import UIKit
import WebKit
import XCTest
@testable import Wisp

/// The script button: it presses only where it was tapped, or on the websites of wisp's own list.
@MainActor
final class ScriptButtonTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var box: UIView!
    private var server: LocalServer!

    private var here: String { "http://127.0.0.1:\(server.port)" }
    /// To a browser, and to wisp, another website.
    private var there: String { "http://localhost:\(server.port)" }

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-press-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        try XCTUnwrap(window).addSubview(box)
        server = try LocalServer { w in
            while true {
                let head = try await w.head()
                guard !head.isEmpty else { return }
                let path = String(head.split(separator: " ").dropFirst().first ?? "/")
                var page = "<!doctype html><title>Page</title><body>"
                    + "<button disabled onclick='window.presses = (window.presses || 0) + 1'>first</button>"
                    + "<button onclick='window.wrong = 1'>second</button>"
                if path != "/frame" { page += "<iframe src='/frame'></iframe>" }
                try await w.write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: \(page.utf8.count)\r\n\r\n\(page)")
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
        XCTFail("waited too long for \(what)")
    }

    private func pause(_ seconds: Double = 2.6) async throws { try await Task.sleep(for: .seconds(seconds)) }

    private func view(_ name: String) throws -> WKWebView { try XCTUnwrap(hub.live[name]?.view) }

    private func read(_ name: String, _ code: String) async -> Int {
        guard let view = hub.live[name]?.view else { return -1 }
        return ((try? await view.callAsyncJavaScript(code, arguments: [:], in: nil, contentWorld: .page)) as? Int) ?? 0
    }

    private func presses(_ name: String) async -> Int { await read(name, "return window.presses || 0") }

    private func loaded(_ name: String, _ url: String) async throws {
        let view = try view(name)
        try await until("the page \(url)") { !view.isLoading && view.url?.absoluteString == url }
    }

    private func open(_ name: String, _ url: String) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, url)
        hub.open(name)
        hub.mount(into: box)
        try await loaded(name, url)
    }

    private func go(_ name: String, _ url: String) async throws {
        hub.go(url)
        try await loaded(name, url)
    }

    func testALinkNamesItsOwnHostOnly() {
        for (link, host) in [("https://www.Example.com/a?b#c", "example.com"), ("example.com", "example.com"),
                             (" shop.example.com/x ", "shop.example.com"), ("http://127.0.0.1:8080/", "127.0.0.1"),
                             ("https://www.com/", "www.com"), ("https://user:pw@example.com:8443/", "example.com"),
                             ("https://example.com./", "example.com"), ("https://bücher.example", "xn--bcher-kva.example"), ("http://[::1]:8080/", "::1")] {
            XCTAssertEqual(ScriptButton.host(of: link), host, link)
        }
        for link in ["", "about:blank", "https://", "file:///etc/hosts", "two words", "javascript:alert(1)", "a\nb.com"] {
            XCTAssertNil(ScriptButton.host(of: link), link.debugDescription)
        }
    }

    func testTheCodeIsAsItWasGiven() {
        XCTAssertTrue(ScriptButton.start("x").contains("""
            setInterval(() => {
              document.querySelector('button[disabled]')?.removeAttribute('disabled');
              document.querySelector('button')?.click();
            }, 2000);
            """))
    }

    func testTheChoiceAndTheListAreKeptForTheDevice() throws {
        XCTAssertTrue(hub.scriptButton.have, "there from the start")
        XCTAssertEqual(hub.scriptButton.sites, [], "and runs nowhere")
        XCTAssertNil(hub.addScriptSite("https://www.b.example/x"))
        XCTAssertNil(hub.addScriptSite("a.example"))
        XCTAssertNil(hub.addScriptSite("A.example"))
        XCTAssertNotNil(hub.addScriptSite("nonsense here"))
        XCTAssertNotNil(hub.addScriptSite("nonsense"))
        hub.setScriptButton(false)
        let again = ScriptButton(root: root)
        XCTAssertFalse(again.have)
        XCTAssertEqual(again.sites, ["a.example", "b.example"])
        XCTAssertEqual(try String(contentsOf: root.appendingPathComponent(".script_button"), encoding: .utf8), "off\na.example\nb.example\n",
                       "as on the desktop, and in no profile")
        // One that cannot be read may say "off": nothing runs, and nothing is written over it.
        let file = root.appendingPathComponent(".script_button")
        try FileManager.default.removeItem(at: file)
        try FileManager.default.createDirectory(at: file, withIntermediateDirectories: true)
        let odd = ScriptButton(root: root)
        XCTAssertFalse(odd.have)
        XCTAssertNotNil(odd.change { $0.have = true })
        XCTAssertFalse(odd.have)
    }

    func testItPressesOnlyAfterATapUntilTappedAgain() async throws {
        try await open("other", here + "/other")
        try await open("presser", here + "/one")
        try await pause()
        var n = await presses("presser")
        XCTAssertEqual(n, 0, "it ran before the button was tapped")
        XCTAssertTrue(hub.state.scriptCan)
        XCTAssertFalse(hub.state.scriptRuns)
        hub.pressScript()
        XCTAssertTrue(hub.state.scriptRuns)
        try await pause(4.6)
        n = await presses("presser")
        XCTAssertTrue((2...3).contains(n), "in 4.6 seconds pressed \(n) times")
        let wrong = await read("presser", "return window.wrong || 0")
        XCTAssertEqual(wrong, 0, "only the first button")
        let framed = await read("presser", "return document.querySelector('iframe').contentWindow.presses || 0")
        XCTAssertEqual(framed, 0, "it ran in a frame")
        let seen = await read("presser", "return globalThis.__wispPress ? 1 : 0")
        XCTAssertEqual(seen, 0, "the page can see it, and so stop it")
        let other = await presses("other")
        XCTAssertEqual(other, 0, "it runs in another profile")
        hub.pressScript()
        XCTAssertFalse(hub.state.scriptRuns)
        try await pause(0.3)
        n = await presses("presser")
        try await pause(4.6)
        let more = await presses("presser")
        XCTAssertEqual(more, n, "tapped again it went on")
    }

    func testItGoesOnOverTheWebsiteAndStopsAtAnother() async throws {
        try await open("presser", here + "/one")
        hub.pressScript()
        try await go("presser", here + "/two")
        XCTAssertTrue(hub.state.scriptRuns)
        try await pause()
        var n = await presses("presser")
        XCTAssertGreaterThanOrEqual(n, 1, "it did not go on at the next page of the website")
        try await go("presser", there + "/far")
        XCTAssertFalse(hub.state.scriptRuns)
        try await pause()
        n = await presses("presser")
        XCTAssertEqual(n, 0, "it went along to another website")
        hub.back()
        try await loaded("presser", here + "/two")
        try await pause()
        let before = await presses("presser") // the page may be the one that was left, with what was counted in it
        try await pause()
        n = await presses("presser")
        XCTAssertEqual(n, before, "back on the first website it goes on")
        XCTAssertFalse(hub.state.scriptRuns)
    }

    func testAProfileThatSleptNeedsATapAgain() async throws {
        try await open("presser", here + "/one")
        hub.pressScript()
        hub.sleep("presser", snapshot: false)
        hub.open("presser")
        hub.mount(into: box)
        try await loaded("presser", here + "/one")
        try await pause()
        let n = await presses("presser")
        XCTAssertEqual(n, 0)
        XCTAssertFalse(hub.state.scriptRuns)
    }

    func testAListedWebsiteHasItInEveryProfileUntilTakenOff() async throws {
        try await open("one", here + "/one")
        try await open("two", here + "/two")
        XCTAssertNil(hub.addScriptSite(here + "/some/page?x"))
        XCTAssertEqual(hub.scriptButton.sites, ["127.0.0.1"])
        try await pause()
        var a = await presses("one"), b = await presses("two")
        XCTAssertTrue(a >= 1 && b >= 1, "not in both profiles that were there: \(a), \(b)")
        try await open("later", here + "/three")
        try await pause()
        a = await presses("later")
        XCTAssertGreaterThanOrEqual(a, 1, "not in a page opened later")
        try await go("later", there + "/unlisted")
        try await pause()
        a = await presses("later")
        XCTAssertEqual(a, 0, "it runs on a website that is not listed")
        // A tap stops it here and now; the list stays.
        hub.open("one")
        XCTAssertTrue(hub.state.scriptRuns)
        hub.pressScript()
        XCTAssertFalse(hub.state.scriptRuns)
        XCTAssertEqual(hub.scriptButton.sites, ["127.0.0.1"])
        hub.removeScriptSite("127.0.0.1")
        try await pause(0.3)
        b = await presses("two")
        try await pause()
        let after = await presses("two")
        XCTAssertEqual(after, b, "taken off the list it still runs")
    }

    func testTurnedOffThereIsNoButtonAndTheListDoesNothing() async throws {
        XCTAssertNil(hub.addScriptSite(here))
        try await open("presser", here + "/one")
        XCTAssertTrue(hub.state.scriptRuns)
        hub.setScriptButton(false)
        XCTAssertFalse(hub.state.scriptHave)
        XCTAssertFalse(hub.state.scriptRuns)
        try await pause(0.3)
        let n = await presses("presser")
        hub.pressScript()
        try await pause()
        var m = await presses("presser")
        XCTAssertEqual(m, n, "it still runs")
        try await go("presser", here + "/two")
        try await pause()
        m = await presses("presser")
        XCTAssertEqual(m, 0)
        hub.setScriptButton(true)
        XCTAssertTrue(hub.state.scriptRuns, "the list holds again")
    }
}
