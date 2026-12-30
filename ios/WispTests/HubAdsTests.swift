import Network
import WebKit
import XCTest
@testable import Wisp

/// Pages of the test's own making, at 127.0.0.1 and at localhost: to WebKit, and to wisp, two different sites.
private final class AdServer {
    struct Reply { var status = "200 OK"; var type = "text/html"; var more = ""; var body = "" }
    private let listener: NWListener
    private let lock = NSLock()
    private var pages: [String: Reply] = [:]
    private var asked: [String] = []
    var port: UInt16 { listener.port!.rawValue }
    var ip: String { "http://127.0.0.1:\(port)/" }
    var name: String { "http://localhost:\(port)/" }

    init() throws {
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { [weak self] c in
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                let request = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                let path = request.split(separator: " ").dropFirst().first.map { String($0.dropFirst()) } ?? ""
                guard let self else { return c.cancel() }
                let r = self.lock.withLock { () -> Reply in
                    self.asked.append(path)
                    return self.pages[path] ?? Reply(type: "text/javascript", more: "Access-Control-Allow-Origin: *\r\n")
                }
                let head = "HTTP/1.1 \(r.status)\r\nContent-Type: \(r.type)\r\n\(r.more)Connection: close\r\nContent-Length: \(r.body.utf8.count)\r\n\r\n"
                c.send(content: Data((head + r.body).utf8), completion: .contentProcessed { _ in c.cancel() })
            }
        }
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
    }

    deinit { listener.cancel() }

    func serve(_ path: String, _ reply: Reply) { lock.withLock { pages[path] = reply } }
    /// A page that asks for these addresses as scripts.
    func serve(_ path: String, scripts: [String]) {
        serve(path, Reply(body: "<!doctype html><title>\(path)</title><p>\(path)" + scripts.map { "<script src='\($0)'></script>" }.joined()))
    }
    func hits(_ path: String) -> Int { lock.withLock { asked.filter { $0 == path }.count } }
}

@MainActor
final class HubAdsTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: AdServer!
    private var store: WKContentRuleListStore!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-ads-\(UUID().uuidString)")
        let lists = root.appendingPathComponent(".lists")
        try FileManager.default.createDirectory(at: lists, withIntermediateDirectories: true)
        store = WKContentRuleListStore(url: lists)
        hub = Hub(profiles: Profiles(root: root), hostsText: "tracker.example\n")
        server = try AdServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        hub = nil
        server = nil
        try? FileManager.default.removeItem(at: root)
    }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () async -> Bool) async throws {
        for _ in 0..<200 {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    private func big(_ text: String, perPart: Int = 1) throws -> AdList {
        let file = root.appendingPathComponent(".adlist.txt")
        try text.write(to: file, atomically: true, encoding: .utf8)
        return AdList(file: file, hostsPerPart: perPart, store: store)
    }

    /// Give the hub its big list and wait until it is in use.
    private func use(_ text: String, perPart: Int = 1) async throws { await hub.ads.load(try big(text, perPart: perPart), besides: "tracker.example\n") }

    private func identifiers() async -> Set<String> {
        await withCheckedContinuation { k in store.getAvailableContentRuleListIdentifiers { k.resume(returning: Set($0 ?? [])) } }
    }

    private var view: WKWebView { hub.live[hub.state.active!]!.view }

    private func go(_ url: String, lands: String? = nil, file: StaticString = #filePath, line: UInt = #line) async throws {
        view.load(URLRequest(url: URL(string: url)!))
        try await shown(lands ?? url, file: file, line: line)
    }

    private func shown(_ url: String, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await wait(url, file: file, line: line) {
            guard self.view.backForwardList.currentItem?.url.absoluteString == url, self.view.url?.absoluteString == url, !self.view.isLoading else { return false }
            return (try? await self.view.evaluateJavaScript("document.readyState + location.href")) as? String == "complete" + url
        }
    }

    private func start(_ name: String, _ url: String, file: StaticString = #filePath, line: UInt = #line) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, url)
        hub.open(name)
        try await shown(url, file: file, line: line)
    }

    /// Whether the page on screen, as it stands, can fetch `url`.
    private func reaches(_ url: String) async -> Bool {
        let js = "try { await fetch(u, {cache: 'no-store'}); return true } catch (e) { return false }"
        return (try? await view.callAsyncJavaScript(js, arguments: ["u": url], in: nil, contentWorld: .page)) as? Bool ?? false
    }

    private func counted(_ n: Int, file: StaticString = #filePath, line: UInt = #line) async throws {
        try await wait("\(n) stopped", file: file, line: line) { self.hub.state.adsStopped == n }
        try await Task.sleep(for: .milliseconds(1300)) // and no more than that
        XCTAssertEqual(hub.state.adsStopped, n, file: file, line: line)
    }

    // MARK: what is blocked

    func testTheBigListIsExactAndLeavesItsHostsAloneAtHome() async throws {
        try await use("# a comment\nads.example\nlocalhost\n127.0.0.1\n")
        server.serve("page", scripts: ["http://ads.example/x.js", "http://sub.ads.example/x.js", server.name + "other.js", server.ip + "own.js"])
        try await start("a", server.ip + "page")
        XCTAssertEqual(server.hits("other.js"), 0, "a listed host on another site")
        XCTAssertEqual(server.hits("own.js"), 1, "a listed host on its own site")
        try await counted(2) // ads.example and localhost: sub.ads.example only fails to load
    }

    func testTheShortListTakesSubdomainsTooAndNothingCountsTwice() async throws {
        try await use("tracker.example\nads.example\n", perPart: 10)
        server.serve("page", scripts: ["http://tracker.example/x.js", "http://a.b.tracker.example/x.js", "http://nottracker.example/x.js"])
        try await start("a", server.ip + "page")
        try await counted(2)
    }

    func testListsThatArriveLateReachThePageWithoutLoadingItAgain() async throws {
        server.serve("page", scripts: [])
        try await start("a", server.ip + "page")
        try await wait("the short list") { !(await self.reaches("http://tracker.example/x")) && self.hub.state.adsStopped ?? 0 > 0 }
        let loads = server.hits("page")
        var reached = await reaches(server.name + "before.js")
        XCTAssertTrue(reached)
        try await use("localhost\n")
        reached = await reaches(server.name + "after.js")
        XCTAssertFalse(reached)
        XCTAssertEqual(server.hits("after.js"), 0)
        XCTAssertEqual(server.hits("page"), loads)
    }

    func testListsThatArriveLateRespectTheSwitch() async throws {
        server.serve("page", scripts: [])
        try hub.profiles.create("a")
        try hub.profiles.setAdsOn("a", ["127.0.0.1"])
        try await start("a", server.ip + "page")
        try await use("localhost\n127.0.0.1\n")
        var reached = await reaches(server.name + "x.js")
        XCTAssertTrue(reached)
        try await go(server.name + "page")
        reached = await reaches(server.ip + "x.js")
        XCTAssertFalse(reached, "another site in the same profile")
    }

    // MARK: the compiled lists

    func testABrokenPartLeavesTheOthersWorking() async throws {
        try await use("ads.example\nbäd.example\nlocalhost\n")
        let ids = await identifiers()
        XCTAssertEqual(ids.count, 2)
        server.serve("page", scripts: ["http://ads.example/x.js", server.name + "x.js"])
        try await start("a", server.ip + "page")
        try await counted(2)
    }

    func testCompiledListsAreKeptFinishedAndReplaced() async throws {
        let text = "ads.example\nlocalhost\nmore.example\n"
        try await use(text)
        let first = await identifiers()
        XCTAssertEqual(first.count, 3)
        // Stopped half way: the next start makes only what is missing.
        let gone = first.sorted()[1]
        await withCheckedContinuation { k in store.removeContentRuleList(forIdentifier: gone) { _ in k.resume() } }
        let folder = root.appendingPathComponent(".lists")
        func made() throws -> [String: Date] {
            try Dictionary(uniqueKeysWithValues: FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.creationDateKey])
                .map { ($0.lastPathComponent, try $0.resourceValues(forKeys: [.creationDateKey]).creationDate!) })
        }
        let kept = try made()
        XCTAssertEqual(kept.count, 2)
        let next = AdBlock()
        await next.load(try big(text), besides: "tracker.example\n")
        let second = await identifiers(), now = try made()
        XCTAssertEqual(second, first)
        for (file, date) in kept { XCTAssertEqual(now[file], date, "compiled again") }
        // Another list, and another short list, which leaves its own hosts out of the big one.
        await next.load(try big("new.example\n"), besides: "tracker.example\n")
        let third = await identifiers()
        XCTAssertEqual(third.count, 1)
        await next.load(try big("new.example\n"), besides: "changed.example\n")
        let fourth = await identifiers()
        XCTAssertEqual(fourth.count, 1)
        XCTAssertTrue(third.isDisjoint(with: fourth))
    }

    // MARK: the switch

    func testTheSwitchIsForOneSiteInOneProfile() async throws {
        try await use("localhost\n127.0.0.1\n")
        server.serve("one", scripts: [server.name + "one.js"])
        server.serve("two", scripts: [server.ip + "two.js"])
        try await start("a", server.ip + "one")
        XCTAssertEqual(server.hits("one.js"), 0)
        XCTAssertEqual(hub.state.adsBlocked, true)

        hub.setAdsBlocked("a", false)
        try await wait("the page with its ads") { self.server.hits("one.js") == 1 }
        try await shown(server.ip + "one")
        XCTAssertEqual(hub.state.adsBlocked, false)
        XCTAssertEqual(try String(contentsOf: root.appendingPathComponent("a/ads_on"), encoding: .utf8).trimmingCharacters(in: .newlines), "127.0.0.1")
        try await go(server.name + "two")
        XCTAssertEqual(server.hits("two.js"), 0, "another site")
        XCTAssertEqual(hub.state.adsBlocked, true)

        try await start("b", server.ip + "one")
        XCTAssertEqual(server.hits("one.js"), 1, "another profile")
        XCTAssertEqual(hub.state.adsBlocked, true)

        hub.open("a")
        try await go(server.ip + "one")
        XCTAssertEqual(server.hits("one.js"), 2)
        hub.setAdsBlocked("a", true)
        try await wait("blocking again") { self.hub.state.adsStopped == 1 }
        XCTAssertEqual(server.hits("one.js"), 2)
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("a/ads_on").path))
    }

    func testTheSwitchSurvivesSleepAndRename() async throws {
        try await use("localhost\n")
        server.serve("page", scripts: [server.name + "ad.js"])
        try await start("a", server.ip + "page")
        hub.setAdsBlocked("a", false)
        try await wait("its ads") { self.server.hits("ad.js") == 1 }
        hub.sleep("a", snapshot: false)
        XCTAssertNil(hub.live["a"])
        hub.open("a")
        try await shown(server.ip + "page")
        XCTAssertEqual(server.hits("ad.js"), 2)
        XCTAssertTrue(hub.rename("a", "c"))
        try await shown(server.ip + "page")
        XCTAssertEqual(server.hits("ad.js"), 3)
        XCTAssertEqual(hub.state.adsBlocked, false)
    }

    func testARedirectEndsWithTheRulesOfWhereItLands() async throws {
        try await use("localhost\n127.0.0.1\n")
        try hub.profiles.create("a")
        try hub.profiles.setAdsOn("a", ["localhost"])
        server.serve("to-name", .init(status: "302 Found", more: "Location: \(server.name)free\r\n"))
        server.serve("to-ip", .init(status: "302 Found", more: "Location: \(server.ip)strict\r\n"))
        server.serve("free", scripts: [server.ip + "free.js"])
        server.serve("strict", scripts: [server.name + "strict.js"])
        try await start("a", server.ip + "strict")
        try await go(server.ip + "to-name", lands: server.name + "free")
        XCTAssertEqual(server.hits("free.js"), 1)
        try await go(server.name + "to-ip", lands: server.ip + "strict")
        XCTAssertEqual(server.hits("strict.js"), 0)
    }

    func testBackAndForwardBringEachPagesOwnRules() async throws {
        try await use("localhost\n127.0.0.1\n")
        try hub.profiles.create("a")
        try hub.profiles.setAdsOn("a", ["127.0.0.1"])
        server.serve("free", scripts: [])
        server.serve("strict", scripts: [])
        try await start("a", server.ip + "free")
        try await go(server.name + "strict")
        for round in 1...3 {
            hub.back()
            try await shown(server.ip + "free")
            var reached = await reaches(server.name + "f\(round).js")
            XCTAssertTrue(reached, "back, round \(round)")
            XCTAssertEqual(hub.state.adsBlocked, false)
            view.goForward()
            try await shown(server.name + "strict")
            reached = await reaches(server.ip + "s\(round).js")
            XCTAssertFalse(reached, "forward, round \(round)")
            XCTAssertEqual(server.hits("s\(round).js"), 0)
        }
        XCTAssertEqual(server.hits("free"), 1, "the page came from the back-forward cache")
        XCTAssertEqual(server.hits("strict"), 1, "the page came from the back-forward cache")
    }

    func testWhatDoesNotBecomeAPageLeavesTheRulesOfThePageOnScreen() async throws {
        try await use("localhost\n127.0.0.1\n")
        try hub.profiles.create("a")
        try hub.profiles.setAdsOn("a", ["127.0.0.1"])
        hub.takeShareLink = { text, _ in text.contains("browser.yashnas.xyz") }
        server.serve("free", scripts: [])
        server.serve("strict", scripts: [])
        server.serve("nothing", .init(status: "204 No Content"))
        server.serve("ads-test-file.bin", .init(type: "application/octet-stream", more: "Content-Disposition: attachment\r\n", body: "x"))
        let saved = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].appendingPathComponent("ads-test-file.bin")
        try? FileManager.default.removeItem(at: saved)
        defer { try? FileManager.default.removeItem(at: saved) }

        // On the page with its ads, then on the one without: each keeps its own rules.
        for (page, other, reachable) in [(server.ip + "free", server.name, true), (server.name + "strict", server.ip, false)] {
            hub.state.active == nil ? try await start("a", page) : try await go(page)
            for (n, away) in ["nothing", "ads-test-file.bin"].enumerated() {
                let before = server.hits(away)
                view.load(URLRequest(url: URL(string: other + away)!))
                try await wait(away) { self.server.hits(away) > before && !self.view.isLoading }
                try await Task.sleep(for: .milliseconds(300))
                let reached = await reaches(other + "still\(n).js")
                XCTAssertEqual(reached, reachable, "\(away) from \(page)")
            }
            for away in ["https://browser.yashnas.xyz/s/x#k", "wisp-no-such-app://x", "http://localhost:1/"] {
                view.load(URLRequest(url: URL(string: away)!))
                try await Task.sleep(for: .milliseconds(300))
                let reached = await reaches(other + "still.js")
                XCTAssertEqual(reached, reachable, "\(away) from \(page)")
            }
        }
    }

    func testLiteModeWorksOnItsOwnAndIsNotCounted() async throws {
        try await use("localhost\n")
        server.serve("page", scripts: [server.name + "ad.js", server.ip + "own.js"])
        try await start("a", server.ip + "page")
        hub.setAdsBlocked("a", false)
        try await wait("its ads") { self.server.hits("ad.js") == 1 }
        try await shown(server.ip + "page")
        let own = server.hits("own.js")
        hub.setLite("a", true)
        try await wait("the page again") { self.server.hits("own.js") > own }
        try await shown(server.ip + "page")
        XCTAssertEqual(server.hits("ad.js"), 1, "lite mode stops other sites' scripts")
        try await counted(0)
        hub.setAdsBlocked("a", true)
        try await counted(1)
        XCTAssertTrue(hub.state.lite.contains("a"))
    }

    // MARK: the count

    func testTheCountStartsAgainWithEachPage() async throws {
        try await use("localhost\n")
        server.serve("three", scripts: (1...3).map { server.name + "\($0).js" })
        server.serve("none", scripts: [])
        try await start("a", server.ip + "three")
        try await counted(3)
        hub.reload()
        try await Task.sleep(for: .milliseconds(500))
        try await counted(3)
        try await go(server.ip + "none")
        try await counted(0)
    }

    func testWhatTheMenuSays() {
        XCTAssertEqual(adsNote(blocked: true, stopped: 12), "12 stopped on this page")
        XCTAssertEqual(adsNote(blocked: true, stopped: 0), "0 stopped on this page")
        XCTAssertNil(adsNote(blocked: true, stopped: nil))
        XCTAssertEqual(adsNote(blocked: false, stopped: 3), "Off on this site")
        XCTAssertTrue(AdBlock.counts, "this iOS tells what was stopped")
        XCTAssertNil(hub.state.adsBlocked, "no page, no switch")
    }

    // MARK: what the app ships

    func testTheListInTheAppIsWhole() throws {
        let file = try XCTUnwrap(Bundle.main.url(forResource: "adlist", withExtension: "txt"))
        let hosts = adHosts(try String(contentsOf: file, encoding: .utf8))
        XCTAssertGreaterThan(hosts.count, 40_000)
        // One bad line would cost its whole part.
        XCTAssertEqual(hosts.filter { $0.range(of: "^[a-z0-9_.-]+$", options: .regularExpression) == nil }, [])
    }
}
