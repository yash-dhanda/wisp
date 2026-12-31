//! What a page asks with `alert`, `confirm` and `prompt`. WebKit leaves the question to the app, and wry has no
//! answer to it: nothing showed, and every "Are you sure?" was a no. Here the sidebar asks (`Msg::Ask`), so that a
//! page cannot stop wisp with it, nor make its question look like wisp's own.
//!
//! The page stands still until it is answered, so each question gets one answer: also when its profile
//! is not on screen, sleeps, or is sent to another page.

use crate::Msg;
use block2::{DynBlock, RcBlock};
use objc2::{
    class,
    ffi::class_addMethod,
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Bool, Imp, Sel},
    sel,
};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;
use std::cell::RefCell;
use tao::event_loop::EventLoopProxy;

/// What to do about a challenge (NSURLSessionAuthChallengeDisposition).
const USE: isize = 0;
const DEFAULT: isize = 1;
const REFUSE: isize = 3;

/// So much of a question is shown.
const LONGEST: usize = 2000;

/// For the sidebar.
#[derive(Debug, Clone)]
pub struct Question {
    pub number: usize,
    /// "alert", "confirm", "prompt" or "login".
    pub kind: &'static str,
    /// The site that asks.
    pub host: String,
    pub text: String,
    /// What the answer to a prompt starts as.
    pub preset: String,
    /// It asked before: the user may tell it to stop.
    pub again: bool,
}

enum Answer {
    Alert(RcBlock<dyn Fn()>),
    Confirm(RcBlock<dyn Fn(Bool)>),
    Prompt(RcBlock<dyn Fn(*const NSString)>),
    Login(RcBlock<dyn Fn(isize, *const AnyObject)>),
}

impl Answer {
    fn give(&self, said: Option<&str>) {
        match self {
            Answer::Alert(done) => done.call(()),
            Answer::Confirm(done) => done.call((Bool::new(said.is_some()),)),
            Answer::Prompt(done) => match said {
                Some(text) => done.call((Retained::as_ptr(&NSString::from_str(text)),)),
                None => done.call((std::ptr::null(),)),
            },
            // The answer is the name, a tab and the password. "No" shows the site's own refusal.
            Answer::Login(done) => match said.and_then(|said| said.split_once('\t')) {
                Some((user, password)) => {
                    let (user, password) = (NSString::from_str(user), NSString::from_str(password));
                    // SAFETY: the class method has these arguments; 1 is "for as long as wisp runs".
                    let login: Retained<AnyObject> = unsafe { msg_send![class!(NSURLCredential), credentialWithUser: &*user, password: &*password, persistence: 1_usize] };
                    done.call((USE, Retained::as_ptr(&login)));
                }
                None => done.call((REFUSE, std::ptr::null())),
            },
        }
    }
}

struct Page {
    /// Where the web view is, to know it again. Never followed.
    view: usize,
    name: String,
    tell: EventLoopProxy<Msg>,
    /// The sites that asked something here, and whether the user told them to stop.
    hosts: Vec<(String, bool)>,
}

thread_local! {
    static PAGES: RefCell<Vec<Page>> = const { RefCell::new(Vec::new()) };
    /// Questions without an answer: number, profile, site.
    static OPEN: RefCell<Vec<(usize, String, String, Answer)>> = const { RefCell::new(Vec::new()) };
    static LAST: RefCell<usize> = const { RefCell::new(0) };
}

fn at(view: &WKWebView) -> usize {
    std::ptr::from_ref(view) as usize
}

type Tell = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &NSString, &AnyObject, &DynBlock<dyn Fn()>);
type Sure = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &NSString, &AnyObject, &DynBlock<dyn Fn(Bool)>);
type Text = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &NSString, Option<&NSString>, &AnyObject, &DynBlock<dyn Fn(*const NSString)>);

/// From now on what the page `view` of profile `name` asks is shown.
pub fn allow(view: &wry::WebView, name: &str, tell: EventLoopProxy<Msg>) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    let view = view.webview();
    // SAFETY: a plain getter.
    let delegate: Option<Retained<AnyObject>> = unsafe { msg_send![&*view, UIDelegate] };
    let delegate = delegate.ok_or("the page has no delegate for its questions")?;
    // SAFETY: `class` returns a class object, which lives as long as the program.
    let class: &AnyClass = unsafe { msg_send![&*delegate, class] };
    let (tells, sure, text): (Tell, Sure, Text) = (alert, confirm, prompt);
    // SAFETY: each function has the arguments of the method it is added as, and the types say so. A method
    // that is there already (a later wry could have its own) stays.
    unsafe {
        let class = std::ptr::from_ref(class).cast_mut();
        class_addMethod(class, sel!(webView:runJavaScriptAlertPanelWithMessage:initiatedByFrame:completionHandler:), std::mem::transmute::<Tell, Imp>(tells), c"v@:@@@@?".as_ptr());
        class_addMethod(class, sel!(webView:runJavaScriptConfirmPanelWithMessage:initiatedByFrame:completionHandler:), std::mem::transmute::<Sure, Imp>(sure), c"v@:@@@@?".as_ptr());
        class_addMethod(class, sel!(webView:runJavaScriptTextInputPanelWithPrompt:defaultText:initiatedByFrame:completionHandler:), std::mem::transmute::<Text, Imp>(text), c"v@:@@@@@?".as_ptr());
        let pages: Option<Retained<AnyObject>> = msg_send![&*view, navigationDelegate];
        let pages = pages.ok_or("the page has no navigation delegate for its questions")?;
        let their: &AnyClass = msg_send![&*pages, class];
        let login: Login = login;
        class_addMethod(std::ptr::from_ref(their).cast_mut(), sel!(webView:didReceiveAuthenticationChallenge:completionHandler:), std::mem::transmute::<Login, Imp>(login), c"v@:@@@?".as_ptr());
        let _: () = msg_send![&*view, setNavigationDelegate: None::<&AnyObject>];
        let _: () = msg_send![&*view, setNavigationDelegate: &*pages];
        // WebKit looks at what a delegate can do when it is set.
        let _: () = msg_send![&*view, setUIDelegate: None::<&AnyObject>];
        let _: () = msg_send![&*view, setUIDelegate: &*delegate];
    }
    PAGES.with_borrow_mut(|pages| {
        pages.retain(|p| p.name != name && p.view != at(&view));
        pages.push(Page { view: at(&view), name: name.to_string(), tell, hosts: Vec::new() });
    });
    Ok(())
}

extern "C-unwind" fn alert(_: &AnyObject, _: Sel, view: &WKWebView, text: &NSString, frame: &AnyObject, done: &DynBlock<dyn Fn()>) {
    ask(view, "alert", text, None, frame, Answer::Alert(done.copy()));
}

extern "C-unwind" fn confirm(_: &AnyObject, _: Sel, view: &WKWebView, text: &NSString, frame: &AnyObject, done: &DynBlock<dyn Fn(Bool)>) {
    ask(view, "confirm", text, None, frame, Answer::Confirm(done.copy()));
}

extern "C-unwind" fn prompt(_: &AnyObject, _: Sel, view: &WKWebView, text: &NSString, preset: Option<&NSString>, frame: &AnyObject, done: &DynBlock<dyn Fn(*const NSString)>) {
    ask(view, "prompt", text, preset, frame, Answer::Prompt(done.copy()));
}

type Login = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &AnyObject, &DynBlock<dyn Fn(isize, *const AnyObject)>);

/// A site, not the proxy, asks for a name and a password in the browser's own box.
extern "C-unwind" fn login(_: &AnyObject, _: Sel, view: &WKWebView, challenge: &AnyObject, done: &DynBlock<dyn Fn(isize, *const AnyObject)>) {
    // SAFETY: WebKit hands over an NSURLAuthenticationChallenge; these are its plain getters.
    let (method, host, safe, proxy, wrong) = unsafe {
        let space: Retained<AnyObject> = msg_send![challenge, protectionSpace];
        let method: Retained<NSString> = msg_send![&*space, authenticationMethod];
        let host: Retained<NSString> = msg_send![&*space, host];
        let scheme: Option<Retained<NSString>> = msg_send![&*space, protocol];
        let proxy: Bool = msg_send![&*space, isProxy];
        let wrong: isize = msg_send![challenge, previousFailureCount];
        (method.to_string(), host.to_string(), scheme.is_some_and(|s| s.to_string() == "https"), proxy.as_bool(), wrong)
    };
    let password = ["HTTPBasic", "HTTPDigest", "NTLM"].iter().any(|kind| method == format!("NSURLAuthenticationMethod{kind}"));
    if !password || proxy {
        return done.call((DEFAULT, std::ptr::null()));
    }
    if wrong >= 3 {
        return done.call((REFUSE, std::ptr::null()));
    }
    let note = if safe { "" } else { "The connection is not encrypted." };
    put(view, "login", note.to_string(), String::new(), host, Answer::Login(done.copy()));
}

fn ask(view: &WKWebView, kind: &'static str, text: &NSString, preset: Option<&NSString>, frame: &AnyObject, answer: Answer) {
    // SAFETY: WebKit hands over a WKFrameInfo; its origin and the origin's host are never nil.
    let host = unsafe {
        let origin: Retained<AnyObject> = msg_send![frame, securityOrigin];
        let host: Retained<NSString> = msg_send![&*origin, host];
        host.to_string()
    };
    let short = |text: &NSString| text.to_string().chars().take(LONGEST).collect::<String>();
    put(view, kind, short(text), preset.map(short).unwrap_or_default(), host, answer);
}

fn put(view: &WKWebView, kind: &'static str, text: String, preset: String, host: String, answer: Answer) {
    let number = LAST.with_borrow_mut(|last| {
        *last += 1;
        *last
    });
    let known = PAGES.with_borrow_mut(|pages| {
        let page = pages.iter_mut().find(|p| p.view == at(view))?;
        let again = match page.hosts.iter().find(|(h, _)| *h == host) {
            Some((_, true)) => return None, // told to stop
            Some(_) => true,
            None => {
                page.hosts.push((host.clone(), false));
                false
            }
        };
        Some((page.name.clone(), page.tell.clone(), again))
    });
    let Some((name, tell, again)) = known else { return answer.give(None) };
    let question = Question { number, kind, host: host.clone(), text, preset, again };
    OPEN.with_borrow_mut(|open| open.push((number, name.clone(), host, answer)));
    if tell.send_event(Msg::Ask(name, question)).is_err() {
        reply(number, None, false);
    }
}

/// The user's answer to question `number`; None is a no. `hush`: the site is to ask nothing more in this page.
pub fn reply(number: usize, said: Option<&str>, hush: bool) {
    let found = OPEN.with_borrow_mut(|open| open.iter().position(|q| q.0 == number).map(|i| open.remove(i)));
    let Some((_, name, host, answer)) = found else { return };
    if hush {
        PAGES.with_borrow_mut(|pages| pages.iter_mut().filter(|p| p.name == name).flat_map(|p| &mut p.hosts).filter(|h| h.0 == host).for_each(|h| h.1 = true));
    }
    answer.give(said); // last: the page goes on, and can ask again
}

/// Say no to what is open and `which` profiles asked. True if there was any.
pub fn refuse(which: impl Fn(&str) -> bool) -> bool {
    let gone: Vec<_> = OPEN.with_borrow_mut(|open| open.extract_if(.., |q| which(&q.1)).collect());
    gone.iter().for_each(|q| q.3.give(None));
    !gone.is_empty()
}

/// The page of profile `name` is closing.
pub fn closed(name: &str) -> bool {
    PAGES.with_borrow_mut(|pages| pages.retain(|p| p.name != name));
    refuse(|n| n == name)
}
