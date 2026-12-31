import UIKit
import WebKit
import XCTest
@testable import Wisp

/// A site on this device that signs in and out with cookies, and keeps what each request carried.
private final class SignInSite: @unchecked Sendable {
    private var server: LocalServer!
    private let got = Shared<[(path: String, cookie: String)]>([])
    var requests: [(path: String, cookie: String)] { got.value.filter { !$0.path.contains("icon") } }
    /// What the latest request for `path` carried, nil when it never came.
    func cookie(_ path: String) -> String? { requests.last { $0.path == path }?.cookie }
    var port: Int { server.port }
    var origin: String { "http://127.0.0.1:\(port)" }
    /// This Mac by its name: unlike 127.0.0.1, which iOS never proxies, this goes where a proxy says.
    var far: String { "http://\(ProcessInfo.processInfo.hostName):\(port)" }
    /// The ports of the connections that came.
    var callers: [Int] { server.callers }

    init() throws {
        server = try LocalServer { [got] w in
            let head = try await w.head()
            guard head.hasSuffix("\r\n\r\n") else { return }
            let path = head.split(separator: " ").dropFirst().first.map(String.init) ?? ""
            let cookie = head.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("cookie:") }.map { $0.dropFirst(7).trimmingCharacters(in: .whitespaces) } ?? ""
            got.change { $0.append((path, cookie)) }
            // /in/x signs in until the browser closes, /keep/x for an hour, /out signs out.
            let value = path.split(separator: "/").dropFirst().first.map(String.init) ?? ""
            var set = ""
            if path.hasPrefix("/in/") { set = "Set-Cookie: sid=\(value); Path=/; HttpOnly\r\n" }
            if path.hasPrefix("/keep/") { set = "Set-Cookie: sid=\(value); Path=/; Max-Age=3600\r\n" }
            if path == "/out" { set = "Set-Cookie: sid=; Path=/; Max-Age=0\r\n" }
            let body = "<!doctype html><title>x</title><p>hello"
            try await w.write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n\(set)Cache-Control: no-store\r\nConnection: close\r\nContent-Length: \(body.utf8.count)\r\n\r\n\(body)", end: true)
        }
    }

    func stop() { server.stop() }
}

private struct WeakStore {
    weak var store: WKWebsiteDataStore?
    init(_ store: WKWebsiteDataStore?) { self.store = store }
}

/// Cookies with no end date last only as long as their data store does, and a sleeping profile has none. Real WebKit.
@MainActor
final class SessionCookieTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var site: SignInSite!
    private var accounts: AccountServer?
    private var phones: [Phone] = []

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-cookies-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        site = try SignInSite()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        phones.forEach { $0.end() }
        phones = []
        accounts?.stop()
        site.stop()
    }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    private func page(_ hub: Hub) throws -> WKWebView {
        let container = UIView()
        hub.mount(into: container)
        return try XCTUnwrap(container.subviews.first as? WKWebView)
    }

    /// Wake `name` and load `path`, or with no path whatever it showed last. Returns what the request carried.
    @discardableResult
    private func visit(_ name: String, _ path: String? = nil, on other: Hub? = nil, file: StaticString = #filePath, line: UInt = #line) async throws -> String {
        let hub = other ?? self.hub!
        try hub.profiles.create(name)
        let expected = path ?? hub.profiles.lastUrl(name).flatMap { URL(string: $0)?.path } ?? "/"
        let before = site.requests.count
        if let path { hub.profiles.setLastUrl(name, site.origin + path) }
        let asleep = hub.live[name] == nil
        hub.open(name)
        if !asleep, let path { hub.go(site.origin + path) }
        try await wait("a request for \(expected)", file: file, line: line) { site.requests.dropFirst(before).contains { $0.path == expected } }
        try await wait("the page", file: file, line: line) { hub.live[name].map { !$0.view.isLoading && !$0.filling } ?? false }
        return site.requests.dropFirst(before).first { $0.path == expected }?.cookie ?? "nothing came"
    }

    /// Put a profile to sleep and wait until its store is gone, then take what WebKit still remembers of it: from then
    /// on only what wisp saved is left.
    private func sleep(_ name: String, on other: Hub? = nil, file: StaticString = #filePath, line: UInt = #line) async throws {
        let hub = other ?? self.hub!
        weak var store = hub.live[name]?.view.configuration.websiteDataStore
        hub.sleep(name, snapshot: false)
        try await wait("the store of \(name) to be let go", file: file, line: line) { store == nil }
        try await forgetMemory(name, on: hub)
    }

    /// What lived only in memory goes, as when wisp is stopped or no profile is awake. With another one awake WebKit
    /// would keep it, and a test would pass or fail by what else happens to be open.
    private func forgetMemory(_ name: String, on other: Hub? = nil) async throws {
        let id = try XCTUnwrap((other ?? hub!).profiles.existingStoreID(name))
        let store = WKWebsiteDataStore(forIdentifier: id) // wisp does not watch this one
        for c in await store.httpCookieStore.allCookies() where c.isSessionOnly { await store.httpCookieStore.deleteCookie(c) }
    }

    /// As after wisp was stopped and started.
    private func restart() { hub = Hub(profiles: Profiles(root: root), hostsText: "") }

    // MARK: staying signed in

    /// WebKit writes a cookie with an end date to disk a moment after the page that had it closes, and drops what it has
    /// not written when the data store goes. So a store that had a page is not let go at once.
    func testACookieWithAnEndDateOutlivesASleepRightAfterItIsSet() async throws {
        var lost: [String] = []
        for round in 0..<3 {
            let names = ["a\(round)", "b\(round)", "c\(round)"]
            for name in names { try await visit(name, "/keep/\(name)") }
            let stores = names.map { name in WeakStore(hub.live[name]?.view.configuration.websiteDataStore) }
            try await Task.sleep(for: .milliseconds(500)) // nobody closes a page the instant it is in
            hub.closeAll()
            try await wait("the stores to be let go") { stores.allSatisfy { $0.store == nil } }
            for name in names {
                let cookies = try await hub.cookieStore(for: name).httpCookieStore.allCookies()
                if !cookies.contains(where: { $0.value == name }) { lost.append(name) }
            }
        }
        XCTAssertEqual(lost, [])
    }


    func testASleepingProfileStaysSignedIn() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testSignedInAfterWispStartsAgain() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        restart()
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testASleepingProfileIsStillSignedInAfterAnotherSleep() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        try await visit("a", "/one")
        try await sleep("a")
        let carried = try await visit("a", "/two")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testAnAddedProfileArrivesSignedInLongAfterItWasAdded() async throws {
        let name = try await hub.adopt(SharedProfile(name: "theirs", cookies: [WebCookie(name: "sid", value: "given", domain: "127.0.0.1", hostOnly: true)],
                                                     lastURL: site.origin + "/in-it"))
        try await Task.sleep(for: .seconds(2))
        try await forgetMemory(name)
        restart()
        let carried = try await visit(name)
        XCTAssertEqual(carried, "sid=given")
    }

    func testASleepingProfileSharesItsSessionCookies() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        restart()
        let shared = try await hub.pack("a", ShareChoice())
        XCTAssertEqual(shared.cookies.map(\.value), ["mine"])
        XCTAssertFalse(hub.state.live.contains("a"), "packing must not wake it")
    }

    func testEachProfileGetsItsOwnCookiesOnly() async throws {
        try await visit("a", "/in/from-a")
        try await visit("b", "/in/from-b")
        try await sleep("a")
        try await sleep("b")
        restart()
        let a = try await visit("a", "/a")
        let b = try await visit("b", "/b")
        let c = try await visit("c", "/c")
        XCTAssertEqual([a, b, c], ["sid=from-a", "sid=from-b", ""])
    }

    // MARK: what was removed or replaced stays so

    func testASiteThatSignedOutStaysSignedOut() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        let before = try await visit("a", "/before")
        XCTAssertEqual(before, "sid=mine")
        try await visit("a", "/out")
        try await sleep("a")
        restart()
        let after = try await visit("a", "/after")
        XCTAssertEqual(after, "")
    }

    func testAPageThatRemovedItsCookieDoesNotGetItBack() async throws {
        try await visit("a", "/first")
        _ = try await page(hub).evaluateJavaScript("document.cookie = 'theme=dark; path=/'; 1")
        try await sleep("a")
        let before = try await visit("a", "/before")
        XCTAssertEqual(before, "theme=dark")
        _ = try await page(hub).evaluateJavaScript("document.cookie = 'theme=; path=/; max-age=0'; 1")
        try await sleep("a") // at once: the store is let go with the removal fresh
        let after = try await visit("a", "/after")
        XCTAssertEqual(after, "")
    }

    func testClearedDataStaysCleared() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        let store = try hub.dataStore(for: "a")
        try await wait("the saved cookie back") { await store.httpCookieStore.allCookies().count == 1 }
        await store.removeData(ofTypes: [WKWebsiteDataTypeCookies], modifiedSince: .distantPast)
        try await Task.sleep(for: .seconds(2))
        restart()
        let after = try await visit("a", "/after")
        XCTAssertEqual(after, "")
    }

    func testANewerValueIsTheOneThatStays() async throws {
        try await visit("a", "/in/old")
        try await sleep("a")
        try await visit("a", "/in/new")
        try await sleep("a")
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=new")
    }

    func testAnOlderSavedCookieDoesNotReplaceOneThatNowHasAnEndDate() async throws {
        try await visit("a", "/in/old")
        try await sleep("a")
        let before = try await visit("a", "/keep/new")
        XCTAssertEqual(before, "sid=old")
        try await sleep("a")
        restart()
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=new")
    }

    func testImportedCookiesWinOverSavedOnes() async throws {
        try await visit("a", "/in/old")
        try await sleep("a")
        restart()
        hub.profiles.setLastUrl("a", site.origin + "/imported")
        XCTAssertNil(hub.importCookies("a", "sid=pasted", site: site.origin))
        try await wait("the first request") { site.cookie("/imported") != nil }
        XCTAssertEqual(site.requests.first { $0.path == "/imported" }?.cookie, "sid=pasted")
        try await sleep("a")
        let later = try await visit("a", "/later")
        XCTAssertEqual(later, "sid=pasted")
    }

    // MARK: the store

    func testASleepingProfilesStoreIsStillLetGo() async throws {
        try await visit("a", "/in/mine")
        weak var store = hub.live["a"]?.view.configuration.websiteDataStore
        XCTAssertNotNil(store)
        hub.sleep("a", snapshot: false)
        try await wait("the store to be let go") { store == nil }
    }

    // MARK: the copy on disk

    private func copy(_ name: String) -> URL { hub.profiles.sessionCookieFile(name) }
    private var exists: (URL) -> Bool { { FileManager.default.fileExists(atPath: $0.path) } }

    func testTheCopyIsSealedOutOfBackupsAndItsKeyStaysOnThisPhone() async throws {
        try await visit("a", "/in/very-secret-value")
        try await sleep("a")
        try await wait("the copy") { exists(copy("a")) }
        let bytes = try Data(contentsOf: copy("a"))
        XCTAssertNil(bytes.range(of: Data("very-secret-value".utf8)), "the value is not to be read in it")
        XCTAssertNil(bytes.range(of: Data("127.0.0.1".utf8)), "nor the site")
        var folder = copy("a").deletingLastPathComponent()
        folder.removeAllCachedResourceValues()
        XCTAssertEqual(try folder.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)

        var out: CFTypeRef?
        let query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: SessionCookies.service,
                                    kSecReturnAttributes as String: true]
        XCTAssertEqual(SecItemCopyMatching(query as CFDictionary, &out), errSecSuccess)
        XCTAssertEqual((out as? [String: Any])?[kSecAttrAccessible as String] as? String, kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly as String)
    }

    func testTheCopyIsWrittenAndRemovedWhileThePageIsStillAwake() async throws {
        try await visit("a", "/in/mine")
        try await wait("the copy, with no sleep: wisp can be stopped at any time") { exists(copy("a")) }
        try await visit("a", "/out")
        try await wait("the copy to go when the site signs out") { !exists(copy("a")) }
    }

    func testDeletingAProfileDeletesItsCopyAndNothingWritesItAgain() async throws {
        try await visit("a", "/in/mine")
        try await wait("the copy") { exists(copy("a")) }
        let folder = hub.profiles.root.appendingPathComponent("a")
        hub.delete("a") // awake: its page's store is still being read
        try await Task.sleep(for: .seconds(2))
        XCTAssertFalse(exists(folder), "not even the folder is back")
    }

    func testARenamedProfileStaysSignedIn() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        XCTAssertTrue(hub.rename("a", "b"))
        restart()
        let carried = try await visit("b", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testACopyFromAnotherProfileIsNotPutBack() async throws {
        try await visit("a", "/in/from-a")
        try await sleep("a")
        try await visit("b", "/b")
        try await sleep("b")
        try await wait("the copy") { exists(copy("a")) }
        try FileManager.default.createDirectory(at: copy("b").deletingLastPathComponent(), withIntermediateDirectories: true)
        try FileManager.default.copyItem(at: copy("a"), to: copy("b"))
        let carried = try await visit("b", "/again")
        XCTAssertEqual(carried, "")
    }

    /// Cut short, rubbish, or nothing at all.
    private func damage(_ name: String, _ how: Int) throws {
        let whole = try Data(contentsOf: copy(name))
        try [whole.prefix(whole.count / 2), Data("not wisp's".utf8), Data()][how].write(to: copy(name))
    }

    func testADamagedCopyStillOpensTheProfileWhichCanSignInAgain() async throws {
        for how in 0..<3 {
            let name = "p\(how)"
            try await visit(name, "/in/mine")
            try await sleep(name)
            try await wait("the copy") { exists(copy(name)) }
            try damage(name, how)
            let carried = try await visit(name, "/after-\(how)")
            XCTAssertEqual(carried, "", "damage \(how), file now \((try? Data(contentsOf: copy(name)).count) ?? -1) bytes")
            try await visit(name, "/in/again")
            try await sleep(name)
            let later = try await visit(name, "/later-\(how)")
            XCTAssertEqual(later, "sid=again")
        }
    }

    func testAWriteThatWasNeverFinishedLeavesTheWholeCopyThatWasThere() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        try await wait("the copy") { exists(copy("a")) }
        // What a write in one step leaves when wisp is stopped in it: half a file beside the one that is there.
        try Data("half".utf8).write(to: copy("a").deletingLastPathComponent().appendingPathComponent(".dat.nosync1234.abcdef"))
        restart()
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    // MARK: what WebKit kept by itself

    func testWithAnotherProfileAwakeTheSavedCopyStaysOutOfWhatWasNeverLost() async throws {
        try await visit("other", "/other") // awake all along: WebKit keeps the memory of the one that sleeps
        try await visit("a", "/in/mine")
        _ = try await page(hub).evaluateJavaScript("document.cookie = 'theme=dark; path=/'; 1")
        try await wait("both in the copy") { (try? Data(contentsOf: copy("a")).count) ?? 0 > 0 }
        weak var store = hub.live["a"]?.view.configuration.websiteDataStore
        hub.sleep("a", snapshot: false)
        try await wait("the store to be let go") { store == nil }
        // One is removed without wisp hearing of it, so the copy still has it.
        let id = try XCTUnwrap(hub.profiles.existingStoreID("a"))
        do {
            let kept = WKWebsiteDataStore(forIdentifier: id)
            let had = await kept.httpCookieStore.allCookies()
            let theme = try XCTUnwrap(had.first { $0.name == "theme" }, "WebKit kept them")
            await kept.httpCookieStore.deleteCookie(theme)
        }
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine", "and the removed one did not come back")
    }

    func testAStaleCopyDoesNotReplaceANewerCookieThatWebKitKept() async throws {
        try await visit("a", "/in/old")
        try await sleep("a")
        // wisp was stopped before it wrote: the copy says "old", WebKit has "new" with an end date.
        let store = WKWebsiteDataStore(forIdentifier: try XCTUnwrap(hub.profiles.existingStoreID("a")))
        await store.httpCookieStore.setCookie(try XCTUnwrap(httpCookie(WebCookie(name: "sid", value: "new", domain: "127.0.0.1", hostOnly: true,
                                                                                 expires: 4_000_000_000, httpOnly: true))))
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=new")
    }

    // MARK: not before it is back

    func testAStoreThatIsReadBeforeItsCookiesAreBackDoesNotLoseThem() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        let store = try hub.dataStore(for: "a")
        await hub.sessionCookies.keep(store) // at once
        XCTAssertTrue(exists(copy("a")), "an empty store that had not got them yet did not write over the copy")
        try await Task.sleep(for: .seconds(2))
        try await forgetMemory("a")
        restart()
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testAProfilePutToSleepAsItWakesLosesNothingAndLoadsNothingLate() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        hub.profiles.setLastUrl("a", site.origin + "/woken")
        hub.open("a")
        hub.sleep("a", snapshot: false) // before its cookies are back
        try await Task.sleep(for: .seconds(2))
        XCTAssertNil(site.cookie("/woken"), "nothing loads for a page that is gone")
        let carried = try await visit("a", "/again")
        XCTAssertEqual(carried, "sid=mine")
    }

    func testAnAddressTypedAsAProfileWakesIsTheOneThatLoadsSignedIn() async throws {
        try await visit("a", "/in/mine")
        try await sleep("a")
        hub.open("a")
        hub.go(site.origin + "/typed")
        try await wait("the typed address") { site.cookie("/typed") != nil }
        XCTAssertEqual(site.requests.first { $0.path == "/typed" }?.cookie, "sid=mine")
    }

    // MARK: written down without waiting for WebKit to speak of it

    func testAPageThatIsClosedIsReadOnceMore() async throws {
        try await visit("a", "/in/mine")
        try await wait("the copy") { exists(copy("a")) }
        hub.sessionCookies.listening = false
        _ = try await page(hub).evaluateJavaScript("document.cookie = 'theme=dark; path=/'; 1")
        try await sleep("a")
        restart()
        let carried = try await visit("a", "/again")
        XCTAssertEqual(Set(carried.components(separatedBy: "; ")), ["sid=mine", "theme=dark"])
    }

    func testAnAddedProfileIsSavedByTheTimeItIsAdded() async throws {
        hub.sessionCookies.listening = false
        let name = try await hub.adopt(SharedProfile(name: "theirs", cookies: [WebCookie(name: "sid", value: "given", domain: "127.0.0.1", hostOnly: true)]))
        XCTAssertTrue(exists(copy(name)), "wisp can be stopped at once")
    }

    func testEveryCookieIsBackBeforeTheFirstRequest() async throws {
        let many = (0..<150).map { WebCookie(name: "c\($0)", value: "v", domain: "127.0.0.1", hostOnly: true) }
        let name = try await hub.adopt(SharedProfile(name: "many", cookies: many))
        try await Task.sleep(for: .seconds(2))
        try await forgetMemory(name)
        restart()
        let carried = try await visit(name, "/first")
        XCTAssertEqual(carried.components(separatedBy: "; ").count, 150)
    }

    // MARK: behind a proxy

    private func proxied(_ name: String, _ port: Int) throws {
        try hub.profiles.create(name)
        try hub.proxies.save(name, ProxySpec(kind: .http, host: "127.0.0.1", port: port, user: "u", pass: "pw"))
    }

    private func far(_ name: String, _ path: String) async throws -> String {
        let before = site.requests.count
        hub.profiles.setLastUrl(name, site.far + path)
        hub.open(name)
        try await wait("a request for \(path)") { site.requests.dropFirst(before).contains { $0.path == path } }
        try await wait("the page") { hub.live[name].map { !$0.view.isLoading && !$0.filling } ?? false }
        return site.requests.dropFirst(before).first { $0.path == path }?.cookie ?? "nothing came"
    }

    func testAProxiedProfileGetsItsCookiesBackAndGoesOnlyThroughItsProxy() async throws {
        let proxy = try FakeProxy()
        defer { proxy.stop() }
        try proxied("p", proxy.port)
        _ = try await far("p", "/in/mine")
        try await sleep("p")
        restart()
        let good = try await far("p", "/good")
        XCTAssertEqual(good, "sid=mine")
        try await sleep("p")
        try await wait("the copy") { exists(copy("p")) }
        try damage("p", 1) // and when they cannot be put back
        restart()
        let bad = try await far("p", "/damaged")
        XCTAssertEqual(bad, "")
        for caller in site.callers { XCTAssertTrue(proxy.ports.contains(caller), "a connection that was not the proxy's") }
    }

    func testACopyNeverMakesADeadOrLostProxyGoDirect() async throws {
        try await visit("p", "/in/mine") // direct: something to put back
        try await sleep("p")
        try proxied("p", 1) // and from now on a proxy that is not there
        hub.profiles.setLastUrl("p", site.far + "/around")
        let came = site.callers.count
        for how in 0..<2 {
            restart()
            if how == 1 { try damage("p", 0) }
            hub.open("p")
            try await Task.sleep(for: .seconds(2))
            hub.sleep("p", snapshot: false)
        }
        hub.proxies.forgetPassword("p") // lost: the profile does not even open
        restart()
        hub.open("p")
        _ = try await hub.cookieStore(for: "p")
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(site.callers.count, came)
    }

    // MARK: with an account

    private func phone(_ name: String) throws -> Phone {
        if accounts == nil { accounts = try AccountServer() }
        let p = Phone(accounts!.url, name)
        phones.append(p)
        return p
    }

    private func puts() -> [String] { accounts!.asked.filter { $0.hasPrefix("PUT ") && !$0.hasSuffix(RecordFile.common) } }

    func testTheAccountGetsASleepingProfilesSessionCookiesAndNothingWhenNothingChanged() async throws {
        let p = try phone("One")
        await p.signUp("yash-1")
        try await visit("work", "/in/mine", on: p.hub)
        try await sleep("work", on: p.hub)
        await p.keeper.sync(.full)
        var file = try XCTUnwrap(p.hub.profiles.record("work"))
        var record = await p.keeper.open(file)
        XCTAssertEqual(record?.profile.cookies.map(\.value), ["mine"])
        let version = file.version

        p.restart()
        accounts!.forget()
        p.keeper.touch("work") // it is read again, and is as the account has it
        await p.keeper.sync(.full)
        XCTAssertEqual(puts(), [], "nothing changed")
        file = try XCTUnwrap(p.hub.profiles.record("work"))
        record = await p.keeper.open(file)
        XCTAssertEqual(file.version, version)
        XCTAssertEqual(record?.profile.cookies.map(\.value), ["mine"])

        // And awake again, with the cookies put back: still nothing to send.
        try await visit("work", "/again", on: p.hub)
        p.keeper.touch("work")
        await p.keeper.sync(.full)
        let sent = p.hub.profiles.record("work")
        record = await p.keeper.open(try XCTUnwrap(sent))
        XCTAssertEqual(record?.profile.cookies.map(\.value), ["mine"])
    }

    func testLoggingOutAndMovingToAnotherDeviceDeleteTheCopies() async throws {
        let p = try phone("One"), q = try phone("Two")
        await p.signUp("yash-1")
        try await visit("work", "/in/mine", on: p.hub)
        let folder = p.hub.profiles.root.appendingPathComponent("work")
        try await wait("the copy") { exists(p.hub.profiles.sessionCookieFile("work")) }
        let out = await p.keeper.logOut()
        XCTAssertEqual(out, .done)
        try await Task.sleep(for: .seconds(1))
        XCTAssertFalse(exists(folder))

        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        let carried = try await visit("work", "/back", on: p.hub)
        XCTAssertEqual(carried, "sid=mine", "logged in again, the profile comes back signed in")
        await p.keeper.sync(.full) // only what was backed up leaves this phone
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        try await Task.sleep(for: .seconds(1))
        XCTAssertFalse(exists(folder))
    }

    func testWhatAnotherDeviceChangedWinsOverTheSavedCopy() async throws {
        let p = try phone("One")
        await p.signUp("yash-1")
        try await visit("work", "/in/old", on: p.hub)
        try await sleep("work", on: p.hub)
        await p.keeper.sync(.full)
        let file = try XCTUnwrap(p.hub.profiles.record("work"))
        let data = try XCTUnwrap(try p.vault.load()?.data)
        let newer = SharedProfile(name: "work", cookies: [WebCookie(name: "sid", value: "new", domain: "127.0.0.1", hostOnly: true)], lastURL: site.origin + "/last")
        let next = try RecordFile(id: file.id, version: file.version + 1, plain: newer.json(), data: data)
        accounts!.change("yash-1") { $0!.records[file.id] = .init(version: next.version, bytes: next.sealed) }
        await p.keeper.sync(.full)
        let carried = try await visit("work", "/again", on: p.hub)
        XCTAssertEqual(carried, "sid=new")
    }

    func testAProfileFromTheAccountIsSavedBeforeItStopsWaiting() async throws {
        let q = try phone("Two")
        await q.signUp("yash-1")
        let data = try XCTUnwrap(try q.vault.load()?.data)
        let given = SharedProfile(name: "work", cookies: [WebCookie(name: "sid", value: "given", domain: "127.0.0.1", hostOnly: true)])
        let file = try RecordFile(id: RecordFile.newID(), version: 1, plain: given.json(), data: data)
        accounts!.change("yash-1") { $0!.records[file.id] = .init(version: 1, bytes: file.sealed) }
        await q.keeper.sync(.full)
        q.hub.sessionCookies.listening = false
        try await q.hub.settle("work")
        XCTAssertFalse(q.hub.profiles.flag("work", Profiles.waiting))
        XCTAssertTrue(exists(q.hub.profiles.sessionCookieFile("work")))
    }

    func testAProfileFromTheAccountStaysSignedInWhenItSleeps() async throws {
        let q = try phone("Two")
        await q.signUp("yash-1")
        let data = try XCTUnwrap(try q.vault.load()?.data)
        let given = SharedProfile(name: "work", cookies: [WebCookie(name: "sid", value: "given", domain: "127.0.0.1", hostOnly: true)], lastURL: site.origin + "/last")
        let file = try RecordFile(id: RecordFile.newID(), version: 1, plain: given.json(), data: data)
        accounts!.change("yash-1") { $0!.records[file.id] = .init(version: 1, bytes: file.sealed) }
        await q.keeper.sync(.full)
        let first = try await visit("work", on: q.hub)
        XCTAssertEqual(first, "sid=given")
        try await sleep("work", on: q.hub)
        q.restart()
        let later = try await visit("work", "/later", on: q.hub)
        XCTAssertEqual(later, "sid=given")
    }
}
