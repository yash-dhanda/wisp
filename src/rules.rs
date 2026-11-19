//! The ad and tracker host list as a WebKit content-blocker rule list. WebKitGTK (Linux) and
//! macOS WebKit read the same format, so both platforms build it here.

// ponytail: ~70 hand-picked ad/tracker hosts, matched by host only. Swap in EasyList
// (adblock crate, content-blocking feature) when this list falls short.
const HOSTS: &str = include_str!("blocked_hosts.txt");

/// The window test serves its own pages, so it needs one blockable host it can reach.
const TEST_HOST: &str = if cfg!(test) { "localhost" } else { "" };

/// The host list as a WebKit content-blocker rule list (one "block" rule per host).
pub fn rules_json() -> String {
    let rules: Vec<String> = HOSTS
        .lines()
        .chain(TEST_HOST.lines())
        .map(str::trim)
        .filter(|h| !h.is_empty() && !h.starts_with('#'))
        .map(|h| {
            let host = h.replace('.', r"\\.");
            format!(r#"{{"trigger":{{"url-filter":"^[^:]+://+([^:/]+\\.)?{host}[:/]"}},"action":{{"type":"block"}}}}"#)
        })
        .collect();
    format!("[{}]", rules.join(","))
}

#[cfg(test)]
mod tests {
    #[test]
    fn blocked_hosts_become_one_escaped_rule_each() {
        let json = super::rules_json();
        let rule = r#"{"trigger":{"url-filter":"^[^:]+://+([^:/]+\\.)?doubleclick\\.net[:/]"},"action":{"type":"block"}}"#;
        assert!(json.starts_with("[{") && json.ends_with("}]"));
        assert!(json.contains(rule), "{json}");
        assert!(!json.contains('#'), "comment lines must not become rules");
    }
}
