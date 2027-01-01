//! Downloads on macOS. WebKit asks where to put a file, and with no answer saves nothing. They go to
//! the user's Downloads folder, over the profile's own data store and so through its proxy.
//!
//! wry's own handler names a download only by its address, so it could neither stop one nor tell two
//! apart. Here wry only says yes; from there each `WKDownload` is kept and answered here. While it
//! arrives a file is called `<name>.part`, and it gets its name when it is whole.

use crate::{Msg, userscripts};
use block2::{DynBlock, RcBlock};
use objc2::{
    MainThreadMarker, MainThreadOnly, define_class, msg_send,
    ffi::{class_getInstanceMethod, method_setImplementation},
    rc::Retained,
    runtime::{AnyClass, AnyObject, Imp, NSObject, ProtocolObject, Sel},
    sel,
};
use objc2_foundation::{NSData, NSError, NSObjectProtocol, NSString, NSURL, NSURLRequest, NSURLResponse};
use objc2_web_kit::{WKDownload, WKDownloadDelegate, WKWebView};
use std::{
    cell::RefCell,
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::OnceLock,
    time::{SystemTime, UNIX_EPOCH},
};
use tao::event_loop::EventLoopProxy;

/// At most this many at once for a profile: a page can start them without a click.
const MOST: usize = 20;
const PART: &str = ".part";

/// What the sidebar is told of a profile's download.
#[derive(Debug, Clone)]
pub enum News {
    Started(String),
    Saved(PathBuf),
    /// The file's name, and why.
    Failed(String, String),
}

struct Page {
    /// Where the web view is, to know it again. Never followed.
    view: usize,
    name: String,
    folder: PathBuf,
    tell: EventLoopProxy<Msg>,
}

struct Job {
    download: Retained<WKDownload>,
    name: String,
    folder: PathBuf,
    /// The file's name once it is whole; empty until WebKit asked for it.
    file: String,
    part: PathBuf,
    tell: EventLoopProxy<Msg>,
    /// Not for the user: wisp reads it, and this is the number of the answer.
    read: Option<usize>,
    kind: String,
}

thread_local! {
    static PAGES: RefCell<Vec<Page>> = const { RefCell::new(Vec::new()) };
    static JOBS: RefCell<Vec<Job>> = const { RefCell::new(Vec::new()) };
    /// A download holds its delegate weakly.
    static KEEPER: RefCell<Option<Retained<Keeper>>> = const { RefCell::new(None) };
}

fn at(view: &WKWebView) -> usize {
    std::ptr::from_ref(view) as usize
}

/// From now on what the page `view` of profile `name` downloads goes to `folder`.
pub fn allow(view: &wry::WebView, name: &str, folder: PathBuf, tell: EventLoopProxy<Msg>) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    let view = view.webview();
    // SAFETY: a plain getter.
    let delegate: Option<Retained<NSObject>> = unsafe { msg_send![&*view, navigationDelegate] };
    let delegate = delegate.ok_or("the page has no navigation delegate")?;
    // `class` and not the object's own class, as in `handoff`.
    // SAFETY: `class` returns a class object, which lives as long as the program.
    let class: &AnyClass = unsafe { msg_send![&*delegate, class] };
    let method = |sel: Sel| {
        // SAFETY: the class and selector are valid; a method lives as long as its class.
        let method = unsafe { class_getInstanceMethod(class, sel) };
        if method.is_null() { Err("this version of the page engine's binding has no downloads") } else { Ok(method.cast_mut()) }
    };
    let answer = method(sel!(webView:decidePolicyForNavigationResponse:decisionHandler:))?;
    let begun = [method(sel!(webView:navigationAction:didBecomeDownload:))?, method(sel!(webView:navigationResponse:didBecomeDownload:))?];
    DECIDE.get_or_init(|| {
        let (ours, begin): (Decide, Begin) = (decide, begin);
        // SAFETY: each function has the arguments of the method it takes the place of, and `decide`
        // calls what was there. What `begin` replaces only hands the download to wry's own delegate.
        unsafe {
            for method in begun {
                method_setImplementation(method, std::mem::transmute::<Begin, Imp>(begin));
            }
            let was = method_setImplementation(answer, std::mem::transmute::<Decide, Imp>(ours));
            std::mem::transmute::<Imp, Decide>(was.expect("a method has an implementation"))
        }
    });
    PAGES.with_borrow_mut(|pages| {
        pages.retain(|p| p.name != name && p.view != at(&view));
        pages.push(Page { view: at(&view), name: name.to_string(), folder, tell });
    });
    Ok(())
}

/// Whether something of profile `name` is still on its way.
pub fn busy(name: &str) -> bool {
    JOBS.with_borrow(|jobs| jobs.iter().any(|j| j.name == name))
}

/// The files on their way to the user's folder, of any profile.
pub fn running() -> Vec<String> {
    JOBS.with_borrow(|jobs| jobs.iter().filter(|j| j.read.is_none() && !j.file.is_empty()).map(|j| j.file.clone()).collect())
}

/// Read `url` for wisp, as profile `name` and over its connection, without touching its page: a site
/// can forbid its page everything, also to be read. The answer is a `Msg::File` with `number`.
pub fn read(view: &wry::WebView, url: &str, number: usize) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    let view = view.webview();
    let url = NSURL::URLWithString(&NSString::from_str(url)).ok_or("that is no address")?;
    let from = at(&view);
    let started = RcBlock::new(move |download: NonNull<WKDownload>| {
        // SAFETY: WebKit hands over a live object.
        keep(from, unsafe { download.as_ref() }, Some(number));
    });
    // SAFETY: on the main thread, where web views are; the block takes what WebKit gives it.
    unsafe { view.startDownloadUsingRequest_completionHandler(&NSURLRequest::requestWithURL(&url), &started) };
    Ok(())
}

/// Forget what wisp reads as `name`. Nothing is answered.
pub fn forget_reads(name: &str) {
    halt(|j| j.name == name && j.read.is_some());
}

/// The bytes there are of what wisp reads as `name`.
pub fn read_size(name: &str) -> u64 {
    JOBS.with_borrow(|jobs| jobs.iter().filter(|j| j.name == name && j.read.is_some()).filter_map(|j| fs::metadata(&j.part).ok()).map(|m| m.len()).sum())
}

/// Stop what profile `name` downloads and remove what there is of it. True if there was any.
pub fn stop(name: &str) -> bool {
    let gone = halt(|j| j.name == name);
    for (tell, name, number) in gone.iter().filter_map(|j| Some((&j.tell, &j.name, j.read?))) {
        let _ = tell.send_event(Msg::File(name.clone(), number, Err("the profile was closed or its downloads stopped".into())));
    }
    !gone.is_empty()
}

fn halt(which: impl Fn(&Job) -> bool) -> Vec<Job> {
    let gone: Vec<Job> = JOBS.with_borrow_mut(|jobs| jobs.extract_if(.., |j| which(j)).collect());
    for job in &gone {
        // SAFETY: on the main thread. No answer is needed: the file is removed now, and WebKit
        // writes on into one that has no name.
        unsafe { job.download.cancel(None) };
        job.clean();
    }
    gone
}

/// The page of profile `name` is closing. True if that cut a download off.
pub fn closed(name: &str) -> bool {
    PAGES.with_borrow_mut(|pages| pages.retain(|p| p.name != name));
    stop(name)
}

impl Job {
    fn clean(&self) {
        if !self.file.is_empty() {
            let _ = fs::remove_file(&self.part);
        }
    }
}

type Decide = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &AnyObject, &DynBlock<dyn Fn(isize)>);
type Begin = extern "C-unwind" fn(&AnyObject, Sel, &WKWebView, &AnyObject, &WKDownload);
/// wry's own answer, which is asked for everything but a file.
static DECIDE: OnceLock<Decide> = OnceLock::new();

/// wry downloads only what WebKit cannot show. A site can also say that something is a file.
extern "C-unwind" fn decide(delegate: &AnyObject, cmd: Sel, view: &WKWebView, answer: &AnyObject, done: &DynBlock<dyn Fn(isize)>) {
    // SAFETY: `response` of a WKNavigationResponse is never nil; the header is asked only of an answer that has some.
    let (url, disposition): (Option<Retained<NSURL>>, Option<Retained<NSString>>) = unsafe {
        let response: Retained<NSURLResponse> = msg_send![answer, response];
        let http = response.respondsToSelector(sel!(valueForHTTPHeaderField:));
        (response.URL(), if http { msg_send![&*response, valueForHTTPHeaderField: &*NSString::from_str("Content-Disposition")] } else { None })
    };
    let file = disposition.is_some_and(|d| d.to_string().trim_start().get(..10).is_some_and(|d| d.eq_ignore_ascii_case("attachment")));
    // A userscript is read off the page, whatever its site calls it.
    let script = url.and_then(|u| u.absoluteString()).is_some_and(|u| userscripts::is_install_url(&u.to_string()));
    match DECIDE.get() {
        Some(wry) if !file || script => wry(delegate, cmd, view, answer, done),
        _ => done.call((2,)), // WKNavigationResponsePolicyDownload
    }
}

extern "C-unwind" fn begin(_: &AnyObject, _: Sel, view: &WKWebView, _: &AnyObject, download: &WKDownload) {
    keep(at(view), download, None);
}

fn keep(view: usize, download: &WKDownload, read: Option<usize>) {
    let page = PAGES.with_borrow(|pages| pages.iter().find(|p| p.view == view).map(|p| (p.name.clone(), p.folder.clone(), p.tell.clone())));
    let (Some((name, folder, tell)), Some(mtm)) = (page, MainThreadMarker::new()) else { return };
    JOBS.with_borrow_mut(|jobs| {
        if jobs.iter().filter(|j| j.name == name).count() >= MOST {
            return; // with no delegate WebKit gives it up
        }
        KEEPER.with_borrow_mut(|keeper| {
            let keeper = keeper.get_or_insert_with(|| Keeper::new(mtm));
            // SAFETY: on the main thread; the keeper lives until wisp ends.
            unsafe { download.setDelegate(Some(ProtocolObject::from_ref(&**keeper))) };
        });
        // SAFETY: a live object WebKit just handed over.
        let download = unsafe { Retained::retain(std::ptr::from_ref(download).cast_mut()) };
        jobs.extend(download.map(|download| Job { download, name, folder, file: String::new(), part: PathBuf::new(), tell, read, kind: String::new() }));
    });
}

fn take(download: &WKDownload) -> Option<Job> {
    JOBS.with_borrow_mut(|jobs| jobs.iter().position(|j| std::ptr::eq(&*j.download, download)).map(|i| jobs.remove(i)))
}

define_class!(
    // SAFETY: NSObject asks nothing of a subclass, and this has no Drop.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = ()]
    struct Keeper;

    unsafe impl NSObjectProtocol for Keeper {}

    // SAFETY: each method has the arguments the protocol gives it.
    unsafe impl WKDownloadDelegate for Keeper {
        #[unsafe(method(download:decideDestinationUsingResponse:suggestedFilename:completionHandler:))]
        fn place(&self, download: &WKDownload, response: &NSURLResponse, suggested: &NSString, answer: &DynBlock<dyn Fn(*const NSURL)>) {
            let part = JOBS.with_borrow_mut(|jobs| {
                let taken: Vec<PathBuf> = jobs.iter().filter(|j| !j.file.is_empty()).map(|j| j.folder.join(&j.file)).collect();
                let job = jobs.iter_mut().find(|j| std::ptr::eq(&*j.download, download))?;
                if let Some(number) = job.read {
                    // SAFETY: only an answer that came over HTTP is asked for its status.
                    let status: isize = unsafe { if response.respondsToSelector(sel!(statusCode)) { msg_send![response, statusCode] } else { 200 } };
                    if !(200..300).contains(&status) {
                        job.kind = format!("the site answered {status}");
                        return None;
                    }
                    job.kind = response.MIMEType().map_or(String::new(), |m| m.to_string());
                    job.file = format!("wisp-read-{}-{number}", std::process::id());
                    job.part = std::env::temp_dir().join(&job.file);
                    let _ = fs::remove_file(&job.part); // WebKit does not write over a file
                    return Some(NSString::from_str(&job.part.to_string_lossy()));
                }
                let _ = fs::create_dir_all(&job.folder);
                job.file = free_name(&job.folder, &safe_name(&suggested.to_string()), &taken);
                job.part = job.folder.join(format!("{}{PART}", job.file));
                let _ = job.tell.send_event(Msg::Download(job.name.clone(), News::Started(job.file.clone())));
                Some(NSString::from_str(&job.part.to_string_lossy()))
            });
            match part {
                Some(part) => answer.call((Retained::as_ptr(&NSURL::fileURLWithPath_isDirectory(&part, false)),)),
                None => answer.call((std::ptr::null(),)),
            }
        }

        #[unsafe(method(downloadDidFinish:))]
        fn finished(&self, download: &WKDownload) {
            let Some(job) = take(download) else { return };
            if let Some(number) = job.read {
                let answer = fs::read(&job.part).map(|bytes| (job.kind.clone(), bytes)).map_err(|e| e.to_string());
                job.clean();
                let _ = job.tell.send_event(Msg::File(job.name, number, answer));
                return;
            }
            from_the_internet(&job.part);
            let mut file = job.folder.join(&job.file); // free when it began; its own part is still there
            if fs::symlink_metadata(&file).is_ok() {
                file = job.folder.join(free_name(&job.folder, &job.file, &[]));
            }
            let news = match fs::rename(&job.part, &file) {
                Ok(()) => News::Saved(file),
                Err(e) => News::Failed(job.file.clone(), e.to_string()),
            };
            let _ = job.tell.send_event(Msg::Download(job.name, news));
        }

        #[unsafe(method(download:didFailWithError:resumeData:))]
        fn failed(&self, download: &WKDownload, error: &NSError, _: Option<&NSData>) {
            let Some(job) = take(download) else { return };
            job.clean();
            if let Some(number) = job.read {
                let why = if job.file.is_empty() && !job.kind.is_empty() { job.kind.clone() } else { error.localizedDescription().to_string() };
                let _ = job.tell.send_event(Msg::File(job.name, number, Err(why)));
                return;
            }
            let file = if job.file.is_empty() { "The file".to_string() } else { job.file.clone() };
            let _ = job.tell.send_event(Msg::Download(job.name, News::Failed(file, error.localizedDescription().to_string())));
        }
    }
);

impl Keeper {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(());
        // SAFETY: NSObject's `init`.
        unsafe { msg_send![super(this), init] }
    }
}

/// A name for a file from what a site calls it: no folder, not hidden, and nothing that makes it read as
/// another kind of file than it is.
fn safe_name(said: &str) -> String {
    let last = said.rsplit(['/', '\\']).next().unwrap_or_default();
    let odd = |c: char| c.is_control() || c == ':' || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let clean: String = last.chars().filter(|&c| !odd(c)).collect();
    let clean = clean.trim().trim_start_matches('.').trim_start();
    if clean.is_empty() {
        return "download".to_string();
    }
    // 255 bytes is the most a name can have; room is left for " (99)" and `PART`.
    let (stem, ext) = split(clean);
    let ext: String = ext.chars().take(30).collect();
    let mut end = stem.len().min(235 - ext.len().min(120));
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{ext}", &stem[..end])
}

/// ("report", ".tar.gz"): where a number goes in between.
fn split(name: &str) -> (&str, &str) {
    let at = name.rfind('.').filter(|&at| at > 0).unwrap_or(name.len());
    let at = name[..at].strip_suffix(".tar").filter(|stem| !stem.is_empty()).map_or(at, str::len);
    name.split_at(at)
}

/// `name`, or with a number if `folder` has one like it or one is on its way there.
fn free_name(folder: &Path, name: &str, taken: &[PathBuf]) -> String {
    let (stem, ext) = split(name);
    let there = |name: &String| {
        let file = folder.join(name);
        fs::symlink_metadata(&file).is_ok() || fs::symlink_metadata(folder.join(format!("{name}{PART}"))).is_ok() || taken.contains(&file)
    };
    std::iter::once(name.to_string()).chain((1..).map(|n| format!("{stem} ({n}){ext}"))).find(|name| !there(name)).expect("numbers do not end")
}

/// What browsers mark a file with so that macOS checks an app before its first start.
fn from_the_internet(file: &Path) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let value = format!("0081;{now:08x};wisp;");
    if let Ok(path) = CString::new(file.as_os_str().as_bytes()) {
        // SAFETY: both strings end in NUL and the length is the value's.
        unsafe { libc::setxattr(path.as_ptr(), c"com.apple.quarantine".as_ptr(), value.as_ptr().cast(), value.len(), 0, 0) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_site_cannot_choose_the_folder_or_disguise_a_file() {
        for (said, want) in [
            ("report.pdf", "report.pdf"), ("../../.ssh/config", "config"), (".zshrc", "zshrc"), ("..", "download"), ("", "download"), ("a/", "download"),
            ("c:\\x\\y.exe", "y.exe"), ("photo\u{202e}gpj.command", "photogpj.command"), ("two\nlines.txt", "twolines.txt"), ("Grüße 2026.txt", "Grüße 2026.txt"),
        ] {
            assert_eq!(safe_name(said), want, "{said:?}");
        }
        let long = safe_name(&format!("{}.pdf", "ü".repeat(400)));
        assert!(long.len() <= 240 && long.ends_with("ü.pdf"), "{long}");
        assert!(safe_name(&format!("a.{}", "ü".repeat(400))).len() <= 240);
    }

    #[test]
    fn a_name_that_is_there_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("wisp-dl-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for name in ["a.tar.gz", "b.txt.part"] {
            fs::write(dir.join(name), "").unwrap();
        }
        assert_eq!(free_name(&dir, "a.tar.gz", &[]), "a (1).tar.gz");
        assert_eq!(free_name(&dir, "b.txt", &[]), "b (1).txt");
        assert_eq!(free_name(&dir, "c", &[dir.join("c"), dir.join("c (1)")]), "c (2)");
        fs::remove_dir_all(&dir).unwrap();
    }
}
