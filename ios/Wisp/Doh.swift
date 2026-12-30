import Foundation
import Network

struct DnsService: Hashable {
    let name: String
    let about: String
    let url: String
}

/// The services wisp offers. Their addresses are numbers, so the phone's own DNS is not even asked where they are.
let dnsServices = [
    DnsService(name: "Cloudflare", about: "Fast, blocks nothing", url: "https://1.1.1.1/dns-query"),
    DnsService(name: "AdGuard", about: "Also blocks ads and trackers", url: "https://94.140.14.14/dns-query"),
    DnsService(name: "Google", about: "Blocks nothing", url: "https://8.8.8.8/dns-query"),
]

/// What to call the DNS at `url` (nil: the phone's own; "": a saved one that cannot be read).
func dnsLabel(_ url: String?) -> String {
    guard let url else { return "The phone's own" }
    if url.isEmpty { return "Cannot be read" }
    return dnsServices.first { $0.url == url }?.name ?? hostOf(url) ?? url
}

/// A DNS over HTTPS address as typed ("dns.example.com", "https://dns.example.com/x{?dns}"), ready to use, or nil
/// when it is not one.
func dnsUrl(_ typed: String) -> String? {
    var t = typed.trimmingCharacters(in: .whitespacesAndNewlines)
    if t.hasSuffix("{?dns}") { t.removeLast(6) }
    guard let u = URLComponents(string: t.contains("://") ? t : "https://" + t, encodingInvalidCharacters: false),
          u.scheme?.lowercased() == "https", let host = u.percentEncodedHost?.lowercased(),
          host.range(of: #"^([a-z0-9]([a-z0-9.-]*[a-z0-9])?|\[[0-9a-f:.]+\])$"#, options: .regularExpression) != nil,
          u.user == nil, u.password == nil, u.percentEncodedQuery == nil, u.percentEncodedFragment == nil,
          (1...65_535).contains(u.port ?? 443) else { return nil }
    let port = u.port.map { $0 == 443 ? "" : ":\($0)" } ?? ""
    let path = u.percentEncodedPath
    return "https://" + host + port + (path.isEmpty || path == "/" ? "/dns-query" : path)
}

/// Looks names up at a DNS over HTTPS service (RFC 8484), so the network the phone is on neither sees nor changes them.
/// When the service does not answer, nothing is found: it never falls back to the phone's own DNS. Any thread.
/// `ask` sends one DNS question and returns the answer.
final class Doh: NameLookup {
    private struct Found {
        let at: [NWEndpoint.Host]
        let until: Double
    }

    let url: String
    private let ask: (Data) async throws -> Data
    private let now: () -> Double
    private let lock = NSLock()
    private var known: [String: Found] = [:]
    private var running: [String: Task<Found, Error>] = [:]

    /// `now` counts seconds, also while the phone sleeps.
    init(_ url: String, ask: ((Data) async throws -> Data)? = nil,
         now: @escaping () -> Double = { Double(clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW)) / 1e9 }) {
        self.url = url
        self.ask = ask ?? DohClient(url).ask
        self.now = now
    }

    func addresses(of host: String) async throws -> [NWEndpoint.Host] {
        let name = String(host.lowercased().reversed().drop { $0 == "." }.reversed())
        if isLiteral(name) { return literal(name).map { [$0] } ?? [] }
        guard dnsQuestion(name, typeA) != nil else { return [] } // not a name at all: nobody is asked
        if isLocalName(name) { return [.name(name, nil)] }
        return try await found(name).value.at
    }

    /// A page asks for the same name many times at once: one question goes out for all of them. It has a task of its
    /// own, so that a caller who gives up does not take the answer from the others.
    private func found(_ name: String) -> Task<Found, Error> {
        lock.withLock {
            if let f = known[name], f.until > now() { return Task { f } }
            if let task = running[name] { return task }
            let task = Task.detached { [self] in
                do {
                    let f = try await resolve(name)
                    finish(name, f)
                    return f
                } catch {
                    finish(name, nil)
                    throw error
                }
            }
            running[name] = task
            return task
        }
    }

    private func finish(_ name: String, _ found: Found?) {
        lock.withLock {
            running[name] = nil
            guard let found else { return }
            if known.count >= 2_000 { known.removeAll() }
            known[name] = found
        }
    }

    private func resolve(_ name: String) async throws -> Found {
        // IPv4 first; IPv6 only for a name that has nothing else. iOS reaches IPv4 addresses on an IPv6-only network too.
        var got = try await question(name, typeA)
        if got.at.isEmpty { got = try await question(name, typeAAAA) }
        // 0.0.0.0, :: or 127.0.0.1 is how a DNS service says "blocked". Connecting there would reach this phone.
        let real = got.at.filter { !isThisPhone($0) }
        return Found(at: real, until: now() + (real.isEmpty ? 30 : min(max(got.ttl, 60), 3600)))
    }

    private func question(_ name: String, _ type: UInt8) async throws -> (at: [NWEndpoint.Host], ttl: Double) {
        guard let q = dnsQuestion(name, type) else { return ([], 0) }
        let answer: Data
        do { answer = try await ask(q) } catch { throw DnsFailure("The DNS service (\(dnsLabel(url))) did not answer.") }
        return try dnsAnswer(answer, type)
    }

    /// Nil when the service works, else what is wrong with it.
    func check() async -> String? {
        do {
            return try await addresses(of: "example.com").isEmpty ? "The DNS service (\(dnsLabel(url))) does not know example.com." : nil
        } catch { return error.localizedDescription }
    }
}

/// Stands in for a saved service that cannot be read. Nothing is found until the user chooses again: going back to
/// the phone's DNS without a word would show the network what it was meant not to see.
final class LostDns: NameLookup {
    func addresses(of host: String) async throws -> [NWEndpoint.Host] {
        throw DnsFailure("The saved DNS setting cannot be read. Choose a DNS in Settings.")
    }
}

/// Sends questions to one service, straight out: no proxy, no cookies, nothing kept.
final class DohClient: NSObject, URLSessionTaskDelegate {
    private let url: String
    private let session: URLSession

    init(_ url: String) {
        self.url = url
        let c = URLSessionConfiguration.ephemeral
        c.timeoutIntervalForRequest = 5
        c.timeoutIntervalForResource = 10 // an answer that trickles in
        c.connectionProxyDictionary = ["HTTPEnable": 0, "HTTPSEnable": 0, "SOCKSEnable": 0, "ProxyAutoConfigEnable": 0, "ProxyAutoDiscoveryEnable": 0]
        c.httpCookieStorage = nil
        c.httpShouldSetCookies = false
        c.httpCookieAcceptPolicy = .never
        c.urlCredentialStorage = nil
        c.urlCache = nil
        c.requestCachePolicy = .reloadIgnoringLocalCacheData
        session = URLSession(configuration: c)
    }

    deinit { session.invalidateAndCancel() }

    /// GET, so that iOS asks again by itself when a kept connection turns out to be closed.
    func ask(_ question: Data) async throws -> Data {
        let q = question.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
        guard let at = URL(string: url + "?dns=" + q) else { throw URLError(.badURL) }
        var request = URLRequest(url: at)
        request.setValue("application/dns-message", forHTTPHeaderField: "Accept")
        request.setValue("wisp", forHTTPHeaderField: "User-Agent")
        request.setValue("*", forHTTPHeaderField: "Accept-Language") // else iOS tells it the phone's languages
        let (bytes, response) = try await session.bytes(for: request, delegate: self)
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            bytes.task.cancel()
            throw URLError(.badServerResponse)
        }
        var out = Data()
        for try await b in bytes {
            guard out.count < 65_535 else { // no DNS message is longer
                bytes.task.cancel()
                throw URLError(.dataLengthExceedsMaximum)
            }
            out.append(b)
        }
        return out
    }

    /// Redirects are not followed: the questions are for the chosen service only.
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest) async -> URLRequest? { nil }
}

// MARK: - DNS messages (RFC 1035)

let typeA: UInt8 = 1
let typeAAAA: UInt8 = 28

private func literal(_ s: String) -> NWEndpoint.Host? {
    if let v4 = IPv4Address(s) { return .ipv4(v4) }
    return IPv6Address(s).map { .ipv6($0) }
}

/// Addresses that lead back to this phone, IPv4 ones written as IPv6 too.
private func isThisPhone(_ host: NWEndpoint.Host) -> Bool {
    switch host {
    case .ipv4(let a): return [0, 127].contains(a.rawValue.first)
    case .ipv6(let a):
        let b = [UInt8](a.rawValue)
        let holdsV4 = b[..<10].allSatisfy { $0 == 0 } && (b[10...11] == [0, 0] || b[10...11] == [255, 255])
        return holdsV4 && (b[12] == 0 || b[12] == 127) // ::1 is among these
    default: return false
    }
}

/// One question as DNS writes it, or nil for a name that cannot be asked.
func dnsQuestion(_ name: String, _ type: UInt8) -> Data? {
    var out = Data([0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0]) // id 0, "please look further", one question
    for label in name.split(separator: ".", omittingEmptySubsequences: false) {
        guard (1...63).contains(label.utf8.count) else { return nil }
        out.append(UInt8(label.utf8.count))
        out.append(contentsOf: label.utf8)
    }
    out.append(contentsOf: [0, 0, type, 0, 1])
    return out.count <= 12 + 255 + 4 ? out : nil
}

/// The addresses of kind `type` in an answer, and how many seconds they hold. Throws DnsFailure when it is cut short,
/// makes no sense or says that the lookup failed.
func dnsAnswer(_ answer: Data, _ type: UInt8) throws -> (at: [NWEndpoint.Host], ttl: Double) {
    var r = DnsReader(bytes: [UInt8](answer))
    _ = try r.u16() // id
    let flags = try r.u16()
    guard flags & 0x8000 != 0 else { throw DnsReader.nonsense }
    guard [0, 3].contains(flags & 15) else { throw DnsFailure("The DNS service could not look up the site.") } // 3: no such name
    let questions = try r.u16(), answers = try r.u16(), others = try r.u16() + r.u16()
    for _ in 0..<questions {
        try r.skipName()
        _ = try r.take(4)
    }
    var at: [NWEndpoint.Host] = []
    var ttl = Double.infinity
    // The records after the answers are only read to see that the message is whole.
    for n in 0..<(answers + others) {
        try r.skipName()
        let kind = try r.u16()
        _ = try r.u16() // class
        let seconds = try Double(r.u16() * 65_536 + r.u16())
        let data = try Data(r.take(r.u16()))
        guard n < answers else { continue }
        ttl = min(ttl, seconds)
        guard kind == Int(type) else { continue }
        if type == typeA, data.count == 4, let a = IPv4Address(data) { at.append(.ipv4(a)) }
        if type == typeAAAA, data.count == 16, let a = IPv6Address(data) { at.append(.ipv6(a)) }
    }
    return (at, at.isEmpty ? 0 : ttl)
}

/// Reads a message front to back and never past its end.
private struct DnsReader {
    static let nonsense = DnsFailure("The DNS service gave an answer that made no sense.")
    let bytes: [UInt8]
    private var i = 0

    init(bytes: [UInt8]) { self.bytes = bytes }

    mutating func take(_ n: Int) throws -> ArraySlice<UInt8> {
        guard n <= bytes.count - i else { throw Self.nonsense }
        defer { i += n }
        return bytes[i..<(i + n)]
    }

    mutating func u8() throws -> Int { Int(try take(1).first!) }
    mutating func u16() throws -> Int { try u8() << 8 | u8() }

    /// Names are not needed, so a pointer to an earlier one is stepped over and never followed: no loop is possible.
    mutating func skipName() throws {
        while true {
            let n = try u8()
            if n == 0 { return }
            if n >= 0xc0 { _ = try u8(); return }
            guard n < 0x40 else { throw Self.nonsense } // no such kind of label
            _ = try take(n)
        }
    }
}
