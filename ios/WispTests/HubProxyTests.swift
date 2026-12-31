import UIKit
import WebKit
import XCTest
@testable import Wisp

/// How the hub treats a proxied profile. Nothing here needs a server: the proxy named does not have to answer.
@MainActor
final class HubProxyTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private let box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
    private let spec = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9, user: "u", pass: "pw")

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-hub-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
    }

    private func page() throws -> WKWebView {
        hub.mount(into: box)
        return try XCTUnwrap(box.subviews.first as? WKWebView)
    }

    private let exit = ProxyExit.read(Data(#"{"ip":"192.0.2.8","country_code":"DE","timezone":{"id":"Europe/Berlin"}}"#.utf8))!

    /// What the page on screen was told to say it is. A page opened again comes a moment later.
    private func overrides(_ hub: Hub) async throws -> String {
        let box = UIView(frame: self.box.frame)
        for _ in 0..<300 where box.subviews.isEmpty {
            try await Task.sleep(for: .milliseconds(50))
            hub.mount(into: box)
        }
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        return view.configuration.userContentController.userScripts.map(\.source).filter { $0.contains("\"zone\":") }.joined()
    }

    func testTheLastExitIsKeptForTheNextRunAndDroppedWithTheProxy() async throws {
        XCTAssertNil(hub.createWith("work", spec))
        XCTAssertNil(hub.setIdentity("work", Identity(followsProxy: true)))
        hub.reaches = { _ in true }
        hub.findExit = { [exit] _ in exit }
        await hub.checkProxies()
        hub.sleep("work", snapshot: false) // one app, one hub: its page lets the store go
        let next = Hub(profiles: Profiles(root: root), hostsText: "")
        next.open("work")
        var told = try await overrides(next)
        XCTAssertTrue(told.contains("Berlin"), "the first page has the zone seen last time")
        let kept = try FileManager.default.contentsOfDirectory(atPath: root.appendingPathComponent("work").path)
            .compactMap { try? String(contentsOf: root.appendingPathComponent("work/\($0)"), encoding: .utf8) }.joined()
        XCTAssertTrue(kept.contains("Berlin"))
        XCTAssertFalse(kept.contains("192.0.2.8"), "not the address")
        let packed = try await next.pack("work", ShareChoice())
        XCTAssertFalse("\(packed)".contains("Berlin"), "it stays on this phone")
        XCTAssertNil(next.setProxy("work", ProxySpec(kind: .http, host: "127.0.0.1", port: 10)))
        told = try await overrides(next)
        XCTAssertFalse(told.contains("Berlin"), "an old proxy's zone is never shown")
        told = try await overrides(next)
        XCTAssertTrue(told.contains("UTC"))
        XCTAssertNil(next.setProxy("work", spec))
        told = try await overrides(next)
        XCTAssertFalse(told.contains("Berlin"), "dropped, not only unused")
    }

    func testTheExitIsAskedForOnlyWithFollowProxy() async throws {
        XCTAssertNil(hub.createWith("work", spec))
        var asked = 0
        hub.reaches = { _ in true }
        hub.findExit = { [exit] _ in asked += 1; return exit }
        await hub.checkProxies()
        XCTAssertEqual(asked, 0, "it uses the proxy's paid data")
        XCTAssertNil(hub.setIdentity("work", Identity(followsProxy: true)))
        await hub.checkProxies()
        XCTAssertEqual(asked, 1, "turned on: asked at once, not in three minutes")
        await hub.checkProxies()
        XCTAssertEqual(asked, 1)
    }

    /// Its store lives on for a moment after it sleeps, and the old page's parting requests with it.
    func testAProfileThatJustFellAsleepGetsTheNewProxyOnItsStore() throws {
        hub.open("p")
        let id = try XCTUnwrap(hub.profiles.existingStoreID("p"))
        hub.sleep("p")
        let store = try XCTUnwrap(hub.sessions[id]?.store, "the store is held for a moment")
        XCTAssertEqual(store.proxyConfigurations.count, 0)
        XCTAssertNil(hub.setProxy("p", ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9)))
        XCTAssertEqual(store.proxyConfigurations.count, 1)
    }

    func testANewProfileCanStartWithItsProxy() throws {
        XCTAssertNil(hub.createWith("work", spec))
        XCTAssertEqual(hub.state.active, "work")
        XCTAssertEqual(hub.state.proxied["work"], "socks5 127.0.0.1:9")
        XCTAssertEqual(try page().configuration.websiteDataStore.proxyConfigurations.count, 1)
        XCTAssertNotNil(hub.createWith("work", spec), "a name already taken is refused")
    }

    func testAProxiedPageHasNoWebRTCNoLinkPreviewAndNoSafeBrowsingLookups() throws {
        XCTAssertNil(hub.createWith("work", spec))
        let v = try page()
        XCTAssertEqual(v.configuration.preferences.value(forKey: "peerConnectionEnabled") as? Bool, false)
        XCTAssertFalse(v.allowsLinkPreview)
        // AirPlay hands the video's address to another device, which fetches it its own way.
        XCTAssertFalse(v.configuration.allowsAirPlayForMediaPlayback)
        XCTAssertFalse(v.configuration.preferences.isFraudulentWebsiteWarningEnabled)
    }

    /// WebKit's ad-click measurement asks the page's site over a connection of its own. On the Mac that was seen going round
    /// the proxy; the Simulator has no such service, so here only the switch can be checked.
    func testAProxiedPageMeasuresNoAdClicksAndHasNoShareSheet() async throws {
        let measured = "privateClickMeasurementEnabled"
        XCTAssertNil(hub.createWith("work", spec))
        XCTAssertEqual(try page().configuration.preferences.value(forKey: measured) as? Bool, false)
        let seen = try await sharing(page())
        XCTAssertEqual(seen, "true,undefined")
        hub.open("home")
        XCTAssertEqual(try page().configuration.preferences.value(forKey: measured) as? Bool, true)
        let open = try await sharing(page())
        XCTAssertEqual(open, "true,function")
    }

    private func sharing(_ view: WKWebView) async throws -> String {
        view.loadHTMLString("<p>x", baseURL: URL(string: "https://secure.wisp-test/"))
        try await Task.sleep(for: .seconds(2))
        return try await view.evaluateJavaScript("[isSecureContext, typeof navigator.share].join()") as? String ?? ""
    }

    /// The APIs that send UDP past a proxy, as a page on a secure site sees them.
    private func udpAPIs(_ view: WKWebView) async throws -> String {
        view.loadHTMLString("<p>x", baseURL: URL(string: "https://secure.wisp-test/"))
        try await Task.sleep(for: .seconds(2))
        return try await view.evaluateJavaScript("[isSecureContext, typeof RTCPeerConnection, typeof WebTransport].join()") as? String ?? ""
    }

    func testASecureProxiedPageHasNothingThatSendsUDP() async throws {
        XCTAssertNil(hub.createWith("work", spec))
        let seen = try await udpAPIs(page())
        XCTAssertEqual(seen, "true,undefined,undefined")
        hub.open("home")
        print("LEAKTEST unproxied secure page: \(try await udpAPIs(page()))")
    }

    func testAnUnproxiedPageKeepsThem() throws {
        hub.open("home")
        let v = try page()
        XCTAssertEqual(v.configuration.preferences.value(forKey: "peerConnectionEnabled") as? Bool, true)
        XCTAssertTrue(v.configuration.preferences.isFraudulentWebsiteWarningEnabled)
    }

    func testAProfileWhoseProxyIsLostLoadsNothing() throws {
        try hub.profiles.create("work")
        try hub.proxies.save("work", spec)
        hub.proxies.forgetPassword("work")
        hub.open("work")
        XCTAssertNil(hub.state.active)
        XCTAssertFalse(hub.state.live.contains("work"))
        XCTAssertTrue(hub.state.message?.contains("proxy") == true, hub.state.message ?? "no message")
        XCTAssertEqual(hub.state.proxied["work"], "proxy lost")
    }

    func testAProxiedProfileAsksBeforeAnotherAppOpens() throws {
        XCTAssertNil(hub.createWith("work", spec))
        let link = URL(string: "mailto:a@example.com")!
        hub.leave(link, from: "work")
        XCTAssertEqual(hub.state.leaving, Leaving(profile: "work", url: link))
        hub.stay()
        XCTAssertNil(hub.state.leaving)
    }

    func testAnEmptyPasswordKeepsTheSavedOneOnlyForTheSameUser() throws {
        XCTAssertNil(hub.createWith("work", spec))
        var edited = spec
        edited.port = 10
        edited.pass = ""
        XCTAssertNil(hub.setProxy("work", edited))
        XCTAssertEqual(try hub.proxies.load("work").pass, "pw")
        edited.user = "someone-else"
        XCTAssertNil(hub.setProxy("work", edited))
        XCTAssertEqual(try hub.proxies.load("work").pass, "")
    }

    /// A full disk, say: the profile already counts as proxied, so the page that went direct must not stay.
    func testAProxyThatCannotBeSavedStopsTheOpenPage() throws {
        hub.open("p")
        let store = try page().configuration.websiteDataStore
        let json = hub.profiles.root.appendingPathComponent("p/proxy.json/in-the-way")
        try FileManager.default.createDirectory(at: json, withIntermediateDirectories: true)
        XCTAssertNotNil(hub.setProxy("p", spec))
        XCTAssertFalse(hub.state.live.contains("p"), "the direct page is still awake")
        XCTAssertEqual(store.proxyConfigurations.count, 1, "its store still goes direct")
    }

    func testTestingADeadProxyFailsInsteadOfGoingDirect() async throws {
        let (ok, why) = await testProxy(spec)
        XCTAssertFalse(ok, why)
        XCTAssertFalse(why.isEmpty)
    }

    func testDeletingAProfileForgetsItsProxy() throws {
        XCTAssertNil(hub.createWith("work", spec))
        hub.delete("work")
        XCTAssertNil(hub.state.proxied["work"])
        try hub.profiles.create("work")
        XCTAssertEqual(try hub.proxies.load("work"), ProxySpec())
    }
}
