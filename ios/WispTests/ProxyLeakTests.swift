import UIKit
import WebKit
import XCTest
@testable import Wisp

/// Real pages in real WebKit views against `ios/leaktest/server.py`. Run them with `ios/leaktest/run.sh`;
/// without it they are skipped. A connection is a leak when the target site got it from anywhere but the proxy.
@MainActor
class ProxyLeakTests: XCTestCase {
    /// Whether every page goes through wisp's helper on its way: see ProxyLeakHelperTests.
    var counting: Bool { false }

    fileprivate struct Seen: Decodable {
        struct Connection: Decodable { var ip: String; var port: Int; var control: Bool; var agent: String }
        struct Request: Decodable { var path: String; var port: Int; var agent: String }
        struct Dial: Decodable { var kind: String; var host: String; var port: Int }
        var connections: [Connection]
        var requests: [Request]
        /// The ports the proxies opened to the site, each with the kind of proxy.
        var upstream: [String: String]
        var proxy: [Dial]
        var udp: Int
        var quic: Int
        var dns: [String]

        /// Ports the site heard from that are not the proxy's: new connections, and requests on ones kept open.
        /// Not counted: the device asking itself (loopback and its own network address), which leaves no one a trace.
        var direct: [String] {
            let through = Set(upstream.keys.compactMap { Int($0) })
            let control = Set(connections.filter(\.control).map(\.port))
            let onDevice = Set(requests.filter { ["/loopback", "/ownaddr", "/sw.html", "/sw.js"].contains($0.path) }.map(\.port))
            let heard = Set(connections.map(\.port) + requests.map(\.port)).subtracting(control).subtracting(through).subtracting(onDevice)
            return heard.sorted().map { port in
                let paths = requests.filter { $0.port == port }.map(\.path)
                return "\(port) \(paths.isEmpty ? "(no request)" : paths.prefix(4).joined(separator: " "))"
            }
        }
        /// Which proxy carried each request: "socks5", "http", or "none".
        var carriers: Set<String> { Set(requests.map { upstream[String($0.port)] ?? "none" }) }
        var asked: [String] { Set(proxy.map { "\($0.kind) \($0.host)" }).sorted() }
        var paths: Set<String> { Set(requests.map { String($0.path.prefix(while: { $0 != "?" })) }) }
        var report: String { requests.first { $0.path.hasPrefix("/report") }?.path ?? "no report" }
    }

    private var site = ""
    private var run = 0
    private var root: URL!
    fileprivate var hub: Hub!
    private var box: UIView!

    private let socks = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 8933, user: "wisp", pass: "s3cret")
    private let http = ProxySpec(kind: .http, host: "127.0.0.1", port: 8932, user: "wisp", pass: "s3cret")

    /// Everything a page loads that must still arrive through a working proxy.
    private let expected: Set<String> = ["/probe", "/img", "/img-name", "/fetch", "/redirected", "/beacon", "/xhr", "/frame", "/ws", "/report"]

    override func setUp() async throws {
        guard let name = ProcessInfo.processInfo.environment["WISP_LEAK_SITE"] else { throw XCTSkip("run ios/leaktest/run.sh") }
        site = name
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-leak-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        hub.setCounting(counting)
        box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        try XCTUnwrap(window).addSubview(box)
        _ = try await fetch("/_proxy_start")
        _ = try await fetch("/_reset")
    }

    override func tearDown() async throws {
        guard hub != nil else { return }
        for n in hub.profiles.names() { hub.delete(n) }
        box.removeFromSuperview()
        try? FileManager.default.removeItem(at: root)
        try await wait(1)
    }

    // MARK: helpers

    fileprivate func wait(_ seconds: Double) async throws { try await Task.sleep(for: .seconds(seconds)) }

    fileprivate func fetch(_ path: String) async throws -> Seen {
        let (data, _) = try await URLSession(configuration: .ephemeral).data(from: URL(string: "http://127.0.0.1:8931\(path)")!)
        return try JSONDecoder().decode(Seen.self, from: data)
    }

    fileprivate func url(_ path: String) -> String { "http://\(site):8931\(path)" }

    fileprivate func open(_ name: String, _ proxy: ProxySpec, at address: String) throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, address)
        XCTAssertNil(hub.setProxy(name, proxy))
        hub.open(name)
        hub.mount(into: box)
    }

    fileprivate func probe(_ proxy: ProxySpec) async throws -> Seen {
        run = Int.random(in: 1...999_999)
        try open("p", proxy, at: url("/probe?run=\(run)"))
        try await wait(4)
        // A script run by the app counts as the user's tap, so media may start.
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        _ = try? await view.evaluateJavaScript("document.querySelectorAll('video,audio').forEach(m=>{m.load();const p=m.play();if(p)p.catch(()=>{})});0")
        try await wait(7)
        let seen = try await fetch("/_log")
        print("LEAKTEST media=\(seen.requests.filter { $0.path.hasSuffix(".mp4") || $0.path.hasSuffix(".mp3") || $0.path.contains("m3u8") || $0.path.hasSuffix(".ts") }.map { "\($0.path) via \(seen.upstream[String($0.port)] ?? "DIRECT") \($0.agent.prefix(30))" })")
        return seen
    }

    /// mDNS can retry lookups from another window or app. Count this page's names.
    fileprivate func probeDNS(_ seen: Seen) -> [String] {
        Set(seen.dns.filter { $0.hasSuffix("-\(run)") }).sorted()
    }

    // MARK: tests

    /// The detectors work: without a proxy the same page is seen going direct, by TCP and by UDP.
    func testWithoutAProxyTheDetectorsSeeDirectTraffic() async throws {
        let seen = try await probe(ProxySpec())
        XCTAssertFalse(seen.direct.isEmpty)
        XCTAssertGreaterThan(seen.udp, 0, "WebRTC asked the STUN server: \(seen.report)")
        XCTAssertFalse(probeDNS(seen).isEmpty, "a name the page asked for is heard on multicast DNS")
        print("LEAKTEST control dns=\(Set(seen.dns).sorted()) direct=\(seen.direct.count) udp=\(seen.udp) report=\(seen.report)")
        XCTAssertTrue(seen.paths.contains("/video.mp4"), "\(seen.paths)")
    }

    func testSocks5ProfileNeverGoesDirect() async throws { try await assertSealed(socks) }

    func testHTTPProfileNeverGoesDirect() async throws { try await assertSealed(http) }

    private func assertSealed(_ proxy: ProxySpec) async throws {
        let seen = try await probe(proxy)
        XCTAssertEqual(seen.direct, [], "reached the site around the proxy; the proxy was asked for \(seen.asked)")
        XCTAssertEqual(seen.udp, 0, "UDP left around the proxy: \(seen.report)")
        XCTAssertEqual(probeDNS(seen), [], "looked up outside the proxy")
        XCTAssertEqual(expected.subtracting(seen.paths), [], "the page did not run through the proxy")
        print("LEAKTEST \(proxy.kind.rawValue) paths=\(seen.paths.sorted()) report=\(seen.report)")
        print("LEAKTEST \(proxy.kind.rawValue) asked=\(seen.asked) direct=\(seen.direct.count)")
    }

    /// A secure site can ask a browser to come back over HTTP/3, which is UDP. Needs `ios/leaktest/http3.sh`.
    func testNoHTTP3GoesAroundTheProxy() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["WISP_LEAK_TLS"] != nil, "run ios/leaktest/http3.sh")
        for (name, proxy) in [("direct", ProxySpec()), ("proxied", socks)] {
            try open(name, proxy, at: "https://\(site):8935/secure")
            try await wait(12)
            hub.reload()
            try await wait(8)
            let seen = try await fetch("/_reset")
            let ticks = seen.requests.filter { $0.path.hasPrefix("/secure-tick") }.count
            print("LEAKTEST http3 \(name): \(ticks) requests over TLS, \(seen.quic) UDP packets")
            XCTAssertGreaterThan(ticks, 0, "\(name): the secure page loaded")
            if proxy.kind == .none && counting {
                XCTAssertEqual(seen.quic, 0, "HTTP/3 went around the helper, so it was not counted")
            } else if proxy.kind == .none {
                XCTAssertGreaterThan(seen.quic, 0, "without a proxy the browser takes up the offer of HTTP/3, or this test shows nothing")
            } else {
                XCTAssertEqual(seen.quic, 0, "HTTP/3 went around the proxy")
                XCTAssertEqual(seen.direct, [])
            }
            hub.delete(name)
            try await wait(2)
        }
    }

    func testADeadOrWrongProxyReachesNothing() async throws {
        var dead = socks
        dead.port = 8999
        var wrong = socks
        wrong.pass = "nope"
        var wrongHttp = http
        wrongHttp.pass = "nope"
        for (name, proxy) in [("dead", dead), ("wrong", wrong), ("wronghttp", wrongHttp)] {
            try open(name, proxy, at: url("/probe"))
            try await wait(5)
            let seen = try await fetch("/_reset")
            XCTAssertEqual(seen.requests.map(\.path), [], name)
            XCTAssertEqual(seen.direct, [], name)
            XCTAssertEqual(seen.udp, 0, name)
        }
        XCTAssertTrue(hub.state.message?.contains("proxy") == true, "the user is told: \(hub.state.message ?? "nothing")")
    }

    func testGivingAnOpenProfileAProxyLeavesNothingDirect() async throws {
        try open("p", ProxySpec(), at: url("/tick.html"))
        try await wait(3)
        XCTAssertNil(hub.setProxy("p", socks))
        try await wait(2)
        hub.mount(into: box)
        _ = try await fetch("/_reset") // from here on, everything must come through the proxy
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/tick"), "\(seen.paths)")
    }

    func testAProxyGivenToAJustClosedProfileLeavesNothingDirect() async throws {
        try open("p", ProxySpec(), at: url("/tick.html"))
        try await wait(3)
        hub.sleep("p", snapshot: false)
        XCTAssertNil(hub.setProxy("p", socks))
        hub.open("p") // at once: it may refuse, but it must not reuse what was open
        try await wait(2)
        hub.open("p")
        hub.mount(into: box)
        try await wait(1)
        _ = try await fetch("/_reset")
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/tick"), "\(seen.paths)")
    }

    func testAProxyThatCannotBeSavedLeavesNothingDirect() async throws {
        try open("p", ProxySpec(), at: url("/tick.html"))
        try await wait(3)
        let json = hub.profiles.root.appendingPathComponent("p/proxy.json/in-the-way")
        try FileManager.default.createDirectory(at: json, withIntermediateDirectories: true)
        XCTAssertNotNil(hub.setProxy("p", socks))
        try await wait(2)
        _ = try await fetch("/_reset")
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
    }

    func testChangingTheProxyUsesOnlyTheNewOne() async throws {
        try open("p", http, at: url("/tick.html"))
        try await wait(3)
        XCTAssertNil(hub.setProxy("p", socks))
        try await wait(2)
        hub.mount(into: box)
        try await wait(1)
        _ = try await fetch("/_reset")
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.carriers, ["socks5"])
    }

    /// The page was loaded direct first, so there are connections and a data store that know the site that way.
    func testAProxySetAfterAPageWentDirectTakesAllOfIt() async throws {
        for (name, proxy, carrier) in [("awake-socks", socks, "socks5"), ("awake-http", http, "http"), ("asleep-socks", socks, "socks5"), ("asleep-http", http, "http")] {
            _ = try await fetch("/_reset")
            try open(name, ProxySpec(), at: url("/tick.html"))
            try await wait(3)
            let before = try await fetch("/_log")
            XCTAssertFalse(before.direct.isEmpty, "\(name): it should have gone direct first")
            if name.hasPrefix("asleep") { hub.sleep(name) }
            XCTAssertNil(hub.setProxy(name, proxy))
            try await wait(2)
            if name.hasPrefix("asleep") { hub.open(name) }
            hub.mount(into: box)
            try await wait(1)
            _ = try await fetch("/_reset")
            hub.go(url("/frame"))
            try await wait(5)
            let seen = try await fetch("/_log")
            XCTAssertEqual(seen.direct, [], name)
            XCTAssertEqual(seen.carriers, [carrier], name)
            hub.sleep(name)
            try await wait(1)
        }
    }

    func testADownloadRunningWhenAProxyIsAddedStops() async throws {
        try open("p", ProxySpec(), at: url("/frame"))
        try await wait(3)
        hub.go(url("/slow"))
        try await wait(3)
        XCTAssertNil(hub.setProxy("p", socks))
        try await wait(2)
        _ = try await fetch("/_reset")
        try await wait(3)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        try? FileManager.default.removeItem(at: docs.appendingPathComponent("slow.bin"))
    }

    /// iOS can kill the process that does WebKit's networking. The one that replaces it must have the proxy.
    func testTheProxyOutlivesTheNetworkProcess() async throws {
        try open("p", socks, at: url("/tick.html"))
        try await wait(3)
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        let store = view.configuration.websiteDataStore
        let kill = NSSelectorFromString("_terminateNetworkProcess")
        try XCTSkipUnless(store.responds(to: kill), "no way to stop the network process here")
        _ = try await fetch("/_reset")
        store.perform(kill)
        try await wait(3)
        hub.reload()
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/tick"), "\(seen.paths)")
    }

    func testATappedLinkToAnotherSiteGoesThroughTheProxy() async throws {
        try open("p", socks, at: url("/frame"))
        try await wait(3)
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        _ = try await view.evaluateJavaScript("const a=document.createElement('a');a.href='http://name.wisp-test:8931/linked';document.body.append(a);a.click();0")
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/linked"), "\(seen.paths)")
        XCTAssertEqual(view.url?.host(), "name.wisp-test")
    }

    func testClosedAndDeletedProfilesLeaveNothingDirect() async throws {
        try open("p", socks, at: url("/tick.html"))
        try await wait(3)
        hub.sleep("p", snapshot: false)
        try await wait(2)
        hub.open("p")
        hub.mount(into: box)
        try await wait(3)
        hub.delete("p")
        try await wait(4)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/tick"), "\(seen.paths)")
    }

    func testMidPageProxyFailureDoesNotReachTheSite() async throws {
        try open("p", socks, at: url("/tick.html"))
        try await wait(3)
        let before = try await fetch("/_log")
        XCTAssertTrue(before.paths.contains("/tick"))
        XCTAssertEqual(before.direct, [])
        _ = try await fetch("/_proxy_stop")
        try await wait(1)
        _ = try await fetch("/_reset")
        try await wait(2)
        hub.reload()
        try await wait(2)
        let after = try await fetch("/_log")
        XCTAssertEqual(after.direct, [])
        XCTAssertTrue(after.paths.isEmpty)
    }

    func testServiceWorkerUsesTheSavedProxyWhenAvailable() async throws {
        try open("p", socks, at: "http://127.0.0.1:8931/sw.html")
        try await wait(2)
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        let available = try await view.evaluateJavaScript("'serviceWorker' in navigator") as? Bool
        try XCTSkipUnless(available == true, "this WebKit configuration does not expose service workers")
        let code = """
            await navigator.serviceWorker.register('/sw.js');
            const active = await Promise.race([navigator.serviceWorker.ready, new Promise(r => setTimeout(() => r(null), 3000))]);
            if (!active) return false;
            active.active.postMessage(1);
            return true;
            """
        let started = try await view.callAsyncJavaScript(code, arguments: [:], in: nil, contentWorld: .page) as? Bool
        XCTAssertEqual(started, true)
        try await wait(3)
        let seen = try await fetch("/_log")
        XCTAssertTrue(seen.paths.contains("/sw-fetch"))
        XCTAssertEqual(seen.direct, [])
    }

    func testRestoreStartsWithTheSavedProxy() async throws {
        try open("p", socks, at: url("/tick.html"))
        try await wait(3)
        hub.closeAll()
        hub.profiles.saveAwake(["p"])
        try await wait(2)
        _ = try await fetch("/_reset")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        hub.setCounting(counting)
        hub.restore()
        hub.mount(into: box)
        try await wait(4)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertTrue(seen.paths.contains("/tick"))
    }

    func testADownloadGoesThroughTheProxy() async throws {
        try open("p", socks, at: url("/frame"))
        try await wait(3)
        hub.go(url("/file"))
        try await wait(5)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        print("LEAKTEST download asked=\(seen.asked)")
        XCTAssertTrue(seen.paths.contains("/file"), "\(seen.paths)")
        let docs = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        try? FileManager.default.removeItem(at: docs.appendingPathComponent("leak.bin"))
    }
}

/// The same again with "Count data" on: page, wisp's helper, proxy. And what the helper alone is there for.
@MainActor
final class ProxyLeakHelperTests: ProxyLeakTests {
    override var counting: Bool { true }

    override func tearDown() async throws {
        if let hub, hub.data.helper != nil { print("LEAKTEST counted \(hub.data.traffic.sessionAll()) bytes") }
        try await super.tearDown()
        hub?.data.helper?.stop()
    }

    func testEverythingAProxiedPageMovesIsCounted() async throws {
        _ = try await probe(ProxySpec(kind: .socks5, host: "127.0.0.1", port: 8933, user: "wisp", pass: "s3cret"))
        XCTAssertGreaterThan(hub.data.traffic.session("p"), 20_000)
        XCTAssertTrue(hub.data.traffic.top("p").contains { $0.site == "name.wisp-test" || $0.site == "wisp-test" }, "\(hub.data.traffic.top("p"))")
    }

    /// A lookup of wisp's own for a profile without a proxy: the phone never asks for a site's name, not even for a
    /// dns-prefetch hint. Only `.local` names can be heard being asked for here.
    func testWithALookupThePhoneIsNeverAsked() async throws {
        for counted in [false, true] {
            hub.setCounting(counted)
            let lookup = FakeLookup { $0.hasPrefix("wisp-ios-dns-") ? [] : ["127.0.0.1"] }
            hub.lookup = lookup
            let seen = try await probe(ProxySpec())
            XCTAssertEqual(Set(seen.dns).sorted(), [], "asked the phone, counting \(counted)")
            XCTAssertTrue(seen.paths.isSuperset(of: ["/probe", "/img", "/img-name", "/fetch", "/ws", "/report"]), "\(seen.paths)")
            XCTAssertTrue(lookup.asked.contains { $0.hasPrefix("wisp-ios-dns-img") }, "\(lookup.asked)")
            print("LEAKTEST lookup asked=\(Set(lookup.asked).sorted()) prefetch=\(lookup.asked.contains { $0.contains("prefetch") })")
            hub.delete("p")
            try await wait(2)
            _ = try await fetch("/_reset")
        }
    }

    /// Switched on and off while the page is open: always through the proxy, and counted only while it is on.
    func testSwitchingCountingLeavesNothingDirect() async throws {
        hub.setCounting(false)
        try open("p", ProxySpec(kind: .http, host: "127.0.0.1", port: 8932, user: "wisp", pass: "s3cret"), at: url("/tick.html"))
        _ = try await fetch("/_reset")
        for on in [true, false, true, false] {
            try await wait(3)
            hub.setCounting(on)
        }
        try await wait(3)
        let seen = try await fetch("/_log")
        XCTAssertEqual(seen.direct, [])
        XCTAssertEqual(seen.carriers, ["http"])
        XCTAssertEqual(Set(seen.dns), [])
        let counted = hub.data.traffic.session("p")
        XCTAssertGreaterThan(counted, 1_000)
        try await wait(2)
        XCTAssertEqual(hub.data.traffic.session("p"), counted)
    }
}
