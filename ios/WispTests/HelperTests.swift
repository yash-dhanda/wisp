import Network
import XCTest
@testable import Wisp

/// Answers for the names it is given, and remembers what it was asked. Never the phone's DNS.
final class FakeLookup: NameLookup, @unchecked Sendable {
    private let lock = NSLock()
    private var names: [String] = []
    private let answer: @Sendable (String) throws -> [NWEndpoint.Host]
    var asked: [String] { lock.withLock { names } }
    init(_ answer: @escaping @Sendable (String) throws -> [NWEndpoint.Host] = { _ in ["127.0.0.1"] }) { self.answer = answer }
    func addresses(of host: String) async throws -> [NWEndpoint.Host] {
        lock.withLock { names.append(host) }
        return try answer(host)
    }
}

final class SlowLookup: NameLookup, @unchecked Sendable {
    let waiting = Shared(false), go = Shared(false)
    func addresses(of host: String) async throws -> [NWEndpoint.Host] {
        waiting.change { $0 = true }
        while !go.value { try? await Task.sleep(for: .milliseconds(20)) }
        return ["127.0.0.1"]
    }
}

/// The helper itself, spoken to as WebKit does.
final class HelperTests: XCTestCase {
    private let id = UUID(), stranger = UUID()
    private var helper: Helper!
    private let route = Shared<Route>(.straight(nil))
    private let counted = Shared<[String: Int]>([:])
    private let told = Shared<[String]>([])

    override func setUp() async throws {
        let known = id
        helper = Helper(
            route: { [route] in $0 == known ? route.value : .refuse },
            count: { [counted] _, host, n in counted.change { $0[host, default: 0] += n } },
            failed: { [told] _, host, why, _ in told.change { $0.append("\(host): \(why)") } })
        try helper.start()
    }

    override func tearDown() async throws {
        helper.stop()
        LocalServer.stopAll()
    }

    private func login(_ id: UUID?, _ token: String?) -> String {
        "Proxy-Authorization: Basic " + Data("\(id?.uuidString ?? "work"):\(token ?? helper.token)".utf8).base64EncodedString() + "\r\n"
    }

    /// CONNECT as this profile: the connection and the status that came back.
    private func ask(_ host: String, _ port: Int, _ login: String? = nil) async throws -> (Wire, Int) {
        let w = try await Wire.to(helper.port)
        try await w.write("CONNECT \(host):\(port) HTTP/1.1\r\nHost: \(host):\(port)\r\n\(login ?? self.login(id, nil))\r\n")
        return (w, status(try await w.head()))
    }

    private func status(_ head: String) -> Int { Int(head.split(separator: " ").dropFirst().first ?? "") ?? 0 }

    private func echo() throws -> LocalServer {
        try LocalServer { w in while case let d = try await w.read(), !d.isEmpty { try await w.write(d) } }
    }

    private func soon(_ what: String, _ done: () -> Bool) async throws {
        for _ in 0..<100 { if done() { return }; try await Task.sleep(for: .milliseconds(30)) }
        XCTFail("gave up waiting: \(what)")
    }

    // MARK: who may use it

    func testStrangersGetNothing() async throws {
        let site = try echo()
        for (what, header, want) in [("no login", "", 407), ("another scheme", "Proxy-Authorization: Bearer x\r\n", 407), ("a wrong token", login(id, "wrong"), 403),
                                     ("an empty token", login(id, ""), 403), ("a name, not an id", login(nil, nil), 403), ("an unknown id", login(stranger, nil), 403)] {
            let (w, status) = try await ask("127.0.0.1", site.port, header)
            XCTAssertEqual(status, want, what)
            w.close()
        }
        XCTAssertEqual(site.callers, [], "nobody was let through")
        XCTAssertEqual(counted.value, [:])
    }

    /// WebKit sends its login only after a 407, and can do so on the same connection.
    func testTheLoginCanFollowOnTheSameConnection() async throws {
        let site = try echo()
        let (w, first) = try await ask("127.0.0.1", site.port, "")
        XCTAssertEqual(first, 407)
        try await w.write("CONNECT 127.0.0.1:\(site.port) HTTP/1.1\r\n\(login(id, nil))\r\n")
        let second = status(try await w.head())
        XCTAssertEqual(second, 200)
    }

    func testEachRunHasATokenOfItsOwn() {
        let other = Helper(route: { _ in .refuse }, count: { _, _, _ in }, failed: { _, _, _, _ in })
        XCTAssertEqual(helper.token.count, 64)
        XCTAssertNotEqual(helper.token, other.token)
    }

    func testItListensOnlyOnThisPhone() async throws {
        let outside = try XCTUnwrap(ownAddress(), "this machine has no network address")
        let c = NWConnection(host: NWEndpoint.Host(outside), port: NWEndpoint.Port(rawValue: UInt16(helper.port))!, using: .tcp)
        let w = Wire(c)
        do { try await w.start(); XCTFail("reached on \(outside)") } catch {}
        w.close()
    }

    private func ownAddress() -> String? {
        var list: UnsafeMutablePointer<ifaddrs>?
        guard getifaddrs(&list) == 0 else { return nil }
        defer { freeifaddrs(list) }
        for at in sequence(first: list!, next: { $0.pointee.ifa_next }) where at.pointee.ifa_addr?.pointee.sa_family == UInt8(AF_INET) && String(cString: at.pointee.ifa_name).hasPrefix("en") {
            var text = [CChar](repeating: 0, count: Int(NI_MAXHOST))
            getnameinfo(at.pointee.ifa_addr, socklen_t(at.pointee.ifa_addr.pointee.sa_len), &text, socklen_t(text.count), nil, 0, NI_NUMERICHOST)
            return String(cString: text)
        }
        return nil
    }

    func testAnythingButATunnelIsRefused() async throws {
        let site = try echo()
        for line in ["GET http://127.0.0.1:\(site.port)/ HTTP/1.1", "CONNECT 127.0.0.1 HTTP/1.1", "CONNECT a b:1 HTTP/1.1", "CONNECT 127.0.0.1:0 HTTP/1.1", "CONNECT /etc:80 HTTP/1.1", "nonsense"] {
            let w = try await Wire.to(helper.port)
            try await w.write("\(line)\r\n\(login(id, nil))\r\n")
            let got = status(try await w.head())
            XCTAssertEqual(got, 400, line)
        }
        let w = try await Wire.to(helper.port)
        try? await w.write(String(repeating: "a", count: 40_000)) // a head that never ends
        let gone = await w.ended()
        XCTAssertTrue(gone)
        XCTAssertEqual(site.callers, [])
    }

    // MARK: through a proxy

    func testAProxiedProfileReachesOnlyItsProxy() async throws {
        let site = try echo(), proxy = try FakeProxy()
        for kind in [ProxyKind.socks5, .http] {
            route.change { $0 = .via(ProxySpec(kind: kind, host: "127.0.0.1", port: proxy.port, user: "u", pass: "pw")) }
            // Not even this phone's own addresses go direct: whatever the name, only the proxy is dialled.
            for host in ["name.wisp-test", "127.0.0.1", "localhost", "[::1]"] {
                let (w, status) = try await ask(host, site.port)
                XCTAssertEqual(status, host == "[::1]" && kind == .http ? 502 : 200, "\(kind) \(host)") // the stand-in reads no IPv6 CONNECT
                guard status == 200 else { continue }
                try await w.write("hello")
                let back = try await w.take(5)
                XCTAssertEqual(back, Data("hello".utf8))
                w.close()
            }
        }
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [], "reached around the proxy")
        XCTAssertEqual(proxy.asked.filter { $0.hasPrefix("name.wisp-test:") }.count, 2, "the proxy gets the name, to look it up itself")
    }

    func testADeadOrRefusingProxyIsAFailureAndNothingGoesDirect() async throws {
        let site = try echo(), proxy = try FakeProxy()
        let quiet = try LocalServer { _ in }
        let cases: [(ProxySpec, String)] = [
            (ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9, user: "u", pass: "pw"), "The proxy refused the connection. Check its host and port."),
            (ProxySpec(kind: .http, host: "127.0.0.1", port: 9), "The proxy refused the connection. Check its host and port."),
            (ProxySpec(kind: .socks5, host: "127.0.0.1", port: proxy.port, user: "u", pass: "bad"), "The SOCKS5 proxy did not accept the login."),
            (ProxySpec(kind: .socks5, host: "127.0.0.1", port: proxy.port), "The SOCKS5 proxy wants a login."),
            (ProxySpec(kind: .http, host: "127.0.0.1", port: proxy.port, user: "u", pass: "bad"), "The proxy wants a login, or did not accept this one (407)."),
            (ProxySpec(kind: .http, host: "127.0.0.1", port: quiet.port), "The proxy closed the connection."),
        ]
        for (spec, why) in cases {
            route.change { $0 = .via(spec) }
            let (w, status) = try await ask("127.0.0.1", site.port)
            XCTAssertEqual(status, 502, why)
            XCTAssertEqual(told.value.last, "127.0.0.1: \(why)")
            w.close()
        }
        XCTAssertEqual(site.callers, [])
        XCTAssertEqual(counted.value, [:], "a refusal is no data used")
    }

    func testAProxyThatNeverAnswersIsGivenUp() async throws {
        helper.stop()
        let known = id
        let silent = try LocalServer { w in _ = try await w.all() }
        helper = Helper(route: { _ in .via(ProxySpec(kind: .socks5, host: "127.0.0.1", port: silent.port)) }, count: { _, _, _ in },
                        failed: { [told] who, host, why, _ in told.change { $0.append("\(who == known) \(host): \(why)") } }, patience: 1)
        try helper.start()
        let (_, status) = try await ask("name.wisp-test", 80)
        XCTAssertEqual(status, 502)
        XCTAssertEqual(told.value, ["true name.wisp-test: No answer within 1 seconds."])
    }

    // MARK: looking names up

    func testTheChosenLookupIsAskedAndEveryAddressIsTried() async throws {
        let site = try echo()
        let lookup = FakeLookup { host in
            switch host {
            case "two.example": return ["::1", "127.0.0.1"] // the site is not on the first
            case "down.example": throw DnsFailure("The DNS service (X) did not answer.")
            case "names.example": return ["localhost"] // a name for an answer would be the phone's DNS after all
            default: return []
            }
        }
        route.change { $0 = .straight(lookup) }
        let (w, ok) = try await ask("two.example", site.port)
        XCTAssertEqual(ok, 200)
        try await w.write("hi")
        let back = try await w.take(2)
        XCTAssertEqual(back, Data("hi".utf8))
        for host in ["down.example", "none.example", "names.example", "localhost", "999.1.1.1"] {
            let (_, status) = try await ask(host, site.port)
            XCTAssertEqual(status, 502, host)
        }
        XCTAssertEqual(lookup.asked, ["two.example", "down.example", "none.example", "names.example", "localhost", "999.1.1.1"])
        XCTAssertEqual(told.value, ["down.example: The DNS service (X) did not answer."] + ["none.example", "names.example", "localhost", "999.1.1.1"].map { "\($0): Could not look up the site." })
        XCTAssertEqual(site.callers.count, 1)
        let (_, literal) = try await ask("127.0.0.1", site.port)
        XCTAssertEqual(literal, 200)
        XCTAssertEqual(lookup.asked.count, 6, "an address needs no lookup")
    }

    /// Names that only this network knows come back as they are: the system looks those up.
    func testALocalNameTheLookupGivesBackIsLeftToTheSystem() async throws {
        let site = try echo()
        let lookup = FakeLookup { [.name($0.hasSuffix(".") ? String($0.dropLast()) : $0, nil)] }
        route.change { $0 = .straight(lookup) }
        for host in ["localhost", "LOCALHOST", "localhost."] {
            let (_, local) = try await ask(host, site.port)
            XCTAssertEqual(local, 200, host)
        }
        let (_, other) = try await ask("example.com", site.port)
        XCTAssertEqual(other, 502, "any other name would go to the phone's DNS")
        XCTAssertEqual(told.value, ["example.com: Could not look up the site."])
    }

    /// A lookup that is shared with others goes on when one who asked is gone. Closing does not wait for it.
    func testASlowLookupDoesNotHoldUpACut() async throws {
        let site = try echo(), lookup = SlowLookup()
        route.change { $0 = .straight(lookup) }
        let w = try await Wire.to(helper.port)
        try await w.write("CONNECT slow.example:\(site.port) HTTP/1.1\r\n\(login(id, nil))\r\n")
        try await soon("the lookup is asked") { lookup.waiting.value }
        helper.cut(id)
        let gone = await w.ended(within: 1)
        XCTAssertTrue(gone)
        lookup.go.change { $0 = true }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(site.callers, [], "the answer came too late to be used")
        XCTAssertEqual(told.value, [])
    }

    func testWithoutALookupTheSystemLooksUp() async throws {
        let site = try echo()
        let (_, ok) = try await ask("localhost", site.port)
        XCTAssertEqual(ok, 200)
        let (_, none) = try await ask("nothing-here.invalid", site.port)
        XCTAssertEqual(none, 502)
        XCTAssertEqual(told.value, ["nothing-here.invalid: Could not look up the site."])
        let (_, refused) = try await ask("127.0.0.1", 9)
        XCTAssertEqual(refused, 502)
        XCTAssertEqual(told.value.last, "127.0.0.1: The site refused the connection.")
    }

    // MARK: cutting

    func testCutEndsWhatAProfileHasOpenAndNothingElse() async throws {
        let site = try echo(), other = UUID(), known = id
        helper.stop()
        helper = Helper(route: { $0 == known || $0 == other ? .straight(nil) : .refuse }, count: { _, _, _ in }, failed: { _, _, _, _ in })
        try helper.start()
        let (mine, _) = try await ask("127.0.0.1", site.port)
        let (theirs, _) = try await ask("127.0.0.1", site.port, login(other, nil))
        try await mine.write("x")
        _ = try await mine.take(1)
        helper.cut(id)
        let gone = await mine.ended()
        XCTAssertTrue(gone)
        try await theirs.write("still")
        let back = try await theirs.take(5)
        XCTAssertEqual(back, Data("still".utf8))
        let (_, again) = try await ask("127.0.0.1", site.port)
        XCTAssertEqual(again, 200, "new connections are welcome")
    }

    /// The route changes while the old proxy is still being asked: nothing may go the old way.
    func testAConnectionStillBeingMadeIsCutToo() async throws {
        let sent = Shared(Data())
        let asked = Shared(0)
        let slow = try LocalServer { w in
            _ = try await w.head()
            asked.change { $0 += 1 }
            try await Task.sleep(for: .milliseconds(400))
            try await w.write("HTTP/1.1 200 OK\r\n\r\n")
            let got = try await w.all()
            sent.change { $0 = got }
        }
        route.change { $0 = .via(ProxySpec(kind: .http, host: "127.0.0.1", port: slow.port)) }
        let w = try await Wire.to(helper.port)
        try await w.write("CONNECT name.wisp-test:80 HTTP/1.1\r\n\(login(id, nil))\r\nsecret")
        try await soon("the proxy is asked") { asked.value == 1 }
        helper.cut(id)
        let gone = await w.ended()
        XCTAssertTrue(gone)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(sent.value, Data())
    }

    // MARK: moving bytes

    private func patterned(_ n: Int) -> Data { Data((0..<n).map { UInt8(truncatingIfNeeded: $0 &* 31 &+ $0 >> 8) }) }

    func testALargeBodyBothWaysArrivesWholeAndIsCounted() async throws {
        let up = patterned(5_000_000), down = patterned(8_000_000)
        let got = Shared(Data())
        // Reads until our side ends, and only then answers: half-closed connections work.
        let site = try LocalServer { w in
            let all = try await w.all()
            got.change { $0 = all }
            try await w.write(down, end: true)
        }
        let (w, status) = try await ask("127.0.0.1", site.port)
        XCTAssertEqual(status, 200)
        try await w.write(up, end: true)
        let back = try await w.all()
        XCTAssertEqual(got.value, up)
        XCTAssertEqual(back, down)
        try await soon("the count") { self.counted.value == ["127.0.0.1": up.count + down.count] }
        XCTAssertEqual(counted.value, ["127.0.0.1": up.count + down.count])
    }

    /// What either side sends together with its head is not lost.
    func testBytesRightBehindTheHeadsArrive() async throws {
        let proxy = try LocalServer { w in
            _ = try await w.head()
            try await w.write("HTTP/1.1 200 OK\r\nX: y\r\n\r\nearly")
            try await w.write(try await w.take(5))
        }
        route.change { $0 = .via(ProxySpec(kind: .http, host: "127.0.0.1", port: proxy.port)) }
        let w = try await Wire.to(helper.port)
        try await w.write("CONNECT name.wisp-test:80 HTTP/1.1\r\n\(login(id, nil))\r\nhello")
        let first = status(try await w.head())
        XCTAssertEqual(first, 200)
        let rest = try await w.take(10)
        XCTAssertEqual(rest, Data("earlyhello".utf8))
    }

    /// A site that sends faster than the page reads waits for it: the helper does not take it all into memory.
    func testASlowReaderHoldsTheSenderBack() async throws {
        let sent = Shared(0)
        let site = try LocalServer { w in
            let chunk = Data(count: 1_000_000)
            for _ in 0..<100 { try await w.write(chunk); sent.change { $0 += chunk.count } }
        }
        let (w, _) = try await ask("127.0.0.1", site.port)
        try await Task.sleep(for: .seconds(2))
        let early = sent.value
        XCTAssertLessThan(early, 30_000_000, "all of it was read ahead")
        XCTAssertGreaterThan(early, 0)
        w.close()
    }

    func testABrokenConnectionIsNotAnOrderlyEnd() async throws {
        let site = try LocalServer { w in
            try await w.write("half of i")
            try await Task.sleep(for: .milliseconds(200))
            w.c.forceCancel()
        }
        let (w, _) = try await ask("127.0.0.1", site.port)
        _ = try await w.take(9)
        do {
            let more = try await w.read()
            XCTFail("a clean end, as if that was all: \(more.count)")
        } catch {}
    }

    func testTwoHundredConnectionsAtOnceNeedFewThreads() async throws {
        let site = try echo()
        let most = Shared(0)
        try await withThrowingTaskGroup(of: Bool.self) { group in
            for i in 0..<200 {
                group.addTask {
                    let (w, status) = try await self.ask("127.0.0.1", site.port)
                    let text = Data("connection \(i)".utf8)
                    for _ in 0..<5 {
                        try await w.write(text)
                        guard try await w.take(text.count) == text else { return false }
                        most.change { $0 = max($0, threadCount()) }
                        try await Task.sleep(for: .milliseconds(50))
                    }
                    w.close()
                    return status == 200
                }
            }
            for try await ok in group { XCTAssertTrue(ok) }
        }
        XCTAssertEqual(site.callers.count, 200)
        XCTAssertLessThan(most.value, 100)
        print("MEASURE threads with 200 connections: \(most.value)")
    }

    // MARK: staying up

    func testItNoticesThatItStoppedAndComesBackOnItsPort() async throws {
        let up = await helper.answers()
        XCTAssertTrue(up)
        let port = helper.port, token = helper.token
        helper.stop()
        let down = await helper.answers()
        XCTAssertFalse(down)
        try helper.start()
        XCTAssertEqual(helper.port, port)
        XCTAssertEqual(helper.token, token)
        let again = await helper.answers()
        XCTAssertTrue(again)
    }

    /// Whoever has the old port now may have been given the old token.
    func testWhenItsPortIsTakenItMovesAndChangesItsToken() async throws {
        let port = helper.port, token = helper.token
        helper.stop()
        var taker: NWListener?
        for _ in 0..<40 where taker == nil {
            let p = NWParameters.tcp
            p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: NWEndpoint.Port(rawValue: UInt16(port))!)
            let l = try NWListener(using: p)
            let ready = expectation(description: "listening or not"), once = Once(), good = Shared(false)
            l.newConnectionHandler = { $0.cancel() }
            l.stateUpdateHandler = { s in
                if case .ready = s { once.run { good.change { $0 = true }; ready.fulfill() } }
                if case .failed = s { once.run { ready.fulfill() } }
                if case .waiting = s { once.run { ready.fulfill() } }
            }
            l.start(queue: .global())
            await fulfillment(of: [ready], timeout: 5)
            if good.value { taker = l } else { l.cancel(); try await Task.sleep(for: .milliseconds(100)) }
        }
        XCTAssertNotNil(taker)
        try helper.start()
        XCTAssertNotEqual(helper.port, port)
        XCTAssertNotEqual(helper.token, token)
        let up = await helper.answers()
        XCTAssertTrue(up)
        taker?.cancel()
    }
}

func threadCount() -> Int {
    var list: thread_act_array_t?, n: mach_msg_type_number_t = 0
    guard task_threads(mach_task_self_, &list, &n) == KERN_SUCCESS else { return 0 }
    vm_deallocate(mach_task_self_, vm_address_t(UInt(bitPattern: list)), vm_size_t(Int(n) * MemoryLayout<thread_t>.stride))
    return Int(n)
}
