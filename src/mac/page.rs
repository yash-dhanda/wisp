//! Which page a view has on screen.

use objc2::{MainThreadMarker, rc::Retained};
use objc2_foundation::NSString;
use objc2_web_kit::WKContentWorld;
use std::cell::OnceCell;
use wry::{WebView, WebViewExtMacOS};

/// The address of the page that is there. The view's own address is already that of one still on its way, and a
/// page can keep it there: one that asks for its victim's address and never gets an answer would be shown under
/// that name. Pages are listed here only once they have come.
pub fn there(view: &WebView) -> Option<String> {
    // SAFETY: plain getters, on the main thread as every use of a web view is.
    unsafe { Some(view.webview().backForwardList().currentItem()?.URL().absoluteString()?.to_string()) }
}

thread_local! {
    /// Kept: WebKit forgets a world nobody holds, with all it knew, and gives the next asker of that name a new one.
    static WORLD: OnceCell<Retained<WKContentWorld>> = const { OnceCell::new() };
}

/// Run `js` in the page, in a world of wisp's own: it sees the same page, but the page sees nothing of it.
pub fn run_apart(view: &WebView, js: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    WORLD.with(|world| {
        // SAFETY: on the main thread; a nil frame is the page itself, and no answer is asked for.
        unsafe {
            let world = world.get_or_init(|| WKContentWorld::worldWithName(&NSString::from_str("wisp"), mtm));
            view.webview().evaluateJavaScript_inFrame_inContentWorld_completionHandler(&NSString::from_str(js), None, world, None);
        }
    });
}
