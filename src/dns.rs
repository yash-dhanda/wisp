//! Who looks up the names of sites on Windows: Windows itself, or a DNS over HTTPS service. WebView2
//! takes that from its own settings file, `Local State` in its folder, and only when it starts, so
//! `win::set_dns` writes the choice there before the first web view opens. No Windows calls in here.
//!
//! That file also holds the key all cookies are encrypted with. It is changed in one place only, the new
//! text must say the same as the old in every other, and if anything is odd it is left alone.

use crate::{
    http,
    json::{self, Json},
    network::Proxy,
    userscripts::js_string,
    winproxy::inside,
};

/// For the browser of the profiles with a proxy. Everything it asks for goes to wisp's relay by number,
/// so it has no name to look up, and with this no page can make it: nobody is at that address.
pub const NOWHERE: &str = "https://127.0.0.1:1/dns-query";
const KEY: &str = "dns_over_https";

/// The address of a service as typed (`dns.example.com`, `https://dns.example.com/x{?dns}`), ready to
/// use, or None when it is not one.
pub fn clean(typed: &str) -> Option<String> {
    let t = typed.trim();
    let t = t.strip_suffix("{?dns}").unwrap_or(t);
    let rest = match t.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        Some(_) => return None,
        None => t,
    };
    let (at, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    let (host, port) = at.split_once(':').map_or((at, None), |(host, port)| (host, Some(port)));
    let host_ok = !host.is_empty() && host.len() <= 253 && !host.starts_with('.') && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-');
    let path_ok = path.len() <= 200 && path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b));
    let port = match port {
        None | Some("443") => String::new(),
        Some(p) => format!(":{}", p.parse::<u16>().ok().filter(|&p| p > 0)?),
    };
    (host_ok && path_ok).then(|| format!("https://{}{port}{}", host.to_ascii_lowercase(), if path.len() < 2 { "/dns-query" } else { path }))
}

/// The service a `Local State` file names, if any.
pub fn current(text: &str) -> Option<String> {
    let all = json::parse(text)?;
    let dns = all.get(KEY)?;
    (dns.get("mode")?.str()? == "secure").then(|| dns.get("templates")?.str().map(str::to_string)).flatten()
}

/// `text`, a `Local State` file or nothing, with this service in it, or with none. None when there is
/// nothing to change, or when it is no file we can read.
pub fn with_dns(text: &str, url: Option<&str>) -> Option<String> {
    if current(text).as_deref() == url {
        return None;
    }
    let part = url.map_or(String::new(), |url| format!("\"mode\":\"secure\",\"templates\":{}", js_string(url)));
    if text.trim().is_empty() {
        return Some(format!("{{\"{KEY}\":{{{part}}}}}"));
    }
    let old = json::parse(text)?;
    let new = match inside(text, KEY) {
        Some(from) => format!("{}{part}{}", &text[..from], &text[end_of(text, from)?..]),
        None if old.get(KEY).is_none() => {
            let from = text.find('{')? + 1;
            let empty = matches!(&old, Json::Obj(all) if all.is_empty());
            format!("{}\"{KEY}\":{{{part}}}{}{}", &text[..from], if empty { "" } else { "," }, &text[from..])
        }
        None => return None,
    };
    let rest = |all: &Json| match all {
        Json::Obj(all) => Some(all.iter().filter(|(key, _)| key != KEY).cloned().collect::<Vec<_>>()),
        _ => None,
    };
    let made = json::parse(&new)?;
    (rest(&made)? == rest(&old)? && current(&new).as_deref() == url).then_some(new)
}

/// Where the object that begins at `from`, after its `{`, ends in `text` (valid JSON): at its `}`.
fn end_of(text: &str, from: usize) -> Option<usize> {
    let s = text.as_bytes();
    let (mut depth, mut i) = (1, from);
    loop {
        match *s.get(i)? {
            b'{' | b'[' => depth += 1,
            b'}' | b']' => depth -= 1,
            b'"' => {
                i += 1;
                while *s.get(i)? != b'"' {
                    i += if s[i] == b'\\' { 2 } else { 1 };
                }
            }
            _ => {}
        }
        if depth == 0 {
            return Some(i);
        }
        i += 1;
    }
}

/// Ask the service for example.com, straight from this PC, so that a wrong address is not found out by
/// pages that do not load. Blocks: on a thread of its own.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn check(url: &str) -> Result<(), String> {
    // The question of RFC 8484's own example, for example.com.
    let url = format!("{url}?dns=AAABAAABAAAAAAAAB2V4YW1wbGUDY29tAAABAAE");
    let name = url.trim_start_matches("https://").split('/').next().unwrap_or_default().to_string();
    let r = http::send(&Proxy::default(), &http::Request { method: "GET", url: &url, headers: &[("Accept", "application/dns-message")], body: b"", most: 65_536 })
        .map_err(|e| format!("{name} did not answer: {e}"))?;
    match r.status {
        // An answer to our question: the same id (0), "this is an answer", no error, one address or more.
        200 if r.body.len() > 12 && r.body[2] & 0x80 != 0 && r.body[3] & 15 == 0 && (r.body[6], r.body[7]) != (0, 0) => Ok(()),
        // It wants HTTP/2, which the browser speaks and this request does not (Quad9).
        505 => Ok(()),
        status => Err(format!("{name} does not answer as a DNS service (HTTP {status}).")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CF: &str = "https://1.1.1.1/dns-query";

    #[test]
    fn the_choice_goes_in_and_out_and_nothing_else_changes() {
        // Shaped like the real file: a key that must survive, text with braces and quotes, numbers.
        let real = r#"{"legacy":{"profile":{"name":{"migrated":true}}},"os_crypt":{"audit_enabled":true,"encrypted_key":"RFBBUEkBAAAA0Iyd\/+=="},"odd":"a \"dns_over_https\":{ \\","list":[1,{"x":2.5}],"uninstall_metrics":{"installation_date2":"1766600000"}}"#;
        let on = with_dns(real, Some(CF)).unwrap();
        assert_eq!(current(&on).as_deref(), Some(CF));
        assert!(on.ends_with(&real[1..]), "{on}");
        assert_eq!(with_dns(&on, Some(CF)), None, "nothing to change");
        let other = with_dns(&on, Some("https://dns.example.com/a")).unwrap();
        assert_eq!(current(&other).as_deref(), Some("https://dns.example.com/a"));
        assert!(other.ends_with(&real[1..]));
        let off = with_dns(&other, None).unwrap();
        assert_eq!(current(&off), None);
        assert_eq!(off, format!("{{\"{KEY}\":{{}},{}", &real[1..]));
        assert_eq!(with_dns(&off, None), None);
        assert_eq!(current(&with_dns(&off, Some(CF)).unwrap()).as_deref(), Some(CF));
        assert_eq!(with_dns(real, None), None, "never chosen: the file is not touched");
    }

    #[test]
    fn a_choice_the_browser_wrote_out_in_full_is_replaced_whole() {
        let theirs = r#"{"a":1,"dns_over_https":{"mode":"automatic","x":{"y":["}"]},"templates":""},"z":[2]}"#;
        assert_eq!(current(theirs), None);
        assert_eq!(with_dns(theirs, Some(CF)).unwrap(), r#"{"a":1,"dns_over_https":{"mode":"secure","templates":"https://1.1.1.1/dns-query"},"z":[2]}"#);
    }

    #[test]
    fn a_new_folder_gets_a_file_and_an_odd_file_is_left_alone() {
        assert_eq!(with_dns("", Some(CF)).unwrap(), r#"{"dns_over_https":{"mode":"secure","templates":"https://1.1.1.1/dns-query"}}"#);
        assert_eq!(current(&with_dns("{}", Some(CF)).unwrap()).as_deref(), Some(CF));
        assert_eq!(with_dns("", None), None);
        for odd in ["{\"a\":", "[]", "nonsense", "{\"dns_over_https\":3}", "{\"dns_over_https\":{\"mode\":\"off\"}"] {
            assert_eq!(with_dns(odd, Some(CF)), None, "{odd}");
        }
    }

    /// `cargo test -- --ignored`: asks the real ones.
    #[test]
    #[ignore = "needs the internet"]
    fn the_services_offered_answer_and_others_are_refused() {
        for url in [CF, "https://94.140.14.14/dns-query", "https://8.8.8.8/dns-query", "https://dns.adguard-dns.com/dns-query", "https://9.9.9.9/dns-query"] {
            assert_eq!(check(url), Ok(()), "{url}");
        }
        for url in ["https://example.com/dns-query", NOWHERE] {
            println!("{}", check(url).unwrap_err());
        }
    }

    #[test]
    fn an_address_is_tidied_or_refused() {
        for (typed, clean_) in [
            (" dns.example.com ", "https://dns.example.com/dns-query"),
            ("1.1.1.1", CF),
            ("HTTPS://DNS.nextdns.io/abc123{?dns}", "https://dns.nextdns.io/abc123"),
            ("https://dns.example.com:8443/q", "https://dns.example.com:8443/q"),
            ("https://dns.example.com:443/", "https://dns.example.com/dns-query"),
        ] {
            assert_eq!(clean(typed).as_deref(), Some(clean_), "{typed}");
        }
        for bad in ["", "http://dns.example.com/", "https://", "https://u:p@x.com/", "https://x.com/q?a=1", "a b.com", "x.com/\"}", "x.com:0", "x.com:99999", "[::1]", "x.com/#a", "b\u{fc}cher.example"] {
            assert_eq!(clean(bad), None, "{bad}");
        }
        assert_eq!(clean(NOWHERE).as_deref(), Some(NOWHERE));
    }
}
