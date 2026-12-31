import XCTest

/// The notice that a newer wisp is out, and its part of Settings. The list comes from a server on this device.
@MainActor
final class UpdateScreens: XCTestCase {
    private var app: XCUIApplication!
    private var server: UpdateServer!
    private var accounts: AccountServer!

    override func setUp() async throws {
        continueAfterFailure = true
        XCUIDevice.shared.orientation = .portrait
        server = try UpdateServer(UpdateServer.list(ios: "99.2.0"))
        accounts = try AccountServer()
    }

    private func launch(text: String? = nil) {
        app = XCUIApplication()
        app.launchEnvironment["WISP_UPDATE_SITE"] = server.site.absoluteString
        app.ownAccount(accounts.url)
        if let text { app.launchArguments = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategory\(text)"] }
        app.launch()
        app.signUp()
    }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func check(_ query: XCUIElement, _ what: String, target: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        let element = query.firstMatch
        guard element.waitForExistence(timeout: 12) else { return XCTFail("\(what) is missing", file: file, line: line) }
        let screen = app.windows.firstMatch.frame, f = element.frame
        XCTAssertTrue(screen.insetBy(dx: -1, dy: -1).contains(f), "\(what) is partly off screen: \(f)", file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(what) cannot be tapped", file: file, line: line)
        if target { XCTAssertGreaterThanOrEqual(min(f.width, f.height), 43.5, "\(what) is small: \(f)", file: file, line: line) }
    }

    private var words: XCUIElement { app.staticTexts["wisp 99.2.0 is out"] }

    private func openProfile() {
        let find = app.textFields["Find or create profile"]
        guard find.waitForExistence(timeout: 5) else { return } // the last one is open again
        find.tap()
        find.typeText("work\n")
        _ = app.buttons["address"].waitForExistence(timeout: 8)
    }

    /// The notice over the page and over the profiles, then Settings.
    private func walk(_ look: String) {
        check(words, "\(look): the notice", target: false)
        openProfile()
        check(app.buttons["Get It"], "\(look): Get It")
        check(app.buttons["Dismiss"], "\(look): Dismiss")
        picture("\(look)-1-browser")
        app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Show profiles")).firstMatch.tap()
        sleep(1)
        picture("\(look)-2-profiles")
        let settings = app.buttons["Settings…"].firstMatch // under the last profile
        for _ in 0..<8 where !(settings.exists && settings.isHittable) { app.swipeUp() }
        settings.tap()
        _ = app.navigationBars["Settings"].waitForExistence(timeout: 5)
        for _ in 0..<12 where !(app.buttons["Check Now"].exists && app.buttons["Check Now"].isHittable && app.buttons["Check Now"].frame.maxY < app.windows.firstMatch.frame.maxY) { app.swipeUp() }
        sleep(1)
        picture("\(look)-3-settings")
        check(app.buttons["Check Now"], "\(look): Check Now")
    }

    // Dark is looked at by hand: wisp started from here stays light even when the simulator is dark.
    func testLight() { launch(); walk("light") }
    func testLargeText() { launch(text: "AccessibilityXXXL"); walk("large") }

    func testSettingsSaysWhatItFoundAndDismissing() {
        launch()
        walk("answers")
        for (body, said) in [("<html>", "Could not check"), (UpdateServer.list(ios: "0.0.1"), "wisp is up to date"), ("{}", "No iPhone version is published yet")] {
            server.answer(body)
            app.buttons["Check Now"].firstMatch.tap()
            XCTAssertTrue(app.staticTexts[said].waitForExistence(timeout: 5), said)
        }
        picture("answers-4-unpublished")
        server.answer("<html>")
        app.buttons["Check Now"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["Could not check"].waitForExistence(timeout: 5))
        picture("answers-5-failed")

        let toggle = app.switches["Check for Updates"].firstMatch
        func flip() { toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap() }
        flip()
        let before = server.requests.count
        XCTAssertFalse(app.buttons["Check Now"].firstMatch.isEnabled, "off: Check Now")
        picture("answers-6-off")
        server.answer(UpdateServer.list(ios: "99.2.0"))
        sleep(1)
        XCTAssertEqual(server.requests.count, before, "off: nothing is asked")
        flip() // asks at once
        XCTAssertTrue(app.buttons["wisp 99.2.0 is out, Get It"].waitForExistence(timeout: 5), "Settings: Get It")
        app.navigationBars.buttons["Done"].firstMatch.tap()
        sleep(1)

        check(app.buttons["Dismiss"], "Dismiss")
        app.buttons["Dismiss"].firstMatch.tap()
        XCTAssertTrue(words.waitForNonExistence(timeout: 3), "dismissed")
        app.launch() // the same phone again, logged in already
        check(words, "back after a new start", target: false)
    }

    func testGetItOpensTheDownloadPage() {
        launch()
        check(app.buttons["Get It"], "Get It")
        app.buttons["Get It"].firstMatch.tap()
        let safari = XCUIApplication(bundleIdentifier: "com.apple.mobilesafari")
        XCTAssertTrue(safari.wait(for: .runningForeground, timeout: 15))
        for _ in 0..<20 where !server.requests.contains(where: { $0.hasPrefix("GET / ") }) { usleep(500_000) }
        XCTAssertTrue(server.requests.contains { $0.hasPrefix("GET / ") }, "the page was not asked for")
    }
}
