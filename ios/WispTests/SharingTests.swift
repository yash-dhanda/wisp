import WebKit
import XCTest
@testable import Wisp

/// Making links and taking them in, against a stand-in server: one profile or several.
@MainActor
final class SharingTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var sharing: Sharing!
    private var server: ShareServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-sharing-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try ShareServer()
        sharing = Sharing(hub: hub)
        sharing.api = URL(string: "http://127.0.0.1:\(server.port)/api/share")!
        sharing.pause = .milliseconds(30)
    }

    override func tearDown() async throws {
        sharing.close()
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) async throws {
        for _ in 0..<200 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    private func profile(_ name: String, signedIn value: String? = nil) async throws {
        try hub.profiles.create(name)
        hub.noticeNew(name)
        if let value {
            let store = try hub.dataStore(for: name)
            await store.httpCookieStore.setCookie(HTTPCookie(properties: [.name: "sid", .value: value, .domain: "example.com", .path: "/"])!)
        }
    }

    private func make(_ names: [String], _ choice: ShareChoice = ShareChoice()) async {
        sharing.start(names)
        await sharing.make(choice)?.value
    }

    func testALinkPerProfileAndEachOpensTheRightOne() async throws {
        try await profile("a", signedIn: "from-a")
        try await profile("b", signedIn: "from-b")
        await make(["a", "b"], ShareChoice(hours: 168))
        let links = try XCTUnwrap(sharing.out?.links)
        XCTAssertEqual(links.map(\.profile), ["a", "b"])
        XCTAssertEqual(links.compactMap(\.link).count, 2)
        XCTAssertEqual(links.first?.summary, "1 cookie from 1 site, 0 pages of history")
        XCTAssertEqual(server.count, 2)
        XCTAssertEqual(server.hours, ["168", "168"])
        XCTAssertNil(sharing.out?.busy)

        let both = links.compactMap(\.link).joined(separator: "\n")
        XCTAssertTrue(sharing.offer(both, from: nil))
        XCTAssertEqual(sharing.incoming?.number, 1)
        XCTAssertEqual(sharing.incoming?.total, 2)
        XCTAssertNil(sharing.incoming?.got)
        XCTAssertEqual(server.count, 2, "nothing is fetched before the user says open")
        await sharing.fetch()?.value
        XCTAssertEqual(sharing.incoming?.got?.name, "a")
        XCTAssertEqual(sharing.incoming?.got?.cookies.map(\.value), ["from-a"])
        XCTAssertEqual(hub.profiles.names(), ["a", "b"], "nothing is added before the user says so")
        await sharing.accept()?.value
        XCTAssertTrue(hub.profiles.exists("a-2"))
        XCTAssertEqual(sharing.incoming?.number, 2)
        await sharing.fetch()?.value
        XCTAssertEqual(sharing.incoming?.got?.cookies.map(\.value), ["from-b"])
        sharing.skip()
        XCTAssertNil(sharing.incoming)
        XCTAssertFalse(hub.profiles.exists("b-2"))
        XCTAssertEqual(server.count, 1, "a preview alone does not spend a link")
    }

    func testTheServersLimitIsWaitedFor() async throws {
        try await profile("a")
        server.refuseNext(2)
        await make(["a"])
        XCTAssertNotNil(sharing.out?.links.first?.link)
        XCTAssertEqual(server.posts, 3)
    }

    func testOneProfileThatCannotBeSharedDoesNotStopTheOthers() async throws {
        try await profile("lost")
        try hub.proxies.save("lost", ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9, user: "u", pass: "pw"))
        hub.proxies.forgetPassword("lost")
        try await profile("fine")
        await make(["lost", "fine"])
        let links = try XCTUnwrap(sharing.out?.links)
        XCTAssertNil(links[0].link)
        XCTAssertTrue(links[0].problem?.contains("proxy") == true, links[0].problem ?? "no reason")
        XCTAssertNotNil(links[1].link)
        XCTAssertEqual(server.posts, 1, "a profile whose proxy is lost sends nothing")
    }

    func testAProxiedProfileIsSharedThroughItsProxyOrNotAtAll() async throws {
        // This Mac by its name: unlike 127.0.0.1, which iOS never proxies, this goes where a proxy says.
        sharing.api = URL(string: "http://\(ProcessInfo.processInfo.hostName):\(server.port)/api/share")!
        try await profile("plain")
        await make(["plain"])
        XCTAssertNotNil(sharing.out?.links.first?.link, "without a proxy this must work, or the check proves nothing")
        sharing.close()

        try await profile("proxied")
        try hub.proxies.save("proxied", ProxySpec(kind: .http, host: "127.0.0.1", port: 1))
        await make(["proxied"])
        XCTAssertNil(sharing.out?.links.first?.link)
        XCTAssertTrue(sharing.out?.links.first?.problem?.hasPrefix("Through proxied's proxy:") == true, sharing.out?.links.first?.problem ?? "no reason")
        XCTAssertEqual(server.posts, 1)
    }

    func testStopKeepsTheLinksAlreadyMade() async throws {
        for n in ["a", "b", "c"] { try await profile(n) }
        server.makeAtMost(1)
        sharing.start(["a", "b", "c"])
        let run = sharing.make(ShareChoice())
        try await wait("the wait for the server") { sharing.out?.busy?.hasPrefix("Waiting") == true }
        sharing.stop()
        await run?.value
        XCTAssertNil(sharing.out?.busy)
        XCTAssertEqual(sharing.out?.links.compactMap(\.link).count, 1)
        XCTAssertEqual(server.count, 1)
    }

    func testCancellingTakesTheLinksOffTheServer() async throws {
        try await profile("a")
        try await profile("b")
        await make(["a", "b"])
        await sharing.cancelLinks()?.value
        XCTAssertEqual(server.count, 0)
        XCTAssertEqual(sharing.out?.cancelled, true)
        XCTAssertEqual(sharing.out?.links.compactMap(\.link), [])
    }

    func testAFailedImportDoesNotUseTheLink() async throws {
        try await profile("a")
        await make(["a"])
        let link = try XCTUnwrap(sharing.out?.links.first?.link)
        XCTAssertTrue(sharing.offer(link, from: nil))
        await sharing.fetch()?.value
        // All candidate names can be taken; an unwriteable root also keeps the source intact.
        let root = hub.profiles.root
        let saved = root.appendingPathExtension("saved")
        try FileManager.default.moveItem(at: root, to: saved)
        do {
            try Data().write(to: root)
            await sharing.accept()?.value
            try FileManager.default.removeItem(at: root)
            try FileManager.default.moveItem(at: saved, to: root)
        } catch {
            try? FileManager.default.removeItem(at: root)
            try? FileManager.default.moveItem(at: saved, to: root)
            throw error
        }
        XCTAssertEqual(server.count, 1)
        XCTAssertFalse(hub.profiles.exists("a-2"))
        await sharing.accept()?.value
        XCTAssertTrue(hub.profiles.exists("a-2"))
        XCTAssertEqual(server.count, 0)
    }

    func testALinkClosedWithoutAddingOpensAgainWhileTheAppRuns() async throws {
        try await profile("a")
        await make(["a"])
        let link = try XCTUnwrap(sharing.out?.links.first?.link)
        XCTAssertTrue(sharing.offer(link, from: nil))
        await sharing.fetch()?.value
        XCTAssertNotNil(sharing.incoming?.got)
        sharing.dismiss()
        XCTAssertTrue(sharing.offer(link, from: nil))
        await sharing.fetch()?.value
        XCTAssertNil(sharing.incoming?.problem)
        XCTAssertNotNil(sharing.incoming?.got, "the server holds the link for the first claim it saw")
    }

    func testAUsedLinkSaysSo() async throws {
        XCTAssertTrue(sharing.offer(shareLink(id: "abcdefghijklmnopqrstuv", key: newShareKey()), from: nil))
        await sharing.fetch()?.value
        XCTAssertEqual(sharing.incoming?.problem, "This link was already used, was cancelled, or has expired.")
        XCTAssertNil(sharing.incoming?.got)
        sharing.skip()
        XCTAssertNil(sharing.incoming)
        XCTAssertFalse(sharing.offer("https://example.com/", from: nil))
    }

    func testALinkThatArrivesWhileLinksAreBeingMadeDoesNotStopThem() async throws {
        try await profile("a")
        server.refuseNext(3)
        sharing.start(["a"])
        let run = sharing.make(ShareChoice())
        try await wait("the wait for the server") { sharing.out?.busy?.hasPrefix("Waiting") == true }
        XCTAssertTrue(sharing.offer(shareLink(id: "abcdefghijklmnopqrstuv", key: newShareKey()), from: nil))
        sharing.dismiss()
        await run?.value
        XCTAssertNil(sharing.out?.busy, "the share screen must not be left busy for ever")
        XCTAssertNotNil(sharing.out?.links.first?.link)
    }

    func testAnotherLinkDoesNotThrowAwayAProfileThatWasFetched() async throws {
        try await profile("a", signedIn: "from-a")
        await make(["a"])
        let link = try XCTUnwrap(sharing.out?.links.first?.link)
        XCTAssertTrue(sharing.offer(link, from: nil))
        await sharing.fetch()?.value
        XCTAssertNotNil(sharing.incoming?.got)

        // A page can send itself to a share link at any time. The fetched copy is the only one there is.
        XCTAssertTrue(sharing.offer(shareLink(id: "abcdefghijklmnopqrstuv", key: newShareKey()), from: nil))
        XCTAssertEqual(sharing.incoming?.got?.cookies.map(\.value), ["from-a"])
        XCTAssertEqual(sharing.incoming?.number, 1)
        XCTAssertEqual(sharing.incoming?.total, 2, "the new one waits its turn")
        sharing.skip()
        XCTAssertEqual(sharing.incoming?.number, 2)
        XCTAssertNil(sharing.incoming?.got)
    }

    func testALinkFromAProxiedProfileIsNotFetchedDirectWhenThatProfileIsGone() async throws {
        sharing.api = URL(string: "http://\(ProcessInfo.processInfo.hostName):\(server.port)/api/share")!
        try await profile("plain")
        await make(["plain"])
        let link = try XCTUnwrap(sharing.out?.links.first?.link, "without a proxy this must work, or the check proves nothing")
        sharing.close()

        try await profile("proxied")
        try hub.proxies.save("proxied", ProxySpec(kind: .http, host: "127.0.0.1", port: 1))
        XCTAssertTrue(sharing.offer(link, from: "proxied"))
        hub.delete("proxied") // an account can take it away, or give it another name, while the question is up
        await sharing.fetch()?.value
        XCTAssertNil(sharing.incoming?.got)
        XCTAssertEqual(server.count, 1, "nothing reached the server")
    }

    func testALinkFromAProfileThatGotAProxyAndAnotherNameIsNotFetchedDirect() async throws {
        sharing.api = URL(string: "http://\(ProcessInfo.processInfo.hostName):\(server.port)/api/share")!
        try await profile("plain")
        await make(["plain"])
        let link = try XCTUnwrap(sharing.out?.links.first?.link)
        sharing.close()

        try await profile("a", signedIn: "x") // it has a store
        XCTAssertTrue(sharing.offer(link, from: "a"))
        try hub.proxies.save("a", ProxySpec(kind: .http, host: "127.0.0.1", port: 1))
        XCTAssertTrue(hub.rename("a", "b"))
        await sharing.fetch()?.value
        XCTAssertNil(sharing.incoming?.got)
        XCTAssertEqual(server.count, 1, "nothing reached the server")
    }
}
