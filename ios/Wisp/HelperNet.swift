import Foundation
import Network

/// Why a connection was not made, in fixed words: never a password.
struct NotReached: LocalizedError {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

/// NWConnection with await. The queue it is started on must be a serial one.
extension NWConnection {
    /// Connected, or an error at once: the system would go on trying by itself for as long as it takes.
    func open(on queue: DispatchQueue) async throws {
        defer { stateUpdateHandler = nil }
        try await withCheckedThrowingContinuation { (k: CheckedContinuation<Void, Error>) in
            var waiting: CheckedContinuation<Void, Error>? = k
            stateUpdateHandler = { state in
                switch state {
                case .ready: waiting?.resume()
                case .waiting(let error), .failed(let error): waiting?.resume(throwing: error)
                case .cancelled: waiting?.resume(throwing: CancellationError())
                default: return
                }
                waiting = nil
            }
            start(queue: queue)
        }
    }

    /// The next bytes, and whether the other side has said its last.
    func next(atLeast least: Int = 1, atMost most: Int = 131_072) async throws -> (data: Data, end: Bool) {
        try await withCheckedThrowingContinuation { k in
            receive(minimumIncompleteLength: least, maximumLength: most) { data, _, end, error in
                if let error, data?.isEmpty ?? true { k.resume(throwing: error) } else { k.resume(returning: (data ?? Data(), end && error == nil)) }
            }
        }
    }

    /// Returns when the system has taken the bytes, which it does no faster than the other side reads. `end`: nothing follows.
    /// Each piece is complete in itself: an end waits for ever behind one that is not.
    func put(_ data: Data, end: Bool = false) async throws {
        try await withCheckedThrowingContinuation { (k: CheckedContinuation<Void, Error>) in
            send(content: data.isEmpty ? nil : data, contentContext: end ? .finalMessage : .defaultMessage, isComplete: true,
                 completion: .contentProcessed { error in if let error { k.resume(throwing: error) } else { k.resume() } })
        }
    }
}

/// A request's or an answer's first line and header lines.
struct Head {
    static let longest = 16_384
    let first: String
    let fields: [(name: String, value: String)]

    func field(_ name: String) -> String? { fields.first { $0.name.lowercased() == name }?.value }

    /// The status of "HTTP/1.1 200 OK", or nil.
    var status: Int? {
        let parts = first.split(separator: " ", maxSplits: 2)
        guard first.hasPrefix("HTTP/"), parts.count > 1, let n = Int(parts[1]), (100...599).contains(n) else { return nil }
        return n
    }

    init?(_ raw: Data) {
        var lines = String(decoding: raw, as: UTF8.self).components(separatedBy: "\r\n")
        while lines.last == "" { lines.removeLast() }
        guard let first = lines.first, !first.isEmpty else { return nil }
        self.first = first
        fields = lines.dropFirst().compactMap { line in
            line.firstIndex(of: ":").map { (String(line[..<$0]), line[line.index(after: $0)...].trimmingCharacters(in: .whitespaces)) }
        }
    }

    /// Reads up to the blank line. What came after it is left in `rest`. Nil at the end, or for anything that is no head.
    static func read(from c: NWConnection, _ rest: inout Data) async throws -> Head? {
        while true {
            if let end = rest.range(of: Data("\r\n\r\n".utf8)) {
                defer { rest = Data(rest[end.upperBound...]) }
                return Head(rest[..<end.lowerBound])
            }
            guard rest.count <= longest else { return nil }
            let more = try await c.next()
            rest.append(more.data)
            if more.data.isEmpty { return nil }
        }
    }
}

/// "host:port" of a CONNECT line, an IPv6 address in brackets, to a checked host and port.
func tunnelTarget(_ text: Substring) -> (host: String, port: Int)? {
    guard let colon = text.lastIndex(of: ":"), let port = proxyPort(String(text[text.index(after: colon)...])) else { return nil }
    let host = text[..<colon]
    if host.contains(":") && !(host.hasPrefix("[") && host.hasSuffix("]")) { return nil }
    return proxyHost(String(host)).map { ($0, port) }
}

private func hostPort(_ host: String, _ port: Int) -> String { (host.contains(":") ? "[\(host)]" : host) + ":\(port)" }

/// An address as an endpoint, or nil for a name.
func addressOnly(_ host: String) -> NWEndpoint.Host? {
    guard isLiteral(host) else { return nil }
    return IPv4Address(host).map { .ipv4($0) } ?? IPv6Address(host).map { .ipv6($0) }
}

/// Asking a profile's own proxy for a tunnel. wisp speaks to the proxy itself: the system's proxy support goes
/// straight to 127.0.0.1 and the phone's own addresses, proxy or not. The proxy gets the site's name, never looked up here.
/// Each returns what the proxy sent behind its answer.
enum Tunnel {
    static let needsLogin = "The proxy wants a login, or did not accept this one (407)."
    private static let closed = NotReached("The proxy closed the connection.")

    static func open(_ c: NWConnection, _ spec: ProxySpec, _ host: String, _ port: Int) async throws -> Data {
        do {
            switch spec.kind {
            case .http: return try await httpConnect(c, spec, host, port)
            case .socks5: try await socks5(c, spec, host, port); return Data()
            case .none: throw NotReached("No proxy is set.")
            }
        } catch NWError.posix(.ECONNRESET), NWError.posix(.EPIPE), NWError.posix(.ENODATA) { throw closed }
    }

    private static func httpConnect(_ c: NWConnection, _ spec: ProxySpec, _ host: String, _ port: Int) async throws -> Data {
        let to = hostPort(host, port)
        let login = spec.user.isEmpty ? "" : "Proxy-Authorization: Basic \(Data("\(spec.user):\(spec.pass)".utf8).base64EncodedString())\r\n"
        try await c.put(Data("CONNECT \(to) HTTP/1.1\r\nHost: \(to)\r\n\(login)Proxy-Connection: keep-alive\r\n\r\n".utf8))
        var rest = Data()
        guard let head = try await Head.read(from: c, &rest) else {
            throw rest.isEmpty ? closed : NotReached("The proxy gave an answer wisp could not read.")
        }
        guard let status = head.status else { throw NotReached("The proxy gave an answer wisp could not read.") }
        if status == 407 { throw NotReached(needsLogin) }
        guard (200...299).contains(status) else { throw NotReached("The proxy refused the connection (HTTP \(status)).") }
        return rest
    }

    private static func socks5(_ c: NWConnection, _ spec: ProxySpec, _ host: String, _ port: Int) async throws {
        func take(_ n: Int) async throws -> [UInt8] {
            let got = try await c.next(atLeast: n, atMost: n).data
            guard got.count == n else { throw closed }
            return [UInt8](got)
        }
        let user = [UInt8](spec.user.utf8), pass = [UInt8](spec.pass.utf8), login = !user.isEmpty
        guard user.count <= 255, pass.count <= 255 else { throw NotReached("The login is too long for SOCKS5 (255 bytes).") }
        try await c.put(Data(login ? [5, 2, 0, 2] : [5, 1, 0]))
        let choice = try await take(2)
        guard choice[0] == 5 else { throw NotReached("That is not a SOCKS5 proxy.") }
        switch choice[1] {
        case 0: break
        case 2 where login:
            try await c.put(Data([1, UInt8(user.count)] + user + [UInt8(pass.count)] + pass))
            guard try await take(2)[1] == 0 else { throw NotReached("The SOCKS5 proxy did not accept the login.") }
        case 2, 0xff: throw NotReached(login ? "The SOCKS5 proxy accepts none of wisp's login methods." : "The SOCKS5 proxy wants a login.")
        default: throw NotReached("The SOCKS5 proxy chose a method wisp does not support.")
        }
        try await c.put(Data([5, 1, 0] + socksAddress(host) + [UInt8(port >> 8), UInt8(port & 0xff)]))
        let head = try await take(4)
        guard head[0] == 5 else { throw NotReached("That is not a SOCKS5 proxy.") }
        switch head[1] {
        case 0: break
        case 2: throw NotReached("The SOCKS5 proxy's rules do not allow this connection.")
        case 3: throw NotReached("The SOCKS5 proxy cannot reach that network.")
        case 4: throw NotReached("The SOCKS5 proxy cannot reach that host.")
        case 5: throw NotReached("The SOCKS5 proxy: the site refused the connection.")
        default: throw NotReached("The SOCKS5 proxy failed (code \(head[1])).")
        }
        let bound: Int
        switch head[3] {
        case 1: bound = 4
        case 4: bound = 16
        case 3: bound = Int(try await take(1)[0])
        default: throw NotReached("The SOCKS5 proxy sent an answer wisp could not read.")
        }
        _ = try await take(bound + 2)
    }

    /// The kind of address and its bytes. `host` has at most 253 characters (see proxyHost).
    private static func socksAddress(_ host: String) -> [UInt8] {
        switch addressOnly(host) {
        case .ipv4(let a): return [1] + a.rawValue
        case .ipv6(let a): return [4] + a.rawValue
        default: return [3, UInt8(host.utf8.count)] + host.utf8
        }
    }
}
