import UIKit
import WebKit
import XCTest
@testable import Wisp

/// What of a profile goes into a shared copy, and what a copy taken in becomes. Real WebKit storage.
@MainActor
final class HubShareTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-hubshare-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private var origin: String { String(server.base.dropLast()) }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    /// The page on screen, the same way the browser screen gets it.
    private func page() throws -> WKWebView {
        let container = UIView()
        hub.mount(into: container)
        return try XCTUnwrap(container.subviews.first as? WKWebView)
    }

    private func open(_ name: String, at path: String) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, server.base + path)
        hub.open(name)
        try await wait("the page") { hub.state.history.first?.url == server.base + path }
    }

    /// A profile signed in to the test site, with something in the site's storage.
    private func signedIn(_ name: String) async throws {
        try await open(name, at: "home")
        XCTAssertNil(hub.importCookies(name, "sid=mine", site: server.base))
        try await wait("the cookie") { server.lastCookies.contains("sid=mine") }
        _ = try await page().evaluateJavaScript("localStorage.setItem('token', 'kept'); 1")
    }

    func testPackingTakesWhatWasChosen() async throws {
        try await signedIn("a")
        let all = try await hub.pack("a", ShareChoice())
        XCTAssertEqual(all.name, "a")
        XCTAssertEqual(all.cookies.map(\.value), ["mine"])
        XCTAssertEqual(all.storage[origin], ["token": "kept"])
        XCTAssertEqual(all.history.map(\.url), [server.base + "home"])
        XCTAssertEqual(all.lastURL, server.base + "home")
        XCTAssertEqual(all.seed, try hub.profiles.fingerprintSeed("a"))
        XCTAssertEqual(all.proxy, ProxySpec())
        XCTAssertFalse(all.locked)

        let bare = try await hub.pack("a", ShareChoice(logins: false, history: false))
        XCTAssertEqual(bare.cookies, [])
        XCTAssertEqual(bare.storage, [:])
        XCTAssertEqual(bare.history, [])
        XCTAssertNil(bare.lastURL)
    }

    func testPackingASleepingProfileReadsWhatIsStored() async throws {
        try await signedIn("a")
        hub.sleep("a", snapshot: false)
        hub = Hub(profiles: Profiles(root: root), hostsText: "") // as after a restart
        let p = try await hub.pack("a", ShareChoice())
        XCTAssertEqual(p.cookies.map(\.value), ["mine"])
        XCTAssertEqual(p.storage[origin], ["token": "kept"])
        XCTAssertFalse(hub.state.live.contains("a"), "packing must not wake it")
    }

    func testAnAddedProfileIsSignedInFromItsFirstRequestAndKeepsItsLook() async throws {
        let seed = [UInt8](repeating: 7, count: 16)
        let got = SharedProfile(
            name: "theirs",
            cookies: [WebCookie(name: "sid", value: "given", domain: "127.0.0.1", hostOnly: true)],
            storage: [origin: ["token": "given"]],
            history: [Page(url: server.base + "old", title: "Old")],
            lastURL: server.base + "in", pinned: true, seed: seed)
        let name = try await hub.adopt(got)
        XCTAssertEqual(name, "theirs")
        XCTAssertNil(server.firstCookies["/in"], "nothing loads while it is being added")
        hub.open(name)
        try await wait("the first request") { server.firstCookies["/in"] != nil }
        XCTAssertEqual(server.firstCookies["/in"], "sid=given")
        try await wait("the page") { hub.state.history.first?.url == server.base + "in" }
        let stored = try await page().evaluateJavaScript("localStorage.getItem('token')") as? String
        XCTAssertEqual(stored, "given")
        XCTAssertEqual(hub.state.history.map(\.url), [server.base + "in", server.base + "old"])
        XCTAssertTrue(hub.state.pinned.contains(name))
        XCTAssertEqual(try hub.profiles.fingerprintSeed(name), seed)
    }

    func testANameThatIsTakenGetsANumber() async throws {
        try hub.profiles.create("work")
        let second = try await hub.adopt(SharedProfile(name: "work"))
        let third = try await hub.adopt(SharedProfile(name: "work"))
        XCTAssertEqual([second, third], ["work-2", "work-3"])
    }

    func testACopyWhoseProxyStayedBehindLoadsNothingUntilToldTo() async throws {
        let name = try await hub.adopt(SharedProfile(
            name: "a", cookies: [WebCookie(name: "sid", value: "kept", domain: "127.0.0.1", hostOnly: true)],
            lastURL: server.base + "never", locked: true))
        hub.open(name)
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertNil(server.firstCookies["/never"])
        XCTAssertNil(hub.setProxy(name, ProxySpec())) // the user says: without one
        hub.open(name)
        try await wait("the page") { server.firstCookies["/never"] != nil }
        XCTAssertEqual(server.firstCookies["/never"], "sid=kept", "its logins were put in place when it was added")
    }

    func testAProxiedCopyGetsTheProxyAndNeverGoesAround() async throws {
        // This Mac by its name: unlike 127.0.0.1, which iOS never proxies, this goes where a proxy says.
        let port = try XCTUnwrap(URL(string: server.base)?.port)
        let far = "http://\(ProcessInfo.processInfo.hostName):\(port)/"
        hub.open(try await hub.adopt(SharedProfile(name: "direct", lastURL: far + "direct")))
        try await wait("the page without a proxy, or this check proves nothing") { server.firstCookies["/direct"] != nil }

        let dead = ProxySpec(kind: .http, host: "127.0.0.1", port: 1, user: "u", pass: "secret")
        let name = try await hub.adopt(SharedProfile(name: "a", lastURL: far + "around", proxy: dead, locked: true))
        XCTAssertEqual(hub.proxy(of: name), dead)
        hub.open(name)
        try await Task.sleep(for: .seconds(2))
        XCTAssertNil(server.firstCookies["/around"])
    }

    func testASiteWebKitCannotLoadDoesNotHoldUpTheRest() async throws {
        let got = SharedProfile(name: "a", storage: ["https://www.127.0.0.1": ["x": "y"], origin: ["token": "given"]], lastURL: server.base + "in")
        let name = try await hub.adopt(got)
        let back = try await hub.pack(name, ShareChoice())
        XCTAssertEqual(back.storage[origin], ["token": "given"])
    }

    func testAShareLinkTypedOrTappedIsOfferedAndNotLoaded() async throws {
        var offered: [(String, String?)] = []
        hub.takeShareLink = { offered.append(($0, $1)); return true }
        try await open("a", at: "home")
        let link = shareLink(id: "abcdefghijklmnopqrstuv", key: newShareKey())
        hub.go(link)
        XCTAssertEqual(offered.map(\.0), [link])
        XCTAssertEqual(offered.map(\.1), ["a"])
        _ = try await page().evaluateJavaScript("location.href = '\(link)'; 1")
        try await wait("the tapped link") { offered.count == 2 }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(try page().url?.absoluteString, server.base + "home")
    }

    func testTheProxyGoesAlongOnlyWhenAsked() async throws {
        let dead = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 1, user: "u", pass: "secret")
        XCTAssertNil(hub.createWith("a", dead))
        let with = try await hub.pack("a", ShareChoice())
        XCTAssertEqual(with.proxy, dead)
        XCTAssertTrue(with.locked)
        let without = try await hub.pack("a", ShareChoice(proxy: false))
        XCTAssertEqual(without.proxy, ProxySpec())
        XCTAssertTrue(without.locked, "the copy must still not go direct")
    }
}
