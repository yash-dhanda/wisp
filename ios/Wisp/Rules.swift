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

/// The hosts of a list with one a line; # starts a comment line.
func adHosts(_ text: String) -> [String] {
    var text = text
    text.makeContiguousUTF8()
    return text.utf8.split(whereSeparator: { $0 == 10 || $0 == 13 }).filter { $0.first != 35 }.compactMap { String($0) }
}

/// Hosts of the big list: exactly that host, not its subdomains, and not on its own site. Those that the short list
/// (`short`) blocks anyway are left out, so that one request is not counted twice.
func adRulesJSON(_ hosts: ArraySlice<String>, besides short: Set<String>) -> String {
    let rules = hosts.lazy.filter { !covered($0, by: short) }.map { host -> String in
        let escaped = host.replacingOccurrences(of: ".", with: #"\\."#)
        return #"{"trigger":{"url-filter":"^[^:]+://+\#(escaped)[:/]","load-type":["third-party"]},"action":{"type":"block"}}"#
    }
    return "[" + rules.joined(separator: ",") + "]"
}

/// Whether `short` has this host or one it is a subdomain of.
private func covered(_ host: String, by short: Set<String>) -> Bool {
    var part = host[...]
    while true {
        if short.contains(String(part)) { return true }
        guard let dot = part.firstIndex(of: ".") else { return false }
        part = part[part.index(after: dot)...]
    }
}

/// Lite mode: blocks images, video and audio, web fonts, and scripts from other sites. Same as desktop.
func liteRulesJSON() -> String {
    #"[{"trigger":{"url-filter":".*","resource-type":["image","media","font"]},"action":{"type":"block"}},"#
        + #"{"trigger":{"url-filter":".*","resource-type":["script"],"load-type":["third-party"]},"action":{"type":"block"}}]"#
}
