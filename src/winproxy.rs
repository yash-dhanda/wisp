//! The Windows proxy rules that need no Windows calls, so they build and are tested on every OS.
//! `win.rs` does the WebView2 side with them.
//!
//! WebView2 reads proxy flags once per browser process, so every profile with a proxy is given the
//! same one: wisp's own relay on this PC (`relay.rs`), which passes each on to its real proxy. They
//! share one data folder and one browser process; a profile with no proxy stays in the other one.

use crate::json::{self, Json};
use crate::network::{Kind, Proxy};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What wry starts the browser with when it is given no arguments of its own (`create_environment`
/// in wry's webview2 module). `with_additional_browser_args` replaces that, so it is repeated here:
/// otherwise a proxied profile would get the "mini menu" and SmartScreen the others have off.
const WRY_DEFAULTS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection";
/// Chromium runs the pages nobody sees at idle priority. Each web view starts as one, and the porter's
/// stays one, so on a PC whose processors are all busy they got no turn: opening a profile froze wisp's
/// window for up to 18 seconds, and a site's saved data was not read in time (measured on 2026-12-25).
/// With these they run like any other program, also when another window covers wisp.
const AWAKE: &str = "--disable-renderer-backgrounding --disable-backgrounding-occluded-windows";
/// Nothing of a proxied profile may go around its proxy. WebRTC may only use connections through
/// the proxy (no UDP from this PC's own address), and QUIC, which runs over UDP, is off. That WebRTC
/// switch stands here twice: Chromium renamed it, and one with a name it does not know does nothing and
/// says nothing (WebView2 159 only knows the first). `--apptest` counts the packets, and as WebView2
/// updates itself on people's PCs there is a second lock, `with_rule`. A proxy
/// that fails is never replaced by a direct connection: Chromium only does that when the proxy
/// list says DIRECT, and ours never does. `<-loopback>` takes away Chromium's own exceptions: it
/// would reach this PC (127.0.0.1) and its link-local neighbours (169.254.x.x, fe80::) directly.
const STRICT: &str = "--proxy-bypass-list=<-loopback> --webrtc-ip-handling-policy=disable_non_proxied_udp --force-webrtc-ip-handling-policy=disable_non_proxied_udp --disable-quic";
/// Set by `--apptest second-lock` only: leaves the WebRTC switches out, to see what the second lock does alone.
pub static NO_WEBRTC_SWITCH: AtomicBool = AtomicBool::new(false);

/// The second lock on WebRTC: what the switch says, as a setting in the browser's own `Preferences`
/// file of one profile. These two are that setting's name and value there, inside `webrtc`.
const RULE: (&str, &str) = ("ip_handling_policy", "disable_non_proxied_udp");

/// `text`, a `Preferences` file or nothing, with the rule in it. None when there is nothing to change,
/// or when this is no file we can read: it is the browser's, so then it stays as it is.
pub fn with_rule(text: &str) -> Option<String> {
    let rule = format!("\"{}\":\"{}\"", RULE.0, RULE.1);
    if text.trim().is_empty() {
        return Some(format!("{{\"webrtc\":{{{rule}}}}}"));
    }
    let old = json::parse(text)?;
    let put = |at: usize, what: &str, empty: bool| format!("{}{what}{}{}", &text[..at], if empty { "" } else { "," }, &text[at..]);
    let new = match (&old, old.get("webrtc")) {
        (_, Some(Json::Obj(webrtc))) if webrtc.iter().all(|(key, _)| key != RULE.0) => put(inside(text, "webrtc")?, &rule, webrtc.is_empty()),
        (Json::Obj(all), None) => put(text.find('{')? + 1, &format!("\"webrtc\":{{{rule}}}"), all.is_empty()),
        _ => return None,
    };
    let kept = json::parse(&new)?.get("webrtc")?.get(RULE.0)?.str() == Some(RULE.1);
    kept.then_some(new)
}

/// Where the object under `key` of the outermost object begins in `text` (valid JSON), after its `{`.
pub fn inside(text: &str, key: &str) -> Option<usize> {
    let s = text.as_bytes();
    let blank = |mut i: usize| {
        while s.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        i
    };
    let (mut depth, mut i) = (0, 0);
    while i < s.len() {
        match s[i] {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                let from = i + 1;
                i = from;
                while *s.get(i)? != b'"' {
                    i += if s[i] == b'\\' { 2 } else { 1 };
                }
                let colon = blank(i + 1);
                if depth == 1 && text.get(from..i) == Some(key) && s.get(colon) == Some(&b':') {
                    let at = blank(colon + 1);
                    return (s.get(at) == Some(&b'{')).then_some(at + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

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

/// The arguments of every browser wisp starts, to pass whole to `with_additional_browser_args`.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn base_args() -> String {
    format!("{WRY_DEFAULTS} {AWAKE}")
}

/// The arguments this proxy's WebView2 browser is started with: `base_args` and `--proxy-server`. None when there is no
/// proxy to use or its host is not safe to pass (the caller must then refuse to open the profile,
/// not open it without the proxy). The login is never part of it: Chromium takes none here.
/// The same proxy always gives the same string, which WebView2 insists on for a shared folder, so the
/// host is normalised.
pub fn browser_args(proxy: &Proxy) -> Option<String> {
    if !proxy.is_on() {
        return None;
    }
    let host = clean_host(&proxy.host)?;
    let args = format!("{} --proxy-server={}://{host}:{} {STRICT}", base_args(), scheme(proxy.kind)?, proxy.port);
    if NO_WEBRTC_SWITCH.load(Ordering::Relaxed) {
        return Some(args.split(' ').filter(|arg| !arg.contains("webrtc")).collect::<Vec<_>>().join(" "));
    }
    Some(args)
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

/// Lets only so many login answers through in a short while. The relay takes a right answer at once,
/// and a page opens many connections before the first one is remembered, so there is room for plenty;
/// but a token the relay no longer knows (its profile was just deleted) must not be sent in a loop.
#[derive(Default)]
pub struct Throttle {
    since: Option<Instant>,
    used: u32,
}

impl Throttle {
    const WINDOW: Duration = Duration::from_secs(10);
    const MAX: u32 = 200;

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

    #[test]
    fn the_rule_goes_into_the_browsers_settings_and_nothing_else_changes() {
        let rule = r#""ip_handling_policy":"disable_non_proxied_udp""#;
        for (old, new) in [
            ("", format!(r#"{{"webrtc":{{{rule}}}}}"#)),
            ("{}", format!(r#"{{"webrtc":{{{rule}}}}}"#)),
            (r#"{"a":[1,2]}"#, format!(r#"{{"webrtc":{{{rule}}},"a":[1,2]}}"#)),
            (r#"{"a":1,"webrtc":{}}"#, format!(r#"{{"a":1,"webrtc":{{{rule}}}}}"#)),
            // As WebView2 writes it, with things that only look like the right place before it.
            (
                r#"{"x":{"webrtc":{"no":1}},"y":"\"webrtc\":{","z":["webrtc",{"webrtc":{}}], "webrtc" : {"udp_port_range":"0-0"}}"#,
                format!(r#"{{"x":{{"webrtc":{{"no":1}}}},"y":"\"webrtc\":{{","z":["webrtc",{{"webrtc":{{}}}}], "webrtc" : {{{rule},"udp_port_range":"0-0"}}}}"#),
            ),
        ] {
            let got = with_rule(old).unwrap_or_else(|| panic!("nothing for {old}"));
            assert_eq!(got, new);
            assert_eq!(with_rule(&got), None, "a second time there is nothing to do");
        }
        for left_alone in ["{", "[]", "7", r#"{"webrtc":7}"#, r#"{"webrtc":{"ip_handling_policy":"default"}}"#, "\u{0}"] {
            assert_eq!(with_rule(left_alone), None, "{left_alone}");
        }
    }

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
        let defaults = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --disable-renderer-backgrounding --disable-backgrounding-occluded-windows";
        assert_eq!(super::base_args(), defaults);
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
        assert!((0..Throttle::MAX).all(|_| limit.allow(start)), "a page's first burst of logins goes through");
        assert!(!limit.allow(start) && !limit.allow(start + Duration::from_secs(9)), "then it stops");
        assert!(limit.allow(start + Duration::from_secs(10)), "and a later try is answered again");
        assert!((1..Throttle::MAX).all(|_| limit.allow(start + Duration::from_secs(10))));
        assert!(!limit.allow(start + Duration::from_secs(11)));
    }
}
