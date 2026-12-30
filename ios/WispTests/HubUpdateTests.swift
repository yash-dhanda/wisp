import UIKit
import XCTest
@testable import Wisp

/// The update check against a server on this device, with a clock the test moves.
@MainActor
final class HubUpdateTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: UpdateServer!
    private var clock = Date(timeIntervalSince1970: 1_800_000_000)
    private var pauses: [TimeInterval] = []
    private let hour: TimeInterval = 3600

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-update-\(UUID().uuidString)")
        server = try UpdateServer(UpdateServer.list(ios: "0.2.0"))
        clock = Date(timeIntervalSince1970: 1_800_000_000)
        pauses = []
        restart()
    }

    override func tearDown() async throws {
        hub = nil
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    /// A Hub as after a start, on the same files.
    private func restart() {
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        updates.site = server.site
        updates.installed = "0.1.0"
        updates.now = { [unowned self] in clock }
        updates.pause = { [unowned self] seconds in
            await MainActor.run { self.pauses.append(seconds) }
            try await Task.sleep(for: .seconds(600)) // the test moves the clock, not the timer
        }
    }

    private var updates: UpdateCheck { hub.updates }
    private var asked: Int { server.requests.count }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) async throws {
        for _ in 0..<100 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    /// Long enough for a request that should not be made to have been made.
    private func settle() async throws { try await Task.sleep(for: .milliseconds(300)) }

    func testNewer() async {
        let answer = await updates.check()
        XCTAssertEqual(answer, .newer("0.2.0"))
        XCTAssertEqual(answer?.text, "wisp 0.2.0 is out")
        XCTAssertEqual(updates.notice, "0.2.0")
        XCTAssertNil(hub.state.message)
    }

    func testSameAndOlder() async {
        for version in ["0.1.0", "0.0.9"] {
            server.answer(UpdateServer.list(ios: version))
            let answer = await updates.check()
            XCTAssertEqual(answer?.text, "wisp is up to date", version)
            XCTAssertNil(updates.notice, version)
        }
    }

    func testNoiPhoneVersionYet() async {
        server.answer(#"{"android": {"version": "9.9.9", "file": "wisp-android.apk"}}"#)
        let answer = await updates.check()
        XCTAssertEqual(answer?.text, "No iPhone version is published yet")
        XCTAssertNil(updates.notice)
    }

    func testJunkIsSilent() async {
        let good = UpdateServer.list(ios: "0.2.0")
        for (body, status) in [("<html>gone</html>", 200), ("", 200), (good, 500), (good, 404),
                               (good + String(repeating: " ", count: 70_000), 200)] { // too long, though it would parse
            server.answer(body, status: status)
            let answer = await updates.check()
            XCTAssertEqual(answer?.text, "Could not check", "\(status) \(body.prefix(20))")
            XCTAssertNil(updates.notice)
            XCTAssertNil(hub.state.message)
        }
    }

    func testNobodyThere() async {
        updates.site = URL(string: "http://127.0.0.1:1")!
        let answer = await updates.check()
        XCTAssertEqual(answer, .failed)
    }

    func testAFailedCheckKeepsWhatWasFound() async {
        await updates.check()
        server.answer("oops")
        await updates.check()
        XCTAssertEqual(updates.notice, "0.2.0")
    }

    func testIsNotSentElsewhere() async throws {
        let other = try UpdateServer(UpdateServer.list(ios: "0.2.0"))
        server.answer("", status: 302, header: "Location: \(other.site)/releases.json")
        let answer = await updates.check()
        XCTAssertEqual(answer, .failed)
        XCTAssertEqual(other.requests, [])
    }

    func testTheRequestSaysNothing() async throws {
        await updates.check()
        await updates.check() // the first answer set a cookie
        XCTAssertEqual(asked, 2)
        for request in server.requests {
            let head = request.lowercased()
            XCTAssertTrue(head.hasPrefix("get /releases.json http/1.1\r\n"), request)
            XCTAssertTrue(head.contains("user-agent: wisp\r\n"), request)
            XCTAssertTrue(head.contains("accept-language: *\r\n"), request) // iOS would say the phone's languages
            for word in ["cookie:", "0.1.0", "darwin", "cfnetwork"] { XCTAssertFalse(head.contains(word), "\(word) in \(request)") }
        }
    }

    func testOffAsksNothing() async throws {
        updates.setOn(false)
        restart()
        XCTAssertFalse(updates.on, "off is kept")
        updates.start()
        clock += 13 * hour
        await updates.checkIfDue()
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        let answer = await updates.check()
        XCTAssertNil(answer)
        try await settle()
        XCTAssertEqual(asked, 0)

        updates.setOn(true) // asks at once, as Android
        try await wait("the check") { updates.notice == "0.2.0" }
        XCTAssertEqual(asked, 1)
        updates.setOn(false)
        XCTAssertNil(updates.notice)
    }

    func testAHubAloneAsksNothing() async throws {
        clock += 13 * hour
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        try await settle()
        XCTAssertEqual(asked, 0)
    }

    func testDismissedUntilTheNextStart() async {
        await updates.check()
        updates.dismiss()
        XCTAssertNil(updates.notice)
        XCTAssertEqual(updates.release?.version, "0.2.0", "Settings still says so")
        await updates.check()
        XCTAssertNil(updates.notice)
        server.answer(UpdateServer.list(ios: "0.2.1"))
        await updates.check()
        XCTAssertEqual(updates.notice, "0.2.1", "only that version was dismissed")
        server.answer(UpdateServer.list(ios: "0.2.0"))
        restart()
        await updates.check()
        XCTAssertEqual(updates.notice, "0.2.0")
    }

    func testAsksShortlyAfterStartThenEveryTwelveHours() async throws {
        updates.start()
        try await settle()
        XCTAssertEqual(asked, 0)
        XCTAssertEqual(pauses, [4])
        clock += 4
        await updates.checkIfDue()
        XCTAssertEqual(asked, 1)
        try await wait("the next timer") { pauses == [4, 12 * hour] }

        clock += 11 * hour
        await updates.checkIfDue()
        XCTAssertEqual(asked, 1)
        clock += hour
        await updates.checkIfDue()
        XCTAssertEqual(asked, 2)

        clock -= 1000 * hour // the user set the date back: not a reason to stop asking
        await updates.checkIfDue()
        XCTAssertEqual(asked, 3)
    }

    func testAsksOnComingBackWhenItIsTime() async throws {
        updates.start()
        clock += 4
        await updates.checkIfDue()
        clock += 11 * hour
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        try await settle()
        XCTAssertEqual(asked, 1)
        clock += hour
        NotificationCenter.default.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        try await wait("the check") { asked == 2 }
    }

    /// The timer itself, not only the question whether it is time.
    func testTheTimerAsks() async throws {
        updates.pause = { [unowned self] seconds in
            if seconds > 5 { return try await Task.sleep(for: .seconds(600)) }
            await MainActor.run { self.clock += seconds }
        }
        updates.start()
        try await wait("the check") { updates.notice == "0.2.0" }
        XCTAssertEqual(asked, 1)
    }
}
