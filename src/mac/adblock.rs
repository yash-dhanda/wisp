//! Ad and tracker blocking on macOS with WebKit's content rule lists, plus lite mode: a second
//! list, added per profile, that blocks the heaviest resources.

use crate::rules::{PART, lite_rules_json, more_hosts, more_rules_json, rules_json};
use block2::RcBlock;
use objc2::{MainThreadMarker, rc::{Retained, Weak}};
use objc2_foundation::{NSError, NSString, NSURL};
use objc2_web_kit::{WKContentRuleList, WKContentRuleListStore, WKUserContentController};
use std::{cell::{Cell, RefCell}, path::Path, ptr, rc::Rc};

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
    /// The short list and the parts of the big one, as they get ready. A profile opened before one is there gets it
    /// then; what it asked for until then was not filtered by it.
    static ADS: RefCell<Vec<Retained<WKContentRuleList>>> = const { RefCell::new(Vec::new()) };
    /// Each page's user-content controller, and whether it is to have the ad lists (not where the site may show ads).
    /// Weak, so a profile put to sleep is not kept alive.
    static PAGES: RefCell<Vec<(Weak<WKUserContentController>, bool)>> = const { RefCell::new(Vec::new()) };
    /// Every part of the big list has been tried.
    static DONE: Cell<bool> = const { Cell::new(false) };
    /// The lite list, or the views waiting for it.
    static LITE: RefCell<Lite> = const { RefCell::new(Lite::Off) };
}

/// A list is ready: every page that blocks ads has it from now on.
fn add(list: Retained<WKContentRuleList>) {
    PAGES.with_borrow(|pages| {
        for manager in pages.iter().filter(|(_, blocks)| *blocks).filter_map(|(m, _)| m.load()) {
            // SAFETY: `load` returned a strong reference, so the manager is alive for the call.
            unsafe { manager.addContentRuleList(&list) };
        }
    });
    ADS.with_borrow_mut(|all| all.push(list));
}

/// Compile the rules of `crate::rules` into lists stored under `store_dir`. Called once on the main thread at start,
/// before any profile opens.
pub fn init(store_dir: &Path) {
    let mtm = MainThreadMarker::new().expect("adblock::init runs on the main thread");
    let _ = std::fs::create_dir_all(store_dir);
    let Some(url) = NSURL::from_directory_path(store_dir) else { return };
    // SAFETY: `url` is a valid file URL of a directory; WebKit keeps its compiled lists there.
    let Some(store) = (unsafe { WKContentRuleListStore::storeWithURL(Some(&url), mtm) }) else { return };
    compile(&store, "wisp-hosts", &rules_json(), "ad blocking", |list| list.into_iter().for_each(add));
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
    big(store, Rc::new(more_hosts()), 0);
}

/// The big list, part `n` and those after it. A part compiled at an earlier start is only looked up.
fn big(store: Retained<WKContentRuleListStore>, hosts: Rc<Vec<&'static str>>, n: usize) {
    let Some(part) = hosts.chunks(PART).nth(n) else { return DONE.set(true) };
    // Named by what is in it, so a newer list is compiled anew.
    let mut hash = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&(1, part), &mut hash); // a new number when more_rules_json changes
    let id = format!("wisp-ads-{:016x}", std::hash::Hasher::finish(&hash));
    let found = {
        let (store, hosts, id) = (store.clone(), hosts.clone(), id.clone());
        RcBlock::new(move |list: *mut WKContentRuleList, _error: *mut NSError| {
            // SAFETY: `list` is null or a valid rule list for the duration of the call.
            if let Some(list) = unsafe { Retained::retain(list) } {
                add(list);
                return big(store.clone(), hosts.clone(), n + 1);
            }
            let Some(part) = hosts.chunks(PART).nth(n) else { return };
            let (next, rest) = (store.clone(), hosts.clone());
            compile(&store, &id, &more_rules_json(part), "a part of the big ad list", move |list| {
                list.into_iter().for_each(add);
                big(next.clone(), rest.clone(), n + 1);
            });
        })
    };
    // SAFETY: a live string and a block WebKit retains until it has run.
    unsafe { store.lookUpContentRuleListForIdentifier_completionHandler(Some(&NSString::from_str(&id)), Some(&found)) };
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

/// Whether every part of the big list is compiled.
pub fn ready() -> bool {
    DONE.get()
}

/// Give one profile's page the ad lists that are ready, and the rest as they come. Called on the main thread right
/// after its webview is built, and again whenever the site it shows may have them or not (`blocks`).
pub fn apply(view: &wry::WebView, blocks: bool) {
    use wry::WebViewExtMacOS;
    let manager = view.manager();
    let had = PAGES.with_borrow_mut(|pages| {
        pages.retain(|(m, _)| m.load().is_some());
        match pages.iter_mut().find(|(m, _)| m.load().is_some_and(|m| ptr::eq(&*m, &*manager))) {
            Some((_, was)) => Some(std::mem::replace(was, blocks)),
            None => {
                pages.push((Weak::new(&manager), blocks));
                None
            }
        }
    });
    if had == Some(blocks) || (had.is_none() && !blocks) {
        return;
    }
    ADS.with_borrow(|all| {
        for list in all {
            // SAFETY: the manager belongs to `view`, which is alive; it retains the list itself.
            unsafe { if blocks { manager.addContentRuleList(list) } else { manager.removeContentRuleList(list) } }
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
