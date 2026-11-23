//! The ad and tracker host list. WebKitGTK (Linux) and macOS WebKit take it as a content-blocker
//! rule list (`rules_json`); Windows checks each request against it (`blocked_url`).

// ponytail: ~70 hand-picked ad/tracker hosts, matched by host only. Swap in EasyList
// (adblock crate, content-blocking feature) when this list falls short.
const HOSTS: &str = include_str!("blocked_hosts.txt");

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

/// Whether `url` goes to a blocked host or one of its subdomains: the same match as each rule of
/// `rules_json`, for Windows, which has no rule lists and asks per request.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn blocked_url(url: &str) -> bool {
    let Some(host) = host_of(url) else { return false };
    hosts().any(|h| host == h || host.strip_suffix(h).is_some_and(|sub| sub.ends_with('.')))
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

/// A host's site: its last two labels. shortcut: wrong for two-part suffixes like `co.uk`, where
/// it calls every `*.co.uk` one site; use the public suffix list if that matters.
fn site(host: &str) -> &str {
    match host.rmatch_indices('.').nth(1) {
        Some((i, _)) => &host[i + 1..],
        None => host,
    }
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
// Linux reads the same format; it calls this once lite mode lands there.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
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
        use super::blocked_url as b;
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
