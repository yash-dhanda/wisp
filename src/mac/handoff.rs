//! What a profile with a proxy must not hand to another device, app or service, which would connect
//! its own way: a video to AirPlay, a selection or a link to the right-click menu and Services, and an
//! address to the app that claims it. wry offers none of this, so the last three are added to its own
//! classes; each asks whether the view it is called for has a proxy, and leaves the others as they were.

use block2::{DynBlock, RcBlock};
use objc2::{
    MainThreadMarker, class,
    ffi::{class_addMethod, class_getInstanceMethod, method_setImplementation},
    msg_send,
    rc::Retained,
    runtime::{AnyClass, AnyObject, Imp, NSObject, Sel},
    sel,
};
use objc2_app_kit::{NSEvent, NSMenu, NSUserInterfaceItemIdentification};
use objc2_foundation::{NSArray, NSObjectProtocol, NSString, NSURLRequest, NSUUID};
use objc2_web_kit::{WKWebView, WKWebViewConfiguration, WKWebsiteDataStore};
use std::sync::OnceLock;

/// The right-click items that send the page's words or an address elsewhere.
const MENU: [&str; 9] = ["SearchWeb", "ShareMenu", "LookUp", "Translate", "RevealImage", "WritingTools", "Summarize", "Proofread", "Rewrite"];

/// The configuration of a proxied profile's page: its data store, and no AirPlay, which gives a
/// video's address to another device that fetches it directly. It cannot be changed on a live view.
pub fn configuration(store: [u8; 16]) -> Result<Retained<WKWebViewConfiguration>, String> {
    let mtm = MainThreadMarker::new().ok_or("the proxy can only be set on the main thread")?;
    // SAFETY: on the main thread; a new configuration and public setters.
    unsafe {
        let configuration = WKWebViewConfiguration::new(mtm);
        configuration.setWebsiteDataStore(&WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(store), mtm));
        configuration.setAllowsAirPlayForMediaPlayback(false);
        Ok(configuration)
    }
}

/// Close the other hand-offs for `view`, which must not have loaded anything yet.
pub fn close(view: &wry::WebView) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    let view = view.webview();
    // `class` and not the object's own class, which key-value observing may have put in its place.
    // SAFETY: `class` returns a class object, which lives as long as the program.
    let class: &AnyClass = unsafe { msg_send![&*view, class] };
    let class = std::ptr::from_ref(class).cast_mut();
    // SAFETY: each function has the arguments and return of the method it is added as, which the type
    // string repeats. wry's class has none of the three, so nothing of its own is replaced; adding one
    // a second time does nothing.
    unsafe {
        let menu: extern "C-unwind" fn(&WKWebView, Sel, &NSMenu, *const NSEvent) = will_open_menu;
        class_addMethod(class, sel!(willOpenMenu:withEvent:), std::mem::transmute::<_, Imp>(menu), c"v@:@@".as_ptr());
        let services: extern "C-unwind" fn(&WKWebView, Sel, *const NSString, *const NSString) -> *mut AnyObject = requestor;
        class_addMethod(class, sel!(validRequestorForSendType:returnType:), std::mem::transmute::<_, Imp>(services), c"@@:@@".as_ptr());
        let look: extern "C-unwind" fn(&WKWebView, Sel, *const NSEvent) = quick_look;
        class_addMethod(class, sel!(quickLookWithEvent:), std::mem::transmute::<_, Imp>(look), c"v@:@".as_ptr());
    }
    // SAFETY: a plain getter.
    let delegate: Option<Retained<NSObject>> = unsafe { msg_send![&*view, navigationDelegate] };
    let delegate = delegate.ok_or("the page has no navigation delegate, so it could open other apps")?;
    // SAFETY: as above.
    let class: &AnyClass = unsafe { msg_send![&*delegate, class] };
    // SAFETY: the class and selector are valid; the method, if there, lives as long as the class.
    let method = unsafe { class_getInstanceMethod(class, sel!(webView:decidePolicyForNavigationAction:decisionHandler:)) };
    if method.is_null() {
        return Err("wisp cannot keep this page from opening other apps".into());
    }
    DECIDE.get_or_init(|| {
        let ours: Decide = decide;
        // SAFETY: `decide` has the method's arguments, and calls what was there before.
        unsafe {
            let was = method_setImplementation(method.cast_mut(), std::mem::transmute::<Decide, Imp>(ours));
            std::mem::transmute::<Imp, Decide>(was.expect("a method has an implementation"))
        }
    });
    Ok(())
}

/// Whether the data store of `view` has a proxy.
fn proxied(view: &WKWebView) -> bool {
    // SAFETY: plain getters, on the main thread, where WebKit and AppKit call everything here.
    unsafe {
        let store = view.configuration().websiteDataStore();
        if !store.respondsToSelector(sel!(proxyConfigurations)) {
            return false;
        }
        let proxies: Option<Retained<NSArray<NSObject>>> = msg_send![&*store, proxyConfigurations];
        proxies.is_some_and(|p| p.count() > 0)
    }
}

extern "C-unwind" fn will_open_menu(view: &WKWebView, _: Sel, menu: &NSMenu, event: *const NSEvent) {
    // SAFETY: the superclass's own method, with what it was called with.
    let _: () = unsafe { msg_send![super(view, class!(WKWebView)), willOpenMenu: menu, withEvent: event] };
    if !proxied(view) {
        return;
    }
    for item in menu.itemArray().iter() {
        let id = item.identifier().map(|i| i.to_string()).unwrap_or_default();
        if id.strip_prefix("WKMenuItemIdentifier").is_some_and(|i| MENU.contains(&i)) {
            menu.removeItem(&item);
        }
    }
}

/// Services (the app menu and the right-click menu) ask this for who can give them the selection.
extern "C-unwind" fn requestor(view: &WKWebView, _: Sel, send: *const NSString, back: *const NSString) -> *mut AnyObject {
    if proxied(view) {
        return std::ptr::null_mut();
    }
    // SAFETY: the superclass's own method, with what it was called with; its result is passed on as is.
    unsafe { msg_send![super(view, class!(WKWebView)), validRequestorForSendType: send, returnType: back] }
}

/// Look Up by force click or a three-finger tap.
extern "C-unwind" fn quick_look(view: &WKWebView, _: Sel, event: *const NSEvent) {
    if !proxied(view) {
        // SAFETY: the superclass's own method, with what it was called with.
        let _: () = unsafe { msg_send![super(view, class!(WKWebView)), quickLookWithEvent: event] };
    }
}

type Decide = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &AnyObject, &DynBlock<dyn Fn(isize)>);
/// wry's own answer to a navigation, which `decide` asks first.
static DECIDE: OnceLock<Decide> = OnceLock::new();

/// "Allow" lets macOS open the app that claims a web address (an app link), and another scheme is
/// another app's altogether. WebKit's own "allow, but no app link" is `_WKNavigationActionPolicy`
/// `AllowWithoutTryingAppLink`, two past "allow".
extern "C-unwind" fn decide(delegate: &AnyObject, cmd: Sel, view: &WKWebView, action: &AnyObject, answer: &DynBlock<dyn Fn(isize)>) {
    let Some(&wry) = DECIDE.get() else { return answer.call((0,)) };
    if !proxied(view) {
        return wry(delegate, cmd, view, action, answer);
    }
    // SAFETY: `request` of a WKNavigationAction, a plain getter.
    let request: Retained<NSURLRequest> = unsafe { msg_send![action, request] };
    let web = request.URL().and_then(|u| u.scheme()).is_some_and(|s| ["http", "https", "about", "data", "blob"].contains(&s.to_string().to_lowercase().as_str()));
    let answer: RcBlock<dyn Fn(isize)> = answer.copy();
    let held = RcBlock::new(move |policy: isize| {
        let allow = 1; // WKNavigationActionPolicyAllow
        answer.call((match policy {
            p if p == allow && web => allow + 2,
            p if p == allow => 0,
            p => p,
        },))
    });
    wry(delegate, cmd, view, action, &held);
}
