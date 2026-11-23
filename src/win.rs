//! Windows-only parts (WebView2). main.rs calls them by the same names as the macOS ones.

/// Ad and tracker blocking. WebView2 has no rule lists, so every request of a page is checked
/// against the host list as it is made, and blocked ones get an empty 403 instead.
pub mod adblock {
    use crate::rules::blocked_url;
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, WebResourceRequestedEventHandler, take_pwstr};
    use windows_core::{HSTRING, Interface, PWSTR};
    use wry::WebViewExtWindows;

    pub fn init(_: &std::path::Path) {}

    pub fn apply(view: &wry::WebView) {
        // SAFETY: COM calls on the thread that made the webview, as wry makes them.
        if let Err(e) = unsafe { hook(&view.webview(), view.environment()) } {
            eprintln!("ad blocking is off for this page: {e}");
        }
    }

    unsafe fn hook(webview: &ICoreWebView2, env: ICoreWebView2Environment) -> windows_core::Result<()> {
        let every = HSTRING::from("*");
        unsafe {
            // Newer runtimes also send iframe and worker requests through the hook when asked to.
            match webview.cast::<ICoreWebView2_22>() {
                Ok(newer) => newer.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    &every,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?,
                Err(_) => webview.AddWebResourceRequestedFilter(&every, COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL)?,
            }
            let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                if blocked_url(&take_pwstr(uri)) {
                    let reply = env.CreateWebResourceResponse(None, 403, &HSTRING::from("Blocked"), &HSTRING::new())?;
                    args.SetResponse(&reply)?;
                }
                Ok(())
            }));
            let mut token = 0;
            webview.add_WebResourceRequested(&handler, &mut token)
        }
    }
}

/// Hidden profiles ask WebView2 to use less memory: it then frees caches and may page the
/// background page out. Sleeping profiles need nothing more on Windows.
pub mod quiet {
    use wry::{MemoryUsageLevel, WebViewExtWindows};

    pub fn hidden(view: &wry::WebView) {
        let _ = view.set_memory_usage_level(MemoryUsageLevel::Low);
    }

    pub fn shown(view: &wry::WebView) {
        let _ = view.set_memory_usage_level(MemoryUsageLevel::Normal);
    }

    pub fn trim(_: &std::path::Path) {}
}
