//! Ad and tracker blocking on macOS with WebKit's content rule lists.

use crate::rules::rules_json;
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::Retained};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore};
use std::{cell::RefCell, path::Path};

thread_local! {
    /// None until WebKit has compiled the rules, a few ms after start. A profile opened
    /// before that runs unfiltered until it is next loaded.
    static LIST: RefCell<Option<Retained<WKContentRuleList>>> = const { RefCell::new(None) };
}

/// Compile `crate::rules::rules_json()` into a rule list stored under `store_dir`.
/// Called once on the main thread at start, before any profile opens.
pub fn init(store_dir: &Path) {
    let mtm = MainThreadMarker::new().expect("adblock::init runs on the main thread");
    let _ = std::fs::create_dir_all(store_dir);
    let Some(url) = NSURL::from_directory_path(store_dir) else { return };
    // SAFETY: `url` is a valid file URL of a directory; WebKit keeps its compiled lists there.
    let Some(store) = (unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) }) else { return };
    // WebKit calls this once, on the main thread, with either a list or an error.
    let done = RcBlock::new(|list: *mut WKContentRuleList, error: *mut NSError| {
        // SAFETY: `list` is null or a valid rule list for the duration of the call; retaining
        // it keeps it alive for the life of the app.
        if let Some(list) = unsafe { Retained::retain(list) } {
            LIST.with_borrow_mut(|l| *l = Some(list));
            return;
        }
        // SAFETY: `error` is null or a valid NSError for the duration of the call.
        match unsafe { error.as_ref() } {
            Some(error) => eprintln!("ad blocking is off: the rule list did not compile: {error}"),
            None => eprintln!("ad blocking is off: the rule list did not compile"),
        }
    });
    // SAFETY: every argument is a live object and none is None; WebKit copies both strings,
    // retains the block until it has run, and keeps the store alive while it compiles.
    unsafe {
        store.compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler(
            Some(&NSString::from_str("wisp-hosts")),
            Some(&NSString::from_str(&rules_json())),
            Some(&done),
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
/// media, web fonts and third-party scripts. Takes effect from the next page load.
/// STUB: the lite task fills this in. Keep this signature.
pub fn set_lite(_view: &wry::WebView, _on: bool) {}
