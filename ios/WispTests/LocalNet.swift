import Foundation
import Network

/// An NWConnection that is read and written with await: both ends of the tests' local servers.
final class Wire: @unchecked Sendable {
    let c: NWConnection
    private var buffer = Data()
    private var finished = false   // the end can come together with the last bytes

    init(_ c: NWConnection) { self.c = c }

    static func to(_ port: Int) async throws -> Wire {
        let w = Wire(NWConnection(host: "127.0.0.1", port: NWEndpoint.Port(rawValue: UInt16(port))!, using: .tcp))
        try await w.start()
        return w
    }

    func start() async throws {
        let once = Once()
        try await withCheckedThrowingContinuation { (k: CheckedContinuation<Void, Error>) in
            c.stateUpdateHandler = { state in
                switch state {
                case .ready: once.run { k.resume() }
                case .waiting(let e), .failed(let e): once.run { k.resume(throwing: e) }
                case .cancelled: once.run { k.resume(throwing: CancellationError()) }
                default: break
                }
            }
            c.start(queue: .global())
        }
    }

    /// What comes next, empty at the end.
    func read(max: Int = 65_536) async throws -> Data {
        if !buffer.isEmpty {
            defer { buffer = Data() }
            return buffer
        }
        if finished { return Data() }
        return try await withCheckedThrowingContinuation { k in
            c.receive(minimumIncompleteLength: 1, maximumLength: max) { [self] data, _, end, error in
                if end, error == nil { finished = true }
                if let data, !data.isEmpty { k.resume(returning: data) } else if let error { k.resume(throwing: error) } else { k.resume(returning: Data()) }
            }
        }
    }

    func take(_ n: Int) async throws -> Data {
        var got = Data()
        while got.count < n {
            let more = try await read()
            if more.isEmpty { return got }
            got.append(more)
        }
        buffer = Data(got.dropFirst(n)) + buffer
        return Data(got.prefix(n))
    }

    /// A request's or answer's head, with its blank line; what follows stays to be read.
    func head() async throws -> String {
        var got = Data()
        while true {
            if let end = got.range(of: Data("\r\n\r\n".utf8)) {
                buffer = Data(got[end.upperBound...])
                return String(decoding: got[..<end.upperBound], as: UTF8.self)
            }
            let more = try await read()
            if more.isEmpty { return String(decoding: got, as: UTF8.self) }
            got.append(more)
        }
    }

    func all() async throws -> Data {
        var got = Data()
        while true {
            let more = try await read()
            if more.isEmpty { return got }
            got.append(more)
        }
    }

    /// True when the other side ends or breaks the connection in time.
    func ended(within seconds: Double = 3) async -> Bool {
        let once = Once()
        return await withCheckedContinuation { k in
            Task { while let d = try? await read(), !d.isEmpty {}; once.run { k.resume(returning: true) } }
            Task { try? await Task.sleep(for: .seconds(seconds)); once.run { k.resume(returning: false) } }
        }
    }

    func write(_ data: Data, end: Bool = false) async throws {
        try await withCheckedThrowingContinuation { (k: CheckedContinuation<Void, Error>) in
            c.send(content: data, contentContext: end ? .finalMessage : .defaultMessage, isComplete: true, completion: .contentProcessed { error in
                if let error { k.resume(throwing: error) } else { k.resume() }
            })
        }
    }

    func write(_ text: String, end: Bool = false) async throws { try await write(Data(text.utf8), end: end) }
    func close() { c.cancel() }

    static func port(_ e: NWEndpoint?) -> Int {
        if case .hostPort(_, let p)? = e { return Int(p.rawValue) }
        return 0
    }
}

final class Once: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false
    func run(_ work: () -> Void) { if lock.withLock({ defer { done = true }; return !done }) { work() } }
}

/// Runs `handle` for every connection to a port of its own on 127.0.0.1, until it or all of them are stopped.
final class LocalServer: @unchecked Sendable {
    private static let running = Shared<[LocalServer]>([])
    static func stopAll() { running.value.forEach { $0.stop() }; running.change { $0 = [] } }
    private let listener: NWListener
    private let lock = NSLock()
    private var from: [Int] = []
    var port: Int { Int(listener.port!.rawValue) }
    /// The ports of the connections that came, in order.
    var callers: [Int] { lock.withLock { from } }

    /// `everyAddress`: for a site asked for by this Mac's name, which can stand for its network address alone.
    init(everyAddress: Bool = false, _ handle: @escaping @Sendable (Wire) async throws -> Void) throws {
        let p = NWParameters.tcp
        if !everyAddress { p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: .any) }
        listener = try NWListener(using: p)
        listener.newConnectionHandler = { [weak self] c in
            self?.lock.withLock { self?.from.append(Wire.port(c.endpoint)) }
            let w = Wire(c)
            Task { try? await w.start(); try? await handle(w); w.close() }
        }
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
        Self.running.change { $0.append(self) }
    }

    func stop() { listener.cancel() }
}

/// Reads and writes from any thread.
final class Shared<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var held: T
    init(_ value: T) { held = value }
    var value: T { lock.withLock { held } }
    func change(_ work: (inout T) -> Void) { lock.withLock { work(&held) } }
}

/// A stand-in HTTP CONNECT and SOCKS5 proxy with a login. Every name is this machine: nothing is looked up.
final class FakeProxy: @unchecked Sendable {
    private var server: LocalServer!
    private let lock = NSLock()
    private var names: [String] = [], outs: Set<Int> = [], raw: [String] = []
    var port: Int { server.port }
    var asked: [String] { lock.withLock { names } }
    /// The ports of its own connections to sites.
    var ports: Set<Int> { lock.withLock { outs } }
    var heads: [String] { lock.withLock { raw } }

    init(user: String = "u", pass: String = "pw") throws {
        server = try LocalServer { [self] w in
            let first = try await w.take(1)
            if first == Data([5]) { try await self.socks(w, user, pass) } else { try await self.connect(w, first, user, pass) }
        }
    }

    func stop() { server.stop() }

    private func site(_ host: String, _ port: Int) async throws -> Wire {
        lock.withLock { names.append("\(host):\(port)") }
        let up = try await Wire.to(port)
        lock.withLock { _ = outs.insert(Wire.port(up.c.currentPath?.localEndpoint)) }
        return up
    }

    private func connect(_ w: Wire, _ first: Data, _ user: String, _ pass: String) async throws {
        let head = try await String(decoding: first, as: UTF8.self) + w.head()
        lock.withLock { raw.append(head) }
        let login = "Basic " + Data("\(user):\(pass)".utf8).base64EncodedString()
        guard head.lowercased().contains("proxy-authorization: \(login.lowercased())\r\n") else {
            return try await w.write("HTTP/1.1 407 No\r\nProxy-Authenticate: Basic realm=\"t\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n", end: true)
        }
        let target = head.split(separator: " ")[1].split(separator: ":")
        guard target.count == 2, let port = Int(target[1]), let up = try? await site(String(target[0]), port) else {
            return try await w.write("HTTP/1.1 502 No\r\nContent-Length: 0\r\n\r\n", end: true)
        }
        try await w.write("HTTP/1.1 200 OK\r\n\r\n")
        try await join(w, up)
    }

    private func socks(_ w: Wire, _ user: String, _ pass: String) async throws {
        let methods = try await w.take(Int(w.take(1)[0]))
        guard methods.contains(2) else { return try await w.write(Data([5, 0xff]), end: true) }
        try await w.write(Data([5, 2]))
        _ = try await w.take(1)
        let u = try await w.take(Int(w.take(1)[0])), p = try await w.take(Int(w.take(1)[0]))
        guard u == Data(user.utf8), p == Data(pass.utf8) else { return try await w.write(Data([1, 1]), end: true) }
        try await w.write(Data([1, 0]))
        let ask = [UInt8](try await w.take(4))
        let host: String
        switch ask[3] {
        case 1: host = try await w.take(4).map { "\($0)" }.joined(separator: ".")
        case 3: host = try await String(decoding: w.take(Int(w.take(1)[0])), as: UTF8.self)
        default: host = "[" + (try await w.take(16)).map { String(format: "%02x", $0) }.joined() + "]"
        }
        let port = [UInt8](try await w.take(2))
        guard let up = try? await site(host, Int(port[0]) << 8 | Int(port[1])) else { return try await w.write(Data([5, 4, 0, 1, 0, 0, 0, 0, 0, 0]), end: true) }
        try await w.write(Data([5, 0, 0, 1, 0, 0, 0, 0, 0, 0]))
        try await join(w, up)
    }

    private func join(_ a: Wire, _ b: Wire) async throws {
        @Sendable func copy(_ from: Wire, _ to: Wire) async {
            while let d = try? await from.read() {
                try? await to.write(d, end: d.isEmpty)
                if d.isEmpty { return }
            }
            a.close(); b.close()
        }
        async let up: Void = copy(a, b)
        await copy(b, a)
        await up
        b.close()
    }
}
