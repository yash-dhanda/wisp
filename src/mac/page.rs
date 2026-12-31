//! Which page a view has on screen.

use wry::{WebView, WebViewExtMacOS};

/// The address of the page that is there. The view's own address is already that of one still on its way, and a
/// page can keep it there: one that asks for its victim's address and never gets an answer would be shown under
/// that name. Pages are listed here only once they have come.
pub fn there(view: &WebView) -> Option<String> {
    // SAFETY: plain getters, on the main thread as every use of a web view is.
    unsafe { Some(view.webview().backForwardList().currentItem()?.URL().absoluteString()?.to_string()) }
}
