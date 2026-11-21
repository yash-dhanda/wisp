//! The ad and tracker host list as a WebKit content-blocker rule list. WebKitGTK (Linux) and
//! macOS WebKit read the same format, so both platforms build it here.

// ponytail: ~70 hand-picked ad/tracker hosts, matched by host only. Swap in EasyList
// (adblock crate, content-blocking feature) when this list falls short.
const HOSTS: &str = include_str!("blocked_hosts.txt");

use std::sync::atomic::{AtomicBool, Ordering};

/// The window test serves its own pages, so it needs one blockable host it can reach.
const TEST_HOST: &str = "localhost";

/// Set by `wisp --selftest` before anything compiles the list, so the real-window check can
/// see a blocked host. Tests always include it.
pub static SELFTEST: AtomicBool = AtomicBool::new(false);

/// The host list as a WebKit content-blocker rule list (one "block" rule per host).
pub fn rules_json() -> String {
    let rules: Vec<String> = HOSTS
        .lines()
        .chain((cfg!(test) || SELFTEST.load(Ordering::Relaxed)).then_some(TEST_HOST))
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.starts_with('#'))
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
#[cfg_attr(target_os = "linux", allow(dead_code))]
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
