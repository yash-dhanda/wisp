//! What sites saved in a profile (localStorage), for `sharing`'s porter on macOS: which sites there
//! are, and a page of each that is given to the view as text, so that no site is contacted.

use objc2::{msg_send, rc::Retained, runtime::NSObject};
use objc2_foundation::{NSArray, NSSet, NSString, NSURL, ns_string};
use objc2_web_kit::WKWebsiteDataRecord;
use std::ptr::NonNull;
use wry::WebViewExtMacOS;

/// Show an empty page of `url`'s site. Whether the view took it.
pub fn blank(view: &wry::WebView, url: &str) -> bool {
    let Some(url) = NSURL::URLWithString(&NSString::from_str(url)) else { return false };
    let view = view.webview();
    // SAFETY: on the main thread, as every wry view; the method takes an NSString and an NSURL and
    // returns a WKNavigation or nil.
    let going: Option<Retained<NSObject>> = unsafe { msg_send![&*view, loadHTMLString: ns_string!("<!doctype html>"), baseURL: &*url] };
    going.is_some()
}

/// Ask WebKit which sites saved something in the view's profile. It names them by their main domain
/// only, so each stands for its address with and without `www`.
pub fn sites(view: &wry::WebView, done: impl Fn(Vec<String>) + 'static) {
    let found = block2::RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
        // SAFETY: WebKit calls this on the main thread with an array that lives through the call.
        let names = unsafe { records.as_ref() }.iter().map(|record| unsafe { record.displayName() }.to_string());
        done(names.flat_map(|name| addresses(&name)).collect());
    });
    let types = NSSet::from_slice(&[ns_string!("WKWebsiteDataTypeLocalStorage")]);
    // SAFETY: on the main thread; the view's own data store.
    unsafe { view.webview().configuration().websiteDataStore().fetchDataRecordsOfTypes_completionHandler(&types, &found) };
}

/// WebKit never finishes a page of `www` and a bare number address.
fn addresses(name: &str) -> Vec<String> {
    let mut all = vec![format!("https://{name}")];
    if name.contains('.') && name.parse::<std::net::IpAddr>().is_err() {
        all.push(format!("https://www.{name}"));
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_domain_stands_for_its_www_address_too_and_a_number_does_not() {
        assert_eq!(addresses("example.com"), ["https://example.com", "https://www.example.com"]);
        assert_eq!(addresses("127.0.0.1"), ["https://127.0.0.1"]);
        assert_eq!(addresses("localhost"), ["https://localhost"]);
    }
}
