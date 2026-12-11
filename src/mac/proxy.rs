//! Per-profile network on macOS: WebKit takes a proxy per website data store (macOS 14 and newer).
//!
//! Each profile has a data store of its own, found by the 16-byte id in `store_id`. A proxy set on
//! that store applies to every webview built on it, and to nothing else. WebKit has no Rust
//! binding for `WKWebsiteDataStore.proxyConfigurations`, so it is set with a message of its own:
//! an array of Network.framework `nw_proxy_config_t` objects.
//!
//! Every profile's store is pointed at wisp's own relay on 127.0.0.1 (HTTP CONNECT, logging in as
//! the profile's id with the run's token), so that the bytes its pages move can be counted. The
//! relay (see `relay.rs`) then connects directly, or through the profile's own proxy, which is
//! registered with it here. WebKit does not send loopback destinations through any proxy, so pages
//! on localhost are neither relayed nor counted.

use crate::{
    network::{Kind, Proxy},
    relay::{Endpoint, Relay},
    traffic::id_hex,
};
use objc2::{MainThreadMarker, msg_send, rc::{Retained, autoreleasepool}, runtime::NSObject, sel};
use objc2_foundation::{NSArray, NSObjectProtocol, NSUUID};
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
    fn nw_proxy_config_set_username_and_password(config: NwObject, user: *const c_char, pass: *const c_char);
}

/// Send the data store with identifier `id` through the relay, and tell the relay where that
/// profile's traffic goes: out directly, or through `proxy`. Called on the main thread right before
/// that profile's webview is built, so the first connection already uses it.
///
/// Every profile gets the relay, `Kind::None` ones too: the store object lives as long as the
/// process, so a profile whose proxy was removed is set again (to the relay, now going direct)
/// rather than skipped. A relay or an upstream proxy that is down fails the page rather than
/// falling back to a direct connection (Network's default, and the relay's own rule). Never prints
/// or returns the password.
pub fn apply(id: &[u8; 16], proxy: &Proxy, relay: &Relay) -> Result<(), String> {
    check(proxy)?; // before anything touches WebKit, so a bad one never reaches it
    if *id == [0; 16] {
        return Err("a profile's data store id cannot be all zeros".into()); // WebKit throws on it
    }
    let mtm = MainThreadMarker::new().ok_or("the proxy can only be set on the main thread")?;
    let key = id_hex(id);
    let config = Wanted::new(&relay.endpoint(&key))?;
    // WebKit hands the store out autoreleased. Own pool, so that this call does not keep the
    // store alive until some outer pool drains: WebKit cannot delete a store while one is held.
    autoreleasepool(|_| {
        // SAFETY: on the main thread (proof above); `NSUUID::from_bytes` makes a valid, non-zero id.
        let store = unsafe { WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(*id), mtm) };
        if !store.respondsToSelector(sel!(setProxyConfigurations:)) {
            return Err("this macOS cannot give a profile its own proxy (needs macOS 14 or newer)".into());
        }
        let configs: Retained<NSArray<NSObject>> = NSArray::from_retained_slice(&[config.config()?]); // the array holds the config now; ours is released here
        // Registered once WebKit can take it, so that a failure above leaves the relay as it was.
        relay.register(&key, proxy.clone());
        // SAFETY: `setProxyConfigurations:` takes an NSArray of nw_proxy_config_t and returns nothing.
        unsafe { msg_send![&*store, setProxyConfigurations: &*configs] }
        Ok(())
    })
}

/// Whether the profile's own proxy is one the relay can use. `Err` says what is wrong, never
/// quoting the password.
fn check(proxy: &Proxy) -> Result<(), String> {
    if proxy.kind == Kind::None {
        return Ok(());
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
    if proxy.user.contains('\0') {
        return Err("the proxy user name has a NUL character".into());
    }
    if proxy.pass.contains('\0') {
        return Err("the proxy password has a NUL character".into());
    }
    if proxy.host.contains('\0') {
        return Err("the proxy host has a NUL character".into());
    }
    Ok(())
}

/// The relay's address and login, in the C strings Network wants.
struct Wanted {
    port: CString,
    user: CString,
    pass: CString,
}

impl Wanted {
    fn new(relay: &Endpoint) -> Result<Self, String> {
        let text = |s: &str| CString::new(s).map_err(|_| "the relay's login has a NUL character".to_string());
        Ok(Self { port: text(&relay.port.to_string())?, user: text(&relay.user)?, pass: text(&relay.pass)? })
    }

    /// The `nw_proxy_config_t`, owned: HTTP CONNECT to the relay, spoken in the clear (it is on this machine).
    fn config(&self) -> Result<Retained<NSObject>, String> {
        // SAFETY: both strings are NUL-terminated; null means Network refused them.
        let endpoint = unsafe { nw_endpoint_create_host(c"127.0.0.1".as_ptr(), self.port.as_ptr()) };
        // SAFETY: a non-null result is a retained object that nothing else owns.
        let endpoint = unsafe { Retained::from_raw(endpoint) }.ok_or("Network.framework refused the relay's address")?;
        let endpoint: *mut NSObject = Retained::as_ptr(&endpoint).cast_mut();
        // SAFETY: `endpoint` is alive (held above); no TLS options: the relay is spoken to in the clear.
        let config = unsafe { nw_proxy_config_create_http_connect(endpoint, std::ptr::null_mut()) }; // the config retains the endpoint; ours is released when `endpoint` drops
        // SAFETY: a non-null result is a retained object that nothing else owns.
        let config = unsafe { Retained::from_raw(config) }.ok_or("Network.framework refused the relay's settings")?;
        // SAFETY: `config` is alive; both strings are NUL-terminated.
        unsafe { nw_proxy_config_set_username_and_password(Retained::as_ptr(&config).cast_mut(), self.user.as_ptr(), self.pass.as_ptr()) };
        Ok(config)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::traffic::Traffic;

    fn proxy(kind: Kind, host: &str, port: u16) -> Proxy {
        Proxy { kind, host: host.into(), port, ..Proxy::default() }
    }

    fn relay() -> Relay {
        Relay::start(Traffic::new()).unwrap()
    }

    #[test]
    fn bad_proxies_are_errors_before_webkit_is_touched() {
        let relay = relay();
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
            let err = apply(&[7; 16], &bad, &relay).unwrap_err();
            assert!(err.contains(why), "{bad:?}: {err}");
        }
    }

    #[test]
    fn errors_never_quote_the_password() {
        let relay = relay();
        let secret = "hunter2-secret";
        let bad = [
            Proxy { user: "a\0b".into(), pass: secret.into(), ..proxy(Kind::Http, "p.example", 80) },
            Proxy { user: "u".into(), pass: secret.repeat(30), ..proxy(Kind::Socks5, "p.example", 1080) },
            Proxy { user: "u".into(), pass: secret.into(), ..proxy(Kind::Http, "bad host", 80) },
            Proxy { user: "u".into(), pass: secret.into(), ..proxy(Kind::Http, "p.example", 0) },
        ];
        for p in bad {
            let err = apply(&[7; 16], &p, &relay).unwrap_err();
            assert!(!err.contains(secret), "the error quotes the password: {err}");
        }
    }

    #[test]
    fn good_proxies_are_accepted_by_the_checks() {
        assert_eq!(check(&Proxy::default()), Ok(()), "no proxy");
        assert_eq!(check(&proxy(Kind::Http, "proxy.example.com", 8080)), Ok(()));
        assert_eq!(check(&proxy(Kind::Socks5, "127.0.0.1", 1080)), Ok(()));
        assert_eq!(check(&proxy(Kind::Socks5, "::1", 1080)), Ok(()));
        assert_eq!(check(&proxy(Kind::Socks5, "[2001:db8::1]", 1080)), Ok(()));
        assert_eq!(check(&Proxy { user: "u".into(), pass: "p".into(), ..proxy(Kind::Http, "p_1.example", 3128) }), Ok(()));
    }

    #[test]
    fn it_refuses_off_the_main_thread_and_a_zero_id_instead_of_crashing() {
        let relay = relay();
        let err = apply(&[7; 16], &proxy(Kind::Http, "p.example", 80), &relay).unwrap_err();
        assert!(err.contains("main thread"), "{err}");
        let err = apply(&[0; 16], &Proxy::default(), &relay).unwrap_err();
        assert!(err.contains("zeros"), "{err}");
    }

    #[test]
    fn a_refused_profile_is_not_registered_with_the_relay() {
        // The relay turns away a profile it does not know (403), so a failed `apply` leaves that profile unable to load.
        use std::io::{Read, Write};
        let relay = relay();
        assert!(apply(&[7; 16], &proxy(Kind::Http, "p.example", 80), &relay).is_err());
        let e = relay.endpoint(&id_hex(&[7; 16]));
        let mut s = std::net::TcpStream::connect(("127.0.0.1", e.port)).unwrap();
        let login = crate::network::base64(format!("{}:{}", e.user, e.pass).as_bytes());
        write!(s, "CONNECT 127.0.0.1:9 HTTP/1.1\r\nProxy-Authorization: Basic {login}\r\n\r\n").unwrap();
        let mut answer = String::new();
        s.read_to_string(&mut answer).unwrap();
        assert!(answer.starts_with("HTTP/1.1 403"), "{answer}");
    }
}
