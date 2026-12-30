import Foundation

/// A port of Android's ProxyRules.kt: what a profile's proxy is, and how typed or pasted text becomes one.
enum ProxyKind: String, Codable, CaseIterable {
    case none, http, socks5
}

/// One profile's proxy. The password never reaches a log or a message: the descriptions leave it out.
struct ProxySpec: Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    var kind: ProxyKind = .none
    var host = ""
    var port = 0
    var user = ""
    var pass = ""

    var description: String { "ProxySpec(\(kind.rawValue) \(host):\(port), login \(user.isEmpty ? "no" : "yes"))" }
    var debugDescription: String { description }

    /// "socks5 proxy.example.com:1080" for the screen, or nil for no proxy.
    var label: String? {
        kind == .none ? nil : "\(kind.rawValue) \(host.contains(":") ? "[\(host)]" : host):\(port)"
    }
}

/// Why fields cannot be saved.
struct ProxyProblem: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

private let hostCharacters = Set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-_:")
private let loginMax = 255

/// A host name or IP address (an IPv6 literal's brackets are dropped), or nil.
func proxyHost(_ raw: String) -> String? {
    var h = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    if h.count >= 2, h.hasPrefix("["), h.hasSuffix("]") { h = String(h.dropFirst().dropLast()) }
    if h.isEmpty || h.count > 253 || !h.allSatisfy(hostCharacters.contains) { return nil }
    if h.hasPrefix(".") || h.contains("..") { return nil }
    if h.contains(":") { // an IPv6 literal: two colons or more, hex digits and dots only
        if h.filter({ $0 == ":" }).count < 2 || !h.allSatisfy({ $0.isHexDigit || $0 == ":" || $0 == "." }) { return nil }
    }
    return h
}

/// 1 to 65535, digits only.
func proxyPort(_ raw: String) -> Int? {
    let t = raw.trimmingCharacters(in: .whitespacesAndNewlines)
    if t.isEmpty || t.count > 5 || !t.allSatisfy({ "0123456789".contains($0) }) { return nil }
    guard let n = Int(t), (1...65535).contains(n) else { return nil }
    return n
}

/// Check the form's fields. None is always fine and forgets the rest. A login is optional.
func proxyForm(_ kind: ProxyKind, _ host: String, _ port: String, _ user: String, _ pass: String) -> Result<ProxySpec, ProxyProblem> {
    if kind == .none { return .success(ProxySpec()) }
    func no(_ why: String) -> Result<ProxySpec, ProxyProblem> { .failure(ProxyProblem(why)) }
    func control(_ s: String) -> Bool { s.unicodeScalars.contains { $0.properties.generalCategory == .control } }
    guard let h = proxyHost(host) else { return no("Host: a name or address like proxy.example.com or 10.0.0.2, with no http://, path, port or spaces.") }
    guard let p = proxyPort(port) else { return no("Port: a number from 1 to 65535.") }
    let u = user.trimmingCharacters(in: .whitespacesAndNewlines)
    if u.count > loginMax || control(u) || u.contains(":") { return no("User name: up to \(loginMax) characters, with no colon.") }
    if pass.count > loginMax || control(pass) { return no("Password: up to \(loginMax) characters, with no control characters.") }
    if u.isEmpty && !pass.isEmpty { return no("A password needs a user name.") }
    return .success(ProxySpec(kind: kind, host: h, port: p, user: u, pass: pass))
}

/// What a pasted proxy line says. `kind` is set only when the line names a scheme.
struct PastedProxy: Equatable {
    var kind: ProxyKind?
    var host: String
    var port: Int
    var user: String
    var pass: String
}

/// `host:port`, `user:pass@host:port`, `host:port:user:pass`, optionally behind `socks5://`, `socks5h://`, `socks://`,
/// `http://` or `https://`, an IPv6 host in brackets. Nil when it is none of these.
func parsePastedProxy(_ raw: String) -> PastedProxy? {
    var t = Substring(raw.trimmingCharacters(in: .whitespacesAndNewlines))
    if t.isEmpty || t.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control }) { return nil }
    var kind: ProxyKind?
    if let scheme = t.range(of: "://") {
        switch t[..<scheme.lowerBound].lowercased() {
        case "socks5", "socks5h", "socks": kind = .socks5
        case "http", "https": kind = .http
        default: return nil
        }
        t = t[scheme.upperBound...]
        while t.hasSuffix("/") { t = t.dropLast() }
    }
    var user = "", pass = "", hasLogin = false
    if let at = t.lastIndex(of: "@") {
        let cred = t[..<at]
        t = t[t.index(after: at)...]
        let parts = cred.split(separator: ":", maxSplits: 1, omittingEmptySubsequences: false)
        user = String(parts[0])
        pass = parts.count > 1 ? String(parts[1]) : ""
        hasLogin = true
    }
    let host: String
    var rest: [String]
    if t.hasPrefix("[") {
        guard let end = t.firstIndex(of: "]") else { return nil }
        host = String(t[...end])
        var tail = t[t.index(after: end)...]
        if tail.hasPrefix(":") { tail = tail.dropFirst() }
        rest = tail.split(separator: ":", maxSplits: 2, omittingEmptySubsequences: false).map(String.init)
    } else {
        let parts = t.split(separator: ":", maxSplits: 3, omittingEmptySubsequences: false).map(String.init)
        host = parts.first ?? ""
        rest = Array(parts.dropFirst())
    }
    if !hasLogin && rest.count == 3 { user = rest[1]; pass = rest[2] } else if rest.count != 1 { return nil }
    guard let h = proxyHost(host), let port = proxyPort(rest[0]) else { return nil }
    return PastedProxy(kind: kind, host: h, port: port, user: user, pass: pass)
}
