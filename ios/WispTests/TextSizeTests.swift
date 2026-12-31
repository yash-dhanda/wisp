import UIKit
import WebKit
import XCTest
@testable import Wisp

/// Text size per profile: the same steps and the same `zoom` file (percent, none when 100) as Android.
@MainActor
final class TextSizeTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-zoom-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private var zoomFile: String? { try? String(contentsOf: root.appendingPathComponent("a/zoom"), encoding: .utf8) }

    private func page() throws -> WKWebView {
        let container = UIView()
        hub.mount(into: container)
        return try XCTUnwrap(container.subviews.first as? WKWebView)
    }

    private func open(_ name: String) async throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, server.base + name)
        hub.open(name)
        for _ in 0..<200 where hub.state.history.first?.url != server.base + name { try await Task.sleep(for: .milliseconds(50)) }
    }

    func testTheStepsAreAndroids() { XCTAssertEqual(textSizes, [100, 120, 150, 200, 80]) }

    func testItIsKeptAsAPercentAndTheDefaultLeavesNoFile() throws {
        try hub.profiles.create("a")
        XCTAssertEqual(hub.profiles.textSize("a"), 100)
        try hub.profiles.setTextSize("a", 150)
        XCTAssertEqual(zoomFile, "150")
        XCTAssertEqual(hub.profiles.textSize("a"), 150)
        try hub.profiles.setTextSize("a", 100)
        XCTAssertNil(zoomFile)
        XCTAssertThrowsError(try hub.profiles.setTextSize("a", 5))
        for bad in ["9999", "x", "1.2", ""] {
            try bad.write(to: root.appendingPathComponent("a/zoom"), atomically: true, encoding: .utf8)
            XCTAssertEqual(hub.profiles.textSize("a"), 100, bad)
        }
    }

    func testThePageTakesItAtOnceAndAfterSleepingAndNoOtherProfileDoes() async throws {
        try await open("a")
        hub.setTextSize("a", 150)
        XCTAssertEqual(try page().pageZoom, 1.5, accuracy: 0.001)
        hub.sleep("a", snapshot: false)
        hub.open("a")
        XCTAssertEqual(try page().pageZoom, 1.5, accuracy: 0.001)
        try await open("b")
        XCTAssertEqual(try page().pageZoom, 1, accuracy: 0.001)
        XCTAssertEqual(hub.profiles.textSize("b"), 100)
    }

    /// A record from the account that replaces a profile here: the size chosen on this iPhone stays, and one that is new
    /// here takes the record's. The record itself is left as it came.
    func testTakingInARecordKeepsThisPhonesSize() throws {
        let record = try ProfileRecord(json: Data(#"{"wisp":"1","name":"a","zoom":"200"}"#.utf8))
        let file = RecordFile(id: RecordFile.newID(), version: 1, sealed: Data("x".utf8))
        XCTAssertEqual(try hub.takeIn(record, file), "a")
        XCTAssertEqual(hub.profiles.textSize("a"), 200)
        hub.setTextSize("a", 80)
        try hub.takeIn(record, file)
        XCTAssertEqual(hub.profiles.textSize("a"), 80)
        hub.setTextSize("a", 100)
        try hub.takeIn(record, file)
        XCTAssertEqual(hub.profiles.textSize("a"), 100)
        XCTAssertEqual(record.fields["zoom"] as? String, "200")
    }
}
