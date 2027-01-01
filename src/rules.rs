//! The ad and tracker host list. WebKitGTK (Linux) and macOS WebKit take it as a content-blocker
//! rule list (`rules_json`); Windows checks each request against it (`blocked_url`).

/// Hand-picked: these and their subdomains, on every page and every system.
const HOSTS: &str = include_str!("blocked_hosts.txt");
/// About 92,000 more, made by build.rs: sorted hashes of exactly these hosts. Windows asks per request.
#[cfg(any(windows, test))]
static MORE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/adlist.bin"));

use std::sync::atomic::{AtomicBool, Ordering};

/// The window test serves its own pages, so it needs one blockable host it can reach.
const TEST_HOST: &str = "localhost";

/// Set by `wisp --selftest` before anything compiles the list, so the real-window check can
/// see a blocked host. Tests always include it.
pub static SELFTEST: AtomicBool = AtomicBool::new(false);

/// The blocked hosts: the list's lines without blanks and comments, plus the test host when
/// tests or `--selftest` run.
fn hosts() -> impl Iterator<Item = &'static str> {
    HOSTS
        .lines()
        .chain((cfg!(test) || SELFTEST.load(Ordering::Relaxed)).then_some(TEST_HOST))
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.starts_with('#'))
}

/// The host of a URL with a `scheme://` part, lowercased, without port, user or trailing dot.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn host_of(url: &str) -> Option<String> {
    let (_, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or(""),
        None => host_port.split(':').next().unwrap_or(""),
    };
    Some(host.trim_end_matches('.').to_ascii_lowercase())
}

/// Whether `host` is on the big list.
#[cfg(any(windows, test))]
fn listed(host: &str) -> bool {
    let want = host.bytes().fold(0xcbf2_9ce4_8422_2325, |h: u64, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)); // as in build.rs
    let (mut from, mut to) = (0, MORE.len() / 8);
    while from < to {
        let mid = (from + to) / 2;
        let at = u64::from_le_bytes(MORE[mid * 8..mid * 8 + 8].try_into().expect("8 bytes"));
        match at.cmp(&want) {
            std::cmp::Ordering::Equal => return true,
            std::cmp::Ordering::Less => from = mid + 1,
            std::cmp::Ordering::Greater => to = mid,
        }
    }
    false
}

/// Whether `url` goes to a blocked host, for Windows, which has no rule lists and asks per request:
/// one of the short list or a subdomain of it (the same match as each rule of `rules_json`), or one of
/// the big list, unless `page` is on the same site. A company's own site works with what it lists.
#[cfg(any(windows, test))]
pub fn blocked_url(url: &str, page: impl FnOnce() -> String) -> bool {
    let Some(host) = host_of(url) else { return false };
    if hosts().any(|h| host == h || host.strip_suffix(h).is_some_and(|sub| sub.ends_with('.'))) {
        return true;
    }
    listed(&host) && host_of(&page()).is_none_or(|at| site(&at) != site(&host))
}

/// The site of the page at `url`, as the switch for ads names it.
#[cfg(any(windows, target_os = "macos", test))]
pub fn site_of(url: &str) -> Option<String> {
    url.starts_with("http").then(|| host_of(url).map(|h| site(&h).to_string())).flatten().filter(|s| !s.is_empty())
}

/// What a request is for, as far as lite mode cares.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
#[derive(Clone, Copy)]
pub enum Kind {
    Heavy, // image, video or audio, web font
    Script,
    Other,
}

/// Lite mode's rule (see `lite_rules_json`) for Windows, which asks per request: block heavy
/// resources, and scripts from another site than the page's.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn lite_blocks(kind: Kind, url: &str, page: &str) -> bool {
    match kind {
        Kind::Heavy => true,
        Kind::Other => false,
        Kind::Script => match (host_of(url), host_of(page)) {
            (Some(a), Some(b)) => site(&a) != site(&b),
            _ => false,
        },
    }
}

/// A host's site: its last two labels, or three under a country's `co.uk`, `com.br` and the like.
/// shortcut: a fixed set of those instead of the public suffix list; use that list if it matters.
fn site(host: &str) -> &str {
    const SECOND: [&str; 14] = ["co", "com", "net", "org", "gov", "edu", "ac", "go", "ne", "or", "gob", "gen", "firm", "ind"];
    if host.contains(':') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return host; // an address
    }
    let mut parts = host.rsplit('.');
    let long = parts.next().is_some_and(|top| top.len() == 2) && parts.next().is_some_and(|second| SECOND.contains(&second));
    match host.rmatch_indices('.').nth(1 + usize::from(long)) {
        Some((i, _)) => &host[i + 1..],
        None => host,
    }
}

/// macOS: the same 92,000 hosts as text, for WebKit's rule lists, which want the names.
#[cfg(any(target_os = "macos", test))]
const MORE_TEXT: &str = include_str!("../android/app/src/main/assets/adlist.txt");
/// WebKit compiles a list inside wisp, and its memory grows with the list: as on the iPhone, in parts.
#[cfg(any(target_os = "macos", test))]
pub const PART: usize = 25_000;

/// The big list's hosts that the short one does not stop already, so a part holds no rule twice.
#[cfg(any(target_os = "macos", test))]
pub fn more_hosts() -> Vec<&'static str> {
    let short: std::collections::BTreeSet<&str> = hosts().collect();
    let covered = |host: &str| std::iter::successors(Some(host), |h| h.split_once('.').map(|(_, rest)| rest)).any(|h| short.contains(h));
    MORE_TEXT.lines().filter(|h| !h.is_empty() && !h.starts_with('#') && !covered(h)).collect()
}

/// A rule list for `hosts` of the big list: exactly that host, and not on its own site (as near as WebKit can say).
#[cfg(any(target_os = "macos", test))]
pub fn more_rules_json(hosts: &[&str]) -> String {
    let rules: Vec<String> = hosts
        .iter()
        .map(|h| {
            let host = h.replace('.', r"\\.");
            format!(r#"{{"trigger":{{"url-filter":"^[^:]+://+{host}[:/]","load-type":["third-party"]}},"action":{{"type":"block"}}}}"#)
        })
        .collect();
    format!("[{}]", rules.join(","))
}

/// The host list as a WebKit content-blocker rule list (one "block" rule per host).
#[cfg_attr(windows, allow(dead_code))]
pub fn rules_json() -> String {
    let rules: Vec<String> = hosts()
        .map(|h| {
            let host = h.replace('.', r"\\.");
            format!(r#"{{"trigger":{{"url-filter":"^[^:]+://+([^:/]+\\.)?{host}[:/]"}},"action":{{"type":"block"}}}}"#)
        })
        .collect();
    format!("[{}]", rules.join(","))
}

/// Lite mode's rule list: blocks what makes heavy pages heavy in RAM (images, video and audio,
/// web fonts, scripts from other sites) and leaves the page itself, its own scripts and its
/// style sheets alone, so logins and layout mostly keep working.
#[cfg_attr(windows, allow(dead_code))]
pub fn lite_rules_json() -> String {
    concat!(
        r#"[{"trigger":{"url-filter":".*","resource-type":["image","media","font"]},"action":{"type":"block"}},"#,
        r#"{"trigger":{"url-filter":".*","resource-type":["script"],"load-type":["third-party"]},"action":{"type":"block"}}]"#,
    )
    .to_string()
}

#[cfg(test)]
mod tests {
    /// One top-level array whose brackets and braces (outside strings) close in order, with
    /// nothing after it. The real compile check is WebKit's; this catches a broken literal.
    fn balanced_array(json: &str) -> bool {
        if !json.starts_with('[') {
            return false;
        }
        let (mut open, mut in_str, mut escaped) = (Vec::new(), false, false);
        for (i, c) in json.char_indices() {
            match (in_str, c) {
                (true, _) if escaped => escaped = false,
                (true, '\\') => escaped = true,
                (_, '"') => in_str = !in_str,
                (false, '[' | '{') => open.push(c),
                (false, ']' | '}') => {
                    if open.pop() != Some(if c == ']' { '[' } else { '{' }) {
                        return false;
                    }
                    if open.is_empty() {
                        return i == json.len() - 1;
                    }
                }
                _ => {}
            }
        }
        false
    }

    #[test]
    fn lite_blocks_heavy_resources_and_third_party_scripts_only() {
        let json = super::lite_rules_json();
        assert!(balanced_array(&json), "{json}");
        let heavy = r#"{"trigger":{"url-filter":".*","resource-type":["image","media","font"]},"action":{"type":"block"}}"#;
        let scripts = r#"{"trigger":{"url-filter":".*","resource-type":["script"],"load-type":["third-party"]},"action":{"type":"block"}}"#;
        assert_eq!(json.matches(r#""trigger""#).count(), 2, "{json}");
        assert!(json.contains(heavy) && json.contains(scripts), "{json}");
        for kept in ["document", "style-sheet", "raw", "first-party"] {
            assert!(!json.contains(kept), "lite mode must leave {kept} alone");
        }
    }

    #[test]
    fn blocked_url_matches_the_host_and_its_subdomains_only() {
        let b = |url: &str| super::blocked_url(url, String::new);
        for hit in [
            "https://doubleclick.net/x",
            "https://ad.doubleclick.net/x?y=1",
            "http://a.b.doubleclick.net:8080/",
            "https://AD.DoubleClick.NET./x",
            "https://user:pw@doubleclick.net/",
            "http://localhost:9/hit",
        ] {
            assert!(b(hit), "{hit} should be blocked");
        }
        for miss in [
            "https://notdoubleclick.net/",
            "https://doubleclick.net.example.com/",
            "https://example.com/doubleclick.net",
            "https://example.com/?u=https://doubleclick.net/",
            "https://example.com#doubleclick.net",
            "about:blank",
            "data:text/html,doubleclick.net",
            "http://[::1]:9/x",
        ] {
            assert!(!b(miss), "{miss} should not be blocked");
        }
    }

    #[test]
    fn the_big_list_is_exact_and_leaves_its_hosts_alone_at_home() {
        let b = |url: &str, page: &str| super::blocked_url(url, || page.to_string());
        assert!(super::MORE.len() / 8 > 40_000 && super::MORE.len().is_multiple_of(8));
        let news = "https://news.example/";
        for hit in ["https://www.googletagmanager.com/gtm.js", "https://cdn.taboola.com/x", "https://WWW.GoogleTagManager.com:443/"] {
            assert!(b(hit, news), "{hit} should be blocked");
        }
        for miss in ["https://www.google.com/", "https://github.com/", "https://js.stripe.com/v3/", "https://browser.yashnas.xyz/", "https://x.www.googletagmanager.com/"] {
            assert!(!b(miss, news), "{miss} should not be blocked");
        }
        assert!(!b("https://api.branch.io/x", "https://dashboard.branch.io/"), "its own site works");
        assert!(b("https://api.branch.io/x", news));
        assert!(b("https://ad.doubleclick.net/", "https://doubleclick.net/"), "the short list holds everywhere");
        // Each line of the file is found, so build.rs and this file agree on the hash.
        let text = include_str!("../android/app/src/main/assets/adlist.txt");
        assert!(text.lines().filter(|l| !l.is_empty() && !l.starts_with('#')).all(super::listed));
    }

    #[test]
    fn a_site_is_its_last_two_labels_or_three_under_a_country() {
        for (host, site) in [("a.b.example.com", "example.com"), ("example.com", "example.com"), ("www.bbc.co.uk", "bbc.co.uk"), ("bbc.co.uk", "bbc.co.uk"), ("co.uk", "co.uk"), ("a.t.co", "t.co"), ("10.0.1.5", "10.0.1.5"), ("localhost", "localhost")] {
            assert_eq!(super::site(host), site);
        }
        assert_eq!(super::site_of("https://www.example.com/a").as_deref(), Some("example.com"));
        assert_eq!(super::site_of("about:blank"), None);
    }

    #[test]
    fn lite_blocks_heavy_and_other_sites_scripts_only() {
        use super::{Kind, lite_blocks as lite};
        let page = "https://www.youtube.com/watch?v=1";
        assert!(lite(Kind::Heavy, "https://i.ytimg.com/a.jpg", page));
        assert!(lite(Kind::Heavy, "https://www.youtube.com/a.woff2", page), "heavy is blocked even from the page's own site");
        assert!(!lite(Kind::Script, "https://www.youtube.com/s/player.js", page));
        assert!(!lite(Kind::Script, "https://m.youtube.com/s/x.js", page), "same site, other subdomain");
        assert!(lite(Kind::Script, "https://www.googletagmanager.com/gtm.js", page));
        assert!(!lite(Kind::Other, "https://anything.example/x", page));
        assert!(!lite(Kind::Script, "https://a.example/x.js", "about:blank"), "no page host: leave it");
    }

    #[test]
    fn the_big_list_for_webkit_is_exact_hosts_of_other_sites_only() {
        let hosts = super::more_hosts();
        assert!(hosts.len() > 40_000 && hosts.len() < 150_000 && !hosts.contains(&"doubleclick.net") && hosts.contains(&"api.branch.io"), "{}", hosts.len());
        let json = super::more_rules_json(&["api.branch.io"]);
        assert_eq!(json, r#"[{"trigger":{"url-filter":"^[^:]+://+api\\.branch\\.io[:/]","load-type":["third-party"]},"action":{"type":"block"}}]"#);
    }

    #[test]
    fn hosts_list_is_one_balanced_array() {
        assert!(balanced_array(&super::rules_json()));
    }

    #[test]
    fn blocked_hosts_become_one_escaped_rule_each() {
        let json = super::rules_json();
        let rule = r#"{"trigger":{"url-filter":"^[^:]+://+([^:/]+\\.)?doubleclick\\.net[:/]"},"action":{"type":"block"}}"#;
        assert!(json.starts_with("[{") && json.ends_with("}]"));
        assert!(json.contains(rule), "{json}");
        assert!(!json.contains('#'), "comment lines must not become rules");
    }
}
