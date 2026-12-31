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

    /// A server that leaves the bookmarks out of its list must not get them again as version 1: every older copy it kept
    /// would then count as newer than what this phone has.
    func testAnOlderCopyOfTheBookmarksIsNotTakenAfterTheServerLeftThemOut() async throws {
        let p = phone()
        let a = Page(url: "https://a.example/", title: "A"), old = Page(url: "https://old.example/", title: "Old")
        let new = Page(url: "https://new.example/", title: "New")
        try p.make("work")
        await p.signUp("yash-1")
        func backUp(_ pages: [Page]) async {
            p.hub.setBookmarks(pages)
            p.keeper.touchBookmarks()
            await p.keeper.sync(.full)
        }
        await backUp([a])
        await backUp([a, old])
        let kept = try XCTUnwrap(server.account("yash-1")?.records[RecordFile.common])
        await backUp([a, new])
        server.change("yash-1") { $0!.records[RecordFile.common] = nil }
        let all = await p.keeper.sync(.full)
        XCTAssertFalse(all)
        XCTAssertNil(server.account("yash-1")?.records[RecordFile.common], "not sent as a new one")
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["Bookmarks"])
        XCTAssertTrue(p.keeper.unbacked.contains("bookmarks"))
        server.change("yash-1") { $0!.records[RecordFile.common] = kept }
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [a, new])
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["Bookmarks"], "and it says why")
    }

    func testAProxyWhosePasswordCannotBeReadIsNotCalledSaved() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let had = server.account("yash-1")?.records.mapValues(\.version)
        XCTAssertNil(p.hub.setProxy("work", proxy))
        p.hub.proxies.forgetPassword("work") // the Keychain does not hand it over
        try p.make("new")
        XCTAssertNil(p.hub.setProxy("new", proxy))
        p.hub.proxies.forgetPassword("new")
        let all = await p.keeper.sync(.full)
        XCTAssertFalse(all)
        XCTAssertEqual(p.keeper.unsynced.map(\.name).sorted(), ["new", "work"])
        XCTAssertEqual(server.account("yash-1")?.records.mapValues(\.version), had, "neither goes without its proxy")
        XCTAssertTrue(p.hub.profiles.flag("work", Profiles.used))
        // The password can be read again: both go.
        XCTAssertNil(p.hub.setProxy("work", proxy))
        XCTAssertNil(p.hub.setProxy("new", proxy))
        let now = await p.keeper.sync(.full)
        XCTAssertTrue(now)
    }

    func testAProxyWhosePasswordCannotBeReadStaysWhenAnotherDeviceTakesOver() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        XCTAssertNil(p.hub.setProxy("work", proxy))
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        var other = proxy
        other.port = 2 // the account has the one before
        XCTAssertNil(p.hub.setProxy("work", other))
        p.hub.proxies.forgetPassword("work")
        server.pass(60)
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"))
    }

    /// The account has this proxy already, so what else changed can go: it keeps the proxy.
    func testAPasswordThatCannotBeReadDoesNotHoldBackWhatTheAccountHasAProxyFor() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        XCTAssertNil(p.hub.setProxy("work", proxy))
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.proxies.forgetPassword("work")
        p.hub.profiles.setLastUrl("work", "https://two.example/")
        p.keeper.touch("work")
        let all = await p.keeper.sync(.full)
        XCTAssertTrue(all)
    }

    func testARenameWhileAProfileIsReadForSendingSendsItAndNotTheOneThatTookItsName() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.keeper.touch("work")
        p.hub.profiles.setLastUrl("work", "https://two.example/")
        var done = false
        p.keeper.fuse = { at in
            guard at == "reading", !done else { return }
            done = true
            XCTAssertTrue(p.hub.rename("work", "job"))
            try p.make("work", url: "https://other.example/")
        }
        let all = await p.keeper.sync(.full)
        XCTAssertTrue(done)
        XCTAssertTrue(all, p.keeper.problem ?? "")
        p.keeper.fuse = { _ in }
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertEqual(q.hub.profiles.lastUrl("job"), "https://two.example/")
    }

    func testADeleteWhileOneDeletedElsewhereIsReadDoesNotFailTheSync() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { a in
            for (id, r) in a!.records where id != RecordFile.common { a!.records[id] = AccountServer.Record(version: r.version + 1, bytes: Data(), gone: true) }
        }
        p.keeper.touch("work")
        var done = false
        p.keeper.fuse = { at in
            guard at == "reading", !done else { return }
            done = true
            p.hub.delete("work")
        }
        let all = await p.keeper.sync(.full)
        XCTAssertTrue(done)
        XCTAssertTrue(all, p.keeper.problem ?? "")
        XCTAssertEqual(p.names, [])
    }

    /// Another device deleted the account, and this one cannot hear of it.
    func testLoggingOutOfflineAsksEvenWhenEverythingWasBackedUp() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { $0 = nil }
        server.play { _ in .breakBefore }
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, _) = end else { return XCTFail("\(end)") }
        XCTAssertEqual(names, ["work"])
        XCTAssertEqual(p.names, ["work"])
    }

    private func signIn(_ p: Phone, _ name: String, _ value: String) async throws {
        let c = try XCTUnwrap(HTTPCookie(properties: [.domain: "s.example", .path: "/", .name: "sid", .value: value, .expires: Date().addingTimeInterval(3600)]))
        await (try p.hub.dataStore(for: name)).httpCookieStore.setCookie(c)
        p.keeper.touch(name)
    }

    private func signedIn(_ p: Phone, _ name: String) async throws -> [String] {
        await (try p.hub.dataStore(for: name)).httpCookieStore.allCookies().map(\.value)
    }

    /// The first upload arrives and its answer does not. Another device does `there`, and this one is logged in again.
    private func unheardThenElsewhere(_ p: Phone, _ there: (Phone) async throws -> Void) async throws {
        let q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        try await signIn(p, "work", "w1")
        server.play { $0.hasPrefix("PUT") ? .breakAfter : nil }
        await p.keeper.sync(.full)
        server.play(nil)
        try await signIn(p, "work", "w2")
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        try await there(q)
        await q.keeper.sync(.full)
        server.change("yash-1") { $0!.sessions = $0!.sessions.filter { $0.value.device != "One" } }
        await p.keeper.sync(.full)
        p.keeper.askAgain()
        server.pass(60)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
    }

    func testASignInAfterALostFirstAnswerOutlivesADeletionElsewhere() async throws {
        let p = phone()
        try await unheardThenElsewhere(p) { q in q.hub.delete("work") }
        XCTAssertEqual(p.names, ["work"])
        let has = try await signedIn(p, "work")
        XCTAssertEqual(has, ["w2"])
    }

    func testASignInAfterALostFirstAnswerIsNotWrittenOverByANewerCopy() async throws {
        let p = phone()
        try await unheardThenElsewhere(p) { q in
            q.hub.profiles.setLastUrl("work", "https://two.example/")
            q.keeper.touch("work")
        }
        XCTAssertEqual(p.names, ["work", "work-2"])
        guard p.names.contains("work-2") else { return }
        let has = try await signedIn(p, "work-2")
        XCTAssertEqual(has, ["w2"])
    }

    /// While one that was deleted elsewhere is dealt with, another is renamed and a new one takes its name.
    func testANewProfileUnderTheNameOfOneDeletedElsewhereIsNotRemoved() async throws {
        let p = phone()
        try p.make("aaa"); try p.make("zzz")
        await p.signUp("yash-1")
        // "aaa" is looked at first.
        for (name, id) in [("aaa", "a"), ("zzz", "b")] { try p.hub.profiles.setAccountID(name, String(repeating: id, count: 32)) }
        await p.keeper.sync(.full)
        server.change("yash-1") { a in
            for (id, r) in a!.records { a!.records[id] = AccountServer.Record(version: r.version + 1, bytes: Data(), gone: true) }
        }
        try await signIn(p, "aaa", "again")
        var done = false
        p.keeper.fuse = { [p] step in
            guard step == "set one apart", !done else { return }
            done = true
            XCTAssertTrue(p.hub.rename("zzz", "old"))
            try p.make("zzz", url: "https://new.example/")
        }
        await p.keeper.sync(.full)
        XCTAssertTrue(done)
        XCTAssertTrue(p.names.contains("zzz"), "\(p.names)")
    }

    /// The account was deleted on another device: what was backed up is nowhere but here.
    func testLoggingOutOfAnAccountThatIsGoneAsksAboutEveryProfile() async throws {
        let p = phone()
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { $0 = nil }
        let out = await p.keeper.logOut()
        guard case .unsaved(let names, _) = out else { return XCTFail("logged out, and \(p.names) is left") }
        XCTAssertEqual(names, ["work"])
        XCTAssertEqual(p.names, ["work"])
    }

    /// The server takes its time to answer the last request: nothing may be signed in to what is about to go.
    func testNoPageIsUsedWhileLoggingOut() async throws {
        let p = phone()
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.play { $0 == "POST /release" ? .hang : nil }
        let out = Task { await p.keeper.logOut() }
        for _ in 0..<250 where !server.asked.contains("POST /release") { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertFalse(p.hub.mayOpen)
        _ = await out.value
        XCTAssertEqual(p.keeper.phase, .start)
    }

    /// The first answer got lost, and the profile changed while the replaced phone was finishing: it stays, and can be
    /// backed up after the next login.
    func testOneThatStaysAfterALostAnswerIsBackedUpAfterTheNextLogin() async throws {
        let p = phone(), q = phone("Two"), r = phone("Three")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        server.play { $0.hasPrefix("PUT") ? .breakAfter : nil }
        await p.keeper.sync(.full)
        server.play(nil)
        server.pass(60)
        await q.logIn("yash-1")
        p.keeper.fuse = { [p] step in
            guard step == "sent again" else { return }
            p.hub.profiles.setLastUrl("work", "https://two.example/")
            p.keeper.touch("work")
        }
        await p.keeper.sync(.look)
        p.keeper.fuse = { _ in }
        XCTAssertEqual(p.names, ["work"])
        server.pass(60)
        await p.logIn("yash-1")
        let all = await p.keeper.sync(.full)
        XCTAssertTrue(all)
        server.pass(60)
        await r.logIn("yash-1")
        await r.keeper.sync(.full)
        XCTAssertTrue(r.names.map { r.hub.profiles.lastUrl($0) }.contains("https://two.example/"), "\(r.names)")
    }

    func testBookmarksFromADeletedAccountJoinTheNextAccounts() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A"), b = Page(url: "https://b.example/", title: "B")
        await q.signUp("yash-2")
        q.hub.setBookmarks([b]); q.keeper.touchBookmarks()
        await q.keeper.sync(.full)
        await p.signUp("yash-1")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        await p.keeper.sync(.full)
        let no = await p.keeper.deleteAccount("correct horse")
        XCTAssertNil(no)
        server.pass(60)
        await p.logIn("yash-2")
        await p.keeper.sync(.full)
        XCTAssertEqual(Set(p.hub.profiles.bookmarks().map(\.url)), [a.url, b.url])
    }
}
