import UIKit
import WebKit
import XCTest
@testable import Wisp

/// Bookmarks and history on disk: the same files Android writes, one page per line.
final class LibraryTests: XCTestCase {
    private var root: URL!
    private var profiles: Profiles!

    override func setUp() {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-lib-\(UUID().uuidString)")
        profiles = Profiles(root: root)
    }

    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    func testPagesAreSavedAsOneLineEach() throws {
        profiles.saveBookmarks([Page(url: "https://a.test/", title: "Two\tlines\nhere"), Page(url: "https://b.test/", title: "")])
        XCTAssertEqual(try String(contentsOf: root.appendingPathComponent(".bookmarks"), encoding: .utf8),
                       "https://a.test/\tTwo lines here\nhttps://b.test/\t")
        XCTAssertEqual(profiles.bookmarks(), [Page(url: "https://a.test/", title: "Two lines here"), Page(url: "https://b.test/", title: "")])
    }

    func testLinesThatAreNoWebPageAndRepeatsAreSkipped() throws {
        try "javascript:alert(1)\tx\nhttps://a.test/\tfirst\n\nhttps://a.test/\tagain"
            .write(to: root.appendingPathComponent(".bookmarks"), atomically: true, encoding: .utf8)
        XCTAssertEqual(profiles.bookmarks(), [Page(url: "https://a.test/", title: "first")])
    }

    func testHistoryBelongsToItsProfileAndGoesWithIt() throws {
        try profiles.create("a")
        try profiles.create("b")
        profiles.saveHistory("a", [Page(url: "https://a.test/", title: "A")])
        XCTAssertEqual(profiles.history("b"), [])
        XCTAssertTrue(profiles.rename("a", "c"))
        XCTAssertEqual(profiles.history("c"), [Page(url: "https://a.test/", title: "A")])
        profiles.delete("c")
        profiles.saveHistory("c", [Page(url: "https://a.test/", title: "A")])
        XCTAssertFalse(profiles.exists("c"), "a late save must not bring a deleted profile back")
    }

    func testTheNewestVisitIsFirstAndEachAddressIsListedOnce() {
        var h = visit([], "https://a.test/", "A")
        h = visit(h, "https://b.test/", "B")
        h = visit(h, "https://a.test/", "A again")
        XCTAssertEqual(h, [Page(url: "https://a.test/", title: "A again"), Page(url: "https://b.test/", title: "B")])
        XCTAssertEqual(visit(h, "about:blank", ""), h)
        XCTAssertEqual(visit(h, "data:text/html,x", ""), h)
    }

    func testOnlyTheLastTwoHundredPagesAreKept() {
        let h = (1...205).reduce([Page]()) { visit($0, "https://a.test/\($1)", "") }
        XCTAssertEqual(h.count, 200)
        XCTAssertEqual(h.first?.url, "https://a.test/205")
        XCTAssertEqual(h.last?.url, "https://a.test/6")
    }

    func testSuggestionsAreUpToThreeBookmarksThenHistoryNeverThePageOnScreen() {
        let marks = (1...4).map { Page(url: "https://m\($0).test/", title: "Mark \($0)") }
        let past = [marks[0], Page(url: "https://here.test/", title: "Here")] + (1...9).map { Page(url: "https://p\($0).test/", title: "Past \($0)") }
        let all = suggestions("", bookmarks: marks, history: past, here: "https://here.test/")
        XCTAssertEqual(all.marks, Array(marks.prefix(3)))
        XCTAssertEqual(all.past.map(\.title), ["Past 1", "Past 2", "Past 3"])
        let typed = suggestions(" PAST 9 ", bookmarks: marks, history: past, here: nil)
        XCTAssertEqual(typed.marks, [])
        XCTAssertEqual(typed.past.map(\.url), ["https://p9.test/"], "title or address, any case")
    }

    func testALateTitleRenamesTheEntryButNeverAddsOne() {
        let h = [Page(url: "https://a.test/", title: ""), Page(url: "https://b.test/", title: "B")]
        XCTAssertEqual(retitle(h, "https://a.test/", "A"), [Page(url: "https://a.test/", title: "A"), h[1]])
        XCTAssertEqual(retitle(h, "https://c.test/", "C"), h)
        XCTAssertEqual(retitle(h, "https://b.test/", ""), h, "a page between two titles keeps the old one")
    }
}

/// What the hub remembers as pages load.
@MainActor
final class HubLibraryTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!
    private let box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-hublib-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private func page(_ path: String) -> Page { Page(url: server.base + path, title: "Page " + path) }

    private func wait(_ what: String, _ done: () -> Bool, file: StaticString = #filePath, line: UInt = #line) async throws {
        for _ in 0..<200 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what); history is \(hub.state.history)", file: file, line: line)
    }

    /// A new profile on screen, its first page one of the server's (never the search page).
    private func open(_ name: String, at path: String) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, server.base + path)
        hub.open(name)
        try await wait("\(path) in \(name)") { hub.state.history.first == page(path) }
    }

    private func view() throws -> WKWebView {
        hub.mount(into: box)
        return try XCTUnwrap(box.subviews.first as? WKWebView)
    }

    func testEachProfileHasItsOwnHistory() async throws {
        try await open("a", at: "one")
        hub.go(server.base + "two")
        try await wait("two") { hub.state.history == [page("two"), page("one")] }
        try await open("b", at: "three")
        XCTAssertEqual(hub.state.history, [page("three")])
        hub.open("a")
        XCTAssertEqual(hub.state.history, [page("two"), page("one")])
        XCTAssertEqual(hub.profiles.history("a"), [page("two"), page("one")], "saved, not only in memory")
    }

    func testBookmarksAreOneListForEveryProfile() async throws {
        try await open("a", at: "one")
        hub.toggleBookmark()
        XCTAssertEqual(hub.state.bookmarks, [page("one")])
        try await open("b", at: "two")
        hub.toggleBookmark()
        XCTAssertEqual(hub.state.bookmarks, [page("two"), page("one")])
        hub.toggleBookmark()
        XCTAssertEqual(hub.state.bookmarks, [page("one")], "the same menu item takes it off again")
        XCTAssertEqual(Hub(profiles: Profiles(root: root), hostsText: "").state.bookmarks, [page("one")])
        hub.removeBookmark(page("one").url)
        XCTAssertEqual(hub.state.bookmarks, [])
        XCTAssertEqual(hub.profiles.bookmarks(), [])
    }

    func testAPageThatNeverLoadedIsNotRemembered() async throws {
        try await open("a", at: "one")
        hub.go("http://127.0.0.1:1/nothing")
        try await Task.sleep(for: .seconds(2))
        XCTAssertEqual(hub.state.history, [page("one")])
    }

    func testAPageThatChangesItsOwnAddressAndTitleIsRemembered() async throws {
        try await open("a", at: "one")
        _ = try await view().evaluateJavaScript("history.pushState(1, '', '/inside'); 1")
        try await wait("the pushed address") { hub.state.history.first?.url == server.base + "inside" }
        _ = try await view().evaluateJavaScript("document.title = 'Inside'; 1")
        try await wait("its title") { hub.state.history.first == Page(url: server.base + "inside", title: "Inside") }
        XCTAssertEqual(hub.state.history.count, 2)
    }

    func testAForgottenPageStaysForgotten() async throws {
        try await open("a", at: "one")
        hub.removeHistory(page("one").url)
        XCTAssertEqual(hub.state.history, [])
        _ = try await view().evaluateJavaScript("document.title = 'still here'; 1")
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(hub.state.history, [])
        XCTAssertEqual(hub.profiles.history("a"), [])
        hub.go(server.base + "two")
        try await wait("two") { hub.state.history == [page("two")] }
        hub.clearHistory()
        XCTAssertEqual(hub.state.history, [])
        XCTAssertEqual(hub.profiles.history("a"), [])
    }

    func testARenamedProfileKeepsItsHistory() async throws {
        try await open("a", at: "one")
        XCTAssertTrue(hub.rename("a", "z"))
        XCTAssertEqual(hub.state.history.first, page("one"))
    }
}
