//! Per-profile proxy on macOS: WebKit takes a proxy per website data store (macOS 14 and newer).
//!
//! Each profile has a data store of its own, found by the 16-byte id in `store_id`. A proxy set on
//! that store applies to every webview built on it, and to nothing else. WebKit has no Rust
//! binding for `WKWebsiteDataStore.proxyConfigurations`, so it is set with a message of its own:
//! an array of Network.framework `nw_proxy_config_t` objects (HTTP CONNECT or SOCKS5).

use crate::network::{Kind, Proxy};
use objc2::{MainThreadMarker, msg_send, rc::{Retained, autoreleasepool}, runtime::{AnyClass, NSObject}, sel};
use objc2_foundation::{NSArray, NSObjectProtocol, NSString, NSUUID};
use objc2_web_kit::WKWebsiteDataStore;
use std::ffi::{CString, c_char};

/// Network.framework objects (`nw_endpoint_t`, `nw_proxy_config_t`) are Objective-C objects that
/// the `nw_*_create_*` calls return retained, so a `Retained` takes them over and releases them.
type NwObject = *mut NSObject;

// SAFETY (all four): plain C calls into Network.framework (macOS 14), declared as in
// <Network/proxy_config.h> and <Network/endpoint.h>. The string arguments are NUL-terminated and
// outlive the call; Network copies them.
#[link(name = "Network", kind = "framework")]
unsafe extern "C" {
    fn nw_endpoint_create_host(host: *const c_char, port: *const c_char) -> NwObject;
    fn nw_proxy_config_create_http_connect(endpoint: NwObject, tls_options: NwObject) -> NwObject;
    fn nw_proxy_config_create_socksv5(endpoint: NwObject) -> NwObject;
    fn nw_proxy_config_set_username_and_password(config: NwObject, user: *const c_char, pass: *const c_char);
}

/// Give the data store with identifier `id` the proxy in `proxy`. Called on the main thread right
/// before that profile's webview is built, so the first connection already uses it.
///
/// `Kind::None` takes any proxy off the store: the store object lives as long as the process, so a
/// profile whose proxy was removed must be given that, not skipped. A proxy that is down fails the
/// page rather than falling back to a direct connection (Network's default). Never prints or
/// returns the password.
pub fn apply(id: &[u8; 16], proxy: &Proxy) -> Result<(), String> {
    let wanted = Wanted::from(proxy)?; // before anything touches WebKit, so a bad one never reaches it
    if *id == [0; 16] {
        return Err("a profile's data store id cannot be all zeros".into()); // WebKit throws on it
    }
    let mtm = MainThreadMarker::new().ok_or("the proxy can only be set on the main thread")?;
    // WebKit hands the store out autoreleased. Own pool, so that this call does not keep the
    // store alive until some outer pool drains: WebKit cannot delete a store while one is held.
    autoreleasepool(|_| {
        // SAFETY: on the main thread (proof above); `NSUUID::from_bytes` makes a valid, non-zero id.
        let store = unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(*id), mtm) };
        if !store.respondsToSelector(sel!(setProxyConfigurations:)) {
            return Err("this macOS cannot give a profile its own proxy (needs macOS 14 or newer)".into());
        }
        let configs: Retained<NSArray<NSObject>> = match wanted {
            None => NSArray::new(),
            Some(wanted) => NSArray::from_retained_slice(&[wanted.config()?]),
        }; // the array holds the config now; ours is released here
        // SAFETY: `setProxyConfigurations:` takes an NSArray of nw_proxy_config_t and returns nothing.
        unsafe { msg_send![&*store, setProxyConfigurations: &*configs] }
        Ok(())
    })
}

/// What WebKit has a switch for and must be off with a proxy. A macOS without one of them has nothing to turn off.
/// - WebTransport sends UDP straight to the other end.
/// - Click measurement: for a click on a link made for it, WebKit asks the page's site for a key, and later sends it
///   and the other site a report, each over a connection of its own that knows no proxy.
/// - Sharing hands the page's words and address to other apps, which look at it their own way.
const OFF: [&str; 3] = ["WebTransportEnabled", "PrivateClickMeasurementEnabled", "WebShareEnabled"];

/// WebRTC sends UDP straight to the other end, around any proxy; Safe Browsing lookups are the system's
/// own requests, outside it too. Turns both and those of `OFF` off for the pages of `view`, which must not
/// have loaded anything yet. Most have no public switch: these are WebKit's own, as `ProxyNet.swift`
/// uses them on iPhone. Err when this macOS lacks them, and then a profile with a proxy must load nothing.
pub fn close_side_doors(view: &wry::WebView) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    const CANNOT: &str = "this macOS does not let wisp turn off WebRTC and WebTransport, which go around a proxy, so it loads nothing";
    MainThreadMarker::new().ok_or("the proxy can only be set on the main thread")?;
    autoreleasepool(|_| {
        // SAFETY: on the main thread (proof above). `configuration` is a copy, but its preferences are the view's own.
        let preferences: Retained<NSObject> = unsafe {
            let configuration: Retained<NSObject> = msg_send![&*view.webview(), configuration];
            msg_send![&*configuration, preferences]
        };
        let class: &AnyClass = objc2::class!(WKPreferences);
        if !preferences.respondsToSelector(sel!(_setPeerConnectionEnabled:))
            || !preferences.respondsToSelector(sel!(_setEnabled:forFeature:))
            // SAFETY: `respondsToSelector:` on a class object asks about its class methods.
            || !unsafe { msg_send![class, respondsToSelector: sel!(_features)] }
        {
            return Err(CANNOT.to_string());
        }
        // SAFETY: WebKit's own methods, found above. `_features` gives an NSArray of _WKFeature, whose
        // `key` is an NSString.
        unsafe {
            let _: () = msg_send![&*preferences, _setPeerConnectionEnabled: false];
            let _: () = msg_send![&*preferences, setFraudulentWebsiteWarningEnabled: false];
            let features: Retained<NSArray<NSObject>> = msg_send![class, _features];
            for feature in features.iter() {
                let key: Retained<NSString> = msg_send![&*feature, key];
                if OFF.contains(&key.to_string().as_str()) {
                    let _: () = msg_send![&*preferences, _setEnabled: false, forFeature: &*feature];
                }
            }
        }
        Ok(())
    })
}

/// A profile without a proxy that was told to have no WebRTC. Before its first page, as `close_side_doors`.
pub fn no_webrtc(view: &wry::WebView) -> Result<(), String> {
    use wry::WebViewExtMacOS;
    MainThreadMarker::new().ok_or("WebRTC can only be turned off on the main thread")?;
    autoreleasepool(|_| {
        // SAFETY: on the main thread (proof above). `configuration` is a copy, but its preferences are the view's own.
        let preferences: Retained<NSObject> = unsafe {
            let configuration: Retained<NSObject> = msg_send![&*view.webview(), configuration];
            msg_send![&*configuration, preferences]
        };
        if !preferences.respondsToSelector(sel!(_setPeerConnectionEnabled:)) {
            return Err("this macOS does not let wisp turn off WebRTC, so this profile loads nothing. Set WebRTC to Normal.".to_string());
        }
        // SAFETY: WebKit's own method, found above.
        let _: () = unsafe { msg_send![&*preferences, _setPeerConnectionEnabled: false] };
        Ok(())
    })
}

/// A proxy that passed the checks, in the C strings Network wants.
struct Wanted {
    kind: Kind,
    host: CString,
    port: CString,
    /// Set only when there is a user name; a password alone is no login.
    login: Option<(CString, Option<CString>)>,
}

impl Wanted {
    /// `Ok(None)` for no proxy, `Err` saying what is wrong (never quoting the password).
    fn from(proxy: &Proxy) -> Result<Option<Self>, String> {
        if proxy.kind == Kind::None {
            return Ok(None);
        }
        let host = proxy.host.strip_prefix('[').and_then(|h| h.strip_suffix(']')).unwrap_or(&proxy.host);
        if host.is_empty() {
            return Err("the proxy host is empty".into());
        }
        let name_char = |c: char| c.is_alphanumeric() || matches!(c, '-' | '.' | '_' | ':');
        if host.len() > 253 || !host.chars().all(name_char) {
            return Err(format!("\"{}\" is not a host name or address", proxy.host.escape_debug()));
        }
        if proxy.port == 0 {
            return Err("the proxy port must be between 1 and 65535".into());
        }
        // SOCKS5 sends each of them with a one-byte length (RFC 1929).
        let limit = if proxy.kind == Kind::Socks5 { 255 } else { usize::MAX };
        if proxy.user.len() > limit || proxy.pass.len() > limit {
            return Err("the proxy user name or password is longer than SOCKS5 allows (255 bytes)".into());
        }
        let text = |s: &str, what: &str| CString::new(s).map_err(|_| format!("the proxy {what} has a NUL character"));
        let login = match proxy.user.as_str() {
            "" => None,
            user => {
                let pass = if proxy.pass.is_empty() { None } else { Some(text(&proxy.pass, "password")?) };
                Some((text(user, "user name")?, pass))
            }
        };
        Ok(Some(Self {
            kind: proxy.kind,
            host: text(host, "host")?,
            port: text(&proxy.port.to_string(), "port")?,
            login,
        }))
    }

    /// The `nw_proxy_config_t`, owned.
    fn config(&self) -> Result<Retained<NSObject>, String> {
        // SAFETY: both strings are NUL-terminated; null means Network refused them.
        let endpoint = unsafe { nw_endpoint_create_host(self.host.as_ptr(), self.port.as_ptr()) };
        // SAFETY: a non-null result is a retained object that nothing else owns.
        let endpoint = unsafe { Retained::from_raw(endpoint) }.ok_or("Network.framework refused the proxy address")?;
        let endpoint: *mut NSObject = Retained::as_ptr(&endpoint).cast_mut();
        let config = match self.kind {
            // SAFETY: `endpoint` is alive (held above); no TLS options: the proxy is spoken to in the clear.
            Kind::Http => unsafe { nw_proxy_config_create_http_connect(endpoint, std::ptr::null_mut()) },
            // SAFETY: as above.
            _ => unsafe { nw_proxy_config_create_socksv5(endpoint) },
        }; // the config retains the endpoint; ours is released when `endpoint` drops
        // SAFETY: a non-null result is a retained object that nothing else owns.
        let config = unsafe { Retained::from_raw(config) }.ok_or("Network.framework refused the proxy settings")?;
        if let Some((user, pass)) = &self.login {
            let pass = pass.as_ref().map_or(std::ptr::null(), |p| p.as_ptr());
            // SAFETY: `config` is alive; `user` is NUL-terminated and `pass` is too, or null.
            unsafe { nw_proxy_config_set_username_and_password(Retained::as_ptr(&config).cast_mut(), user.as_ptr(), pass) };
        }
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(kind: Kind, host: &str, port: u16) -> Proxy {
        Proxy { kind, host: host.into(), port, ..Proxy::default() }
    }

    #[test]
    fn bad_proxies_are_errors_before_webkit_is_touched() {
        // Not the main thread here: reaching WebKit would fail with a different message.
        for (bad, why) in [
            (proxy(Kind::Http, "", 8080), "empty"),
            (proxy(Kind::Http, "   ", 8080), "not a host"),
            (proxy(Kind::Socks5, "a b", 1080), "not a host"),
            (proxy(Kind::Socks5, "host/path", 1080), "not a host"),
            (proxy(Kind::Http, "user@host", 1080), "not a host"),
            (proxy(Kind::Http, "nul\0host", 1080), "not a host"),
            (proxy(Kind::Http, "proxy.example", 0), "port"),
            (Proxy { user: "x".repeat(256), ..proxy(Kind::Socks5, "p.example", 1080) }, "255"),
            (Proxy { user: "a\0b".into(), ..proxy(Kind::Http, "p.example", 80) }, "NUL"),
            (Proxy { user: "u".into(), pass: "a\0b".into(), ..proxy(Kind::Http, "p.example", 80) }, "NUL"),
        ] {
            let err = apply(&[7; 16], &bad).unwrap_err();
            assert!(err.contains(why), "{bad:?}: {err}");
        }
    }

    #[test]
    fn errors_never_quote_the_password() {
        let secret = "hunter2-secret";
        let bad = [
            Proxy { user: "a\0b".into(), pass: secret.into(), ..proxy(Kind::Http, "p.example", 80) },
            Proxy { user: "u".into(), pass: secret.repeat(30), ..proxy(Kind::Socks5, "p.example", 1080) },
            Proxy { user: "u".into(), pass: secret.into(), ..proxy(Kind::Http, "bad host", 80) },
            Proxy { user: "u".into(), pass: secret.into(), ..proxy(Kind::Http, "p.example", 0) },
        ];
        for p in bad {
            let err = apply(&[7; 16], &p).unwrap_err();
            assert!(!err.contains(secret), "the error quotes the password: {err}");
        }
    }

    #[test]
    fn good_proxies_are_accepted_by_the_checks() {
        let ok = |p: &Proxy| Wanted::from(p).map(|w| w.is_some());
        assert_eq!(ok(&Proxy::default()), Ok(false), "no proxy");
        assert_eq!(ok(&proxy(Kind::Http, "proxy.example.com", 8080)), Ok(true));
        assert_eq!(ok(&proxy(Kind::Socks5, "127.0.0.1", 1080)), Ok(true));
        assert_eq!(ok(&proxy(Kind::Socks5, "::1", 1080)), Ok(true));
        assert_eq!(ok(&proxy(Kind::Socks5, "[2001:db8::1]", 1080)), Ok(true));
        assert_eq!(ok(&Proxy { user: "u".into(), pass: "p".into(), ..proxy(Kind::Http, "p_1.example", 3128) }), Ok(true));
    }

    #[test]
    fn it_refuses_off_the_main_thread_and_a_zero_id_instead_of_crashing() {
        let err = apply(&[7; 16], &proxy(Kind::Http, "p.example", 80)).unwrap_err();
        assert!(err.contains("main thread"), "{err}");
        let err = apply(&[0; 16], &Proxy::default()).unwrap_err();
        assert!(err.contains("zeros"), "{err}");
    }
}
