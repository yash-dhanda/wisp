import WebKit
import XCTest
@testable import Wisp

/// The address wisp shows and keeps is that of the page on screen, not of one the page only asked for.
@MainActor
final class HubAddressTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-address-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
        try hub.profiles.create("spoof")
        hub.profiles.setLastUrl("spoof", server.base + "real")
        hub.open("spoof")
        try await wait("the page") { self.hub.state.history.first?.url == self.server.base + "real" && !self.view.isLoading }
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        hub = nil
        server = nil
        try? FileManager.default.removeItem(at: root)
    }

    private var view: WKWebView { hub.live["spoof"]!.view }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) async throws {
        for _ in 0..<200 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    func testAPageThatAsksForAnotherAddressKeepsItsOwn() async throws {
        let real = server.base + "real"
        _ = try? await view.evaluateJavaScript("location.href = '/never'; 1")
        try await wait("the other address to be on its way") { self.view.url?.path() == "/never" }
        _ = try? await view.evaluateJavaScript("document.title = 'Your bank'; 1")
        try await Task.sleep(for: .milliseconds(400))
        hub.publish()
        XCTAssertEqual(view.url?.path(), "/never", "no longer on its way, so this shows nothing")
        XCTAssertEqual(hub.state.sites["spoof"], real)
        XCTAssertEqual(hub.profiles.lastUrl("spoof"), real)
        XCTAssertEqual(hub.state.history.map(\.url), [real])
        hub.sleep("spoof", snapshot: false)
        XCTAssertEqual(hub.profiles.lastUrl("spoof"), real, "it wakes on a page it never had")
    }

    func testWhatTheUserEntersShowsAtOnceAndALinkOnceItsPageIsThere() async throws {
        hub.go(server.base + "never")
        XCTAssertEqual(hub.state.sites["spoof"], server.base + "never")
        hub.go(server.base + "two")
        try await wait("the second page") { self.hub.state.sites["spoof"] == self.server.base + "two" && !self.view.isLoading }
        _ = try? await view.evaluateJavaScript("location.href = '/three'; 1")
        try await wait("the third page") { self.hub.state.sites["spoof"] == self.server.base + "three" }
        try await wait("it to be kept") { self.hub.profiles.lastUrl("spoof") == self.server.base + "three" }
        _ = try? await view.evaluateJavaScript("history.pushState({}, '', '/pushed'); 1")
        try await wait("an address the page gives itself") { self.hub.state.sites["spoof"] == self.server.base + "pushed" }
    }
}
