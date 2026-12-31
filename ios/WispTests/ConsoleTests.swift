import UIKit
import WebKit
import XCTest
@testable import Wisp

/// The console under a page: what the page says, what is run in it, and that a page without one is left alone.
@MainActor
final class ConsoleTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var box: UIView!
    private var server: LocalServer!

    private var site: String { "http://127.0.0.1:\(server.port)" }

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-console-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        try XCTUnwrap(window).addSubview(box)
        server = try LocalServer { w in
            while true {
                let head = try await w.head()
                guard !head.isEmpty else { return }
                let path = String(head.split(separator: " ").dropFirst().first ?? "/")
                var page = "<!doctype html><title>Page</title><body><p>hello"
                if path == "/loud" {
                    page += "<script>console.log('one', {a:1}); console.warn('two'); console.error(new Error('three'));"
                        + "Promise.reject('four'); null.five()</script>"
                }
                // A page that allows no script of its own and no eval.
                let csp = path == "/strict" ? "Content-Security-Policy: default-src 'none'\r\n" : ""
                try await w.write("HTTP/1.1 200 OK\r\n\(csp)Content-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: \(page.utf8.count)\r\n\r\n\(page)")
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
        XCTFail("waited too long for \(what); the console has \(said)")
    }

    private var said: [String] { hub.state.console?.lines.map { "\($0.level) \($0.text)" } ?? [] }
    private func says(_ level: ConsoleLine.Level, _ part: String) -> Bool {
        hub.state.console?.lines.contains { $0.level == level && $0.text.contains(part) } == true
    }

    private func open(_ name: String, _ path: String = "/") async throws -> WKWebView {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, site + path)
        hub.open(name)
        hub.mount(into: box)
        let view = try XCTUnwrap(box.subviews.first as? WKWebView)
        try await until("the page") { !view.isLoading && view.url?.path == path }
        return view
    }

    private func js(_ view: WKWebView, _ code: String) async -> Any? {
        try? await view.callAsyncJavaScript(code, arguments: [:], in: nil, contentWorld: .page)
    }

    func testAPageWithoutAConsoleIsLeftAlone() async throws {
        let view = try await open("work")
        XCTAssertNil(hub.state.console)
        let native = await js(view, "return String(console.log).includes('[native code]')") as? Bool
        XCTAssertEqual(native, true)
        let handlers = await js(view, "return !!(window.webkit && window.webkit.messageHandlers && Object.keys(window.webkit.messageHandlers).length)") as? Bool
        XCTAssertNotEqual(handlers, true)
    }

    func testWhatAPageSaysAndItsErrorsShow() async throws {
        let view = try await open("work", "/loud")
        hub.openConsole()
        view.reload()
        try await until("all five") {
            self.says(.log, "one {\"a\":1}") && self.says(.warn, "two") && self.says(.error, "three")
                && self.says(.error, "four") && self.says(.error, "five")
        }
    }

    func testAPageAlreadyThereIsHeardAtOnce() async throws {
        let view = try await open("work")
        hub.openConsole()
        _ = await js(view, "console.info('late'); return 1")
        try await until("the line") { self.says(.log, "late") }
    }

    func testCodeRunsAlsoWhereThePageAllowsNoScript() async throws {
        _ = try await open("work", "/strict")
        hub.openConsole()
        hub.runInConsole("1 + 2")
        try await until("a sum") { self.says(.result, "3") }
        XCTAssertTrue(says(.input, "1 + 2"))
        hub.runInConsole("var n = 4; n * 10")
        try await until("statements") { self.says(.result, "40") }
        hub.runInConsole("document.title")
        try await until("a string") { self.says(.result, "Page") }
        hub.runInConsole("({who: 'me'})")
        try await until("an object") { self.says(.result, "{\"who\":\"me\"}") }
        hub.runInConsole("Promise.resolve('later')")
        try await until("a promise") { self.says(.log, "later") }
        hub.runInConsole("nothing.here")
        try await until("an error") { self.says(.error, "nothing") }
        hub.runInConsole("function twice(x) { return x * 2 }")
        hub.runInConsole("twice(21)")
        try await until("a function that stays") { self.says(.result, "42") }
    }

    /// wisp's own look at the code must not show, to the page or in the console, and a failure is said once.
    func testAFailureIsSaidOnceAndWispsOwnLookNotAtAll() async throws {
        let view = try await open("work")
        hub.openConsole()
        _ = await js(view, "window.heard = []; addEventListener('error', e => heard.push(e.message)); return 1")
        var errors: Int { hub.state.console?.lines.filter { $0.level == .error }.count ?? 0 }
        hub.runInConsole("var n = 4; n * 10")
        try await until("statements") { self.says(.result, "40") }
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(errors, 0)
        var heard = await js(view, "return heard.length") as? Int
        XCTAssertEqual(heard, 0, "the page heard wisp looking at the code")
        hub.runInConsole("nothing.here")
        try await until("an error") { self.says(.error, "nothing") }
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(errors, 1)
        hub.runInConsole("this is not code")
        try await until("a second error") { self.says(.error, "SyntaxError") }
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(errors, 2)
        heard = await js(view, "return heard.length") as? Int
        XCTAssertLessThanOrEqual(heard ?? 0, 1)
    }

    /// What has a side effect runs once, whatever it then throws.
    func testCodeRunsOnce() async throws {
        let view = try await open("work")
        hub.openConsole()
        hub.runInConsole("window.times = (window.times || 0) + 1, JSON.parse('{')")
        try await until("an error") { self.says(.error, "JSON") }
        try await Task.sleep(for: .seconds(1))
        let times = await js(view, "return window.times") as? Int
        XCTAssertEqual(times, 1)
    }

    func testClosingGivesThePageItsOwnConsoleBack() async throws {
        try hub.scripting.add("// ==UserScript==\n// @name Stays\n// @match http://*/*\n// ==/UserScript==\nwindow.stays = 1",
                              required: "", sourceUrl: "")
        let view = try await open("work")
        hub.openConsole()
        hub.closeConsole()
        XCTAssertNil(hub.state.console)
        var native = await js(view, "return String(console.log).includes('[native code]')") as? Bool
        XCTAssertEqual(native, true)
        view.reload()
        try await Task.sleep(for: .seconds(1))
        try await until("the page again") { !view.isLoading }
        native = await js(view, "return String(console.log).includes('[native code]')") as? Bool
        XCTAssertEqual(native, true)
        let stays = await js(view, "return window.stays") as? Int
        XCTAssertEqual(stays, 1, "closing the console must not take the userscripts with it")
    }

    func testEachProfileHasItsOwnAndAFloodIsCut() async throws {
        let work = try await open("work")
        hub.openConsole()
        _ = await js(work, "for (let i = 0; i < 2000; i++) console.log('n' + i); console.log('x'.repeat(100000)); return 1")
        try await until("the end of it") { self.says(.log, "xxxx") }
        XCTAssertLessThanOrEqual(hub.state.console?.lines.count ?? 0, 500)
        XCTAssertLessThanOrEqual(hub.state.console?.lines.last?.text.count ?? 0, 4001)
        _ = try await open("home")
        XCTAssertNil(hub.state.console)
        hub.open("work")
        XCTAssertNotNil(hub.state.console)
    }
}
