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
        await p.keeper.sync(.quiet)
        change(p, "work", "https://three.example/")
        XCTAssertNil(p.hub.setProxy("work", proxy))
        server.play { [server] in if $0.hasPrefix("PUT") { server!.arrive() }; return nil } // it comes in just before the next one
        await p.keeper.sync(.quiet)
        await p.keeper.sync(.quiet)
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
        await p.keeper.sync(.quiet)
        p.hub.setBookmarks([c, b, a]); p.keeper.touchBookmarks()
        server.play { [server] in if $0.hasPrefix("PUT") { server!.arrive() }; return nil }
        await p.keeper.sync(.quiet)
        await p.keeper.sync(.quiet)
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
            await p.keeper.sync(.quiet)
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
        let all = await p.keeper.sync(.quiet)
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
        let value = String(repeating: "v", count: RecordFile.maxBytes - 4_000)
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
        let near = await q.keeper.sync(.quiet)
        check(near, "\(q.keeper.unsynced) \(q.keeper.problem ?? "")")
        XCTAssertEqual(records[id]?.version, 2)
        // 200 pages with long titles push it over.
        q.hub.profiles.saveHistory("big", (0..<200).map { Page(url: "https://example.com/\($0)", title: String(repeating: "t", count: 200)) })
        q.keeper.touch("big")
        try q.make("small")
        let over = await q.keeper.sync(.quiet)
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
        server.play { $0.hasPrefix("PUT") ? .answer(413, #"{"error":"This profile is too big to sync (6 MB at most).","code":"big"}"#) : nil }
        await p.keeper.sync(.quiet)
        XCTAssertEqual(p.keeper.unsynced.map(\.name), ["work"])
        server.play(nil)
        change(p, "work", "https://one.example/")
        let all = await p.keeper.sync(.quiet)
        check(all, "\(p.keeper.unsynced)")
        let end = await p.keeper.logOut()
        XCTAssertEqual(end, .done)
    }

    /// A full account refuses the bookmarks: the profiles still go, and a replaced device keeps the bookmarks and finishes.
    func testAFullAccountDoesNotStopTheProfiles() async throws {
        let p = phone(), q = phone("Two")
        let a = Page(url: "https://a.example/", title: "A")
        await p.signUp("yash-1")
        try p.make("work")
        p.hub.setBookmarks([a]); p.keeper.touchBookmarks()
        server.play { $0 == "PUT /records/" + RecordFile.common ? .answer(413, #"{"error":"This account is full (300 MB).","code":"full"}"#) : nil }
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
            await q.keeper.sync(.quiet)
            await q.keeper.sync(.quiet)
            XCTAssertEqual(q.names, ["px"], at ?? "the end")
            XCTAssertEqual(q.hub.proxy(of: "px"), proxy, at ?? "the end")
            guard at != nil else { return }
            n += 1
        }
        XCTFail("no end")
    }

    // MARK: what the other device sends late

    /// The replaced device sends what was new on it whenever it gets to the server. This one gets it without being asked.
    func testWhatTheOldDeviceSendsLaterArrivesByItself() async throws {
        let p = phone(), q = phone("Two")
        await p.signUp("yash-1")
        await q.logIn("yash-1")
        await q.keeper.dontWait()
        XCTAssertEqual(q.keeper.phase, .open)
        q.keeper.beat = 0.2
        q.keeper.every = 0.5
        q.keeper.start()
        try await wait { q.keeper.phase == .open }
        try await Task.sleep(for: .seconds(1))
        try p.make("late")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
        XCTAssertEqual(live, 1)
        try await wait { q.names == ["late"] }
        XCTAssertEqual(q.names, ["late"])
    }

    // MARK: the network cut in a handover

    /// The old device has a changed, an unchanged, a new, and a proxied profile. The network goes at request `n`: either
    /// every request from there on fails, or only that one's answer is lost. Returns the number of requests of a clean run.
    private func cutHandover(at n: Int, lostAnswer: Bool, waitItOut: Bool) async throws -> Int {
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
        if waitItOut { server.pass(60) } // the other one stopped waiting
        for _ in 0..<3 where p.keeper.phase != .moved { await p.keeper.sync(.look) }
        for _ in 0..<3 { await q.keeper.sync(.quiet) }
        let at = "request \(n), \(lostAnswer ? "answer lost" : "network gone"), \(waitItOut ? "waited" : "at once")"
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

    func testTheNetworkCutAtEveryRequestOfAHandover() async throws {
        for waitItOut in [false, true] {
            let requests = try await cutHandover(at: 1000, lostAnswer: false, waitItOut: waitItOut)
            XCTAssertGreaterThan(requests, 5)
            for n in 1...requests {
                for lost in [false, true] { _ = try await cutHandover(at: n, lostAnswer: lost, waitItOut: waitItOut) }
            }
        }
    }

    /// Sending took longer than the other device waits, or its user chose "Don't wait": this one still hears that it was
    /// replaced, and moves out. It must not end at "Log in again" with the same profiles in use on both.
    func testAHandoverThatTakesTooLongStillMovesOut() async throws {
        let p = phone(), q = phone("Two")
        try p.make("work")
        await p.signUp("yash-1")
        await p.keeper.sync(.full)
        try p.make("new")
        await q.logIn("yash-1")
        p.keeper.fuse = { [server] step in if step == "before sending" { server!.pass(41) } }
        await p.keeper.sync(.look)
        p.keeper.fuse = { _ in }
        XCTAssertFalse(p.keeper.needsLogin)
        XCTAssertEqual(p.keeper.phase, .moved)
        XCTAssertEqual(p.names, [])
        await q.keeper.sync(.quiet)
        XCTAssertEqual(q.names, ["new", "work"])
    }

    /// "Cancel" on the new device while this one is still sending: this one stays logged in.
    func testTheOtherOneCancelsWhileThisOneSends() async throws {
        let p = phone(), q = phone("Two")
        await p.signUp("yash-1")
        try p.make("new")
        await q.logIn("yash-1")
        p.keeper.fuse = { [server] step in // as its `/release` does
            if step == "before sending" { server!.change("yash-1") { $0!.sessions = $0!.sessions.filter { $0.value.state != "waiting" } } }
        }
        await p.keeper.sync(.look)
        p.keeper.fuse = { _ in }
        await p.keeper.sync(.look)
        XCTAssertFalse(p.keeper.needsLogin)
        XCTAssertEqual(p.keeper.phase, .open)
        XCTAssertEqual(p.names, ["new"])
    }

    // MARK: many, and two at once

    /// 250 profiles go up and over; then the old device's time runs out in the middle of sending 100 new ones.
    func testManyProfilesAndAHandoverThatTakesTooLong() async throws {
        let p = phone(timeout: 20), q = phone("Two", timeout: 20)
        let first = (0..<150).map { "a\($0)" }, later = (0..<100).map { "b\($0)" }
        for name in first { try p.make(name, url: "https://\(name).example/") }
        await p.signUp("yash-1")
        var start = Date()
        let up = await p.keeper.sync(.full)
        print("wisp test: 150 profiles sent in \(Date().timeIntervalSince(start)) s")
        check(up, p.keeper.problem ?? "")
        for name in later { try p.make(name, url: "https://\(name).example/") }
        for name in first.prefix(5) { change(p, name, "https://\(name).example/changed") }
        await q.logIn("yash-1")
        var sent = 0
        p.keeper.fuse = { [server] step in
            guard step == "before sending" else { return }
            sent += 1
            if sent == 20 { server!.pass(41) } // the other one does not wait longer
        }
        start = Date()
        await p.keeper.sync(.look)
        p.keeper.fuse = { _ in }
        print("wisp test: handover of 250 in \(Date().timeIntervalSince(start)) s")
        XCTAssertEqual(p.keeper.phase, .moved, p.keeper.problem ?? "")
        XCTAssertEqual(live, 250)
        XCTAssertEqual(Set(p.names), Set(p.keeper.note.kept.map(\.name)))
        for name in p.names { XCTAssertEqual(p.hub.profiles.lastUrl(name), "https://\(name).example/changed", name) }
        for name in first.prefix(5) where !p.names.contains(name) { check(records[name] == nil) }
        start = Date()
        await q.keeper.sync(.full)
        print("wisp test: 250 profiles arrived in \(Date().timeIntervalSince(start)) s")
        XCTAssertEqual(q.names.sorted(), (first + later).sorted())
        for name in first.prefix(5) {
            let url = "https://\(name).example/changed"
            check(q.hub.profiles.lastUrl(name) == url || (p.names.contains(name) && p.hub.profiles.lastUrl(name) == url), "\(name) lost its change")
        }
    }

    /// Two devices log in at the same moment, with the first one there or gone: each profile is in the account once, one
    /// device has them, and the others have nothing that it does not.
    func testTwoDevicesLogInAtTheSameMoment() async throws {
        for gone in [false, true] {
            server.change("yash-1") { $0 = nil }
            let a = phone("A"), b = phone("B"), c = phone("C")
            try a.make("a1"); try a.make("a2"); try b.make("b1"); try c.make("c1")
            await a.signUp("yash-1")
            await a.keeper.sync(.full)
            if gone { server.pass(60) }
            async let one: Void = b.logIn("yash-1")
            async let two: Void = c.logIn("yash-1")
            _ = await (one, two)
            for round in 0..<6 {
                for p in [a, b, c] { await p.keeper.sync(.quiet) }
                if round == 2 { server.pass(60) }
            }
            let open = [a, b, c].filter { $0.keeper.phase == .open }
            XCTAssertEqual(open.count, 1, "gone \(gone): \([a, b, c].map { "\($0.keeper.phase)" })")
            XCTAssertEqual(open.first?.names, ["a1", "a2", "b1", "c1"], "gone \(gone)")
            for p in [a, b, c] where p.keeper.phase != .open { XCTAssertEqual(p.names, [], "gone \(gone), \(p.name)") }
            XCTAssertEqual(live, 4, "gone \(gone)")
            phones.forEach { $0.end() }
            phones = []
        }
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
        await q.keeper.sync(.quiet)
        server.pass(60)
        await p.logIn("yash-1")
        await p.keeper.sync(.look)
        XCTAssertEqual(p.hub.profiles.bookmarks(), [])
    }
}

private final class Counter: @unchecked Sendable {
    private let lock = NSLock()
    private var n = 0
    var value: Int { lock.withLock { n } }
    func next() -> Int { lock.withLock { n += 1; return n } }
}
