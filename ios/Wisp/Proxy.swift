import Foundation

/// How a profile reaches the internet. The raw value is what the profile's `network` file holds.
enum ProxyKind: String, CaseIterable {
    case none, http, socks5

    var title: String {
        switch self {
        case .none: "None"
        case .http: "HTTP"
        case .socks5: "SOCKS5"
        }
    }
}

/// Field limits. A SOCKS5 login (RFC 1929) holds at most 255 bytes each for the name and the password;
/// 253 is the longest host name DNS allows.
enum ProxyLimits {
    static let host = 253
    static let credential = 255
}

enum ProxyError: LocalizedError, Equatable {
    case hostMissing, hostBad, hostTooLong
    case portBad
    case userBad, userTooLong
    case passBad, passTooLong, passWithoutUser
    case file(String)

    var errorDescription: String? {
        switch self {
        case .hostMissing: "Enter the proxy's host name or address."
        case .hostBad: "The host cannot have spaces or control characters."
        case .hostTooLong: "The host can be at most \(ProxyLimits.host) characters."
        case .portBad: "The port is a number from 1 to 65535."
        case .userBad: "The username cannot have control characters."
        case .userTooLong: "The username can be at most \(ProxyLimits.credential) bytes."
        case .passBad: "The password cannot have control characters."
        case .passTooLong: "The password can be at most \(ProxyLimits.credential) bytes."
        case .passWithoutUser: "A password needs a username. Add one, or clear the password."
        case .file(let why): "The saved network settings are not valid: \(why)."
        }
    }
}

/// A profile's network settings. `pass` lives in the Keychain, never in the profile's folder.
struct ProxySettings: Equatable {
    var kind: ProxyKind = .none
    var host = ""
    var port = 0
    var user = ""
    var pass = ""

    static let none = ProxySettings()

    /// A proxy that will really be used: a kind, a host and a port.
    var isOn: Bool { kind != .none && !host.isEmpty && (1...65535).contains(port) }

    /// "socks5 host:1080", the same words the desktop sidebar shows; nil without a proxy.
    var summary: String? {
        guard isOn else { return nil }
        return "\(kind.rawValue) \(host.contains(":") ? "[\(host)]" : host):\(port)"
    }
}

// MARK: validation

private func hasControl(_ s: String) -> Bool {
    s.unicodeScalars.contains { $0.properties.generalCategory == .control || $0.properties.generalCategory == .format }
}

extension ProxySettings {
    /// Checks what the form holds, as text, and returns the settings it means. With no proxy chosen
    /// every other field is ignored. The host is trimmed; the username and password are kept as typed.
    static func check(kind: ProxyKind, host: String, port: String, user: String, pass: String) throws -> ProxySettings {
        if kind == .none { return .none }
        let h = host.trimmingCharacters(in: .whitespacesAndNewlines)
        if h.isEmpty { throw ProxyError.hostMissing }
        if h.utf8.count > ProxyLimits.host { throw ProxyError.hostTooLong }
        if hasControl(h) || h.unicodeScalars.contains(where: { $0.properties.isWhitespace }) { throw ProxyError.hostBad }
        let p = port.trimmingCharacters(in: .whitespaces)
        guard (1...5).contains(p.count), p.allSatisfy({ ("0"..."9").contains($0) }),
              let n = Int(p), (1...65535).contains(n) else { throw ProxyError.portBad }
        if hasControl(user) { throw ProxyError.userBad }
        if user.utf8.count > ProxyLimits.credential { throw ProxyError.userTooLong }
        if hasControl(pass) { throw ProxyError.passBad }
        if pass.utf8.count > ProxyLimits.credential { throw ProxyError.passTooLong }
        if user.isEmpty && !pass.isEmpty { throw ProxyError.passWithoutUser }
        return ProxySettings(kind: kind, host: h, port: n, user: user, pass: pass)
    }

    /// The same checks for settings already in hand (the file, or a caller of the model).
    func validated() throws -> ProxySettings {
        try ProxySettings.check(kind: kind, host: host, port: String(port), user: user, pass: pass)
    }
}

// MARK: the `network` file

extension ProxySettings {
    /// The profile's `network` file: plain `key=value` lines, as on desktop. Never the password.
    var fileText: String { "kind=\(kind.rawValue)\nhost=\(host)\nport=\(port)\nuser=\(user)\n" }

    /// Reads a `network` file. No lines at all means no proxy. Anything else must be valid, because a
    /// damaged file read as "no proxy" would quietly send a proxied profile's traffic out directly.
    /// Unknown keys and `#` comments are skipped; the last of a repeated key wins.
    static func parse(fileText text: String) throws -> ProxySettings {
        var kv: [String: String] = [:]
        for line in text.split(whereSeparator: \.isNewline) {
            let t = line.trimmingCharacters(in: .whitespaces)
            guard !t.isEmpty, !t.hasPrefix("#"), let eq = t.firstIndex(of: "=") else { continue }
            kv[t[..<eq].trimmingCharacters(in: .whitespaces)] = t[t.index(after: eq)...].trimmingCharacters(in: .whitespaces)
        }
        if kv.isEmpty { return .none }
        guard let kind = kv["kind"].flatMap(ProxyKind.init(rawValue:)) else {
            throw ProxyError.file(kv["kind"].map { "kind “\($0)” is not none, http or socks5" } ?? "it has no kind")
        }
        do {
            return try check(kind: kind, host: kv["host"] ?? "", port: kv["port"] ?? "", user: kv["user"] ?? "", pass: "")
        } catch let e as ProxyError {
            throw ProxyError.file((e.errorDescription ?? "").trimmingCharacters(in: CharacterSet(charactersIn: ".")))
        }
    }
}
