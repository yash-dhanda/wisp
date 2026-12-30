import Foundation
import Network

/// Where a profile's connections go.
enum Route {
    /// Straight out. Names are looked up by `lookup`, or by the phone when it is nil.
    case straight(NameLookup?)
    /// Through this proxy, whatever fails.
    case via(ProxySpec)
    /// Nowhere: nobody wisp knows, or a proxy whose settings cannot be read.
    case refuse
}

/// A small CONNECT proxy on 127.0.0.1, on a port of its own. WebKit says nothing about the bytes it moves and leaves
/// no say in looking names up, so profiles that need either go through here. Every app on the phone can reach it:
/// each connection has to give the token of this run as its password. The user name is the id of the profile's data
/// store, not its name, which can belong to another profile later. Nothing here is written to a log.
final class Helper: @unchecked Sendable {
    private let route: @Sendable (UUID) -> Route
    private let count: @Sendable (UUID, _ host: String, _ bytes: Int) -> Void
    /// `dns`: the service that looks names up failed, not the site or the proxy.
    private let failed: @Sendable (UUID, _ host: String, _ why: String, _ dns: Bool) -> Void
    /// Seconds to connect in.
    private let patience: Double

    /// Every connection's events, one at a time: hundreds of connections need no threads of their own.
    private let queue = DispatchQueue(label: "wisp.helper", qos: .userInitiated)
    /// Reading a route takes files and the Keychain.
    private let routes = DispatchQueue(label: "wisp.helper.routes", qos: .userInitiated)
    private let lock = NSLock()
    private var listener: NWListener?
    private var up = false
    private var at = 0
    private var secret = Helper.newToken()
    private var open: [UUID: [ObjectIdentifier: Relay]] = [:]
    private var seen: Set<String> = []

    var token: String { lock.withLock { secret } }
    var port: Int { lock.withLock { at } }
    var isUp: Bool { lock.withLock { up } }

    init(route: @escaping @Sendable (UUID) -> Route, count: @escaping @Sendable (UUID, String, Int) -> Void,
         failed: @escaping @Sendable (UUID, String, String, Bool) -> Void, patience: Double = 15) {
        self.route = route
        self.count = count
        self.failed = failed
        self.patience = patience
    }

    private static func newToken() -> String {
        var gen = SystemRandomNumberGenerator()
        return (0..<32).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &gen)) }.joined()
    }

    // MARK: up and down

    /// Listen, on the port it had before if it can be had. On another port the token is new too: whoever has the old
    /// port by now may have been given the old one.
    func start() throws {
        if isUp { return }
        let before = port
        if before != 0, listen(before) { return }
        if before != 0 { lock.withLock { secret = Self.newToken() } }
        guard listen(0) else { throw NotReached("wisp's local helper could not start") }
    }

    func stop() {
        let (l, relays) = lock.withLock {
            defer { listener = nil; up = false; open = [:] }
            return (listener, open.values.flatMap(\.values))
        }
        relays.forEach { $0.end() }
        guard let l else { return }
        let gone = DispatchSemaphore(value: 0)
        l.stateUpdateHandler = { if case .cancelled = $0 { gone.signal() } }
        l.cancel()
        _ = gone.wait(timeout: .now() + 1) // the port is free only then, for start() to have it again
    }

    /// The caller waits, a few milliseconds.
    private func listen(_ port: Int) -> Bool {
        let p = NWParameters.tcp
        p.requiredLocalEndpoint = .hostPort(host: .ipv4(.loopback), port: NWEndpoint.Port(rawValue: UInt16(port)) ?? .any)
        p.requiredInterfaceType = .loopback
        guard let l = try? NWListener(using: p) else { return false }
        let settled = DispatchSemaphore(value: 0)
        l.newConnectionHandler = { [weak self] in self?.take($0) }
        l.stateUpdateHandler = { [weak self, weak l] state in
            if case .setup = state { return }
            self?.lock.withLock {
                guard let self, let l, self.listener === l else { return }
                self.up = state == .ready
                if self.up { self.at = Int(l.port?.rawValue ?? 0) }
            }
            settled.signal()
        }
        lock.withLock { listener = l }
        l.start(queue: queue)
        _ = settled.wait(timeout: .now() + 2)
        if isUp { return true }
        l.cancel()
        return false
    }

    /// Whether it still answers. iOS can take the socket of a suspended app without a word.
    func answers() async -> Bool {
        guard isUp, let port = NWEndpoint.Port(rawValue: UInt16(port)) else { return false }
        let mark = Self.newToken()
        let c = NWConnection(host: .ipv4(.loopback), port: port, using: .tcp)
        // What counts is that it got here, not what came back: another app may have the port by now.
        _ = try? await within(2, c) {
            try await c.open(on: self.queue)
            try await c.put(Data("wisp \(mark)\r\n\r\n".utf8))
            _ = try await c.next()
        }
        c.cancel()
        return lock.withLock { seen.remove(mark) != nil }
    }

    /// End every connection `id` has open or is making: its route has changed. The route is read after a connection
    /// is listed here, so none slips by.
    func cut(_ id: UUID) { lock.withLock { open.removeValue(forKey: id) }?.values.forEach { $0.end() } }

    // MARK: one connection

    /// The two connections that one tunnel is made of.
    private final class Relay: @unchecked Sendable {
        let client: NWConnection
        private let lock = NSLock()
        private var upstream: NWConnection?
        private var over = false
        var isOver: Bool { lock.withLock { over } }

        init(_ client: NWConnection) { self.client = client }

        /// Before `c` is started, so that a cut reaches it.
        func use(_ c: NWConnection) throws {
            try lock.withLock {
                if over { throw CancellationError() }
                upstream = c
            }
        }

        /// At once, for both sides: an end in the middle must not look like the end of the page.
        func end() {
            let c = lock.withLock { over = true; return upstream }
            client.forceCancel()
            c?.forceCancel()
        }

        /// Everything has been said.
        func close() {
            client.cancel()
            lock.withLock { upstream }?.cancel()
        }
    }

    private func take(_ c: NWConnection) {
        let relay = Relay(c)
        Task { [weak self] in
            do {
                try await self?.serve(relay)
                relay.close()
            } catch { relay.end() }
        }
    }

    private func serve(_ relay: Relay) async throws {
        let client = relay.client
        var rest = Data()
        let (head, id) = try await within(patience, client) {
            try await client.open(on: self.queue)
            return try await self.greet(client, &rest)
        }
        guard let id else { return }
        lock.withLock { open[id, default: [:]][ObjectIdentifier(relay)] = relay }
        defer { lock.withLock { open[id]?[ObjectIdentifier(relay)] = nil; if open[id]?.isEmpty == true { open[id] = nil } } }

        let way = await withCheckedContinuation { k in routes.async { k.resume(returning: self.route(id)) } }
        if case .refuse = way { return try await answer(client, "403 Forbidden", "wisp: refused") }
        let parts = head.first.split(separator: " ", omittingEmptySubsequences: false)
        // WebKit asks for a tunnel for every page, http ones too.
        guard parts.count == 3, parts[0] == "CONNECT", parts[2].hasPrefix("HTTP/1."), let to = tunnelTarget(parts[1]) else {
            return try await answer(client, "400 Bad Request", "wisp: not a tunnel")
        }
        let upstream: NWConnection, early: Data
        do { (upstream, early) = try await dial(way, to.host, to.port, relay) } catch {
            if relay.isOver { return }
            let why = reason(error, way)
            failed(id, to.host, why, error is DnsFailure)
            return try await answer(client, "502 Bad Gateway", "wisp: \(why)")
        }
        try await client.put(Data("HTTP/1.1 200 Connection Established\r\n\r\n".utf8))
        watch(upstream, relay)
        try await join(relay, upstream, id, to.host, up: rest, down: early)
    }

    /// The first check of every connection: its head and the profile it is for, or nil when it has had its answer.
    /// WebKit gives its login only when asked, and can do so on the same connection.
    private func greet(_ c: NWConnection, _ rest: inout Data) async throws -> (Head, UUID?) {
        for _ in 0..<3 {
            guard let head = try await Head.read(from: c, &rest) else { throw CancellationError() }
            if head.first.hasPrefix("wisp ") { // from answers()
                lock.withLock { if seen.count < 100 { seen.insert(String(head.first.dropFirst(5))) } }
                try await answer(c, "200 OK", "")
                return (head, nil)
            }
            let words = (head.field("proxy-authorization") ?? "").split(separator: " ")
            guard words.count == 2, words[0].lowercased() == "basic", let login = Data(base64Encoded: String(words[1])),
                  let colon = login.firstIndex(of: UInt8(ascii: ":")) else {
                try await c.put(Data("HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"wisp\"\r\nContent-Length: 0\r\nProxy-Connection: keep-alive\r\n\r\n".utf8))
                continue
            }
            guard sameBytes(login[login.index(after: colon)...], Data(token.utf8)), let id = UUID(uuidString: String(decoding: login[..<colon], as: UTF8.self)) else {
                try await answer(c, "403 Forbidden", "wisp: refused")
                return (head, nil)
            }
            return (head, id)
        }
        throw CancellationError()
    }

    /// Takes as long for a near miss as for any other wrong token.
    private func sameBytes(_ a: Data, _ b: Data) -> Bool {
        a.count == b.count && zip(a, b).reduce(UInt8(0)) { $0 | ($1.0 ^ $1.1) } == 0
    }

    private func answer(_ c: NWConnection, _ status: String, _ text: String) async throws {
        try await c.put(Data("HTTP/1.1 \(status)\r\nContent-Type: text/plain\r\nContent-Length: \(text.utf8.count)\r\nConnection: close\r\n\r\n\(text)".utf8), end: true)
    }

    // MARK: the way out

    /// A connection that is ready for the page's bytes, and what the other side has already sent.
    private func dial(_ way: Route, _ host: String, _ port: Int, _ relay: Relay) async throws -> (NWConnection, Data) {
        switch way {
        case .refuse: throw CancellationError()
        case .via(let spec): // the only thing dialled for a profile with a proxy is that proxy
            let c = connection(NWEndpoint.Host(spec.host), spec.port, ownProxy: true)
            try relay.use(c)
            return try await within(patience, c) {
                try await c.open(on: self.queue)
                return (c, try await Tunnel.open(c, spec, host, port))
            }
        case .straight(let lookup):
            var hosts = [addressOnly(host) ?? NWEndpoint.Host(host)]
            if let lookup, addressOnly(host) == nil {
                var name = host.lowercased()[...]
                while name.hasSuffix(".") { name = name.dropLast() }
                let asked = String(name)
                hosts = Array(try await lookup.addresses(of: asked).filter { answer in
                    // A name for an answer goes to the phone's own DNS: only for one that only this network knows.
                    if case .name(let same, _) = answer { same == asked && isLocalName(asked) } else { true }
                }.prefix(4))
            }
            // Each address gets a try: on many networks one kind of them (IPv4 or IPv6) leads nowhere.
            var last: Error = NotReached("Could not look up the site.")
            for h in hosts {
                let c = connection(h, port, ownProxy: false)
                try relay.use(c)
                do {
                    try await within(patience / Double(hosts.count), c) { try await c.open(on: self.queue) }
                    return (c, Data())
                } catch {
                    c.forceCancel()
                    if relay.isOver { throw error }
                    last = error
                }
            }
            throw last
        }
    }

    private func connection(_ host: NWEndpoint.Host, _ port: Int, ownProxy: Bool) -> NWConnection {
        let tcp = NWProtocolTCP.Options()
        tcp.noDelay = true
        tcp.enableKeepalive = true // a connection whose other side is gone must not stay open for ever
        tcp.keepaliveIdle = 60
        tcp.keepaliveInterval = 15
        tcp.keepaliveCount = 4
        let p = NWParameters(tls: nil, tcp: tcp)
        p.preferNoProxies = ownProxy
        return NWConnection(host: host, port: NWEndpoint.Port(rawValue: UInt16(port)) ?? 1, using: p)
    }

    /// The phone left the network this went over. WebKit only sees its connection to the helper, which stays good, so
    /// it has to be told.
    private func watch(_ upstream: NWConnection, _ relay: Relay) {
        upstream.viabilityUpdateHandler = { [queue, weak upstream, weak relay] viable in
            guard !viable else { return }
            queue.asyncAfter(deadline: .now() + 5) {
                if upstream?.currentPath?.status != .satisfied { relay?.end() }
            }
        }
    }

    private func reason(_ error: Error, _ way: Route) -> String {
        var viaProxy = false
        if case .via = way { viaProxy = true }
        switch error {
        case let e as NotReached: return e.message
        case let e as DnsFailure: return e.message
        case NWError.posix(.ECONNREFUSED): return viaProxy ? "The proxy refused the connection. Check its host and port." : "The site refused the connection."
        case NWError.dns: return viaProxy ? "Could not look up the proxy's host name." : "Could not look up the site."
        default: return "The connection failed."
        }
    }

    // MARK: moving bytes

    /// Both ways at once, until both sides have said their last or one breaks.
    private func join(_ relay: Relay, _ upstream: NWConnection, _ id: UUID, _ host: String, up: Data, down: Data) async throws {
        try await withThrowingTaskGroup(of: Void.self) { both in
            both.addTask { try await self.copy(relay.client, upstream, first: up) { self.count(id, host, $0) } }
            both.addTask { try await self.copy(upstream, relay.client, first: down) { self.count(id, host, $0) } }
            do { while try await both.next() != nil {} } catch {
                relay.end() // wakes the other one
                throw error
            }
        }
    }

    /// Reads on only when the other side has taken what was read.
    private func copy(_ from: NWConnection, _ to: NWConnection, first: Data, counted: (Int) -> Void) async throws {
        var piece = (data: first, end: false)
        while true {
            if !piece.data.isEmpty || piece.end { try await to.put(piece.data, end: piece.end) }
            counted(piece.data.count)
            if piece.end { return }
            piece = try await from.next()
        }
    }

    private final class Late: @unchecked Sendable { var isLate = false }

    /// `work` on `c`, which is broken off when it takes too long.
    private func within<T>(_ seconds: Double, _ c: NWConnection, _ work: () async throws -> T) async throws -> T {
        let late = Late()
        let alarm = DispatchWorkItem { late.isLate = true; c.forceCancel() }
        queue.asyncAfter(deadline: .now() + seconds, execute: alarm)
        defer { alarm.cancel() }
        do { return try await work() } catch {
            throw late.isLate ? NotReached("No answer within \(Int(seconds.rounded(.up))) seconds.") : error
        }
    }
}
