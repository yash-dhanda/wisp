import Foundation

/// The ad and tracker hosts as a WebKit content-blocker rule list: one "block" rule per host and its
/// subdomains. The same JSON desktop builds in src/rules.rs.
func rulesJSON(hostsText: String) -> String {
    let rules = hostsText.split(whereSeparator: \.isNewline)
        .map { $0.trimmingCharacters(in: .whitespaces) }
        .filter { !$0.isEmpty && !$0.hasPrefix("#") }
        .map { host -> String in
            let escaped = host.replacingOccurrences(of: ".", with: #"\\."#)
            return #"{"trigger":{"url-filter":"^[^:]+://+([^:/]+\\.)?\#(escaped)[:/]"},"action":{"type":"block"}}"#
        }
    return "[" + rules.joined(separator: ",") + "]"
}

/// Lite mode: blocks images, video and audio, web fonts, and scripts from other sites. Same as desktop.
func liteRulesJSON() -> String {
    #"[{"trigger":{"url-filter":".*","resource-type":["image","media","font"]},"action":{"type":"block"}},"#
        + #"{"trigger":{"url-filter":".*","resource-type":["script"],"load-type":["third-party"]},"action":{"type":"block"}}]"#
}
