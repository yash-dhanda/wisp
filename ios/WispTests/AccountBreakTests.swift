import XCTest
@testable import Wisp

private struct Killed: Error {}

/// Accounts broken on purpose: late and old answers, a full account, the network cut at each request, wisp killed between
/// two steps. No profile and no login may be lost, or be used on two devices, and a proxied profile stays proxied.
@MainActor
final class AccountBreakTests: XCTestCase {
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
    private var records: [String: AccountServer.Record] { server.account("yash-1")?.records.filter { !$0.value.gone && $0.key != RecordFile.common } ?? [:] }
    private var live: Int { records.count }
    private let proxy = ProxySpec(kind: .socks5, host: "127.0.0.1", port: 1, user: "u", pass: "secret")

    private func change(_ p: Phone, _ name: String, _ url: String) {
        p.hub.profiles.setLastUrl(name, url)
        p.keeper.touch(name)
    }

    private func wait(_ seconds: Double = 5, _ until: () -> Bool) async throws {
        for _ in 0..<Int(seconds * 50) where !until() { try await Task.sleep(for: .milliseconds(20)) }
    }

    // MARK: answers that come late, old, or for something else

    /// A request that the phone gave up on still arrives, after newer changes. It must not come back over them, least of all
    /// over a proxy that was set meanwhile.
    func testAPutThatArrivesLateDoesNotBringTheOldContentBack() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        change(p, "work", "https://two.example/")
        server.play { $0.hasPrefix("PUT") ? .late : nil }
        await p.keeper.sync(.full)
        change(p, "work", "https://three.example/")
        XCTAssertNil(p.hub.setProxy("work", proxy))
        server.play { [server] in if $0.hasPrefix("PUT") { server!.arrive() }; return nil } // it comes in just before the next one
        await p.keeper.sync(.full)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://three.example/")
        check(p.hub.proxies.isProxied("work"), "a proxied profile must not come back without its proxy")
        XCTAssertEqual(p.hub.proxy(of: "work"), proxy)
        // And the account has the same.
        server.pass(60)
        let q = phone("Two")
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.hub.profiles.lastUrl("work"), "https://three.example/")
        XCTAssertEqual(q.hub.proxy(of: "work"), proxy)
    }

    func testBookmarksThatArriveLateDoNotBringTheOldOnesBack() async throws {
        let p = phone()
        let a = Page(url: "https://a.example/", title: "A"), b = Page(url: "https://b.example/", title: "B"), c = Page(url: "https://c.example/", title: "C")
        await p.signUp("yash-1")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        await p.keeper.sync(.full)
        p.hub.setBookmarks([b, a]); p.keeper.touchBookmarks()
        server.play { $0.hasPrefix("PUT") ? .late : nil }
        await p.keeper.sync(.full)
        p.hub.setBookmarks([c, b, a]); p.keeper.touchBookmarks()
        server.play { [server] in if $0.hasPrefix("PUT") { server!.arrive() }; return nil }
        await p.keeper.sync(.full)
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [c, b, a])
    }

    /// An older record, another profile's record, and half of one: none of them replaces what is here.
    func testARecordThatIsNotTheOneListedChangesNothing() async throws {
        let p = phone()
        try p.make("px", url: "https://one.example/"); try p.make("other", url: "https://other.example/")
        XCTAssertNil(p.hub.setProxy("px", proxy))
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        let id = p.hub.profiles.accountID("px")!, otherID = p.hub.profiles.accountID("other")!
        let data = try XCTUnwrap(try p.vault.load()?.data)
        let old = try XCTUnwrap(records[id]), other = try XCTUnwrap(records[otherID])
        // As if another wisp had written a version 2 without a proxy, and the server handed out the wrong bytes for it.
        let new = try RecordFile(id: id, version: 2, plain: SharedProfile(name: "px", lastURL: "https://new.example/").json(), data: data)
        server.change("yash-1") { $0!.records[id] = .init(version: 2, bytes: new.sealed) }
        let wrong: [(String, AccountServer.Reply)] = [
            ("the old one", .init(body: old.bytes, version: 1)), ("the old one as the new", .init(body: old.bytes, version: 2)),
            ("another's", .init(body: other.bytes, version: 1)), ("another's as this", .init(body: other.bytes, version: 2)),
            ("cut off", .init(body: new.sealed.prefix(new.sealed.count / 2), version: 2)), ("no version", .init(body: new.sealed)),
            ("a page", .init(body: Data("<!doctype html>".utf8), version: 2)), ("nothing", .init(version: 2)),
        ]
        for (what, reply) in wrong {
            server.play { $0 == "GET /records/" + id ? .reply(reply) : nil }
            await p.keeper.sync(.full)
            XCTAssertEqual(p.hub.profiles.lastUrl("px"), "https://one.example/", what)
            XCTAssertEqual(p.hub.profiles.version("px"), 1, what)
            XCTAssertEqual(p.hub.proxy(of: "px"), proxy, what)
            XCTAssertEqual(p.names, ["other", "px"], what)
        }
    }

    /// An answer to an earlier request, given again: nothing counts as saved for it.
    func testARepeatedAnswerSavesNothing() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        change(p, "work", "https://two.example/")
        server.play { $0.hasPrefix("PUT") ? .answer(200, #"{"version":1}"#) : nil }
        let all = await p.keeper.sync(.full)
        check(!all)
        XCTAssertEqual(p.hub.profiles.version("work"), 1)
        check(p.hub.profiles.flag("work", Profiles.used))
    }

    // MARK: size

    /// Just under the limit it goes and arrives; just over it stays, is named, and nothing else is held up.
    func testAProfileAtTheSizeLimit() async throws {
        let p = phone()
        await p.signUp("yash-1")
        let data = try XCTUnwrap(try p.vault.load()?.data), id = RecordFile.newID()
        // Letters that packing takes only a quarter off, so that this goes up as about 6 MB.
        let value = AccountKeys.random(6_000_000).base64EncodedString()
        let storage = ["https://example.com": ["token": value]]
        let sealed = try RecordFile(id: id, version: 1, plain: SharedProfile(name: "big", storage: storage).json(), data: data).sealed
        XCTAssertLessThanOrEqual(sealed.count, RecordFile.maxBytes)
        server.change("yash-1") { $0!.records[id] = .init(version: 1, bytes: sealed) }
        server.pass(60)
        let q = phone("Two", timeout: 20)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.names, ["big"])
        q.hub.setPinned("big", true)
        let near = await q.keeper.sync(.full)
        check(near, "\(q.keeper.unsynced) \(q.keeper.problem ?? "")")
        XCTAssertEqual(records[id]?.version, 2)
        // 200 pages with long titles, which do not pack either, push it over.
        q.hub.profiles.saveHistory("big", (0..<200).map { Page(url: "https://example.com/\($0)", title: AccountKeys.random(3_000).base64EncodedString()) })
        q.keeper.touch("big")
        try q.make("small")
        let over = await q.keeper.sync(.full)
        check(!over)
        XCTAssertEqual(q.keeper.unsynced.map(\.name), ["big"])
        XCTAssertEqual(records[id]?.version, 2)
        XCTAssertEqual(live, 2, "the small one went")
        let third = phone("Three")
        server.pass(60)
        await third.logIn("yash-1")
        await q.keeper.sync(.look)
        XCTAssertEqual(q.keeper.phase, .moved)
        XCTAssertEqual(q.names, ["big"])
        XCTAssertEqual(q.hub.profiles.history("big").count, 200)
    }

    /// Cleared down to what the account has, it is not too big any more.
    func testAProfileThatShrinksBackIsNoLongerTooBig() async throws {
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        change(p, "work", "https://two.example/")
        server.play { $0.hasPrefix("PUT") ? .answer(413, #"{"error":"This profile is too big to back up (6 MB at most).","code":"big"}"#) : nil }
        await p.keeper.sync(.full)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"])
        server.play(nil)
        change(p, "work", "https://one.example/")
        let all = await p.keeper.sync(.full)
        check(all, "\(p.keeper.unsynced)")
        let end = await p.keeper.logOut()
        XCTAssertEqual(end, .done)
    }

    /// What the server refused is not on its way: the next backup sends what is here now, once, not the refused one first.
    func testARefusedUploadIsNotSentAgain() async throws {
        for (status, code) in [(413, "big"), (413, "full")] {
            server.change("yash-1") { $0 = nil }
            server.play(nil)
            let p = phone()
            try p.make("work", url: "https://one.example/")
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            change(p, "work", "https://two.example/")
            server.play { $0.hasPrefix("PUT") ? .answer(status, "{\"error\":\"Too much.\",\"code\":\"\(code)\"}") : nil }
            await p.keeper.sync(.full)
            XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"], code)
            server.play(nil)
            server.forget()
            change(p, "work", "https://three.example/")
            await p.keeper.sync(.full)
            XCTAssertEqual(server.asked.filter { $0.hasPrefix("PUT") }.count, 1, code)
            XCTAssertEqual(p.keeper.unsynced, [], code)
            phones.forEach { $0.end() }
            phones = []
        }
    }

    /// A full account refuses the bookmarks: the profiles still go, and a replaced device keeps the bookmarks and finishes.
    func testAFullAccountDoesNotStopTheProfiles() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A")
        await p.signUp("yash-1")
        try p.make("work")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        server.play { $0 == "PUT /records/" + RecordFile.common ? .answer(413, #"{"error":"An account holds 2000 profiles at most.","code":"full"}"#) : nil }
        let all = await p.keeper.sync(.full)
        check(!all)
        XCTAssertEqual(live, 1)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["Bookmarks"])
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved, p.keeper.problem ?? "")
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(p.hub.profiles.bookmarks(), [a])
    }

    /// Cloudflare's storage is used up: the server's words are shown, everything stays, and it goes when there is room.
    func testAFullServerIsSaidAndLosesNothing() async throws {
        let words = "wisp's server is full, so it cannot save anything new. Nothing on this device is lost. Try again later."
        let p = phone()
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        change(p, "work", "https://two.example/")
        try p.make("new")
        server.play { $0.hasPrefix("PUT") ? .answer(507, "{\"error\":\"\(words)\",\"code\":\"server-full\"}") : nil }
        let all = await p.keeper.sync(.full)
        check(!all)
        XCTAssertEqual(p.keeper.problem, words)
        let end = await p.keeper.logOut()
        guard case .unsaved(let names, let why) = end else { return XCTFail("\(end)") }
        XCTAssertEqual(why, words)
        XCTAssertTrue(names.contains("work") && names.contains("new"), "\(names)")
        XCTAssertEqual(p.names.sorted(), ["new", "work"])
        server.play(nil)
        let later = await p.keeper.sync(.full)
        check(later, p.keeper.problem ?? "")
        XCTAssertEqual(p.keeper.unsynced, [])
    }

    // MARK: killed

    /// Swiped away while the last sync was still reading: an awake page's logins may be newer than the account's.
    func testKilledDuringTheSyncInTheBackground() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        p.hub.profiles.setFlag("work", Profiles.awake, true) // its page was open at that sync
        p.hub.profiles.setLastUrl("work", "https://two.example/") // and changed since, without a word
        server.forget()
        server.play { _ in .hang }
        p.keeper.finishInBackground()
        try await wait { !server.asked.isEmpty }
        p.restart() // killed
        server.play(nil)
        server.pass(60)
        await q.logIn("yash-1")
        await q.keeper.sync(.look)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, ["work"], "what the account does not have stays")
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://two.example/")
    }

    /// The bookmarks that the account does not have stay, wherever wisp is stopped while it moves out.
    func testStoppedAnywhereWhileMovingOutWithUnsentBookmarks() async throws {
        let a = Page(url: "https://a.example/", title: "A"), b = Page(url: "https://b.example/", title: "B")
        var n = 0
        while n < 50 {
            server.change("yash-1") { $0 = nil }
            server.play(nil)
            let p = phone(), q = phone("Two")
            try p.make("work")
            await p.signUp("yash-1")
            p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
            await p.keeper.sync(.full)
            p.hub.setBookmarks([b, a]); p.keeper.touchBookmarks()
            server.play { $0 == "PUT /records/" + RecordFile.common ? .answer(500, "") : nil }
            await q.logIn("yash-1")
            server.pass(60) // the other one stops waiting: the bookmarks cannot be sent, and this one moves out
            var left = n, at: String?
            p.keeper.fuse = { step in
                if at != nil { throw Killed() }
                if left == 0 { at = step; throw Killed() }
                left -= 1
            }
            await p.keeper.sync(.look)
            p.keeper.fuse = { _ in }
            p.restart()
            server.play(nil)
            if p.keeper.phase != .moved { await p.keeper.sync(.look) }
            XCTAssertEqual(p.keeper.phase, .moved, at ?? "the end")
            XCTAssertEqual(p.hub.profiles.bookmarks(), [b, a], "after \(at ?? "the end")")
            XCTAssertEqual(live, 1)
            guard at != nil else { return }
            n += 1
        }
        XCTFail("no end")
    }

    /// The same while going back from "Getting the latest": the bookmarks that were here are on the disk at every step.
    func testCancellingTheJoinKeepsTheBookmarksAtEveryStep() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A")
        await p.signUp("yash-1")
        q.hub.setBookmarks([a])
        await q.logIn("yash-1")
        var seen: [String: [Page]] = [:]
        q.keeper.fuse = { [q] step in seen[step] = q.hub.profiles.bookmarks() }
        await q.keeper.cancelJoining()
        XCTAssertEqual(seen.count, 2, "\(seen.keys)")
        for (step, marks) in seen { XCTAssertEqual(marks, [a], "wisp stopped here would lose them: \(step)") }
    }

    /// Every step of putting a changed proxied profile in place: whenever it is there, it has its proxy.
    func testAProxiedProfileKeepsItsProxyWhereverTheTakingInStops() async throws {
        var n = 0
        while n < 50 {
            server.change("yash-1") { $0 = nil }
            let p = phone(), q = phone("Two")
            try p.make("px", url: "https://one.example/")
            XCTAssertNil(p.hub.setProxy("px", proxy))
            await p.signUp("yash-1")
            await p.keeper.sync(.full)
            server.pass(60)
            await q.logIn("yash-1")
            var left = n, at: String?
            q.keeper.fuse = { step in
                if at != nil { throw Killed() }
                if left == 0 { at = step; throw Killed() }
                left -= 1
            }
            await q.keeper.sync(.look)
            q.keeper.fuse = { _ in }
            q.restart()
            for name in q.names { XCTAssertEqual(q.hub.proxy(of: name), proxy, "\(name) after \(at ?? "the end")") }
            await q.keeper.sync(.full)
            await q.keeper.sync(.full)
            XCTAssertEqual(q.names, ["px"], at ?? "the end")
            XCTAssertEqual(q.hub.proxy(of: "px"), proxy, at ?? "the end")
            guard at != nil else { return }
            n += 1
        }
        XCTFail("no end")
    }

    // MARK: the network cut after another device logged in

    /// The old device has a changed, an unchanged, a new, and a proxied profile. The network goes at request `n`: either
    /// every request from there on fails, or only that one's answer is lost. Returns the number of requests of a clean run.
    private func cutMovingOut(at n: Int, lostAnswer: Bool) async throws -> Int {
        server.change("yash-1") { $0 = nil }
        server.play(nil)
        let p = phone(timeout: 2), q = phone("Two")
        for name in ["changed", "same", "px"] { try p.make(name, url: "https://\(name).example/") }
        XCTAssertNil(p.hub.setProxy("px", proxy))
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        try p.make("new", url: "https://new.example/")
        change(p, "changed", "https://changed.example/again")
        await q.logIn("yash-1")
        let count = Counter()
        server.play { _ in
            let now = count.next()
            return lostAnswer ? (now == n ? .breakAfter : nil) : (now >= n ? .breakBefore : nil)
        }
        await p.keeper.sync(.look)
        let asked = count.value
        p.restart() // killed there
        server.play(nil)
        for _ in 0..<3 where p.keeper.phase != .moved { await p.keeper.sync(.look) }
        for _ in 0..<3 { await q.keeper.sync(.full) }
        let at = "request \(n), \(lostAnswer ? "answer lost" : "network gone")"
        XCTAssertEqual(p.keeper.phase, .moved, at)
        XCTAssertEqual(q.keeper.phase, .open, at)
        let want = ["changed": "https://changed.example/again", "same": "https://same.example/", "px": "https://px.example/", "new": "https://new.example/"]
        for (name, url) in want {
            let there = q.names.contains(name) ? q.hub.profiles.lastUrl(name) : nil
            let here = p.names.contains(name) ? p.hub.profiles.lastUrl(name) : nil
            check(there == url || here == url, "\(name) is lost: \(there ?? "-") there, \(here ?? "-") here, \(at)")
        }
        XCTAssertEqual(Set(p.names), Set(p.keeper.note.kept.map(\.name)), "only what is named stays, \(at)")
        XCTAssertEqual(q.names, ["changed", "new", "px", "same"], at)
        XCTAssertEqual(q.hub.proxy(of: "px"), proxy, at)
        if p.names.contains("px") { XCTAssertEqual(p.hub.proxy(of: "px"), proxy, at) }
        phones.forEach { $0.end() }
        phones = []
        return asked
    }

    func testTheNetworkCutAtEveryRequestOfMovingOut() async throws {
        let requests = try await cutMovingOut(at: 1000, lostAnswer: false)
        XCTAssertGreaterThanOrEqual(requests, 2) // the state, and what was never backed up
        for n in 1...requests {
            for lost in [false, true] { _ = try await cutMovingOut(at: n, lostAnswer: lost) }
        }
    }

    /// A login in the middle of a backup: the one that was backing up hears it, moves out, and loses nothing.
    func testAnotherDeviceLogsInDuringABackup() async throws {
        let p = phone(), q = phone("Two")
        for name in ["a", "b", "c"] { try p.make(name, url: "https://\(name).example/") }
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        for name in ["a", "b", "c"] { change(p, name, "https://\(name).example/again") }
        var sent = 0
        p.keeper.fuse = { [server] step in
            guard step == "before sending" else { return }
            sent += 1
            if sent == 2 { server!.change("yash-1") { a in for id in a!.sessions.keys { a!.sessions[id]!.state = "replaced" } } }
        }
        await p.keeper.sync(.full)
        p.keeper.fuse = { _ in }
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertFalse(p.keeper.needsLogin)
        XCTAssertEqual(p.names, ["b", "c"], "what was not taken stays")
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names, ["a", "b", "c"])
        XCTAssertEqual(q.hub.profiles.lastUrl("a"), "https://a.example/again")
    }

    // MARK: many, and two at once

    /// 250 profiles go up and over, and the old phone has 100 new ones that were never backed up.
    func testManyProfilesAndAnotherDeviceLogsIn() async throws {
        let p = phone(timeout: 20), q = phone("Two", timeout: 20)
        let first = (0..<150).map { "a\($0)" }, later = (0..<100).map { "b\($0)" }
        for name in first { try p.make(name, url: "https://\(name).example/") }
        await p.signUp("yash-1")
        var start = Date()
        let up = await p.keeper.sync(.full)
        print("wisp test: 150 profiles backed up in \(Date().timeIntervalSince(start)) s")
        check(up, p.keeper.problem ?? "")
        for name in later { try p.make(name, url: "https://\(name).example/") }
        for name in first.prefix(5) { change(p, name, "https://\(name).example/changed") }
        start = Date()
        await q.logIn("yash-1")
        print("wisp test: 150 profiles arrived in \(Date().timeIntervalSince(start)) s")
        start = Date()
        await p.keeper.sync(.look)
        print("wisp test: moving out with 250 in \(Date().timeIntervalSince(start)) s")
        XCTAssertEqual(p.keeper.phase, .moved, p.keeper.problem ?? "")
        XCTAssertEqual(p.names.sorted(), first.prefix(5).sorted(), "the changed ones stay")
        XCTAssertEqual(live, 250)
        await q.keeper.sync(.full)
        XCTAssertEqual(q.names.sorted(), (first + later).sorted())
    }

    /// Two devices log in at the same moment, with the first one there or gone: each profile is in the account once, one
    /// device has them, and the others have nothing that it does not.
    func testTwoDevicesLogInAtTheSameMoment() async throws {
        let a = phone("A"), b = phone("B"), c = phone("C")
        try a.make("a1"); try a.make("a2"); try b.make("b1"); try c.make("c1")
        await a.signUp("yash-1")
        await a.keeper.sync(.full)
        async let one: Void = b.logIn("yash-1")
        async let two: Void = c.logIn("yash-1")
        _ = await (one, two)
        for _ in 0..<3 {
            for p in [a, b, c] { await p.keeper.sync(.full) }
        }
        let open = [a, b, c].filter { $0.keeper.phase == .open }
        XCTAssertEqual(open.count, 1, "\([a, b, c].map { "\($0.keeper.phase)" })")
        XCTAssertEqual(open.first?.names, ["a1", "a2", "b1", "c1"])
        for p in [a, b, c] where p.keeper.phase != .open { XCTAssertEqual(p.names, [], p.name) }
        XCTAssertEqual(live, 4)
    }

    func testServerClockChangesDoNotDecideWhichProfileVersionWins() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work", url: "https://one.example/")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        server.pass(10 * 86400)
        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.profiles.setLastUrl("work", "https://two.example/")
        q.keeper.touch("work")
        await q.keeper.sync(.full)
        await p.keeper.sync(.look)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.names, ["work"])
        XCTAssertEqual(p.hub.profiles.lastUrl("work"), "https://two.example/")
    }

    func testRemovingAllBookmarksOfflineSurvivesTakeoverAndRestart() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A")
        let b = Page(url: "https://b.example/", title: "B")
        await p.signUp("yash-1")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        await p.keeper.sync(.full)
        p.hub.removeBookmark(a.url)

        await q.logIn("yash-1")
        await q.keeper.sync(.full)
        q.hub.setBookmarks([a, b]); q.keeper.touchBookmarks()
        await q.keeper.sync(.full)
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        p.restart()
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [b])
    }

    /// A bookmark removed on the other device does not come back when this one logs in again without a restart.
    func testARemovedBookmarkStaysRemoved() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A")
        await p.signUp("yash-1")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        await p.keeper.sync(.full)
        await q.logIn("yash-1")
        await p.keeper.sync(.look)
        await q.keeper.sync(.look)
        q.hub.removeBookmark(a.url)
        await q.keeper.sync(.full)
        await p.logIn("yash-1")
        await p.keeper.sync(.full)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [])
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    var value: Int { lock.withLock { n } }
    func next() -> Int { lock.withLock { n += 1; return n } }
}
