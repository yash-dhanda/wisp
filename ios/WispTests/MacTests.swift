import WebKit
import XCTest
@testable import Wisp

/// The iPhone's part of an account that wisp on this Mac made, on the real Worker: ios/mactest.sh runs both. The Mac's part,
/// and what its site sees of the pages opened here, is `with_an_iphone` in src/apptest.rs.
@MainActor
final class MacTests: XCTestCase {
    func testProfilesOfTheMacOpenHereAndGoBack() async throws {
        let given = ProcessInfo.processInfo.environment
        guard let user = given["WISP_MEET"], let api = given["WISP_MEET_API"].flatMap(URL.init(string:)) else { throw XCTSkip("run ios/mactest.sh") }
        let p = Phone(api, "iPhone", timeout: 20)
        defer { p.end() }

        await p.logIn(user)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.keeper.phase, .open)
        XCTAssertEqual(p.names, ["far", "work"])
        XCTAssertEqual(p.keeper.unsynced, [])
        XCTAssertEqual(p.hub.profiles.bookmarks().map(\.title), ["A"])
        XCTAssertEqual(p.hub.proxy(of: "far")?.kind, .socks5)

        let last = try XCTUnwrap(p.hub.profiles.lastUrl("work"))
        XCTAssertTrue(last.hasSuffix("/in?last"), last)
        let base = last.replacingOccurrences(of: "/in?last", with: "")
        try await open("work", "last", p)
        // Signed in to on the Mac with a cookie that has no end date: it came, and still has none. Then one of this phone's.
        try await carried("mac", "work", p)
        p.hub.go(base + "/stay?phone")
        try await loaded("work", "phone", p)
        p.hub.go(base + "/in?moved")
        try await loaded("work", "moved", p)
        try await open("far", "far", p)
        try await carried("macfar", "far", p)
        let far = try XCTUnwrap(p.hub.profiles.lastUrl("far")).replacingOccurrences(of: "/in?far", with: "")
        p.hub.go(far + "/stay?phonefar")
        try await loaded("far", "phonefar", p)
        p.hub.go(far + "/in?far")
        try await loaded("far", "far", p)
        try p.make("from-phone", url: base + "/in?phone")
        try await open("from-phone", "phone", p)
        p.hub.closeAll() // what goes back to the Mac is what sleeping profiles have
        let backedUp = await p.keeper.sync(.full)
        XCTAssertTrue(backedUp, p.keeper.problem ?? "")
        _ = try await URLSession.shared.data(from: URL(string: base + "/phone-done")!) // the Mac waits for this to log in

        try await until("the Mac to take over", 90) { await p.keeper.sync(.look); return p.keeper.phase == .moved }
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(p.keeper.unsynced, [])
    }

    private func open(_ name: String, _ query: String, _ p: Phone) async throws {
        p.hub.open(name)
        try await loaded(name, query, p)
    }

    private func carried(_ cookie: String, _ name: String, _ p: Phone) async throws {
        let store = try await p.hub.cookieStore(for: name)
        let found = await store.httpCookieStore.allCookies().first { $0.name == cookie }
        XCTAssertNil(try XCTUnwrap(found, "\(cookie) did not come").expiresDate, cookie)
    }

    private func loaded(_ name: String, _ query: String, _ p: Phone) async throws {
        try await until("\(name) at \(query)", 30) {
            guard let view = p.hub.live[name]?.view else { return false }
            return !view.isLoading && view.url?.query == query
        }
        try await Task.sleep(for: .milliseconds(500)) // what the page's own script does after that
    }

    private struct Late: LocalizedError { let errorDescription: String? }

    private func until(_ what: String, _ seconds: Double, _ done: () async -> Bool) async throws {
        let end = Date() + seconds
        while !(await done()) {
            guard Date() < end else { throw Late(errorDescription: "Waited \(Int(seconds)) seconds for \(what).") }
            try await Task.sleep(for: .milliseconds(300))
        }
    }
}
