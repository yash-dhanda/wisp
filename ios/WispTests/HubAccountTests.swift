import UIKit
import WebKit
import XCTest
@testable import Wisp

/// A phone of the tests: its own folder and its own item in the Keychain. `restart` is wisp started again on the same files.
@MainActor
final class Phone {
    let root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-phone-\(UUID().uuidString)")
    let vault = AccountVault(service: "app.wisp.account.test.\(UUID().uuidString)")
    let api: URL, name: String, timeout: TimeInterval
    private(set) var hub: Hub!
    private(set) var keeper: AccountKeeper!

    init(_ api: URL, _ name: String, timeout: TimeInterval = 5) {
        self.api = api
        self.name = name
        self.timeout = timeout
        restart()
    }

    func restart() {
        hub?.closeAll()
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        keeper = AccountKeeper(hub: hub, api: AccountAPI(api, timeout: timeout), vault: vault, device: name)
    }

    var names: [String] { hub.profiles.names() }

    /// A profile as a real one is on the disk, without WebKit: what it has is in its settings.
    func make(_ name: String, url: String = "https://example.com/") throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, url)
        hub.noticeNew(name)
    }

    func end() {
        for n in names { hub.remove(n) }
        try? vault.clear()
        try? AccountVault(service: vault.service + ".new").clear()
        try? FileManager.default.removeItem(at: root)
    }

    func signUp(_ user: String, file: StaticString = #filePath, line: UInt = #line) async {
        let no = await keeper.makeAccount(user, "correct horse")
        XCTAssertNil(no, file: file, line: line)
        keeper.codeSaved()
        XCTAssertEqual(keeper.phase, .open, file: file, line: line)
    }

    func logIn(_ user: String, file: StaticString = #filePath, line: UInt = #line) async {
        let no = await keeper.logIn(user, "correct horse")
        XCTAssertNil(no, file: file, line: line)
    }
}

private struct Killed: Error {}

/// The sync against a server in this process, which can also answer what the real one never does. No page of a site opens.
@MainActor
final class HubAccountTests: XCTestCase {
    private var server: AccountServer!
    private var phones: [Phone] = []

    override func setUp() async throws { server = try AccountServer() }

    override func tearDown() async throws {
        phones.forEach { $0.end() }
        phones = []
        server.stop()
    }

    private func phone(_ name: String = "One", timeout: TimeInterval = 5) -> Phone {
        let p = Phone(server.url, name, timeout: timeout)
        phones.append(p)
        return p
    }

    private func check(_ yes: Bool, _ what: String = "", file: StaticString = #filePath, line: UInt = #line) { XCTAssertTrue(yes, what, file: file, line: line) }
    private var live: Int { server.account("yash-1")?.records.filter { !$0.value.gone && $0.key != RecordFile.common }.count ?? -1 }

    // MARK: who gets in

    func testNoPageOpensWithoutAnAccount() async throws {
        let p = phone()
        try p.make("work")
        XCTAssertEqual(p.keeper.phase, .start)
        p.hub.open("work")
        p.hub.restore()
        _ = p.hub.createWith("other", ProxySpec(kind: .http, host: "127.0.0.1", port: 1))
        _ = p.hub.importCookies("work", "a=1", site: "example.com")
        XCTAssertTrue(p.hub.live.isEmpty)
        do { _ = try await p.hub.adopt(SharedProfile(name: "x")); XCTFail("adopted") } catch {}
        XCTAssertFalse(p.hub.profiles.exists("x"))
        XCTAssertEqual(server.asked, [], "and nothing is asked")
    }

    func testMakingAnAccountMovesTheProfilesIntoIt() async throws {
        let p = phone()
        try p.make("work"); try p.make("home")
        let no = await p.keeper.makeAccount(" Yash-1 ", "correct horse")
        XCTAssertNil(no)
        guard case .code(let code) = p.keeper.phase else { return XCTFail("no recovery code") }
        XCTAssertNotNil(RecoveryCode.read(code))
        p.hub.open("work")
        XCTAssertTrue(p.hub.live.isEmpty, "not before the code is saved")
        p.restart()
        XCTAssertEqual(p.keeper.phase, .code(code), "wisp was stopped before the tick: it is shown again")
        p.keeper.codeSaved()
        XCTAssertEqual(p.keeper.phase, .open)
        XCTAssertNil(try p.vault.load()?.recovery)
        let all = await p.keeper.sync(.full)
        check(all)
        XCTAssertEqual(live, 2)
        XCTAssertEqual(p.names, ["home", "work"])
        server.forget()
        await p.keeper.sync(.full)
        XCTAssertEqual(server.asked, ["GET /state", "GET /records"], "nothing changed, nothing is sent")
        for h in server.headers { XCTAssertFalse(h.lowercased().contains("cookie:")); XCTAssertFalse(h.components(separatedBy: "\r\n")[0].contains("yash")) }
    }

    func testAnOldLoginInTheKeychainIsNotThisInstalls() async throws {
        let p = phone()
        await p.signUp("yash-1")
        p.hub.closeAll()
        try FileManager.default.removeItem(at: p.root) // the app was deleted; the Keychain keeps its item
        XCTAssertNotNil(try p.vault.load())
        p.restart()
        XCTAssertEqual(p.keeper.phase, .start)
        server.forget()
        await p.keeper.sync(.full)
        XCTAssertEqual(server.asked, [])
    }

    func testWrongPasswordAndTakenName() async throws {
        let p = phone(), q = phone("Two")
        await p.signUp("yash-1")
        let taken = await q.keeper.makeAccount("yash-1", "another password")
        XCTAssertEqual(taken, "That username is taken.")
        let wrong = await q.keeper.logIn("yash-1", "wrong horse battery")
        XCTAssertEqual(wrong, "The username or password is not right.")
        XCTAssertEqual(q.keeper.phase, .start)
        XCTAssertNil(try q.vault.load())
    }

    func testANewAccountWhoseAnswerGotLostIsRecognised() async throws {
        let p = phone()
        server.play { $0 == "POST /new" ? .breakAfter : nil }
        let first = await p.keeper.makeAccount("yash-1", "correct horse")
        XCTAssertEqual(first, AccountFault.offline.errorDescription)
        XCTAssertEqual(p.keeper.phase, .start)
        server.play(nil)
        let second = await p.keeper.makeAccount("yash-1", "correct horse")
        XCTAssertNil(second)
        guard case .code(let code) = p.keeper.phase else { return XCTFail() }
        // And its code is the one the server knows.
        let q = phone("Two")
        let back = await q.keeper.recover("yash-1", code: code, "a brand new password")
        XCTAssertNil(back)
    }

    func testAForgottenAndAChangedPassword() async throws {
        let p = phone()
        try p.make("work")
        _ = await p.keeper.makeAccount("yash-1", "correct horse")
        guard case .code(let code) = p.keeper.phase else { return XCTFail() }
        p.keeper.codeSaved()
        await p.keeper.sync(.full)
        let bad = await p.keeper.changePassword("not it at all", "new password 1")
        XCTAssertEqual(bad, "The username or password is not right.")
        let good = await p.keeper.changePassword("correct horse", "new password 1")
        XCTAssertNil(good)
        server.pass(60)
        let q = phone("Two")
        let old = await q.keeper.logIn("yash-1", "correct horse")
        XCTAssertNotNil(old)
        let wrong = await q.keeper.recover("yash-1", code: RecoveryCode.text(AccountKeys.random(20)), "new password 2")
        XCTAssertEqual(wrong, "The username or recovery code is not right.")
        let back = await q.keeper.recover("yash-1", code: code.lowercased(), "new password 2")
        XCTAssertNil(back)
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["work"])
    }

    // MARK: two devices

    func testLoggingInElsewhereTakesOverAtOnceWithTheLastBackup() async throws {
        let p = phone(), q = phone("Two")
        try p.make("changed", url: "https://old.example/"); try p.make("same")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("changed", "https://new.example/"); p.keeper.touch("changed")
        try p.make("made-since")
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertEqual(q.keeper.phase, .open, "nothing is waited for")
        XCTAssertEqual(q.names, ["changed", "same"])
        XCTAssertEqual(q.hub.profiles.lastUrl("changed"), "https://old.example/")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["changed"], "what was never backed up stays")
        XCTAssertEqual(p.keeper.note.kept.map(\.name), ["changed"])
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["changed", "made-since", "same"], "one the account never had is added to it")
    }

    func testNothingIsSentUntilABackup() async throws {
        let p = phone()
        try p.make("work")
        p.keeper.start()
        await p.signUp("yash-1")
        try await Task.sleep(for: .seconds(1))
        server.forget()
        p.hub.profiles.setLastUrl("work", "https://new.example/"); p.keeper.touch("work")
        p.keeper.slept("work")
        try await Task.sleep(for: .seconds(4))
        XCTAssertEqual(server.asked, [])
        XCTAssertEqual(p.keeper.unbacked, ["work"])
        await p.keeper.sync(.full)
        XCTAssertEqual(p.keeper.unbacked, [])
    }

    /// Logged in again with changes that were never backed up, and the account has moved on meanwhile: both stay.
    private func apart(_ there: (Phone) async throws -> Void) async throws -> Phone {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { $0!.sessions = [:] } // the session is gone, and this phone does not hear of the other
        await p.keeper.sync(.look)
        XCTAssertTrue(p.keeper.needsLogin)
        let store = try await p.hub.cookieStore(for: "work")
        await store.httpCookieStore.setCookie(HTTPCookie(properties: [.name: "sid", .value: "mine", .domain: "one.example", .path: "/", .expires: Date() + 3600])!)
        p.keeper.touch("work")
        p.hub.setBookmarks([Page(url: "https://kept.example/", title: "Kept")]); p.keeper.touchBookmarks()
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.setBookmarks([Page(url: "https://theirs.example/", title: "Theirs")]); q.keeper.touchBookmarks()
        try await there(q)
        let all = await q.keeper.sync(.full)
        XCTAssertTrue(all)
        p.keeper.askAgain()
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        return p
    }

    private func cookies(_ p: Phone, _ name: String) async throws -> [String] {
        if p.hub.profiles.flag(name, Profiles.waiting) {
            let file = try XCTUnwrap(p.hub.profiles.record(name))
            let record = await p.keeper.open(file)
            return try XCTUnwrap(record).profile.cookies.map(\.value)
        }
        return await (try p.hub.cookieStore(for: name)).httpCookieStore.allCookies().map(\.value)
    }

    func testWhatWasNeverBackedUpStaysBesideTheNewerCopy() async throws {
        let p = try await apart { q in q.hub.profiles.setLastUrl("work", "https://two.example/"); q.keeper.touch("work") }
        XCTAssertEqual(p.names, ["work", "work-2"])
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://two.example/")
        let kept = try await cookies(p, "work-2")
        XCTAssertEqual(kept, ["mine"])
        XCTAssertEqual(p.hub.state.bookmarks.map(\.url).sorted(), ["https://kept.example/", "https://theirs.example/"])
        XCTAssertEqual(live, 2)
    }

    func testWhatWasNeverBackedUpOutlivesADeletionElsewhere() async throws {
        let p = try await apart { q in q.hub.delete("work") }
        XCTAssertEqual(p.names, ["work"])
        let kept = try await cookies(p, "work")
        XCTAssertEqual(kept, ["mine"])
        XCTAssertEqual(live, 1)
    }

    func testAProxyGivenHereLocksTheAccountsCopyTooWhenBothStay() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { $0!.sessions = [:] }
        await p.keeper.sync(.look)
        XCTAssertNil(p.hub.setProxy("work", ProxySpec(kind: .socks5, host: "proxy.example", port: 1080)))
        let store = try await p.hub.cookieStore(for: "work")
        await store.httpCookieStore.setCookie(HTTPCookie(properties: [.name: "sid", .value: "mine", .domain: "one.example", .path: "/", .expires: Date() + 3600])!)
        p.keeper.touch("work")
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.profiles.setLastUrl("work", "https://two.example/"); q.keeper.touch("work")
        await q.keeper.sync(.full)
        p.keeper.askAgain()
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work", "work-2"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"), "it must not go out without the proxy")
        XCTAssertTrue(p.hub.proxies.isProxied("work-2"))
    }

    func testAProxyGivenHereAndNotBackedUpIsNotTakenOffByTheAccountsNewerCopy() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.change("yash-1") { $0!.sessions = [:] }
        await p.keeper.sync(.look)
        XCTAssertNil(p.hub.setProxy("work", ProxySpec(kind: .socks5, host: "proxy.example", port: 1080)))
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.profiles.setLastUrl("work", "https://two.example/"); q.keeper.touch("work")
        await q.keeper.sync(.full)
        p.keeper.askAgain()
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"), "it must not go out without the proxy")
    }

    /// `p` has backed up `work`, then gives it a proxy, and `q` takes the account over before that is sent.
    private func shutOutWithAProxy(_ p: Phone, _ q: Phone) async throws {
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        XCTAssertNil(p.hub.setProxy("work", ProxySpec(kind: .socks5, host: "proxy.example", port: 1080)))
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"])
    }

    func testAProxyKeptWhenShutOutStaysOnTheNameAtTheNextLogin() async throws {
        let p = phone(), q = phone("Two")
        try await shutOutWithAProxy(p, q)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"), "it must not go out without the proxy")
        XCTAssertEqual(live, 1)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["work"])
        XCTAssertTrue(q.hub.proxies.isProxied("work"), "and the account has the proxy now")
    }

    func testAProxyKeptWhenShutOutLocksTheAccountsNewerCopy() async throws {
        let p = phone(), q = phone("Two")
        try await shutOutWithAProxy(p, q)
        q.hub.profiles.setLastUrl("work", "https://two.example/"); q.keeper.touch("work")
        await q.keeper.sync(.full)
        p.restart()
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"), "it must not go out without the proxy")
    }

    func testAnOfflineLoginAndProxyStayWhenTheOtherDeviceUpdatesTheProfile() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let spec = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9)
        XCTAssertNil(p.hub.setProxy("work", spec))
        let store = try p.hub.dataStore(for: "work")
        let cookie = try XCTUnwrap(HTTPCookie(properties: [.domain: "site.example", .path: "/", .name: "sid", .value: "offline"]))
        await store.httpCookieStore.setCookie(cookie)
        p.keeper.touch("work")

        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.profiles.setLastUrl("work", "https://two.example/")
        q.keeper.touch("work")
        await q.keeper.sync(.full)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)

        XCTAssertEqual(p.names, ["work", "work-2"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"))
        XCTAssertEqual(p.hub.proxy(of: "work-2"), spec)
        let local = try p.hub.dataStore(for: "work-2")
        let cookies = await local.httpCookieStore.allCookies()
        XCTAssertEqual(cookies.first { $0.name == "sid" }?.value, "offline")
    }

    func testAProxyKeptWhenShutOutOutlivesACancelledLogin() async throws {
        let p = phone(), q = phone("Two")
        try await shutOutWithAProxy(p, q)
        await p.logIn("yash-1")
        XCTAssertEqual(p.keeper.phase, .joining)
        await p.keeper.cancelJoining()
        XCTAssertEqual(p.names, ["work"])
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertTrue(p.hub.proxies.isProxied("work"), "it must not go out without the proxy")
    }

    func testWhatStayedWhenShutOutIsNewToAnotherAccount() async throws {
        let p = phone(), q = phone("Two"), r = phone("Three")
        try r.make("home")
        await r.signUp("other-1")
        await r.keeper.sync(.full)
        try await shutOutWithAProxy(p, q)
        let old = try XCTUnwrap(q.hub.profiles.accountID("work"))
        await p.logIn("other-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["home", "work"])
        XCTAssertNotEqual(p.hub.profiles.accountID("work"), old)
        XCTAssertTrue(p.hub.proxies.isProxied("work"))
        XCTAssertEqual(server.account("other-1")?.records[old]?.gone, nil)
        XCTAssertEqual(server.account("other-1")?.records.filter { !$0.value.gone && $0.key != RecordFile.common }.count, 2)
    }

    func testTheRecoveryCodeShutsTheOtherDeviceOut() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        _ = await p.keeper.makeAccount("yash-1", "correct horse")
        guard case .code(let code) = p.keeper.phase else { return XCTFail() }
        p.keeper.codeSaved()
        await p.keeper.sync(.full)
        try p.make("late") // not sent yet

        let back = await q.keeper.recover("yash-1", code: code, "a brand new password")
        XCTAssertNil(back)
        XCTAssertNil(q.keeper.other)
        await q.keeper.sync(.full)
        XCTAssertEqual(q.keeper.phase, .open)
        XCTAssertEqual(q.names, ["work"])

        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["late"], "what the server never got stays on the device that was shut out")
        XCTAssertEqual(live, 1)
    }

    func testTheSameNameOnBothSides() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://account.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.pass(60)
        try q.make("work", url: "https://phone.example/"); try q.make("mine")
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.names, ["mine", "work", "work-2"])
        XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://account.example/")
        XCTAssertEqual(q.hub.profiles.lastUrl("work-2"), "https://phone.example/")
        XCTAssertEqual(live, 3)
    }

    func testCancellingLeavesWhatWasHere() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        try q.make("mine")
        await q.logIn("yash-1")
        await q.keeper.cancelJoining()
        XCTAssertEqual(q.keeper.phase, .start)
        XCTAssertEqual(q.names, ["mine"])
        // The login had taken over by then: the first one hears it, and what it backed up is in the account.
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(live, 1)
    }

    // MARK: what syncs

    func testEveryChangeTravels() async throws {
        let p = phone()
        for n in ["a", "b", "c"] { try p.make(n) }
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.rename("a", "renamed")
        p.hub.delete("b")
        let dead = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 1, user: "u", pass: "secret")
        XCTAssertNil(p.hub.setProxy("c", dead))
        p.hub.setBookmarks([Page(url: "https://b.example/", title: "B")]); p.keeper.touchBookmarks()
        _ = try await p.hub.adopt(SharedProfile(name: "shared", locked: true))
        let all = await p.keeper.sync(.full)
        check(all)
        XCTAssertTrue(p.keeper.note.deleted.isEmpty)
        server.pass(60)
        let q = phone("Two")
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.names, ["c", "renamed", "shared"])
        XCTAssertEqual(q.hub.proxy(of: "c"), dead)
        XCTAssertTrue(q.hub.proxies.isProxied("shared"), "locked, without its proxy")
        XCTAssertNil(q.hub.proxy(of: "shared"))
        XCTAssertEqual(q.hub.profiles.bookmarks().count, 1)
    }

    func testTheStartPageAndTheSearchEngineGoWithTheAccount() async throws {
        let p = phone()
        p.hub.setStartPage("https://start.example/"); p.hub.setGoogle(true)
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let q = phone("Two")
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertEqual(q.hub.profiles.startPage(), "https://start.example/")
        XCTAssertTrue(q.hub.state.google)
        XCTAssertFalse(q.keeper.note.marks, "nothing of its own to send")
        q.hub.setStartPage(nil); q.hub.setGoogle(false)
        await q.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.startPage(), "https://start.example/")
        await p.keeper.sync(.look)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertNil(p.hub.profiles.startPage())
        XCTAssertFalse(p.hub.state.google)
        p.hub.setGoogle(true)
        let out = await p.keeper.logOut()
        XCTAssertEqual(out, .done)
        XCTAssertNil(p.hub.profiles.setting("google"), "it went with the account")
    }

    func testWhatAnotherWispKnowsComesBack() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        // As Android would write it.
        let data = try XCTUnwrap(try p.vault.load()?.data)
        let id = try XCTUnwrap(p.hub.profiles.accountID("work"))
        let theirs = try RecordFile(id: id, version: 2, plain: Data(#"{"wisp":"1","name":"work","from":"android","tz":"Europe/Paris","flags":"sparkle lite","proxy":["quic","p.example","1","",""]}"#.utf8), data: data)
        server.change("yash-1") { $0!.records[id] = .init(version: 2, bytes: theirs.sealed) }
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertTrue(q.hub.proxies.isProxied("work"), "a proxy this wisp cannot read locks")
        q.hub.open("work")
        XCTAssertTrue(q.hub.live.isEmpty)
        q.hub.rename("work", "job")
        await q.keeper.sync(.full)
        let r = try XCTUnwrap(server.account("yash-1")?.records[id])
        XCTAssertEqual(r.version, 3)
        let back = try XCTUnwrap(JSONSerialization.jsonObject(with: RecordFile(id: id, version: 3, sealed: r.bytes).open(data)) as? [String: Any])
        XCTAssertEqual(back["name"] as? String, "job")
        XCTAssertEqual(back["tz"] as? String, "Europe/Paris")
        XCTAssertEqual(back["proxy"] as? [String], ["quic", "p.example", "1", "", ""])
        XCTAssertTrue((back["flags"] as! String).contains("sparkle"))
    }

    func testADeletedOneGoesHereAndAnOlderOneIsRefused() async throws {
        let p = phone()
        try p.make("gone"); try p.make("older")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let gone = p.hub.profiles.accountID("gone")!, older = p.hub.profiles.accountID("older")!
        try p.hub.profiles.saveRecord("older", RecordFile(id: older, version: 5, sealed: p.hub.profiles.record("older")!.sealed))
        server.change("yash-1") { $0!.records[gone] = .init(version: 2, bytes: Data(), gone: true) }
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["older"])
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["older"])
        XCTAssertEqual(p.hub.profiles.version("older"), 5)
    }

    // MARK: what must never remove a profile

    /// Everything a request can come to, in each place, on a phone in use: all profiles stay, and wisp goes on afterwards.
    func testNoOddAnswerRemovesAnything() async throws {
        let p = phone(timeout: 1)
        try p.make("work"); try p.make("home")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let html = "<!doctype html><title>Sign in to the Wi-Fi</title>"
        let odd: [(String, AccountServer.Trick)] = [
            ("401", .answer(401, #"{"error":"Log in again."}"#)), ("401 html", .answer(401, html)), ("404", .answer(404, #"{"error":"Not found"}"#)),
            ("500", .answer(500, "")), ("503", .answer(503, html)), ("html 200", .answer(200, html)), ("empty 200", .answer(200, "")),
            ("half", .half), ("cut", .answer(200, #"{"state":"replac"#)), ("other word", .answer(200, #"{"state":"Replaced"}"#)),
            ("not a word", .answer(200, #"{"state":["replaced"]}"#)), ("replaced with 403", .answer(403, #"{"state":"replaced","error":"x"}"#)),
            ("replaced with 401", .answer(401, #"{"state":"replaced"}"#)), ("replaced with 500", .answer(500, #"{"state":"replaced"}"#)),
            ("replaced with 201", .answer(201, #"{"state":"replaced"}"#)), ("redirect", .redirect("/api/account/state")),
            ("broken", .breakBefore), ("no answer", .hang), ("null", .answer(200, "null")), ("list", .answer(200, "[]")),
            ("odd records", .answer(200, #"{"state":"active","records":[{"id":"x"}]}"#)), ("no records", .answer(200, #"{"state":"active","records":null}"#)),
        ]
        for (what, trick) in odd {
            for place in ["GET /state", "GET /records", "PUT", "POST"] {
                p.hub.setPinned("work", !p.hub.profiles.flag("work", Profiles.pinned)) // something to send
                server.play { $0.hasPrefix(place) ? trick : nil }
                await p.keeper.sync(.full)
                XCTAssertEqual(p.names, ["home", "work"], "\(what) for \(place)")
                XCTAssertEqual(p.keeper.phase, .open, "\(what) for \(place)")
                XCTAssertNotNil(try p.vault.load()?.session, "\(what) for \(place)")
            }
        }
        // An empty list is no reason either: the profiles are new to that account.
        server.play { $0 == "GET /records" ? .answer(200, #"{"records":[]}"#) : nil }
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["home", "work"])
        server.play(nil)
        let all = await p.keeper.sync(.full)
        check(all, p.keeper.problem ?? "")
        XCTAssertFalse(p.keeper.needsLogin)
    }

    /// A list that cannot be read is not an empty account. Taken for one, every profile would lose its id and version, and the
    /// server's copy would come back over changes that were never sent.
    func testAListThatCannotBeReadChangesNothing() async throws {
        let p = phone(timeout: 1)
        try p.make("work", url: "https://old.example/"); try p.make("home")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let a = p.hub.profiles.accountID("work")!, b = p.hub.profiles.accountID("home")!
        p.hub.profiles.setLastUrl("work", "https://unsent.example/"); p.keeper.touch("work")
        func entry(_ id: String, _ version: String) -> String { #"{"id":"\#(id)","version":\#(version),"size":1,"at":0,"gone":false}"# }
        func list(_ entries: String...) -> String { #"{"records":[\#(entries.joined(separator: ","))]}"# }
        let odd: [(String, AccountServer.Trick)] = [
            ("html", .answer(200, "<!doctype html><title>Sign in to the Wi-Fi</title>")), ("empty", .answer(200, "")), ("cut off", .half),
            ("no list", .answer(200, "{}")), ("null", .answer(200, #"{"records":null}"#)), ("a word", .answer(200, #"{"records":"none"}"#)),
            ("a bare list", .answer(200, "[]")), ("not 200", .answer(201, #"{"records":[]}"#)), ("500 with a list", .answer(500, #"{"records":[]}"#)),
            ("404 with a list", .answer(404, #"{"records":[]}"#)), ("one bad id", .answer(200, list(entry(b, "1"), entry("nonsense", "1")))),
            ("no id", .answer(200, list(entry(b, "1"), #"{"version":1}"#))), ("version 0", .answer(200, list(entry(b, "1"), entry(a, "0")))),
            ("version -1", .answer(200, list(entry(b, "1"), entry(a, "-1")))), ("version 1.5", .answer(200, list(entry(b, "1"), entry(a, "1.5")))),
            ("version in quotes", .answer(200, list(entry(b, "1"), entry(a, "\"1\"")))), ("version true", .answer(200, list(entry(b, "1"), entry(a, "true")))),
            ("no version", .answer(200, list(entry(b, "1"), #"{"id":"\#(a)"}"#))), ("an entry that is a word", .answer(200, list(entry(b, "1"), "7"))),
            ("the same twice", .answer(200, list(entry(a, "1"), entry(a, "1"), entry(b, "1")))),
        ]
        for (what, trick) in odd {
            server.forget()
            server.play { $0 == "GET /records" ? trick : nil }
            let all = await p.keeper.sync(.full)
            check(!all, what)
            XCTAssertEqual([a, b], [p.hub.profiles.accountID("work"), p.hub.profiles.accountID("home")], what)
            XCTAssertEqual([1, 1], [p.hub.profiles.version("work"), p.hub.profiles.version("home")], what)
            XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://unsent.example/", what)
            check(p.hub.profiles.flag("work", Profiles.used), "\(what): it is still known as not sent")
            XCTAssertEqual(p.names, ["home", "work"], what)
            check(server.asked.allSatisfy { $0.hasPrefix("GET /state") || $0 == "GET /records" }, "\(what): the sync ends there, \(server.asked)")
        }
        server.play(nil)
        let all = await p.keeper.sync(.full)
        check(all, p.keeper.problem ?? "")
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://unsent.example/")
        XCTAssertEqual(server.account("yash-1")?.records[a]?.version, 2)
        XCTAssertEqual(live, 2)
    }

    func testReplacedWithProfilesThatCannotBeSent() async throws {
        let p = phone(timeout: 1), q = phone("Two")
        try p.make("sent")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        for n in ["new-1", "new-2"] { try p.make(n) }
        server.play { $0.hasPrefix("PUT") ? .answer(500, "") : nil }
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moving)
        XCTAssertEqual(p.names, ["new-1", "new-2", "sent"], "nothing goes before all that is new is sent")
        p.restart() // stopped here: it asks again, and goes on
        XCTAssertEqual(p.names.count, 3)
        server.play(nil)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["new-1", "new-2", "sent"])
    }

    /// A 409 is not "sent": the profile stays when the device is replaced, is named, and joins the next login as one of its own.
    func testAConflictIsNotSentWhenReplaced() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://old.example/"); try p.make("fine")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("work", "https://new.example/"); p.keeper.touch("work")
        server.play { $0.hasPrefix("PUT") ? .answer(409, #"{"error":"Another version was saved first.","version":9}"#) : nil }
        let sent = await p.keeper.sync(.full)
        check(!sent)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"])
        await q.logIn("yash-1")
        await p.keeper.sync(.look) // handover: it says it is done, and keeps what was not taken
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertEqual(p.keeper.note.kept.map(\.name), ["work"])
        server.play(nil)
        await q.keeper.sync(.look)
        XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://old.example/")
        server.pass(60)
        await p.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.names, ["fine", "work", "work-2"])
        XCTAssertEqual(p.hub.profiles.lastUrl("work-2"), "https://new.example/", "nothing is lost")
    }

    /// A 200 that is not the server's answer saved nothing: named at log out, and kept when the device is replaced.
    func testA200ThatIsNotTheAnswerIsNotSaved() async throws {
        let odd = ["<!doctype html><title>Sign in to the Wi-Fi</title>", "", #"{"version":"#, "{}", "[]", "null", "2", #"{"version":1}"#, #"{"version":3}"#, #"{"version":"2"}"#, #"{"version":true}"#, #"{"version":null}"#]
        for (n, body) in odd.enumerated() {
            server.change("yash-1") { $0 = nil }
            let p = phone(timeout: 2), q = phone("Two")
            // The first is at version 1 on the server, and the other was never there: for that one, 1 would be the answer.
            try p.make("work", url: "https://old.example/")
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            p.hub.profiles.setLastUrl("work", "https://new.example/"); p.keeper.touch("work")
            if n != 7 { try p.make("new") }
            server.play { $0.hasPrefix("PUT") ? .answer(200, body) : nil }
            let end = await p.keeper.logOut()
            guard case .unsaved(let names, _) = end else { XCTFail("logged out after \(body)"); continue }
            XCTAssertEqual(names, n != 7 ? ["new", "work"] : ["work"], body)
            XCTAssertEqual(p.hub.profiles.version("work"), 1, body)

            server.pass(60)
            await q.logIn("yash-1") // it was away too long: it is replaced at once
            await q.keeper.sync(.look)
            await p.keeper.sync(.look)
            XCTAssertTrue(p.names.contains("work"), body)
            if n != 7 { XCTAssertTrue(p.names.contains("new"), body) }
            // Once the Wi-Fi lets it through: the new one goes, the changed one stays and is named.
            server.play(nil)
            await p.keeper.sync(.look)
            XCTAssertEqual(p.keeper.phase, .moved, body)
            XCTAssertEqual(p.names, ["work"], body)
            XCTAssertEqual(p.keeper.note.kept.map(\.name), ["work"], body)
            XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://new.example/", body)
            await q.keeper.sync(.full)
            XCTAssertEqual(q.names, n != 7 ? ["new", "work"] : ["work"], body)
        }
    }

    /// The other replies: nothing is taken for done that the server did not say in its own words.
    func testEveryOtherReplyMustBeTheServers() async throws {
        let html = "<!doctype html><title>Sign in to the Wi-Fi</title>"
        let p = phone(timeout: 2), q = phone("Two", timeout: 2)
        for body in [html, "{}", #"{"session":"short","wrapped":"x","state":"active"}"#, #"{"state":"active"}"#] {
            server.play { $0 == "POST /login" ? .answer(200, body) : $0 == "POST /new" ? .answer(201, body) : nil }
            let new = await p.keeper.makeAccount("yash-1", "correct horse"), login = await p.keeper.logIn("yash-1", "correct horse")
            XCTAssertNotNil(new, body); XCTAssertNotNil(login, body)
            XCTAssertEqual(p.keeper.phase, .start, body)
            XCTAssertNil(try p.vault.load(), body)
        }
        server.play(nil)
        try p.make("work"); try p.make("gone")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        for body in [html, "{}", #"{"version":true}"#, #"{"version":7}"#] { // DELETE: it is sent again until the server says so
            server.play { $0.hasPrefix("DELETE /records") ? .answer(200, body) : nil }
            if p.hub.profiles.exists("gone") { p.hub.delete("gone") }
            await p.keeper.sync(.full)
            XCTAssertEqual(p.keeper.note.deleted.count, 1, body)
        }
        server.play(nil)
        await p.keeper.sync(.full)
        XCTAssertEqual(live, 1)
        XCTAssertTrue(p.keeper.note.deleted.isEmpty)
        // Erasing the account and a new password: not done.
        server.play { $0 == "DELETE " || $0 == "POST /password" ? .answer(200, html) : nil }
        let erased = await p.keeper.deleteAccount("correct horse"), changed = await p.keeper.changePassword("correct horse", "another password")
        XCTAssertNotNil(erased); XCTAssertNotNil(changed)
        XCTAssertEqual(p.keeper.phase, .open)
        XCTAssertNotNil(try p.vault.load()?.session)
        server.play(nil)
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
    }

    func testAConflictIsNamedAtLogOutAndSettledByTheNextSync() async throws {
        let p = phone()
        try p.make("work", url: "https://old.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("work", "https://new.example/"); p.keeper.touch("work")
        server.play { $0.hasPrefix("PUT") ? .answer(409, #"{"error":"Another version was saved first.","version":9}"#) : nil }
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, _) = end else { return XCTFail("\(end)") }
        XCTAssertEqual(names, ["work"])
        XCTAssertEqual(p.names, ["work"])
        server.play(nil)
        let again = await p.keeper.logOut()
        XCTAssertEqual(again, .done)
        XCTAssertEqual(p.names, [])
    }

    /// A first version that the server has already, from a phone that is replaced: nobody can say it has this content.
    func testAFirstVersionThatTheServerHasStays() async throws {
        let p = phone(), q = phone("Two")
        await p.signUp("yash-1")
        try p.make("work", url: "https://one.example/")
        server.play { $0.hasPrefix("PUT") ? .breakAfter : nil }
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("work", "https://two.example/"); p.keeper.touch("work")
        server.play(nil)
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://one.example/")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://two.example/")
    }

    func testChangesMadeOfflineStayWhenAnotherDeviceTookOver() async throws {
        let p = phone(timeout: 1), q = phone("Two")
        try p.make("changed", url: "https://old.example/"); try p.make("same")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.play { _ in .breakBefore }
        p.hub.profiles.setLastUrl("changed", "https://new.example/"); p.keeper.touch("changed")
        p.keeper.touch("same") // used, and as it was
        await p.keeper.sync(.full)
        server.play(nil)
        server.pass(60)
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["changed"])
        XCTAssertEqual(p.keeper.note.kept.map(\.name), ["changed"])
    }

    func testALostAnswerIsNoConflict() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("work", "https://two.example/"); p.keeper.touch("work")
        server.play { $0.hasPrefix("PUT") ? .breakAfter : nil }
        await p.keeper.sync(.full)
        p.hub.profiles.setLastUrl("work", "https://three.example/"); p.keeper.touch("work") // and on it goes
        server.play(nil)
        let all = await p.keeper.sync(.full)
        check(all)
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://three.example/", "its own older version does not replace it")
        XCTAssertEqual(p.hub.profiles.version("work"), 3)
        XCTAssertEqual(live, 1)
    }

    func testTooBigIsNamedAndStays() async throws {
        let p = phone(), q = phone("Two")
        try p.make("big"); try p.make("small")
        await p.signUp("yash-1")
        let id = try p.hub.profiles.needAccountID("big")
        server.play { $0 == "PUT /records/" + id ? .answer(413, #"{"error":"This profile is too big to back up (6 MB at most).","code":"big"}"#) : nil }
        let all = await p.keeper.sync(.full)
        check(!all)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["big"])
        server.forget()
        await p.keeper.sync(.full)
        XCTAssertFalse(server.asked.contains { $0.hasPrefix("PUT") }, "not tried again before it changes")
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, _) = end else { return XCTFail() }
        XCTAssertEqual(names, ["big"])
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["big"])
    }

    /// The bookmarks and the rest of the shared record follow the rules of a profile.
    func testBookmarksThatAreNotSavedAreNamedAndKept() async throws {
        let odd: [(String, AccountServer.Trick)] = [("409", .answer(409, #"{"error":"Another version was saved first.","version":9}"#)),
                                                    ("500", .answer(500, "")), ("another version", .answer(200, #"{"version":9}"#))]
        for (what, trick) in odd {
            server.change("yash-1") { $0 = nil }
            let p = phone(timeout: 2), q = phone("Two")
            let a = Page(url: "https://a.example/", title: "A"), b = Page(url: "https://b.example/", title: "B")
            await p.signUp("yash-1")
            p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
            await p.keeper.sync(.full)
            p.hub.setBookmarks([b, a]); p.keeper.touchBookmarks()
            server.play { $0.hasPrefix("PUT") ? trick : nil }
            let end = await p.keeper.logOut()
            guard case .unsaved(let names, _) = end else { XCTFail("logged out after \(what)"); continue }
            XCTAssertEqual(names, ["bookmarks"], what)
            XCTAssertEqual(p.hub.profiles.bookmarks(), [b, a], what)

            server.pass(60)
            await q.logIn("yash-1")
            await q.keeper.sync(.look)
            server.play(nil)
            await p.keeper.sync(.look)
            XCTAssertEqual(p.keeper.phase, .moved, what)
            XCTAssertEqual(p.hub.profiles.bookmarks(), [b, a], "\(what): a replaced device keeps them")
            server.pass(60)
            await p.logIn("yash-1")
            await p.keeper.sync(.look)
            await p.keeper.sync(.full)
            XCTAssertEqual(Set(p.hub.profiles.bookmarks().map(\.url)), [a.url, b.url], what)
        }
    }

    /// Log out removes the profiles, so what changed while it was syncing has to go too, or be named.
    func testAChangeMadeWhileLoggingOutIsNotLost() async throws {
        for again in [false, true] {
            server.change("yash-1") { $0 = nil }
            let p = phone()
            try p.make("work", url: "https://one.example/")
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            p.hub.profiles.setLastUrl("work", "https://two.example/"); p.keeper.touch("work")
            var n = 0
            p.keeper.fuse = { [p] step in
                guard step == "before sending", again || n == 0 else { return }
                n += 1
                p.hub.profiles.setLastUrl("work", "https://three.example/\(n)"); p.keeper.touch("work")
            }
            let end = await p.keeper.logOut()
            if again {
                guard case .unsaved(let names, _) = end else { return XCTFail("logged out while it kept changing") }
                XCTAssertEqual(names, ["work"])
                XCTAssertEqual(p.names, ["work"])
                continue
            }
            XCTAssertEqual(end, .done)
            server.pass(60)
            let q = phone("Two")
            await q.logIn("yash-1")
            await q.keeper.sync(.look)
            XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://three.example/1")
        }
    }

    func testAProfileThatCannotBeFetchedIsSaidAndFetchedLater() async throws {
        let p = phone()
        try p.make("a"); try p.make("b")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let id = p.hub.profiles.accountID("a")!
        server.pass(60)
        let q = phone("Two")
        await q.logIn("yash-1")
        server.play { $0 == "GET /records/" + id ? .answer(500, "") : nil }
        let all = await q.keeper.sync(.look)
        check(!all, "not all of them are here")
        XCTAssertEqual(q.names, ["b"])
        XCTAssertEqual(q.keeper.unsynced.count, 1)
        server.play(nil)
        let later = await q.keeper.sync(.full)
        check(later)
        XCTAssertEqual(q.names, ["a", "b"])
    }

    func testCancelDoesNotWaitForADownloadThatHangs() async throws {
        let p = phone()
        try p.make("a")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.pass(60)
        let q = phone("Two", timeout: 30)
        await q.logIn("yash-1")
        server.play { $0.hasPrefix("GET /records/") ? .hang : nil }
        server.forget()
        let fetching = Task { await q.keeper.sync(.look) }
        for _ in 0..<200 where !server.asked.contains(where: { $0.hasPrefix("GET /records/") }) { try await Task.sleep(for: .milliseconds(20)) }
        let start = Date()
        await q.keeper.cancelJoining()
        XCTAssertLessThan(Date().timeIntervalSince(start), 5)
        XCTAssertEqual(q.keeper.phase, .start)
        XCTAssertEqual(q.names, [])
        _ = await fetching.value
    }

    // MARK: another data key

    func testAnAccountDeletedElsewhereAndItsNameTakenAgain() async throws {
        let p = phone(), q = phone("Two")
        try p.make("a", url: "https://a.example/"); try p.make("b")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let ids = p.names.compactMap(p.hub.profiles.accountID)
        server.change("yash-1") { $0 = nil }
        await q.signUp("yash-1") // the same name and even the same password, another key
        try q.make("theirs")
        await q.keeper.sync(.full)
        server.pass(60)
        await p.keeper.sync(.full)
        XCTAssertTrue(p.keeper.needsLogin)
        XCTAssertEqual(p.names, ["a", "b"])
        await p.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.names, ["a", "b", "theirs"])
        XCTAssertEqual(live, 3)
        XCTAssertTrue(Set(p.names.compactMap(p.hub.profiles.accountID)).isDisjoint(with: ids), "new ids")
        XCTAssertEqual(p.names.map { p.hub.profiles.version($0) }, [1, 1, 1])
    }

    /// An id and a version say nothing across keys, even when the other account lists the very same id.
    func testTheSameIdUnderAnotherKeyIsAnotherProfile() async throws {
        let p = phone(), q = phone("Two")
        try p.make("a", url: "https://mine.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let id = p.hub.profiles.accountID("a")!
        server.change("yash-1") { $0 = nil }
        await q.signUp("yash-1")
        let data = try XCTUnwrap(try q.vault.load()?.data)
        let theirs = try RecordFile(id: id, version: 1, plain: SharedProfile(name: "a", lastURL: "https://theirs.example/").json(), data: data)
        server.change("yash-1") { $0!.records[id] = .init(version: 1, bytes: theirs.sealed) }
        server.pass(60)
        await p.logIn("yash-1")
        await p.keeper.sync(.look)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["a", "a-2"])
        XCTAssertEqual(p.hub.profiles.lastUrl("a"), "https://theirs.example/")
        XCTAssertEqual(p.hub.profiles.lastUrl("a-2"), "https://mine.example/", "not taken for the same one, and not lost")
        XCTAssertEqual(server.account("yash-1")?.records[id]?.bytes, theirs.sealed, "and nothing was written over theirs")
        XCTAssertEqual(live, 2)
    }

    func testAnIdTheServerDoesNotListIsNewToIt() async throws {
        let p = phone()
        try p.make("a")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let id = p.hub.profiles.accountID("a")!
        server.change("yash-1") { $0!.records[id] = nil }
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["a"])
        XCTAssertNotEqual(p.hub.profiles.accountID("a"), id)
        XCTAssertEqual(p.hub.profiles.version("a"), 1)
        XCTAssertEqual(live, 1)
    }

    /// Logins that wait for a first opening are nowhere else on the phone.
    func testWaitingLoginsOutliveTheirAccount() async throws {
        let cookie = WebCookie(name: "sid", value: "kept", domain: "example.com", hostOnly: true, expires: 4_000_000_000)
        let p = phone(), q = phone("Two")
        await p.signUp("yash-1")
        let data = try XCTUnwrap(try p.vault.load()?.data), id = RecordFile.newID()
        let sealed = try RecordFile(id: id, version: 1, plain: SharedProfile(name: "work", cookies: [cookie]).json(), data: data).sealed
        server.change("yash-1") { $0!.records[id] = .init(version: 1, bytes: sealed) }
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertTrue(q.hub.profiles.flag("work", Profiles.waiting))

        let shared = try await q.hub.pack("work", ShareChoice())
        XCTAssertEqual(shared.cookies, [cookie], "sharing one that was never opened")

        let no = await q.keeper.deleteAccount("correct horse")
        XCTAssertNil(no)
        XCTAssertEqual(q.keeper.phase, .start)
        XCTAssertNil(server.account("yash-1"))
        XCTAssertEqual(q.names, ["work"])
        q.restart()
        await q.signUp("yash-2")
        let all = await q.keeper.sync(.full)
        check(all, "\(q.keeper.unsynced)")
        server.pass(60)
        await p.logIn("yash-2")
        await p.keeper.sync(.look)
        let there = try XCTUnwrap(p.hub.profiles.record("work"))
        let opened = await p.keeper.open(there)
        XCTAssertEqual(opened?.profile.cookies, [cookie])
    }

    func testAWaitingRecordThatNoKeyOpensIsNamedAndNeverDropped() async throws {
        let p = phone()
        try p.make("work")
        let lost = try RecordFile(id: RecordFile.newID(), version: 3, plain: SharedProfile(name: "work").json(), data: AccountKeys.random(32))
        try p.hub.profiles.saveRecord("work", lost)
        try p.hub.profiles.setAccountID("work", lost.id)
        p.hub.profiles.setFlag("work", Profiles.waiting, true)
        await p.signUp("yash-1")
        let all = await p.keeper.sync(.full)
        check(!all)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"])
        XCTAssertEqual(p.hub.profiles.record("work"), lost)
        XCTAssertEqual(live, 0, "an empty one is not sent in its place")
        p.hub.open("work")
        for _ in 0..<100 where !p.hub.live.isEmpty { try await Task.sleep(for: .milliseconds(20)) }
        XCTAssertTrue(p.hub.live.isEmpty)
        XCTAssertTrue(p.hub.state.message?.contains("locked with the key") == true, p.hub.state.message ?? "nothing said")
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, _) = end else { return XCTFail() }
        XCTAssertEqual(names, ["work"])
    }

    // MARK: logging out, deleting

    func testLoggingOutWithoutTheServer() async throws {
        let p = phone(timeout: 1)
        try p.make("work"); try p.make("home")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.setPinned("work", true)
        server.play { _ in .breakBefore }
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, let why) = end else { return XCTFail() }
        XCTAssertEqual(names, ["home", "work"], "nobody can say that the account is still there")
        XCTAssertTrue(p.keeper.unsure, "the screen must not say that all of them have changes")
        XCTAssertEqual(why, AccountFault.offline.errorDescription)
        XCTAssertEqual(p.names.count, 2)
        let anyway = await p.keeper.logOut(anyway: true)
        XCTAssertEqual(anyway, .done)
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(p.keeper.phase, .start)
        XCTAssertNil(try p.vault.load())
    }

    func testDeletingTheAccountLeavesTheProfiles() async throws {
        let p = phone()
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let wrong = await p.keeper.deleteAccount("not the password")
        XCTAssertNotNil(wrong)
        XCTAssertNotNil(server.account("yash-1"))
        XCTAssertEqual(p.keeper.phase, .open)
        let no = await p.keeper.deleteAccount("correct horse")
        XCTAssertNil(no)
        XCTAssertNil(server.account("yash-1"))
        XCTAssertEqual(p.names, ["work"])
        XCTAssertEqual(p.keeper.phase, .start)
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(live, 1)
    }

    // MARK: stopped between any two steps

    /// Run `work` again and again, stopped one step later each time, and once to the end. After each stop wisp starts again.
    private func stopEverywhere(_ setUp: () async throws -> Phone, _ work: (Phone) async -> Void, _ after: (Phone, String) async throws -> Void) async throws -> Int {
        var n = 0
        while true {
            let p = try await setUp()
            var left = n, at: String?
            p.keeper.fuse = { step in
                if at != nil { throw Killed() }
                if left == 0 { at = step; throw Killed() }
                left -= 1
            }
            await work(p)
            p.keeper.fuse = { _ in }
            p.restart()
            try await after(p, at ?? "the end")
            guard at != nil else { return n }
            n += 1
            if n > 200 { XCTFail("no end"); return n }
        }
    }

    func testStoppedAnywhereInAFirstUpload() async throws {
        let steps = try await stopEverywhere({
            server.change("yash-1") { $0 = nil }
            let p = phone()
            for n in ["a", "b", "c"] { try p.make(n, url: "https://\(n).example/") }
            p.hub.setBookmarks([Page(url: "https://m.example/", title: "M")])
            return p
        }, { p in
            _ = await p.keeper.makeAccount("yash-1", "correct horse")
            p.keeper.codeSaved()
            await p.keeper.sync(.full)
        }, { p, at in
            XCTAssertEqual(p.names, ["a", "b", "c"], at)
            for n in p.names { XCTAssertEqual(p.hub.profiles.lastUrl(n), "https://\(n).example/", at) }
            if p.keeper.phase == .start, server.account("yash-1") != nil { // stopped before the login was noted
                server.pass(60)
                await p.logIn("yash-1")
                guard case .code(let code) = p.keeper.phase else { return XCTFail("the recovery code was never shown, after \(at)") }
                XCTAssertNotNil(RecoveryCode.read(code))
            } else if p.keeper.phase == .start { _ = await p.keeper.makeAccount("yash-1", "correct horse") }
            p.keeper.codeSaved()
            let all = await p.keeper.sync(.full)
            check(all, "after \(at): \(p.keeper.problem ?? "") \(p.keeper.unsynced)")
            XCTAssertEqual(live, 3, "each once, after \(at)")
            XCTAssertEqual(p.names, ["a", "b", "c"], at)
        })
        XCTAssertGreaterThan(steps, 15)
    }

    func testStoppedAnywhereInASync() async throws {
        let steps = try await stopEverywhere({
            server.change("yash-1") { $0 = nil }
            let p = phone()
            for n in ["changed", "deleted", "gone", "newer"] { try p.make(n) }
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            let ids = Dictionary(uniqueKeysWithValues: p.names.map { ($0, p.hub.profiles.accountID($0)!) }), data = try p.vault.load()!.data!
            let newer = try RecordFile(id: ids["newer"]!, version: 2, plain: SharedProfile(name: "clash", lastURL: "https://account.example/").json(), data: data)
            server.change("yash-1") {
                $0!.records[ids["gone"]!] = .init(version: 2, bytes: Data(), gone: true)
                $0!.records[newer.id] = .init(version: 2, bytes: newer.sealed)
            }
            try p.make("clash", url: "https://phone.example/")
            p.hub.profiles.setLastUrl("changed", "https://changed.example/"); p.keeper.touch("changed")
            p.hub.delete("deleted")
            return p
        }, { p in await p.keeper.sync(.full) }, { p, at in
            let all = await p.keeper.sync(.full)
            check(all, "after \(at): \(p.keeper.problem ?? "") \(p.keeper.unsynced)")
            XCTAssertEqual(p.names, ["changed", "clash", "clash-2"], at)
            XCTAssertEqual(p.hub.profiles.lastUrl("changed"), "https://changed.example/", at)
            XCTAssertEqual(p.hub.profiles.lastUrl("clash"), "https://account.example/", at)
            XCTAssertEqual(p.hub.profiles.lastUrl("clash-2"), "https://phone.example/", at)
            XCTAssertEqual(live, 3, at)
        })
        XCTAssertGreaterThan(steps, 12)
    }

    func testStoppedAnywhereWhileMovingOut() async throws {
        let steps = try await stopEverywhere({
            server.change("yash-1") { $0 = nil }
            let p = phone(), q = phone("Two")
            for n in ["a", "b"] { try p.make(n) }
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            try p.make("new")
            await q.logIn("yash-1")
            return p
        }, { p in await p.keeper.sync(.look) }, { p, at in
            if p.keeper.phase != .moved { await p.keeper.sync(.look) }
            XCTAssertEqual(live, 3, "all of them are on the server, after \(at)")
            // Stopped after the session was given up, what is left is asked for at the first screen; nothing is lost either way.
            XCTAssertEqual(p.names, [], at)
            XCTAssertTrue(p.keeper.phase == .moved, at)
        })
        XCTAssertGreaterThan(steps, 8)
    }

    func testStoppedAnywhereWhileLoggingOut() async throws {
        _ = try await stopEverywhere({
            server.change("yash-1") { $0 = nil }
            let p = phone()
            for n in ["a", "b"] { try p.make(n) }
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            return p
        }, { p in _ = await p.keeper.logOut() }, { p, at in
            p.keeper.start()
            if p.keeper.phase == .leaving || p.keeper.phase == .start {
                for _ in 0..<100 where p.keeper.phase != .start { try await Task.sleep(for: .milliseconds(20)) }
                XCTAssertEqual(p.names, [], at)
                XCTAssertEqual(p.keeper.phase, .start, at)
            } else { XCTAssertEqual(p.names, ["a", "b"], at) }
            XCTAssertEqual(live, 2, at)
        })
    }

    /// Logging in with another account's profiles, stopped anywhere: every login that waits stays readable.
    func testStoppedAnywhereWhileMovingToAnotherAccount() async throws {
        let cookie = WebCookie(name: "sid", value: "kept", domain: "example.com", hostOnly: true, expires: 4_000_000_000)
        _ = try await stopEverywhere({
            server.change("yash-1") { $0 = nil }
            server.change("yash-2") { $0 = nil }
            let p = phone()
            await p.signUp("yash-1")
            let data = try p.vault.load()!.data!
            for n in ["a", "b"] {
                let file = try RecordFile(id: RecordFile.newID(), version: 1, plain: SharedProfile(name: n, cookies: [cookie]).json(), data: data)
                server.change("yash-1") { $0!.records[file.id] = .init(version: 1, bytes: file.sealed) }
            }
            await p.keeper.sync(.full)
            _ = await p.keeper.deleteAccount("correct horse")
            return p
        }, { p in
            _ = await p.keeper.makeAccount("yash-2", "correct horse")
            p.keeper.codeSaved()
            await p.keeper.sync(.full)
        }, { p, at in
            if p.keeper.phase == .start {
                server.pass(60)
                await p.logIn("yash-2")
            }
            p.keeper.codeSaved()
            let all = await p.keeper.sync(.full)
            check(all, "after \(at): \(p.keeper.unsynced)")
            for n in ["a", "b"] {
                let record = await p.keeper.open(try XCTUnwrap(p.hub.profiles.record(n), at))
                XCTAssertEqual(record?.profile.cookies, [cookie], at)
            }
            XCTAssertEqual(server.account("yash-2")?.records.count, 2, at)
        })
    }

    // MARK: many

    func testThreeHundredProfiles() async throws {
        let p = phone()
        await p.signUp("yash-1")
        let data = try XCTUnwrap(try p.vault.load()?.data)
        for n in 0..<300 {
            let file = try RecordFile(id: RecordFile.newID(), version: 1, plain: SharedProfile(name: "p\(n)", cookies: [WebCookie(name: "a", value: "b", domain: "example.com", hostOnly: true, expires: 4_000_000_000)]).json(), data: data)
            server.change("yash-1") { $0!.records[file.id] = .init(version: 1, bytes: file.sealed) }
        }
        server.pass(60)
        let q = phone("Two")
        await q.logIn("yash-1")
        let start = Date()
        await q.keeper.sync(.look)
        let took = Date().timeIntervalSince(start)
        print("wisp test: 300 profiles arrived in \(took) s")
        XCTAssertEqual(q.names.count, 300)
        XCTAssertEqual(q.keeper.phase, .open)
        XCTAssertLessThan(took, 60)
        server.forget()
        await q.keeper.sync(.full)
        XCTAssertEqual(server.asked.count, 2)
        let out = await q.keeper.logOut()
        XCTAssertEqual(out, .done)
        XCTAssertEqual(q.names, [])
        XCTAssertEqual(live, 300)
    }
}
