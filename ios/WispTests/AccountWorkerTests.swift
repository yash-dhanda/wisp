import XCTest
@testable import Wisp

/// Two devices against the real Worker on this Mac: ios/accounttest.sh starts it. Never against browser.yashnas.xyz.
@MainActor
final class AccountWorkerTests: XCTestCase {
    private let url = URL(string: ProcessInfo.processInfo.environment["WISP_TEST_API"] ?? "http://127.0.0.1:8802/api/account")!
    private var phones: [Phone] = []
    private let user = "test-" + RecordFile.newID().prefix(12)

    override func setUp() async throws {
        var ask = URLRequest(url: url.appendingPathComponent("state"))
        ask.timeoutInterval = 3
        let status = (try? await URLSession(configuration: .ephemeral).data(for: ask))?.1 as? HTTPURLResponse
        try XCTSkipUnless(status?.statusCode == 401, "The test account server is not running. Start it with ios/accounttest.sh")
    }

    override func tearDown() async throws {
        for p in phones { if p.keeper.phase == .open { _ = await p.keeper.deleteAccount("correct horse") }; p.end() }
        phones = []
    }

    private func phone(_ name: String) -> Phone {
        let p = Phone(url, name, timeout: 20)
        phones.append(p)
        return p
    }

    func testTwoDevicesTakeOver() async throws {
        let p = phone("One"), q = phone("Two")
        try p.make("work", url: "https://one.example/"); try p.make("home"); try p.make("gone")
        p.hub.setBookmarks([Page(url: "https://b.example/", title: "B")]); p.keeper.touchBookmarks()
        await p.signUp(user)
        let first = await p.keeper.sync(.full)
        XCTAssertTrue(first, p.keeper.problem ?? "")
        p.hub.delete("gone")
        p.hub.profiles.setLastUrl("work", "https://two.example/"); p.keeper.touch("work")
        try q.make("work", url: "https://phone.example/")
        await p.keeper.sync(.full) // "press Back Up on your other device first"
        await q.logIn(user)
        await q.keeper.sync(.full)
        XCTAssertEqual(q.keeper.phase, .open)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.keeper.note.moved?.device, "Two")
        XCTAssertEqual(p.names, [])
        let all = await q.keeper.sync(.look)
        XCTAssertTrue(all, q.keeper.problem ?? "\(q.keeper.unsynced)")
        XCTAssertEqual(q.names, ["home", "work", "work-2"])
        XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://two.example/")
        XCTAssertEqual(q.hub.profiles.lastUrl("work-2"), "https://phone.example/")
        XCTAssertEqual(q.hub.profiles.bookmarks().map(\.title), ["B"])

        // And back.
        await p.logIn(user)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.keeper.phase, .open)
        XCTAssertEqual(p.names, ["home", "work", "work-2"])
        await q.keeper.sync(.look)
        XCTAssertEqual(q.keeper.phase, .moved)
        XCTAssertEqual(q.names, [])
    }

    func testLoggingOutAndInAndPasswords() async throws {
        let p = phone("One")
        try p.make("work")
        _ = await p.keeper.makeAccount(user, "correct horse")
        guard case .code(let code) = p.keeper.phase else { return XCTFail(p.keeper.problem ?? "") }
        p.keeper.codeSaved()
        let out = await p.keeper.logOut()
        XCTAssertEqual(out, .done)
        XCTAssertEqual(p.names, [])
        let wrong = await p.keeper.logIn(user, "incorrect horse")
        XCTAssertEqual(wrong, "The username or password is not right.")
        let back = await p.keeper.recover(user, code: code, "another password")
        XCTAssertNil(back)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        let changed = await p.keeper.changePassword("another password", "correct horse")
        XCTAssertNil(changed)
        let gone = await p.keeper.deleteAccount("correct horse")
        XCTAssertNil(gone)
        XCTAssertEqual(p.names, ["work"])
        let none = await p.keeper.logIn(user, "correct horse")
        XCTAssertNotNil(none)
    }

    /// The account is deleted on another device and its name taken again, on the real server.
    func testTheSameNameWithAnotherKey() async throws {
        let p = phone("One"), q = phone("Two")
        try p.make("mine")
        await p.signUp(user)
        await p.keeper.sync(.full)
        await q.logIn(user)
        await q.keeper.sync(.full)
        _ = await q.keeper.deleteAccount("correct horse")
        for n in q.names { q.hub.remove(n) }
        try q.make("other")
        await q.signUp(user)
        await q.keeper.sync(.full)
        await p.keeper.sync(.full)
        XCTAssertTrue(p.keeper.needsLogin)
        XCTAssertEqual(p.names, ["mine"])
        await p.logIn(user)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["mine", "other"])
        XCTAssertEqual(p.keeper.unsynced, [])
        XCTAssertEqual(p.hub.profiles.version("mine"), 1)
    }
}
