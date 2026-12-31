import UIKit
import WebKit
import XCTest
@testable import Wisp

/// A site on this device that counts every connection, for "nothing was asked of it".
final class CountingSite: @unchecked Sendable {
    private var server: LocalServer!
    private let got = Shared<[(path: String, cookie: String)]>([])
    var requests: [(path: String, cookie: String)] { got.value.filter { !$0.path.contains("icon") } }
    var callers: [Int] { server.callers }
    var port: Int { server.port }
    var origin: String { "http://127.0.0.1:\(port)" }
    /// This Mac by its name: unlike 127.0.0.1, which iOS never proxies, this goes where a proxy says.
    var far: String { "http://\(ProcessInfo.processInfo.hostName):\(port)" }

    init() throws {
        server = try LocalServer(everyAddress: true) { [got] w in
            let head = try await w.head()
            guard head.hasSuffix("\r\n\r\n") else { return }
            let path = head.split(separator: " ").dropFirst().first.map(String.init) ?? ""
            let cookie = head.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("cookie:") }.map { $0.dropFirst(7).trimmingCharacters(in: .whitespaces) } ?? ""
            got.change { $0.append((path, cookie)) }
            // What the storage held when the page's first script ran is its title.
            let body = "<!doctype html><script>document.title = 'token ' + localStorage.getItem('token')</script><p>hello"
            try await w.write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(body.utf8.count)\r\n\r\n\(body)", end: true)
        }
    }

    func stop() { server.stop() }
}

/// What a sync does with the cookies and the storage of real WebKit profiles, and what a site and a proxy see of it.
@MainActor
final class AccountPagesTests: XCTestCase {
    private var server: AccountServer!
    private var site: CountingSite!
    private var phones: [Phone] = []

    override func setUp() async throws {
        server = try AccountServer()
        site = try CountingSite()
    }

    override func tearDown() async throws {
        phones.forEach { $0.end() }
        phones = []
        server.stop()
        site.stop()
    }

    private func phone(_ name: String) -> Phone {
        let p = Phone(server.url, name)
        phones.append(p)
        return p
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

    private func cookie(_ value: String, at host: String = "127.0.0.1") -> WebCookie {
        WebCookie(name: "sid", value: value, domain: host, hostOnly: true, expires: 4_000_000_000)
    }

    /// A profile that another device put into the account.
    private func give(_ p: SharedProfile, to phone: Phone) throws {
        let data = try XCTUnwrap(try phone.vault.load()?.data)
        let file = try RecordFile(id: RecordFile.newID(), version: 1, plain: p.json(), data: data)
        server.change("yash-1") { $0!.records[file.id] = .init(version: 1, bytes: file.sealed) }
    }

    func testAProfileArrivesSignedInAndIsPlacedOnlyWhenOpened() async throws {
        let p = phone("One"), q = phone("Two")
        await p.signUp("yash-1")
        XCTAssertTrue(p.hub.createWith("work", ProxySpec()) == nil)
        p.hub.go(site.origin + "/first")
        try await wait("the page") { p.hub.state.history.first?.url == site.origin + "/first" }
        XCTAssertNil(p.hub.importCookies("work", "sid=mine", site: site.origin))
        _ = try await page(p.hub).evaluateJavaScript("localStorage.setItem('token', 'kept'); 1")
        try await wait("the cookie") { site.requests.last?.cookie == "sid=mine" }
        await q.logIn("yash-1")
        let before = site.callers.count
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
        XCTAssertTrue(p.hub.live.isEmpty)

        await q.keeper.sync(.look)
        XCTAssertEqual(q.names, ["work"])
        XCTAssertTrue(q.hub.profiles.flag("work", Profiles.waiting))
        q.restart() // and it waits as long as it must
        q.hub.restore()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(site.callers.count, before, "reading, sending and fetching a profile ask nothing of its sites")

        q.hub.open("work")
        try await wait("the page") { site.callers.count > before }
        XCTAssertEqual(site.requests.last?.cookie, "sid=mine", "signed in from its first request")
        try await wait("its storage") { (try? self.page(q.hub).title) == "token kept" }
        XCTAssertFalse(q.hub.profiles.flag("work", Profiles.waiting))
        XCTAssertFalse(site.requests.contains { $0.path == "/" }, "the empty pages were not loaded from the site")
    }

    func testAProxiedProfileIsPlacedReadAndOpenedOnlyThroughItsProxy() async throws {
        let proxy = try FakeProxy()
        defer { proxy.stop() }
        let q = phone("Two")
        await q.signUp("yash-1")
        let host = ProcessInfo.processInfo.hostName
        try give(SharedProfile(name: "direct", cookies: [cookie("a", at: host)], lastURL: site.far + "/direct"), to: q)
        try give(SharedProfile(name: "far", cookies: [cookie("b", at: host)], storage: [site.far: ["token": "given"]], lastURL: site.far + "/in",
                               proxy: ProxySpec(kind: .http, host: "127.0.0.1", port: proxy.port, user: "u", pass: "pw"), locked: true), to: q)
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["direct", "far"])
        XCTAssertTrue(q.hub.proxies.isProxied("far"))
        q.hub.open("direct")
        try await wait("the page without a proxy, or this check proves nothing") { site.requests.contains { $0.path == "/direct" } }
        q.hub.delete("direct")
        let before = site.callers.count
        q.hub.open("far")
        try await wait("the page through the proxy") { site.requests.contains { $0.path == "/in" } }
        XCTAssertEqual(site.requests.last { $0.path == "/in" }?.cookie, "sid=b")
        try await wait("its storage") { (try? self.page(q.hub).title) == "token given" }
        q.keeper.touch("far")
        let all = await q.keeper.sync(.full) // reads it, while it is open
        XCTAssertTrue(all)
        q.hub.sleep("far", snapshot: false)
        q.keeper.touch("far")
        await q.keeper.sync(.full) // and asleep
        for caller in site.callers.dropFirst(before) { XCTAssertTrue(proxy.ports.contains(caller), "a connection that was not the proxy's") }
    }

    func testAProfileWhoseProxyIsDeadOrMissingLoadsNothing() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        let host = ProcessInfo.processInfo.hostName
        let dead = ProxySpec(kind: .http, host: "127.0.0.1", port: 1, user: "u", pass: "secret")
        try give(SharedProfile(name: "dead", cookies: [cookie("a", at: host)], storage: [site.far: ["token": "x"]], lastURL: site.far + "/dead", proxy: dead, locked: true), to: q)
        try give(SharedProfile(name: "missing", cookies: [cookie("a", at: host)], storage: [site.far: ["token": "x"]], lastURL: site.far + "/missing", locked: true), to: q)
        await q.keeper.sync(.full)
        for name in ["dead", "missing"] {
            q.hub.open(name)
            q.hub.go(site.far + "/typed-while-it-is-placed")
            try await Task.sleep(for: .seconds(2))
            q.keeper.touch(name)
            await q.keeper.sync(.full)
        }
        XCTAssertEqual(site.callers.count, 0)
        XCTAssertTrue(q.hub.profiles.flag("missing", Profiles.waiting), "its logins still wait")
    }

    func testAnAddressTypedWhileItIsPlacedIsTheOneThatLoads() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        try give(SharedProfile(name: "work", cookies: [cookie("given")], storage: [site.origin: ["token": "given"]], lastURL: site.origin + "/last"), to: q)
        await q.keeper.sync(.full)
        q.hub.open("work")
        q.hub.go(site.origin + "/typed")
        try await wait("the page") { !site.requests.isEmpty }
        try await Task.sleep(for: .milliseconds(500))
        XCTAssertEqual(site.requests.map(\.path), ["/typed"])
        XCTAssertEqual(site.requests.first?.cookie, "sid=given")
    }

    /// Only what was used since the last sync is read, and the page on screen stays as it is.
    func testAQuietSyncLeavesTheRestAndThePageAlone() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        for n in ["a", "b", "c"] { try give(SharedProfile(name: n, cookies: [cookie(n)], storage: [site.origin: ["token": n]], lastURL: site.origin + "/" + n), to: q) }
        await q.keeper.sync(.full)
        q.hub.open("a")
        try await wait("the page") { (try? self.page(q.hub).title) == "token a" }
        let view = try page(q.hub)
        _ = try await view.evaluateJavaScript("window.stays = 1; localStorage.setItem('token', 'changed'); 1")
        let asked = site.callers.count
        server.forget()
        await q.keeper.sync(.full)
        XCTAssertEqual(server.asked.filter { $0.hasPrefix("PUT") }.count, 1, "only the one that was used: \(server.asked)")
        XCTAssertTrue(try page(q.hub) === view)
        let stays = try await view.evaluateJavaScript("window.stays") as? Int
        XCTAssertEqual(stays, 1)
        XCTAssertEqual(site.callers.count, asked)
        for n in ["b", "c"] { XCTAssertTrue(q.hub.profiles.flag(n, Profiles.waiting), "\(n) was not touched at all") }
        // What the page changed went along.
        let id = try XCTUnwrap(q.hub.profiles.accountID("a"))
        let there = try XCTUnwrap(server.account("yash-1")?.records[id])
        let record = await q.keeper.open(RecordFile(id: id, version: there.version, sealed: there.bytes))
        XCTAssertEqual(record?.profile.storage[site.origin], ["token": "changed"])
        XCTAssertEqual(record?.profile.cookies.map(\.value), ["a"])
    }

    /// A page changes its logins without a word: an awake profile is read again when it goes to sleep.
    func testWhatAPageChangedBeforeItSleptIsSent() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        try give(SharedProfile(name: "a", cookies: [cookie("a")], storage: [site.origin: ["token": "first"]], lastURL: site.origin + "/a"), to: q)
        await q.keeper.sync(.full)
        q.hub.open("a")
        try await wait("the page") { (try? self.page(q.hub).title) == "token first" }
        await q.keeper.sync(.full)
        _ = try await page(q.hub).evaluateJavaScript("localStorage.setItem('token', 'later'); 1")
        q.hub.sleep("a", snapshot: false)
        await q.keeper.sync(.full)
        let stored = try await stored("a", of: q)
        XCTAssertEqual(stored, ["token": "later"])
    }

    /// While syncs do not get through, nobody knows what an awake page changed. A replaced phone keeps such a profile.
    func testAnUnnoticedChangeStaysWhenSyncsWereNotGettingThrough() async throws {
        let p = phone("One"), q = phone("Two")
        await p.signUp("yash-1")
        try give(SharedProfile(name: "a", storage: [site.origin: ["token": "first"]], lastURL: site.origin + "/a"), to: p)
        try give(SharedProfile(name: "b", storage: [site.origin: ["other": "same"]], lastURL: site.origin + "/b"), to: p)
        await p.keeper.sync(.full)
        p.hub.open("a")
        try await wait("the page") { (try? self.page(p.hub).title) == "token first" }
        await p.keeper.sync(.full)
        server.play { _ in .breakBefore }
        _ = try await page(p.hub).evaluateJavaScript("localStorage.setItem('token', 'offline'); 1")
        await p.keeper.sync(.full)
        p.restart() // and iOS ended wisp before the server was back
        server.play(nil)
        server.pass(60)
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["a"], "the one that changed stays, the other one is in the account")
        XCTAssertEqual(p.keeper.note.kept.map(\.name), ["a"])
    }

    /// Only so many origins are asked. The others keep what the record had.
    func testOriginsThatWereNotAskedKeepWhatTheRecordHad() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        let storage = Dictionary(uniqueKeysWithValues: (0..<5).map { ("https://site-\($0).example", ["k": "\($0)"]) })
        try give(SharedProfile(name: "a", storage: storage, seed: [UInt8](repeating: 7, count: 16)), to: q)
        await q.keeper.sync(.full)
        try await q.hub.settle("a")
        let file = try XCTUnwrap(q.hub.profiles.record("a"))
        let record = await q.keeper.open(file)
        let base = try XCTUnwrap(record)
        let now = try await q.hub.now("a", known: base.profile, origins: 2)
        XCTAssertEqual(now.asked.count, 2)
        XCTAssertEqual(base.with(now).profile.storage, storage)
    }

    private func stored(_ name: String, of phone: Phone) async throws -> [String: String]? {
        let id = try XCTUnwrap(phone.hub.profiles.accountID(name))
        let there = try XCTUnwrap(server.account("yash-1")?.records[id])
        let record = await phone.keeper.open(RecordFile(id: id, version: there.version, sealed: there.bytes))
        return record?.profile.storage[site.origin]
    }

    /// How long reading takes with many sites: it must not hold up a phone that has 30 seconds in the background.
    func testReadingManyOriginsIsQuick() async throws {
        let q = phone("Two")
        await q.signUp("yash-1")
        var storage: [String: [String: String]] = [:]
        for n in 0..<40 { storage["https://site-\(n).example"] = ["k": "\(n)"] }
        try give(SharedProfile(name: "a", storage: storage, seed: [UInt8](repeating: 7, count: 16)), to: q)
        await q.keeper.sync(.full)
        let start = Date()
        try await q.hub.settle("a")
        let placed = Date()
        q.keeper.touch("a")
        server.forget()
        let all = await q.keeper.sync(.full)
        XCTAssertTrue(all)
        print("wisp test: 40 origins placed in \(placed.timeIntervalSince(start)) s, read in \(Date().timeIntervalSince(placed)) s")
        XCTAssertFalse(server.asked.contains { $0.hasPrefix("PUT") }, "what was placed reads back the same")
        XCTAssertLessThan(Date().timeIntervalSince(placed), 15)
    }
}
