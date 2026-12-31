import WebKit
import XCTest
@testable import Wisp

/// wisp killed between two steps: what was only on this phone is still there at the next start.
@MainActor
final class KilledTests: XCTestCase {
    private var server: AccountServer!
    private var phones: [Phone] = []

    override func setUp() async throws { server = try AccountServer() }

    override func tearDown() async throws {
        phones.forEach { $0.end() }
        phones = []
        server.stop()
    }

    private func phone(_ name: String = "One") -> Phone {
        let p = Phone(server.url, name)
        phones.append(p)
        return p
    }

    /// WebKit writes a cookie to disk a moment after it has it, so until then the record is the only copy.
    func testALoginStillWaitsUntilWebKitHasHadTimeToWriteIt() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        let c = try XCTUnwrap(HTTPCookie(properties: [.domain: "s.example", .path: "/", .name: "sid", .value: "w1", .expires: Date().addingTimeInterval(3600)]))
        await (try p.hub.dataStore(for: "work")).httpCookieStore.setCookie(c)
        p.keeper.touch("work")
        await p.keeper.sync(.full)
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertTrue(q.hub.profiles.flag("work", Profiles.waiting))
        let store = try q.hub.dataStore(for: "work")
        let settling = Task { try await q.hub.settle("work") }
        let clock = ContinuousClock(), end = clock.now + .seconds(10)
        while await store.httpCookieStore.allCookies().isEmpty, clock.now < end { try await Task.sleep(for: .milliseconds(10)) }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertTrue(q.hub.profiles.flag("work", Profiles.waiting), "killed now, the login must be put in again")
        try await settling.value
        XCTAssertFalse(q.hub.profiles.flag("work", Profiles.waiting))
    }
}
