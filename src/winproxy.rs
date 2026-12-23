//! The Windows proxy rules that need no Windows calls, so they build and are tested on every OS.
//! `win.rs` does the WebView2 side with them.
//!
//! WebView2 reads proxy flags once per browser process, and a second webview that opens the same
//! data folder with other flags fails (HRESULT 0x8007139F). So a profile with a proxy gets a data
//! folder of its own, named by `env_folder`, and its browser is started with `browser_args`; every
//! profile with the same proxy shares that one folder and so one browser. A profile with no proxy
//! stays in the folder all of them share.

use crate::network::{Kind, Proxy};
use std::time::{Duration, Instant};

/// What wry starts the browser with when it is given no arguments of its own (`create_environment`
/// in wry's webview2 module). `with_additional_browser_args` replaces that, so it is repeated here:
/// otherwise a proxied profile would get the "mini menu" and SmartScreen the others have off.
const WRY_DEFAULTS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
/// Nothing of a proxied profile may go around its proxy. WebRTC may only use connections through
/// the proxy (no UDP from this PC's own address), and QUIC, which runs over UDP, is off. A proxy
/// that fails is never replaced by a direct connection: Chromium only does that when the proxy
/// list says DIRECT, and ours never does.
const STRICT: &str = "--force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-quic";

/// The host as it goes into a browser argument: lowercase, with an IPv6 address in brackets. None
/// unless it is a plain host name (letters, digits, `-`, `_`, dots between labels) or an IPv6
/// address. Anything else could add switches or proxy rules to the argument string, since the
/// browser splits it on spaces and reads `;`, `=` and `,` in a proxy value: hosts with spaces,
/// quotes, control characters, slashes or non-ASCII letters (give those in their punycode form)
/// are refused.
pub fn clean_host(host: &str) -> Option<String> {
    let (bare, bracketed) = match host.strip_prefix('[') {
        Some(inner) => (inner.strip_suffix(']')?, true),
        None => (host, false),
    };
    if bare.is_empty() || bare.len() > 253 || (bracketed && !bare.contains(':')) {
        return None;
    }
    if bare.contains(':') {
        let v6 = bare.bytes().all(|b| b.is_ascii_hexdigit() || b == b':' || b == b'.');
        return (v6 && bare.matches(':').count() >= 2).then(|| format!("[{}]", bare.to_ascii_lowercase()));
    }
    let label = |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    bare.split('.').all(label).then(|| bare.to_ascii_lowercase())
}

fn scheme(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::None => None,
        Kind::Http => Some("http"),
        Kind::Socks5 => Some("socks5"),
    }
}

/// The arguments this proxy's WebView2 browser is started with, to pass whole to
/// `with_additional_browser_args`: wry's own defaults and `--proxy-server`. None when there is no
/// proxy to use or its host is not safe to pass (the caller must then refuse to open the profile,
/// not open it without the proxy). The login is never part of it: Chromium takes none here.
/// Two proxies that `env_folder` puts in one folder always give the same string, which WebView2
/// insists on for a shared folder, so the host is normalised.
pub fn browser_args(proxy: &Proxy) -> Option<String> {
    if !proxy.is_on() {
        return None;
    }
    let host = clean_host(&proxy.host)?;
    Some(format!("{WRY_DEFAULTS} --proxy-server={}://{host}:{} {STRICT}", scheme(proxy.kind)?, proxy.port))
}

/// FNV-1a, 64 bit. Written out, not `DefaultHasher`, whose results may change between Rust
/// versions: this names a folder on disk, and a different name would strand the profiles' logins.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// Name of the data folder shared by every profile with this kind, host and port: 16 lowercase hex
/// digits of a hash, so it holds no host text. Not a secret: it only tells proxies apart.
pub fn env_folder(proxy: &Proxy) -> String {
    let host = clean_host(&proxy.host).unwrap_or_else(|| proxy.host.to_ascii_lowercase());
    let key = format!("{}|{host}|{}", scheme(proxy.kind).unwrap_or("none"), proxy.port);
    format!("{:016x}", fnv1a(key.as_bytes()))
}

/// Whether this proxy's login can be used. Chromium logs in to HTTP proxies (answered through
/// WebView2's `BasicAuthenticationRequested`) but not to SOCKS5 ones, so a SOCKS5 profile with a
/// login is refused with this text: connecting without the login would only fail at the proxy.
pub fn login_supported(proxy: &Proxy) -> Result<(), String> {
    if proxy.kind == Kind::Socks5 && !(proxy.user.is_empty() && proxy.pass.is_empty()) {
        return Err("Windows cannot log in to a SOCKS5 proxy: the browser engine does not support it. \
                    Use an HTTP proxy for this login, or a SOCKS5 proxy that needs none."
            .to_string());
    }
    Ok(())
}

/// Whether `uri`, from a login request, names this proxy and so not a site. For a proxy's login
/// request WebView2 gives the proxy's address, for a site's its own page. The host must match
/// exactly (the text after an `@` is the host, so `http://proxy:80@evil.com/` is `evil.com`) and the
/// port too, where a missing port means the scheme's own (80 for http, 443 for https).
pub fn uri_is_proxy(uri: &str, proxy: &Proxy) -> bool {
    let (scheme, rest) = match uri.split_once("://") {
        Some((scheme, rest)) => (Some(scheme.to_ascii_lowercase()), rest),
        None => (None, uri),
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority.rsplit('@').next().unwrap_or_default();
    let parsed = if let Some(inner) = authority.strip_prefix('[') {
        inner.split_once(']').and_then(|(host, after)| match after {
            "" => Some((host, None)),
            _ => after.strip_prefix(':').map(|port| (host, Some(port))),
        })
    } else {
        // A bare IPv6 address with a port is ambiguous (`::1:80`), so only brackets are read as one.
        Some(authority.rsplit_once(':').map_or((authority, None), |(host, port)| (host, Some(port)))).filter(|(host, _)| !host.contains(':'))
    };
    let Some((host, port)) = parsed else { return false };
    let port = match (port, scheme.as_deref()) {
        (Some(port), _) => port.parse::<u16>().ok(),
        (None, Some("http")) => Some(80),
        (None, Some("https")) => Some(443),
        (None, _) => None,
    };
    proxy.is_on() && port == Some(proxy.port) && clean_host(host).is_some() && clean_host(host) == clean_host(&proxy.host)
}

/// Lets only a few login answers through in a short while. A wrong password is rejected again and
/// again, and each rejection is another login request: without a limit the browser would send the
/// same wrong login to the proxy over and over (and some proxies lock the account for it). Past the
/// limit WebView2 shows its own login box instead. Several requests at once are normal: a page
/// opens many connections before the first login is remembered.
#[derive(Default)]
pub struct Throttle {
    since: Option<Instant>,
    used: u32,
}

impl Throttle {
    const WINDOW: Duration = Duration::from_secs(10);
    const MAX: u32 = 8;

    /// Whether one more answer may be given at `now`.
    pub fn allow(&mut self, now: Instant) -> bool {
        if self.since.is_none_or(|start| now.saturating_duration_since(start) >= Self::WINDOW) {
            (self.since, self.used) = (Some(now), 0);
        }
        self.used += 1;
        self.used <= Self::MAX
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(kind: Kind, host: &str, port: u16) -> Proxy {
        Proxy { kind, host: host.to_string(), port, ..Proxy::default() }
    }

    fn http(host: &str, port: u16) -> Proxy {
        proxy(Kind::Http, host, port)
    }

    #[test]
    fn hosts_are_cleaned_or_refused() {
        for (given, clean) in [
            ("proxy.example.com", "proxy.example.com"),
            ("Proxy.Example.COM", "proxy.example.com"),
            ("10.0.0.1", "10.0.0.1"),
            ("localhost", "localhost"),
            ("my_proxy-1.local", "my_proxy-1.local"),
            ("xn--bcher-kva.example", "xn--bcher-kva.example"),
            ("::1", "[::1]"),
            ("[::1]", "[::1]"),
            ("[2001:DB8::1]", "[2001:db8::1]"),
            ("::ffff:10.0.0.1", "[::ffff:10.0.0.1]"),
        ] {
            assert_eq!(clean_host(given).as_deref(), Some(clean), "{given}");
        }
        for bad in [
            "", " ", "a b", " a", "a ", "a\"b", "a'b", "a\tb", "a\nb", "a\rb", "a\0b", "a\x7fb", "a;b", "a=b", "a,b", "a/b", "a\\b",
            "a@b", "a#b", "a?b", "a%20b", "a:b", "http://a", "a:80", "[::1", "::1]", "[]", "[a.b]", "[::1%eth0]", "a..b", ".a", "a.",
            "b\u{fc}cher.example", "a\u{202e}b", "--proxy-server=x y", "host --no-sandbox", &"a".repeat(64), &"a.".repeat(130),
        ] {
            assert_eq!(clean_host(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn arguments_hold_the_defaults_and_the_proxy_only() {
        let defaults = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
        assert_eq!(
            browser_args(&http("Proxy.Example.com", 8080)).as_deref(),
            Some(format!("{defaults} --proxy-server=http://proxy.example.com:8080 {STRICT}").as_str())
        );
        assert_eq!(
            browser_args(&proxy(Kind::Socks5, "::1", 1080)).as_deref(),
            Some(format!("{defaults} --proxy-server=socks5://[::1]:1080 {STRICT}").as_str())
        );
        // The login never goes on the command line (any process can read it there).
        let login = Proxy { user: "alice".into(), pass: "s3cret".into(), ..http("p.example.com", 3128) };
        let args = browser_args(&login).unwrap();
        assert!(!args.contains("alice") && !args.contains("s3cret") && !args.contains('@'), "{args}");
        // Case differences must not give two argument strings for one folder.
        assert_eq!(browser_args(&http("P.EXAMPLE.com", 1)), browser_args(&http("p.example.com", 1)));
    }

    #[test]
    fn no_arguments_unless_there_is_a_safe_proxy() {
        assert_eq!(browser_args(&Proxy::default()), None);
        assert_eq!(browser_args(&proxy(Kind::None, "p.example.com", 8080)), None);
        assert_eq!(browser_args(&http("", 8080)), None);
        assert_eq!(browser_args(&http("p.example.com", 0)), None);
        for host in ["a b", "a\"b", "a\nb", "a;b", "p.example.com --no-sandbox", "p.example.com;direct://", "http=a:1"] {
            assert_eq!(browser_args(&http(host, 8080)), None, "{host:?}");
            assert_eq!(browser_args(&proxy(Kind::Socks5, host, 8080)), None, "{host:?}");
        }
    }

    #[test]
    fn hash_is_fnv1a_64() {
        // The reference test vectors of FNV-1a 64.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }

    #[test]
    fn folders_are_short_stable_and_tell_proxies_apart() {
        let folder = env_folder(&http("proxy.example.com", 8080));
        assert_eq!(folder.len(), 16);
        assert!(folder.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)), "{folder}");
        assert!(!folder.contains("proxy") && !folder.contains("example"));
        // Pinned: a changed name would leave every proxied profile's logins behind in the old folder.
        assert_eq!(folder, "472ffa78774bba0a");
        assert_eq!(folder, env_folder(&http("Proxy.Example.COM", 8080)), "same proxy, spelled differently");
        let login = Proxy { user: "u".into(), pass: "p".into(), ..http("proxy.example.com", 8080) };
        assert_eq!(folder, env_folder(&login), "profiles with other logins on one proxy share it");
        for other in [
            http("proxy.example.com", 8081),
            http("proxy2.example.com", 8080),
            proxy(Kind::Socks5, "proxy.example.com", 8080),
        ] {
            assert_ne!(folder, env_folder(&other), "{other:?}");
        }
    }

    #[test]
    fn one_folder_means_one_argument_string() {
        let spellings = [http("p.example.com", 80), http("P.Example.Com", 80)];
        assert_eq!(env_folder(&spellings[0]), env_folder(&spellings[1]));
        assert_eq!(browser_args(&spellings[0]), browser_args(&spellings[1]));
        let v6 = [proxy(Kind::Socks5, "::1", 9), proxy(Kind::Socks5, "[::1]", 9)];
        assert_eq!(env_folder(&v6[0]), env_folder(&v6[1]));
        assert_eq!(browser_args(&v6[0]), browser_args(&v6[1]));
    }

    #[test]
    fn only_http_proxies_take_a_login() {
        let with = |kind, user: &str, pass: &str| Proxy { user: user.into(), pass: pass.into(), ..proxy(kind, "p.example.com", 1080) };
        assert!(login_supported(&with(Kind::Http, "alice", "pw")).is_ok());
        assert!(login_supported(&with(Kind::Http, "", "")).is_ok());
        assert!(login_supported(&with(Kind::Socks5, "", "")).is_ok());
        assert!(login_supported(&with(Kind::None, "alice", "pw")).is_ok());
        for socks in [with(Kind::Socks5, "alice", "pw"), with(Kind::Socks5, "alice", ""), with(Kind::Socks5, "", "pw")] {
            let why = login_supported(&socks).unwrap_err();
            assert!(why.contains("SOCKS5") && why.contains("HTTP"), "{why}");
        }
    }

    #[test]
    fn only_the_proxy_itself_gets_the_login() {
        let target = http("Proxy.Example.com", 8080);
        for yes in [
            "http://proxy.example.com:8080/",
            "http://proxy.example.com:8080",
            "HTTP://PROXY.EXAMPLE.COM:8080/x?y#z",
            "https://proxy.example.com:8080/",
            "proxy.example.com:8080",
            "http://user:pw@proxy.example.com:8080/",
        ] {
            assert!(uri_is_proxy(yes, &target), "{yes}");
        }
        for no in [
            "",
            "https://site.example.com/",
            "http://site.example.com:8080/",
            "http://proxy.example.com/",
            "http://proxy.example.com:8081/",
            "http://proxy.example.com.evil.com:8080/",
            "http://evil.com:8080/proxy.example.com:8080",
            "http://proxy.example.com:8080@evil.com/",
            "http://proxy.example.com:8080.evil.com/",
            "http://proxy.example.com:99999/",
            "http://proxy.example.com:/",
            "http://xproxy.example.com:8080/",
            "proxy.example.com",
        ] {
            assert!(!uri_is_proxy(no, &target), "{no:?}");
        }
        // A scheme's own port stands in when the address leaves it out.
        assert!(uri_is_proxy("http://proxy.example.com/", &http("proxy.example.com", 80)));
        assert!(uri_is_proxy("https://proxy.example.com/", &http("proxy.example.com", 443)));
        assert!(!uri_is_proxy("https://proxy.example.com/", &http("proxy.example.com", 80)));
        let v6 = http("::1", 3128);
        assert!(uri_is_proxy("http://[::1]:3128/", &v6));
        for no in ["http://[::2]:3128/", "http://[::1]:3129/", "http://[::1/", "http://[::1]3128/", "http://::1:3128/"] {
            assert!(!uri_is_proxy(no, &v6), "{no}");
        }
        // With no proxy configured nothing is the proxy.
        assert!(!uri_is_proxy("http://proxy.example.com:8080/", &Proxy::default()));
        assert!(!uri_is_proxy("http://proxy.example.com:8080/", &proxy(Kind::None, "proxy.example.com", 8080)));
    }

    #[test]
    fn answers_are_limited_to_a_burst() {
        let start = Instant::now();
        let mut limit = Throttle::default();
        assert!((0..8).all(|_| limit.allow(start)), "a page's first burst of logins goes through");
        assert!(!limit.allow(start) && !limit.allow(start + Duration::from_secs(9)), "then a wrong password stops");
        assert!(limit.allow(start + Duration::from_secs(10)), "and a later try is answered again");
        assert!((0..7).all(|_| limit.allow(start + Duration::from_secs(10))));
        assert!(!limit.allow(start + Duration::from_secs(11)));
    }
}
