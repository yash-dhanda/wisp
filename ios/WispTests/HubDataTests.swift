import CryptoKit
import Network
import UIKit
import WebKit
import XCTest
@testable import Wisp

/// The counter and the helper as the hub uses them: real pages, from a site and proxies on this machine. The site has
/// a name, because WebKit goes to 127.0.0.1 without any proxy; only a fake lookup or a stand-in proxy knows it.
@MainActor
final class HubDataTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var proxy: FakeProxy!
    private var site: LocalServer!
    private let paths = Shared<[String]>([])
    private let box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
    private let big = 300_000

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-data-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        proxy = try FakeProxy()
        site = try LocalServer { [paths, big] w in
            let head = try await w.head()
            let path = head.split(separator: " ").dropFirst().first.map(String.init) ?? ""
            paths.change { $0.append(path) }
            if path == "/ws" { return try await Self.socket(w, head) }
            var body = Data("<!doctype html><link rel=icon href='data:,'><title>Page \(path.dropFirst())</title><p>\(path)".utf8), kind = "text/html", extra = ""
            if path == "/big" { body = Data(count: big); kind = "image/png" }
            if path == "/file" { body = Data(count: big); kind = "application/octet-stream"; extra = "Content-Disposition: attachment; filename=\"counted.bin\"\r\n" }
            try await w.write(Data("HTTP/1.1 200 OK\r\nContent-Type: \(kind)\r\nCache-Control: no-store\r\n\(extra)Connection: close\r\nContent-Length: \(body.count)\r\n\r\n".utf8) + body, end: true)
            _ = try await w.all()
        }
    }

    /// A WebSocket that says "tick" twice a second for as long as it is open.
    private nonisolated static func socket(_ w: Wire, _ head: String) async throws {
        let key = head.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("sec-websocket-key:") }?.dropFirst(18).trimmingCharacters(in: .whitespaces) ?? ""
        let accept = Data(Insecure.SHA1.hash(data: Data((key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").utf8))).base64EncodedString()
        try await w.write("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: \(accept)\r\n\r\n")
        while true {
            try await w.write(Data([0x81, 4]) + Data("tick".utf8))
            try await Task.sleep(for: .milliseconds(500))
        }
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        hub.data.helper?.stop()
        LocalServer.stopAll()
        try? FileManager.default.removeItem(at: root)
    }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () async -> Bool) async throws {
        for _ in 0..<240 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what); the app says: \(hub.state.message ?? "nothing")", file: file, line: line)
    }

    private func url(_ path: String) -> String { "http://site.wisp-test:\(site.port)/\(path)" }

    private func spec(_ kind: ProxyKind = .http) -> ProxySpec { ProxySpec(kind: kind, host: "127.0.0.1", port: proxy.port, user: "u", pass: "pw") }

    private func page() throws -> WKWebView {
        hub.mount(into: box)
        return try XCTUnwrap(box.subviews.first as? WKWebView)
    }

    private func open(_ name: String, _ path: String, _ proxy: ProxySpec = ProxySpec()) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, url(path))
        XCTAssertNil(hub.setProxy(name, proxy))
        hub.open(name)
        try await loaded(path)
    }

    private func loaded(_ path: String, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await wait("the page /\(path)", file: file, line: line) {
            self.hub.mount(into: self.box)
            return (self.box.subviews.first as? WKWebView)?.title == "Page \(path)"
        }
    }

    private func reached() -> Int { paths.value.count }

    /// The store's proxies, which the helper is one of.
    private func ways(_ name: String) throws -> Int { try hub.dataStore(for: name).proxyConfigurations.count }

    // MARK: who goes through it

    func testNothingChangesUntilItIsAskedFor() async throws {
        XCTAssertFalse(hub.state.counting)
        try await open("work", "a", spec())
        try hub.profiles.create("home")
        hub.open("home")
        XCTAssertEqual(try ways("home"), 0)
        XCTAssertNil(hub.data.helper, "nobody needs it, so it is not there")
        XCTAssertEqual(hub.data.traffic.sessionAll(), 0)
    }

    func testCountingAnAwakeProfileThroughItsProxyAndBack() async throws {
        for kind in [ProxyKind.http, .socks5] {
            let name = kind.rawValue
            try await open(name, "one", spec(kind))
            XCTAssertEqual(hub.data.traffic.session(name), 0)
            hub.setCounting(true)
            XCTAssertTrue(hub.state.counting)
            try await loaded("one")
            hub.go(url("two"))
            try await loaded("two")
            let counted = hub.data.traffic.session(name)
            XCTAssertGreaterThan(counted, 100)
            XCTAssertEqual(hub.data.traffic.top(name).map(\.site), ["site.wisp-test"])
            hub.setCounting(false)
            hub.open(name)
            try await loaded("two")
            hub.go(url("three"))
            try await loaded("three")
            XCTAssertEqual(hub.data.traffic.session(name), counted, "it goes straight to its proxy again")
            hub.sleep(name, snapshot: false)
        }
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [], "never around the proxy")
    }

    func testTheSettingIsRemembered() async throws {
        hub.setCounting(true)
        XCTAssertTrue(Hub(profiles: Profiles(root: root), hostsText: "").state.counting)
        hub.setCounting(false)
        XCTAssertFalse(Hub(profiles: Profiles(root: root), hostsText: "").state.counting)
    }

    func testALookupIsForProfilesWithoutAProxy() async throws {
        let lookup = FakeLookup()
        hub.lookup = lookup
        try await open("work", "a", spec())
        XCTAssertEqual(lookup.asked, [], "its proxy looks names up")
        XCTAssertNil(hub.data.helper)
        try await open("home", "b")
        XCTAssertEqual(Set(lookup.asked), ["site.wisp-test"])
        XCTAssertEqual(hub.data.traffic.sessionAll(), 0, "counting is off")
    }

    /// The saved lookup is put in place while the hub is being made, when nobody is told of the change.
    func testTheFirstPageAfterAStartAlreadyUsesTheLookup() async throws {
        let lookup = FakeLookup()
        hub.lookup = lookup
        hub.data.callers.lookup = nil // as if it had never been told
        try await open("home", "first")
        XCTAssertEqual(Set(lookup.asked), ["site.wisp-test"])
    }

    func testAnotherLookupIsUsedAtOnceAndNoneMeansThePhone() async throws {
        let first = FakeLookup(), second = FakeLookup()
        hub.lookup = first
        try await open("home", "a")
        let was = first.asked.count
        hub.lookup = second
        try await wait("the page again") { self.paths.value.filter { $0 == "/a" }.count == 2 }
        XCTAssertFalse(second.asked.isEmpty)
        XCTAssertEqual(first.asked.count, was)
        hub.lookup = nil
        try await wait("the profile") { self.hub.state.live.contains("home") }
        XCTAssertEqual(try ways("home"), 0)
    }

    func testAProfileWhoseProxyIsLostIsRefusedByTheHelperToo() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        let id = try hub.profiles.storeID("work")
        hub.proxies.forgetPassword("work")
        if case .refuse = hub.data.callers.route(id) {} else { XCTFail("not refused") }
        if case .refuse = hub.data.callers.route(UUID()) {} else { XCTFail("a stranger was not refused") }
        let before = reached()
        hub.go(url("lost"))
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(reached(), before, "requests: \(paths.value)")
    }

    // MARK: what the user is told

    func testAFailingDnsServiceIsToldAndAnUnknownNameIsNot() async throws {
        let lookup = FakeLookup { host in
            if host == "down.wisp-test" { throw DnsFailure("The DNS service (X) did not answer.") }
            return host == "site.wisp-test" ? ["127.0.0.1"] : []
        }
        hub.lookup = lookup
        try await open("home", "a")
        hub.go("http://none.wisp-test/")
        try await wait("the lookup") { lookup.asked.contains("none.wisp-test") }
        try await wait("the end of loading") { !self.hub.state.loading.contains("home") }
        XCTAssertNil(hub.state.message)
        hub.go("http://down.wisp-test/")
        try await wait("the message") { self.hub.state.message != nil }
        XCTAssertEqual(hub.state.message, "home: the page did not load. The DNS service (X) did not answer.")
        hub.go(url("b"))
        try await loaded("b")
        XCTAssertNil(hub.state.message, "no longer news")
    }

    func testTheHelperSaysWhyAProxyFailed() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        var wrong = spec()
        wrong.pass = "nope"
        XCTAssertNil(hub.setProxy("work", wrong))
        try await wait("the message") { self.hub.state.message != nil }
        XCTAssertEqual(hub.state.message, "work: the page did not load through its proxy. wisp does not use the normal connection instead. The proxy wants a login, or did not accept this one (407).")
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [])
    }

    // MARK: what is counted

    func testPagesPicturesAndDownloadsAreCounted() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        _ = try await page().evaluateJavaScript("new Image().src = '/big'; 1")
        try await wait("the picture") { self.hub.data.traffic.session("work") > self.big }
        let before = hub.data.traffic.session("work")
        hub.go(url("file"))
        try await wait("the download") { self.hub.state.message?.contains("Downloaded counted") == true }
        XCTAssertGreaterThan(hub.data.traffic.session("work"), before + big)
        XCTAssertLessThan(hub.data.traffic.session("work"), before + big + 20_000)
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [])
        try? FileManager.default.removeItem(at: FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("counted.bin"))
        // The screens hear of it by themselves, a little later.
        try await wait("the screens") { self.hub.state.dataSession["work"] == self.hub.data.traffic.session("work") }
        XCTAssertEqual(hub.state.dataAll, hub.data.traffic.session("work"))
    }

    func testTheScreensAreNotToldAboutEveryPiece() async throws {
        hub.setCounting(true)
        var told = 0
        let watch = hub.$state.dropFirst().sink { _ in told += 1 }
        for i in 0..<200 {
            hub.data.traffic.add("work", "a.com", i + 1)
            try await Task.sleep(for: .milliseconds(20))
        }
        XCTAssertGreaterThan(told, 0)
        XCTAssertLessThanOrEqual(told, 3, "about every two seconds")
        watch.cancel()
    }

    func testARenamedProfileGoesOnBeingCounted() async throws {
        hub.setCounting(true)
        try await open("old", "a", spec())
        let used = hub.data.traffic.session("old")
        XCTAssertTrue(hub.rename("old", "new"))
        try await loaded("a")
        hub.go(url("b"))
        try await loaded("b")
        XCTAssertGreaterThan(hub.data.traffic.session("new"), used)
        XCTAssertEqual(hub.data.traffic.session("old"), 0)
    }

    func testTotalsOutliveARunARenameAndADeletedProfile() async throws {
        hub.setCounting(true)
        for n in ["a", "b"] { try hub.profiles.create(n) }
        hub.data.traffic.add("a", "x.com", 100)
        hub.data.traffic.add("b", "x.com", 10)
        XCTAssertTrue(hub.rename("a", "c"))
        XCTAssertEqual(hub.dataTotal("c"), 100)
        NotificationCenter.default.post(name: UIApplication.didEnterBackgroundNotification, object: nil)

        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        XCTAssertEqual(hub.dataTotal("c"), 100)
        XCTAssertEqual(hub.state.dataAll, 110)
        XCTAssertNil(hub.state.dataSession["c"], "nothing in this run yet")
        hub.data.traffic.add("c", "x.com", 5)
        XCTAssertEqual(hub.dataTotal("c"), 105)
        hub.delete("c")
        XCTAssertEqual(hub.state.dataAll, 115, "what it used was used")
        try hub.profiles.create("c")
        XCTAssertEqual(hub.dataTotal("c"), 0, "a new profile with an old name starts at nothing")
        hub.saveData()

        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        XCTAssertEqual(hub.state.dataAll, 115)
        XCTAssertEqual(hub.dataTotal("b"), 10)
    }

    func testSleepingSavesTheCount() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        hub.sleep("work", snapshot: false)
        let used = hub.data.traffic.session("work")
        XCTAssertGreaterThan(used, 0)
        XCTAssertGreaterThan(Hub(profiles: Profiles(root: root), hostsText: "").dataTotal("work"), 0)
    }

    // MARK: connections that stay

    func testAWebSocketStaysOpenAndEndsWhenTheWayChanges() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        let view = try page()
        _ = try await view.evaluateJavaScript("window.got = 0; const s = new WebSocket('ws://' + location.host + '/ws'); s.onmessage = () => got++; s.onclose = () => got = -1000; 1")
        try await Task.sleep(for: .seconds(3))
        let got = try await view.evaluateJavaScript("got") as? Int ?? 0
        XCTAssertGreaterThan(got, 4)
        // The helper ends it, whatever the page does.
        hub.data.helper?.cut(try hub.profiles.storeID("work"))
        try await Task.sleep(for: .seconds(1))
        let after = try await view.evaluateJavaScript("got") as? Int ?? 0
        XCTAssertLessThan(after, 0)
    }

    // MARK: coming back to the app

    func testAStoppedHelperIsStartedAgainWhenTheAppComesBack() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        let helper = try XCTUnwrap(hub.data.helper)
        helper.stop()
        let before = reached()
        hub.go(url("while-down"))
        try await wait("the message") { self.hub.state.message != nil }
        XCTAssertEqual(reached(), before, "while it is down nothing loads, and nothing goes direct")
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        try await wait("the helper") { await helper.answers() }
        hub.go(url("back"))
        try await loaded("back")
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [])
    }

    func testAwakeProfilesFollowTheHelperToANewPort() async throws {
        hub.setCounting(true)
        try await open("work", "a", spec())
        let helper = try XCTUnwrap(hub.data.helper)
        let port = helper.port
        helper.stop()
        let taken = Shared(0)
        let p = NWParameters.tcp
        p.requiredLocalEndpoint = .hostPort(host: "127.0.0.1", port: NWEndpoint.Port(rawValue: UInt16(port))!)
        let taker = try NWListener(using: p), ready = expectation(description: "the port is taken")
        taker.newConnectionHandler = { $0.cancel(); taken.change { $0 += 1 } }
        taker.stateUpdateHandler = { if case .ready = $0 { ready.fulfill() } }
        taker.start(queue: .global())
        await fulfillment(of: [ready], timeout: 5)
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        try await wait("the helper") { await helper.answers() }
        XCTAssertNotEqual(helper.port, port)
        hub.go(url("moved"))
        try await loaded("moved")
        XCTAssertGreaterThan(hub.data.traffic.session("work"), 0)
        XCTAssertEqual(Set(site.callers).subtracting(proxy.ports), [])
        taker.cancel()
    }
}
