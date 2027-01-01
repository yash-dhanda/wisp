import UIKit
import WebKit
import XCTest
@testable import Wisp

/// What the Android app does that wisp on the iPhone does too: searches, the start page, clearing a profile, moving a page
/// to another profile, a site's own login box and a certificate that is not trusted.
@MainActor
final class ParityTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var box: UIView!
    private var server: LocalServer!
    private let asked = Shared<[String]>([])

    private var here: String { "http://127.0.0.1:\(server.port)" }

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-parity-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        try XCTUnwrap(window).addSubview(box)
        server = try LocalServer { [asked] w in
            while true {
                let head = try await w.head()
                guard !head.isEmpty else { return }
                let path = String(head.split(separator: " ").dropFirst().first ?? "/")
                let auth = head.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("authorization:") }
                asked.change { $0.append(path + (auth.map { " " + $0.dropFirst(15) } ?? "")) }
                var status = "200 OK", extra = "", page = "<!doctype html><title>Page</title><body>hello"
                if path == "/router", auth?.hasSuffix(Data("admin:secret".utf8).base64EncodedString()) != true {
                    status = "401 Unauthorized"; extra = "WWW-Authenticate: Basic realm=\"router\"\r\n"; page = "no"
                }
                if path == "/router", status == "200 OK" { page = "<!doctype html><title>In</title>welcome" }
                try await w.write("HTTP/1.1 \(status)\r\n\(extra)Content-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: \(page.utf8.count)\r\n\r\n\(page)")
            }
        }
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        box.removeFromSuperview()
        LocalServer.stopAll()
        try? FileManager.default.removeItem(at: root)
    }

    private func until(_ what: String, _ done: () async -> Bool) async throws {
        let end = Date().addingTimeInterval(20)
        while Date() < end {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("waited too long for \(what); the site got \(asked.value)")
    }

    private func open(_ name: String, _ path: String = "/") async throws -> WKWebView {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, here + path)
        hub.open(name)
        hub.mount(into: box)
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        try await until("the page \(path)") { !view.isLoading && view.url?.path == path }
        return view
    }

    func testSearchesAndBangs() {
        XCTAssertEqual(addressOf("two words"), "https://duckduckgo.com/?q=two%20words")
        XCTAssertEqual(addressOf("two words", google: true), "https://www.google.com/search?q=two%20words")
        XCTAssertEqual(addressOf("!yt cats & dogs"), "https://www.youtube.com/results?search_query=cats%20%26%20dogs")
        XCTAssertEqual(addressOf("!GH wisp", google: true), "https://github.com/search?q=wisp")
        XCTAssertEqual(addressOf("!nope x"), "https://duckduckgo.com/?q=%21nope%20x")
        XCTAssertEqual(addressOf("!yt"), "https://duckduckgo.com/?q=%21yt")
        XCTAssertEqual(addressOf("example.com"), "https://example.com")
    }

    func testTrackingPartsAreCut() {
        XCTAssertEqual(stripTracking("https://a.example/p?utm_source=x&id=5&fbclid=y&b#utm_x"), "https://a.example/p?id=5&b#utm_x")
        XCTAssertEqual(stripTracking("https://a.example/?gclid=1"), "https://a.example/")
        XCTAssertEqual(stripTracking("https://a.example/#x?utm_source=1"), "https://a.example/#x?utm_source=1")
        XCTAssertEqual(stripTracking("https://a.example/p"), "https://a.example/p")
    }

    func testANewProfileStartsOnTheChosenPage() async throws {
        hub.setStartPage(here + "/start")
        XCTAssertEqual(hub.state.startPage, here + "/start")
        hub.open("fresh")
        hub.mount(into: box)
        try await until("the start page") { self.asked.value.contains("/start") }
        hub.setStartPage(nil)
        XCTAssertNil(hub.state.startPage)
    }

    func testTheSearchEngineAndPullToRefreshAreKept() async throws {
        XCTAssertFalse(hub.state.google)
        XCTAssertTrue(hub.state.pull)
        let view = try await open("work")
        XCTAssertNotNil(view.scrollView.refreshControl)
        hub.setGoogle(true)
        hub.setPull(false)
        XCTAssertNil(view.scrollView.refreshControl)
        let again = Hub(profiles: Profiles(root: root), hostsText: "")
        XCTAssertTrue(again.state.google)
        XCTAssertFalse(again.state.pull)
    }

    func testPullingReloads() async throws {
        let view = try await open("work", "/pulled")
        let before = asked.value.filter { $0 == "/pulled" }.count
        let control = try XCTUnwrap(view.scrollView.refreshControl)
        control.beginRefreshing()
        control.sendActions(for: .valueChanged)
        try await until("another request") { self.asked.value.filter { $0 == "/pulled" }.count > before }
        try await until("the spinner to stop") { !control.isRefreshing }
    }

    func testClearingSignsAProfileOutAndKeepsIt() async throws {
        var view = try await open("work", "/a")
        _ = try? await view.callAsyncJavaScript("localStorage.setItem('k', 'v'); document.cookie = 'sid=1; max-age=999'", arguments: [:], in: nil, contentWorld: .page)
        let old = try hub.profiles.storeID("work")
        hub.setPinned("work", true)
        hub.clearData("work")
        XCTAssertNotEqual(try hub.profiles.storeID("work"), old)
        XCTAssertTrue(hub.state.pinned.contains("work"))
        XCTAssertEqual(hub.state.active, "work")
        hub.mount(into: box)
        view = try XCTUnwrap(box.subviews.first as? WKWebView)
        try await until("the page again") { !view.isLoading && view.url?.path == "/a" }
        let left = try await view.callAsyncJavaScript("return (localStorage.getItem('k') || '') + document.cookie", arguments: [:], in: nil, contentWorld: .page) as? String
        XCTAssertEqual(left, "")
    }

    func testAPageCanBeOpenedInAnotherProfile() async throws {
        _ = try await open("home", "/h")
        _ = try await open("work", "/w")
        hub.openPage(in: "home")
        XCTAssertEqual(hub.state.active, "home")
        try await until("the page there") { self.hub.state.sites["home"] == self.here + "/w" }
    }

    func testSwipingGoesThroughTheAwakeOnes() async throws {
        for n in ["a", "b", "c"] { _ = try await open(n) }
        hub.step(1)
        XCTAssertEqual(hub.state.active, "a")
        hub.step(-1)
        XCTAssertEqual(hub.state.active, "c")
        hub.openPrevious()
        XCTAssertEqual(hub.state.active, "a")
    }

    func testASitesOwnLoginBoxIsAsked() async throws {
        var boxes: [String] = []
        hub.askLogin = { where_ in boxes.append(where_); return ("admin", "secret") }
        let view = try await open("work", "/router")
        try await until("to be let in") { view.title == "In" }
        XCTAssertEqual(boxes.count, 1)
        XCTAssertTrue(boxes.first?.contains("127.0.0.1") == true)
    }

    func testAWrongOrRefusedLoginEnds() async throws {
        var boxes = 0
        hub.askLogin = { _ in boxes += 1; return boxes > 9 ? nil : ("admin", "wrong") }
        _ = try await open("work", "/router")
        XCTAssertLessThanOrEqual(boxes, 3)
    }

    func testAnotherProfileHasNoneOfIt() async throws {
        hub.askLogin = { _ in ("admin", "secret") }
        let first = try await open("work", "/router")
        try await until("to be let in") { first.title == "In" }
        var boxes = 0
        hub.askLogin = { _ in boxes += 1; return nil }
        _ = try await open("home", "/router")
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(boxes, 1, "the other profile was let in with this one's password")
    }

    func testAnUntrustedCertificateIsSaid() {
        for code in [NSURLErrorServerCertificateUntrusted, NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateHasUnknownRoot] {
            XCTAssertTrue(untrusted(NSError(domain: NSURLErrorDomain, code: code)))
        }
        XCTAssertFalse(untrusted(NSError(domain: NSURLErrorDomain, code: NSURLErrorCannotConnectToHost)))
    }
}
