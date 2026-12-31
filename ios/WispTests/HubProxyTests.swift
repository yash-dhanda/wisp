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
