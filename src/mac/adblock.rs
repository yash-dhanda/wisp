//! Ad and tracker blocking on macOS with WebKit's content rule lists, plus lite mode: a second
//! list, added per profile, that blocks the heaviest resources.

use crate::rules::{lite_rules_json, rules_json};
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::{Retained, Weak}};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore, WKUserContentController};
use std::{cell::RefCell, path::Path, ptr};

/// Where the lite list is. Views turned lite while it compiles wait for it, so a profile
/// restored in lite mode at start-up gets it within milliseconds, not at its next load.
enum Lite {
    /// No list is coming: `init` has not run, or the list failed to compile.
    Off,
    /// Compiling; the user-content controllers of views turned lite meanwhile. Weak, so a
    /// profile put to sleep before the list is ready is not kept alive for it.
    Compiling(Vec<Weak<WKUserContentController>>),
    Ready(Retained<WKContentRuleList>),
}

thread_local! {
    /// None until WebKit has compiled the rules, a few ms after start. A profile opened
    /// before that runs unfiltered until it is next loaded.
    static LIST: RefCell<Option<Retained<WKContentRuleList>>> = const { RefCell::new(None) };
    /// The lite list, or the views waiting for it.
    static LITE: RefCell<Lite> = const { RefCell::new(Lite::Off) };
}

/// Compile `crate::rules::rules_json()` and `lite_rules_json()` into rule lists stored under
/// `store_dir`. Called once on the main thread at start, before any profile opens.
pub fn init(store_dir: &Path) {
    let mtm = MainThreadMarker::new().expect("adblock::init runs on the main thread");
    let _ = std::fs::create_dir_all(store_dir);
    let Some(url) = NSURL::from_directory_path(store_dir) else { return };
    // SAFETY: `url` is a valid file URL of a directory; WebKit keeps its compiled lists there.
    let Some(store) = (unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) }) else { return };
    compile(&store, "wisp-hosts", &rules_json(), "ad blocking", |list| {
        LIST.with_borrow_mut(|l| *l = list);
    });
    LITE.set(Lite::Compiling(Vec::new()));
    compile(&store, "wisp-lite", &lite_rules_json(), "lite mode", |list| {
        let waiting = LITE.replace(list.clone().map_or(Lite::Off, Lite::Ready));
        if let (Lite::Compiling(waiting), Some(list)) = (waiting, list) {
            for manager in waiting.iter().filter_map(Weak::load) {
                // SAFETY: `load` returned a strong reference, so the manager is alive for the
                // call; it retains the list itself.
                unsafe { manager.addContentRuleList(&list) };
            }
        }
    });
}

/// Compile `json` under `id` in `store`. WebKit then calls `done` once, on the main thread,
/// with the list, or with None after this prints why `what` is off.
fn compile(
    store: &WKContentRuleListStore,
    id: &str,
    json: &str,
    what: &'static str,
    done: impl Fn(Option<Retained<WKContentRuleList>>) + 'static,
) {
    let block = RcBlock::new(move |list: *mut WKContentRuleList, error: *mut NSError| {
        // SAFETY: `list` is null or a valid rule list for the duration of the call; retaining
        // it lets `done` keep it for the life of the app.
        let list = unsafe { Retained::retain(list) };
        if list.is_none() {
            // SAFETY: `error` is null or a valid NSError for the duration of the call.
            match unsafe { error.as_ref() } {
                Some(error) => eprintln!("{what} is off: the rule list did not compile: {error}"),
                None => eprintln!("{what} is off: the rule list did not compile"),
            }
        }
        done(list);
    });
    // SAFETY: every argument is a live object and none is None; WebKit copies both strings,
    // retains the block until it has run, and keeps the store alive while it compiles.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str(id)),
            Some(&NSString::from_str(json)),
            Some(&block),
        );
    }
}

/// Add the compiled rule list to one profile's webview, if compilation has finished.
/// Called on the main thread right after each profile's webview is built.
pub fn apply(view: &wry::WebView) {
    use wry::WebViewExtMacOS;
    LIST.with_borrow(|list| {
        if let Some(list) = list {
            // SAFETY: the manager belongs to `view`, which is alive; it retains the list itself.
            unsafe { view.manager().addContentRuleList(list) };
        }
    });
}

/// Turn lite mode on or off for one profile's webview: a second rule list that blocks images,
/// media, web fonts and third-party scripts. Takes effect from the next page load. Called on
/// the main thread; calling it twice with the same value changes nothing.
pub fn set_lite(view: &wry::WebView, on: bool) {
    use wry::WebViewExtMacOS;
    let manager = view.manager();
    LITE.with_borrow_mut(|lite| match lite {
        // SAFETY: the manager belongs to `view`, which is alive, and retains the list itself.
        // It keeps one list per identifier, so a second add replaces the list with itself.
        Lite::Ready(list) if on => unsafe { manager.addContentRuleList(list) },
        // SAFETY: as above; removing a list the manager does not have is a no-op.
        Lite::Ready(list) => unsafe { manager.removeContentRuleList(list) },
        Lite::Compiling(waiting) => {
            // Drop this view's entry (and any for views already gone), then queue it if on.
            waiting.retain(|w| w.load().is_some_and(|m| !ptr::eq(&*m, &*manager)));
            if on {
                waiting.push(Weak::new(&manager));
            }
        }
        Lite::Off => {}
    });
}
