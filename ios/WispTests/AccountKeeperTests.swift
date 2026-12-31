import WebKit
import XCTest
@testable import Wisp

/// Ways a backup could lose a sign-in, a proxy or a bookmark without a word.
@MainActor
final class AccountKeeperTests: XCTestCase {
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

    private let proxy = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 1, user: "u", pass: "secret")

    func testMoreCookiesThanAProfileMayHaveAreNotCutOffAndCalledSaved() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let store = try p.hub.dataStore(for: "work")
        for n in 0...cookiesMax {
            let c = try XCTUnwrap(HTTPCookie(properties: [.domain: "s\(n / 100).example", .path: "/", .name: "c\(n)", .value: "1",
                                                          .expires: Date().addingTimeInterval(3600)]))
            await store.httpCookieStore.setCookie(c)
        }
        p.keeper.touch("work")
        let all = await p.keeper.sync(.full)
        XCTAssertFalse(all, "not all of it is in the account")
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"])
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"], "the cookies that are not in the account are here only")
    }

    /// The session is forgotten by the server (it keeps a few old ones only), the user logs in again, and the account has a
    /// newer copy without the proxy that was given here.
    func testAProxyNotSentYetIsNotTakenOffByTheAccountsNewerCopy() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.profiles.setLastUrl("work", "https://two.example/")
        q.keeper.touch("work")
        await q.keeper.sync(.full)
        server.change("yash-1") { $0!.sessions = $0!.sessions.filter { $0.value.device != "One" } }
        XCTAssertNil(p.hub.setProxy("work", proxy))
        await p.keeper.sync(.full)
        XCTAssertTrue(p.keeper.needsLogin)
        p.keeper.askAgain()
        server.pass(60)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://two.example/")
        XCTAssertEqual(p.hub.proxy(of: "work"), proxy)
    }

    /// The bookmarks have one id for every device: a "no" for them does not mean that this phone's arrived.
    func testBookmarksThatNeverArrivedStayWhenAnotherDeviceHasSentItsOwn() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A"), b = Page(url: "https://b.example/", title: "B")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        server.play { $0 == "PUT /records/" + RecordFile.common ? .breakBefore : nil }
        await p.keeper.sync(.full)
        server.play(nil)
        server.pass(60)
        q.hub.setBookmarks([b])
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertNotNil(server.account("yash-1")?.records[RecordFile.common])
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [a])
    }
}
