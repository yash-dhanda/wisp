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
        XCTAssertEqual(p.keeper.phase, .joining, "the Mac still has them")
        try await until("the Mac to hand over", 60) { await p.keeper.sync(.look); return p.keeper.phase == .open }
        XCTAssertEqual(p.names, ["far", "work"])
        XCTAssertEqual(p.keeper.unsynced, [])
        XCTAssertEqual(p.hub.profiles.bookmarks().map(\.title), ["A"])
        XCTAssertEqual(p.hub.proxy(of: "far")?.kind, .socks5)

        let last = try XCTUnwrap(p.hub.profiles.lastUrl("work"))
        XCTAssertTrue(last.hasSuffix("/in?last"), last)
        let base = last.replacingOccurrences(of: "/in?last", with: "")
        try await open("work", "last", p)
        p.hub.go(base + "/in?moved")
        try await loaded("work", "moved", p)
        try await open("far", "far", p)
        try p.make("from-phone", url: base + "/in?phone")
        try await open("from-phone", "phone", p)

        try await until("the Mac to take over", 90) { await p.keeper.sync(.look); return p.keeper.phase == .moved }
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(p.keeper.unsynced, [])
    }

    private func open(_ name: String, _ query: String, _ p: Phone) async throws {
        p.hub.open(name)
        try await loaded(name, query, p)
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
