import XCTest

/// The DNS screen: pictures of it in usual and large text, and what it says when a service does not answer. In the
/// simulator's look: `xcrun simctl ui <id> appearance dark` first for dark ones.
/// Saving a real service asks the internet, so that only runs with TEST_RUNNER_WISP_LIVE_DNS=1.
@MainActor
final class DnsScreensTests: XCTestCase {
    private var app: XCUIApplication!
    private var accounts: AccountServer!

    override func setUp() async throws {
        continueAfterFailure = true
        XCUIDevice.shared.orientation = .portrait
        accounts = try AccountServer()
    }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private var save: XCUIElement { app.navigationBars.buttons["Save"].firstMatch }
    private var problem: XCUIElement { app.staticTexts["dnsProblem"] }

    private func row(_ text: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", text)).firstMatch
    }

    private func openSettings(textSize: String? = nil) {
        app = XCUIApplication()
        if let textSize { app.launchArguments = ["-UIPreferredContentSizeCategoryName", textSize] }
        app.ownAccount(accounts.url)
        app.launch()
        app.signUp()
        let find = app.textFields["Find or create profile"]
        if find.waitForExistence(timeout: 5) { find.tap(); find.typeText("dns\n") }
        let menu = app.buttons["Menu"]
        XCTAssertTrue(menu.waitForExistence(timeout: 8))
        menu.tap()
        let settings = app.buttons["Settings…"]
        // in large text the menu scrolls, and its last items are at the top
        for _ in 0..<4 where !settings.waitForExistence(timeout: 2) { app.collectionViews.firstMatch.swipeDown() }
        settings.tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
        reach(row("DNS")) // under the account
        XCTAssertTrue(row("DNS").waitForExistence(timeout: 5))
    }

    private func reach(_ element: XCUIElement) {
        for _ in 0..<6 where !(element.exists && element.isHittable) { app.swipeUp() }
    }

    private func walk(_ look: String) {
        picture("\(look)-1-settings")
        row("DNS").tap()
        XCTAssertTrue(row("The phone's own").waitForExistence(timeout: 5))
        XCTAssertTrue(row("The phone's own").isSelected)
        XCTAssertFalse(save.isEnabled, "nothing to save yet")
        picture("\(look)-2-dns")
        reach(row("Your own"))
        row("Your own").tap()
        let field = app.textFields["dnsAddress"]
        reach(field)
        field.tap()
        if app.buttons["Continue"].waitForExistence(timeout: 1) { app.buttons["Continue"].tap() }
        field.typeText("127.0.0.1:9") // nothing listens there
        picture("\(look)-3-typing")
        save.tap()
        XCTAssertTrue(problem.waitForExistence(timeout: 12))
        XCTAssertTrue(problem.label.contains("did not answer"), problem.label)
        sleep(1)
        XCTAssertTrue(problem.isHittable, "the reason is in view")
        picture("\(look)-4-problem")
    }

    func testTheScreen() { openSettings(); walk("usual") }
    func testTheScreenInLargeText() { openSettings(textSize: "UICTContentSizeCategoryAccessibilityXL"); walk("large") }

    func testARealServiceIsSavedAndTakenBack() throws {
        try XCTSkipIf(ProcessInfo.processInfo.environment["WISP_LIVE_DNS"] == nil, "asks the internet: set WISP_LIVE_DNS")
        openSettings()
        row("DNS").tap()
        row("Cloudflare").tap()
        picture("live-1-picked")
        save.tap()
        let saved = app.buttons.matching(NSPredicate(format: "label CONTAINS 'DNS' AND label CONTAINS 'Cloudflare'")).firstMatch
        XCTAssertTrue(saved.waitForExistence(timeout: 12), "back in Settings, which names it")
        picture("live-2-saved")
        saved.tap()
        XCTAssertTrue(row("Cloudflare").isSelected)
        row("The phone's own").tap()
        app.navigationBars.buttons["Settings"].firstMatch.tap()
        XCTAssertTrue(app.buttons.matching(NSPredicate(format: "label CONTAINS 'DNS' AND label CONTAINS 'own'")).firstMatch.waitForExistence(timeout: 5), "the phone's own is saved at once")
    }
}
