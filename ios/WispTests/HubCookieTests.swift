import UIKit
import WebKit
import XCTest
@testable import Wisp

/// Imported cookies as WebKit and a site see them.
@MainActor
final class HubCookieTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-hubck-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    func testACookieKeepsWhatItSaysOnTheWayThroughWebKit() {
        let month = Int64(Date().timeIntervalSince1970) + 30 * 86400
        let c = WebCookie(name: "sid", value: "a\"b=é", domain: "example.com", hostOnly: false, path: "/app", expires: month, secure: true, httpOnly: true, sameSite: "lax")
        XCTAssertEqual(webCookie(httpCookie(c)!), c)
        let alone = WebCookie(name: "x", value: "", domain: "www.example.com", hostOnly: true, sameSite: "strict")
        XCTAssertEqual(webCookie(httpCookie(alone)!), alone)
    }

    func testImportedCookiesSignTheProfileInAndNoOther() async throws {
        try hub.profiles.create("a")
        hub.profiles.setLastUrl("a", server.base + "cookies")
        try hub.profiles.create("b")
        hub.open("a")
        try await wait("the page") { hub.state.history.first?.url == server.base + "cookies" }
        XCTAssertNil(hub.importCookies("a", "sid=from-elsewhere; theme=dark", site: server.base))
        try await wait("the site to see them") { server.lastCookies.contains("sid=from-elsewhere") && server.lastCookies.contains("theme=dark") }
        XCTAssertEqual(hub.state.message, "Added 2 cookies to a.")

        server.lastCookies = ""
        hub.profiles.setLastUrl("b", server.base + "cookies")
        hub.open("b")
        try await wait("b's page") { hub.state.history.first?.url == server.base + "cookies" }
        XCTAssertEqual(server.lastCookies, "")
    }

    func testCookiesForASleepingProfileAreThereForItsFirstRequest() async throws {
        try hub.profiles.create("a")
        hub.profiles.setLastUrl("a", server.base + "first")
        XCTAssertNil(hub.importCookies("a", "sid=early", site: server.base))
        try await wait("the first request") { server.firstCookies["/first"] != nil }
        XCTAssertEqual(server.firstCookies["/first"], "sid=early")
    }

    func testTextWithNoCookiesInItSaysSo() {
        XCTAssertNoThrow(try hub.profiles.create("a"))
        XCTAssertNotNil(hub.importCookies("a", "hello", site: ""))
        XCTAssertNotNil(hub.importCookies("nobody", "a=1", site: "example.com"))
    }
}
