import Network
import XCTest
@testable import Wisp

/// Android's DnsTest, and what is different here: many callers in tasks that can be cancelled.
final class DohTests: XCTestCase {
    private typealias Record = (type: UInt8, ttl: UInt32, data: [UInt8])

    /// What the stand-in service was asked, and the clock.
    private final class Log: @unchecked Sendable {
        private let lock = NSLock()
        private var names: [String] = []
        private var time = 0.0
        var asked: [String] { lock.withLock { names } }
        var now: Double { get { lock.withLock { time } } set { lock.withLock { time = newValue } } }
        func add(_ s: String) { lock.withLock { names.append(s) } }
    }

    private let log = Log()
    private let ok: [Record] = [(1, 60, [1, 2, 3, 4])]

    /// An answer to `q` with these records, the name written as a pointer to the question.
    private func answer(_ q: Data, _ code: UInt8 = 0, _ records: [Record] = []) -> Data {
        var out = Data([0, 0, 0x81, 0x80 | code, 0, 1, 0, UInt8(records.count), 0, 0, 0, 0]) + q.dropFirst(12)
        for r in records {
            out += [0xc0, 12, 0, r.type, 0, 1, UInt8(r.ttl >> 24), UInt8(r.ttl >> 16 & 255), UInt8(r.ttl >> 8 & 255), UInt8(r.ttl & 255), 0, UInt8(r.data.count)] + r.data
        }
        return out
    }

    private func nameIn(_ q: Data) -> (String, UInt8) {
        let b = [UInt8](q)
        var labels: [String] = [], i = 12
        while b[i] != 0 { labels.append(String(decoding: b[(i + 1)...(i + Int(b[i]))], as: UTF8.self)); i += Int(b[i]) + 1 }
        return (labels.joined(separator: "."), b[i + 2])
    }

    private func doh(_ service: @escaping (String, UInt8, Data) async throws -> Data) -> Doh {
        let log = log
        return Doh("https://1.1.1.1/dns-query", ask: { [self] q in
            let (n, t) = nameIn(q)
            log.add("\(n) \(t)")
            return try await service(n, t, q)
        }, now: { log.now })
    }

    private func ip(_ s: String) -> NWEndpoint.Host { s.contains(":") ? .ipv6(IPv6Address(s)!) : .ipv4(IPv4Address(s)!) }

    @discardableResult
    private func fails(_ d: Doh, _ host: String = "example.com", _ why: String = "", line: UInt = #line) async -> String {
        do {
            let got = try await d.addresses(of: host)
            XCTFail("found \(got) \(why)", line: line)
        } catch let e as DnsFailure { return e.message } catch { XCTFail("\(error) \(why)", line: line) }
        return ""
    }

    func testTheQuestionIsWrittenAsTheRfcShows() {
        // RFC 8484, 4.1.1: www.example.com, type A.
        XCTAssertEqual(dnsQuestion("www.example.com", 1)?.map { String(format: "%02x", $0) }.joined(),
                       "00000100000100000000000003777777076578616d706c6503636f6d0000010001")
        for bad in ["", "a..b", String(repeating: "x", count: 64) + ".com", Array(repeating: "abc", count: 80).joined(separator: ".")] {
            XCTAssertNil(dnsQuestion(bad, 1), bad)
        }
    }

    func testAddressesAreFoundThroughAliasesAndKeptAsLongAsTheySay() async throws {
        let d = doh { [self] _, _, q in answer(q, 0, [(5, 300, [1, 120, 0]), (1, 120, [93, 184, 215, 14]), (1, 500, [93, 184, 215, 15])]) }
        let got = try await d.addresses(of: "Example.com.")
        XCTAssertEqual(got, [ip("93.184.215.14"), ip("93.184.215.15")])
        log.now += 119
        _ = try await d.addresses(of: "example.com")
        XCTAssertEqual(log.asked, ["example.com 1"], "answered from memory")
        log.now += 2
        _ = try await d.addresses(of: "example.com")
        XCTAssertEqual(log.asked.count, 2, "asked again once it ran out")
    }

    func testAnAnswerIsKeptForAMinuteAtLeastAndAnHourAtMost() async throws {
        for (ttl, kept) in [(UInt32(0), 60.0), (5, 60), (UInt32.max, 3600)] {
            let before = log.asked.count
            let d = doh { [self] _, _, q in answer(q, 0, [(1, ttl, [1, 2, 3, 4])]) }
            _ = try await d.addresses(of: "example.com")
            log.now += kept - 1
            _ = try await d.addresses(of: "example.com")
            XCTAssertEqual(log.asked.count, before + 1, "\(ttl)")
            log.now += 2
            _ = try await d.addresses(of: "example.com")
            XCTAssertEqual(log.asked.count, before + 2, "\(ttl)")
        }
    }

    func testIPv6IsOnlyAskedForWhenThereIsNoIPv4() async throws {
        let six: [UInt8] = [0x20, 1] + Array(repeating: 0, count: 13) + [9]
        let d = doh { [self] _, t, q in t == 28 ? answer(q, 0, [(28, 60, six)]) : answer(q) }
        let got = try await d.addresses(of: "six.example.com")
        XCTAssertEqual(got, [ip("2001::9")])
        XCTAssertEqual(log.asked, ["six.example.com 1", "six.example.com 28"])
    }

    func testAnUnknownOrBlockedNameHasNoAddressAndNeverMeansThisPhone() async throws {
        let blocked: [String: [UInt8]] = [
            "zero.example.com": [0, 0, 0, 0], "loop.example.com": [127, 0, 0, 1], "loop9.example.com": [127, 9, 9, 9],
            "zero6.example.com": Array(repeating: 0, count: 16), "loop6.example.com": Array(repeating: 0, count: 15) + [1],
            "mapped.example.com": Array(repeating: 0, count: 10) + [255, 255, 127, 0, 0, 1],
        ]
        let d = doh { [self] n, t, q in
            guard let data = blocked[n] else { return answer(q, 3) }
            return t == (data.count == 4 ? 1 : 28) ? answer(q, 0, [(t, 3600, data)]) : answer(q)
        }
        for n in ["none.example.com"] + blocked.keys {
            let got = try await d.addresses(of: n)
            XCTAssertEqual(got, [], n)
        }
        XCTAssertTrue(log.asked.contains("loop6.example.com 28"))
        let before = log.asked.count
        log.now += 29
        _ = try await d.addresses(of: "zero.example.com")
        XCTAssertEqual(log.asked.count, before, "that is remembered for a moment too")
        log.now += 2
        _ = try await d.addresses(of: "zero.example.com")
        XCTAssertEqual(log.asked.count, before + 1, "but only for a moment")
    }

    func testAServiceThatFailsIsSaidSoAndNothingElseIsAsked() async throws {
        let broken = Log() // its clock says whether the service is broken
        let d = doh { [self] _, _, q in if broken.now == 0 { throw URLError(.timedOut) }; return answer(q, 0, ok) }
        let said = await fails(d)
        XCTAssertTrue(said.contains("Cloudflare"), said)
        let checked = await d.check()
        XCTAssertTrue(checked?.contains("did not answer") == true, "\(checked ?? "nil")")
        broken.now = 1
        let got = try await d.addresses(of: "example.com")
        XCTAssertEqual(got, [ip("1.2.3.4")], "a failure is not remembered")
        let fine = await d.check()
        XCTAssertNil(fine)
        await fails(doh { [self] _, _, q in answer(q, 2) }, "example.com", "a server error is not an unknown name")
        let unknown = await doh { [self] _, _, q in answer(q, 3) }.check()
        XCTAssertTrue(unknown?.contains("does not know") == true, "\(unknown ?? "nil")")
    }

    func testAnswersThatMakeNoSenseOrAreCutShortFail() async throws {
        for junk in [Data(), Data(count: 5), Data(count: 12), Data("HTTP/1.1 200 OK and more text".utf8)] {
            await fails(doh { _, _, _ in junk }, "example.com", "\(junk.count) bytes")
        }
        let q = try XCTUnwrap(dnsQuestion("example.com", 1))
        let whole = answer(q, 0, [(5, 9, [0xc0, 12]), (1, 60, [1, 2, 3, 4])])
        XCTAssertEqual(try dnsAnswer(whole, 1).at, [ip("1.2.3.4")])
        for n in 0..<whole.count { await fails(doh { _, _, _ in whole.prefix(n) }, "example.com", "cut at \(n)") }
        let nothing = answer(q)
        for n in 0..<nothing.count { XCTAssertThrowsError(try dnsAnswer(nothing.prefix(n), 1), "an empty answer cut at \(n)") }
        // a slice that does not start at 0 is read the same way
        XCTAssertEqual(try dnsAnswer((Data([9, 9, 9]) + whole).dropFirst(3), 1).at, [ip("1.2.3.4")])
        // names that point at themselves, past the end, or are of a kind that does not exist
        for name in [[0xc0, 29], [0xc0, 0xff], [0xff, 0xff], [0xc0], [0x80, 1, 0], [63]] as [[UInt8]] {
            _ = try? dnsAnswer(Data([0, 0, 0x81, 0x80, 0, 0, 0, 1, 0, 0, 0, 0]) + name, 1)
        }
    }

    func testNoAnswerWhateverItSaysCrashes() async throws {
        var dice = SystemRandomNumberGenerator()
        let q = try XCTUnwrap(dnsQuestion("example.com", 1))
        let whole = answer(q, 0, [(5, 9, [0xc0, 12]), (1, 60, [1, 2, 3, 4]), (28, 60, Array(repeating: 7, count: 16))])
        func byte() -> UInt8 { UInt8.random(in: 0...255, using: &dice) }
        var read = 0, refused = 0
        for n in 0..<9_000 {
            var message: Data
            switch n % 3 {
            case 0: message = Data((0..<Int.random(in: 0...300, using: &dice)).map { _ in byte() })
            case 1: // a head that is let through, then anything
                message = Data([0, 0, 0x81, 0x80, 0, byte() % 3, byte() % 2, byte(), byte() % 2, byte(), 0, byte()])
                message += (0..<Int.random(in: 0...600, using: &dice)).map { _ in Bool.random(using: &dice) ? 0xc0 : byte() }
            default: // a good one with a few bytes changed, and cut
                message = whole
                for _ in 0..<Int.random(in: 1...6, using: &dice) { message[Int.random(in: 0..<message.count, using: &dice)] = byte() }
                message = message.prefix(Int.random(in: 0...message.count, using: &dice))
            }
            for type in [typeA, typeAAAA] {
                do { _ = try dnsAnswer(message, type); read += 1 } catch { XCTAssertTrue(error is DnsFailure, "\(error)"); refused += 1 }
            }
        }
        XCTAssertGreaterThan(read, 0)
        XCTAssertGreaterThan(refused, 0)
    }

    func testManyPagesAskingAtOnceAskOnce() async throws {
        let d = doh { [self] _, _, q in try await Task.sleep(for: .milliseconds(200)); return answer(q, 0, ok) }
        let got = try await withThrowingTaskGroup(of: [NWEndpoint.Host].self) { group in
            for _ in 0..<200 { group.addTask { try await d.addresses(of: "example.com") } }
            return try await group.reduce(into: []) { $0.append($1) }
        }
        XCTAssertEqual(got, Array(repeating: [ip("1.2.3.4")], count: 200))
        XCTAssertEqual(log.asked, ["example.com 1"])
    }

    func testManyNamesFromManyTasksAreEachAskedOnce() async throws {
        let d = doh { [self] _, _, q in answer(q, 0, ok) }
        try await withThrowingTaskGroup(of: Void.self) { group in
            for n in 0..<4_000 { group.addTask { _ = try await d.addresses(of: "n\(n % 500).example.com") } }
            try await group.waitForAll()
        }
        XCTAssertEqual(log.asked.count, 500)
    }

    func testOneCallerGivingUpDoesNotFailTheOthers() async throws {
        let d = doh { [self] _, _, q in try await Task.sleep(for: .milliseconds(300)); return answer(q, 0, ok) }
        let first = Task { try await d.addresses(of: "example.com") }
        try await Task.sleep(for: .milliseconds(50))
        let others = (0..<10).map { _ in Task { try await d.addresses(of: "example.com") } }
        try await Task.sleep(for: .milliseconds(50))
        first.cancel()
        for t in others {
            let got = try await t.value
            XCTAssertEqual(got, [ip("1.2.3.4")])
        }
        XCTAssertEqual(log.asked, ["example.com 1"], "the question was not asked again")
    }

    func testAFailureReachesEveryoneWaitingAndTheNextOneAsksAgain() async throws {
        let d = doh { _, _, _ in try await Task.sleep(for: .milliseconds(100)); throw URLError(.networkConnectionLost) }
        await withTaskGroup(of: Bool.self) { group in
            for _ in 0..<20 { group.addTask { do { _ = try await d.addresses(of: "example.com"); return false } catch { return error is DnsFailure } } }
            for await failed in group { XCTAssertTrue(failed) }
        }
        XCTAssertEqual(log.asked.count, 1)
        await fails(d)
        XCTAssertEqual(log.asked.count, 2)
    }

    func testWhatIsRememberedHasALimit() async throws {
        let d = doh { [self] _, _, q in answer(q, 0, ok) }
        for n in 0...2_000 { _ = try await d.addresses(of: "n\(n).example.com") }
        _ = try await d.addresses(of: "n2000.example.com")
        XCTAssertEqual(log.asked.count, 2_001, "the latest is still known")
        _ = try await d.addresses(of: "n0.example.com")
        XCTAssertEqual(log.asked.count, 2_002, "the first was let go")
    }

    func testNumbersAndNamesOfTheOwnNetworkAreNotSentAnywhere() async throws {
        let d = doh { _, _, _ in throw URLError(.timedOut) }
        for (host, want) in [("10.0.0.1", ip("10.0.0.1")), ("::1", ip("::1")), ("2001:DB8::1", ip("2001:db8::1"))] {
            let got = try await d.addresses(of: host)
            XCTAssertEqual(got, [want], host)
        }
        // only the network the phone is on knows these, so the system finds them
        for host in ["router", "Printer.local", "nas.home.arpa.", "localhost"] {
            let got = try await d.addresses(of: host)
            XCTAssertEqual(got, [.name(host.lowercased().trimmingCharacters(in: ["."]), nil)], host)
        }
        // neither a number nor a name: never handed to the system, which would ask its DNS
        for host in ["999.1.1.1", "::zz", "", ".", "a..example.com", String(repeating: "x", count: 64), String(repeating: "x", count: 64) + ".com"] {
            let got = try await d.addresses(of: host)
            XCTAssertEqual(got, [], host)
        }
        XCTAssertEqual(log.asked, [])
    }

    func testAnAddressIsTidiedOrRefused() {
        for (typed, url) in [(" dns.example.com ", "https://dns.example.com/dns-query"), ("1.1.1.1", "https://1.1.1.1/dns-query"),
                             ("https://DNS.nextdns.io/abc123{?dns}", "https://dns.nextdns.io/abc123"),
                             ("https://dns.example.com:8443/q", "https://dns.example.com:8443/q"), ("HTTPS://dns.example.com:443", "https://dns.example.com/dns-query"),
                             ("https://[2606:4700:4700::1111]/dns-query", "https://[2606:4700:4700::1111]/dns-query")] {
            XCTAssertEqual(dnsUrl(typed), url, typed)
        }
        for bad in ["", "http://dns.example.com/", "ftp://x.com", "https://", "https://u:p@x.com/", "https://x.com/q?a=1", "a b.com", "https://x.com/#a",
                    "https://x.com:99999/", "https://x.com:0/", "https://x.com/a b", "https://x.com/?", "https://ex%61mple.com/"] { XCTAssertNil(dnsUrl(bad), bad) }
        XCTAssertEqual(dnsServices.map(\.name), ["Cloudflare", "AdGuard", "Google"])
        for s in dnsServices { XCTAssertEqual(dnsUrl(s.url), s.url) }
        XCTAssertEqual(dnsLabel("https://94.140.14.14/dns-query"), "AdGuard")
        XCTAssertEqual(dnsLabel("https://dns.example.com/q"), "dns.example.com")
        XCTAssertEqual(dnsLabel(nil), "The phone's own")
    }

    // MARK: the question as it is sent

    func testTheQuestionGoesOutAsAPlainGetThatTellsNothingElse() async throws {
        let reply = Data([1, 2, 3])
        let server = try RawServer { _ in RawServer.http("200 OK", "Set-Cookie: id=1; Path=/\r\nCache-Control: max-age=600\r\n", reply) }
        let client = DohClient(server.base + "dns-query")
        let q = try XCTUnwrap(dnsQuestion("www.example.com", 1))
        for _ in 0..<2 {
            let got = try await client.ask(q)
            XCTAssertEqual(got, reply)
        }
        XCTAssertEqual(server.heads.count, 2, "nothing comes from a cache")
        for head in server.heads {
            XCTAssertTrue(head.hasPrefix("GET /dns-query?dns=AAABAAABAAAAAAAAA3d3dwdleGFtcGxlA2NvbQAAAQAB HTTP/1.1"), head) // RFC 8484, 4.1.1
            let low = head.lowercased()
            XCTAssertTrue(low.contains("accept: application/dns-message"), head)
            XCTAssertTrue(low.contains("user-agent: wisp\r\n"), head)
            XCTAssertFalse(low.contains("cookie"), head)
            XCTAssertFalse(low.contains("en-us"), "the phone's language: \(head)")
        }
    }

    func testRedirectsErrorsAndEndlessAnswersFail() async throws {
        let elsewhere = try RawServer { _ in RawServer.http("200 OK", "", Data([1])) }
        let server = try RawServer { path in
            if path.hasPrefix("/moved") { return RawServer.http("302 Found", "Location: \(elsewhere.base)x\r\n", Data()) }
            if path.hasPrefix("/busy") { return RawServer.http("503 Busy", "", Data([1])) }
            return RawServer.http("200 OK", "", Data(count: path.hasPrefix("/full") ? 65_535 : 65_536))
        }
        for path in ["moved", "busy", "toolong"] {
            do { _ = try await DohClient(server.base + path).ask(Data([1])); XCTFail(path) } catch {}
        }
        XCTAssertEqual(elsewhere.heads, [])
        let full = try await DohClient(server.base + "full").ask(Data([1]))
        XCTAssertEqual(full.count, 65_535)
    }

    func testAServiceThatSaysNothingIsGivenUpOnAfterFiveSeconds() async throws {
        let server = try RawServer { _ in nil }
        let start = Date()
        await fails(Doh(server.base + "dns-query"))
        XCTAssertEqual(Date().timeIntervalSince(start), 5, accuracy: 2)
    }

    /// Asks the real services: TEST_RUNNER_WISP_LIVE_DNS=1 xcodebuild test …
    func testTheRealServicesAnswer() async throws {
        try XCTSkipIf(ProcessInfo.processInfo.environment["WISP_LIVE_DNS"] == nil, "asks the internet: set WISP_LIVE_DNS")
        for s in dnsServices {
            let d = Doh(s.url)
            let start = Date()
            let got = try await d.addresses(of: "example.com")
            XCTAssertFalse(got.isEmpty, s.name)
            print("LIVEDNS \(s.name): \(got) in \(Int(Date().timeIntervalSince(start) * 1000)) ms")
        }
    }
}

/// Answers each request on this device with the bytes it is told, or with nothing at all.
private final class RawServer {
    private let listener: NWListener
    private let lock = NSLock()
    private var got: [String] = []
    private var open: [NWConnection] = []
    var heads: [String] { lock.withLock { got } }
    var base: String { "http://127.0.0.1:\(listener.port!.rawValue)/" }

    static func http(_ status: String, _ headers: String, _ body: Data) -> Data {
        Data("HTTP/1.1 \(status)\r\n\(headers)Content-Length: \(body.count)\r\nConnection: close\r\n\r\n".utf8) + body
    }

    init(_ reply: @escaping (_ path: String) -> Data?) throws {
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { [weak self] c in
            self?.lock.withLock { self?.open.append(c) }
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                guard let data else { return c.cancel() }
                let head = String(decoding: data, as: UTF8.self)
                self?.lock.withLock { self?.got.append(head) }
                guard let out = reply(head.split(separator: " ").dropFirst().first.map(String.init) ?? "/") else { return }
                c.send(content: out, completion: .contentProcessed { _ in c.cancel() })
            }
        }
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
    }

    deinit {
        listener.cancel()
        open.forEach { $0.cancel() }
    }
}
