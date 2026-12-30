import XCTest

/// A web link handed to the running wisp, as iOS does for the default browser.
@MainActor
final class LinkScreens: XCTestCase {
    override func setUp() async throws { continueAfterFailure = false }

    func testALinkFromAnotherApp() throws {
        let server = try AccountServer(), site = try PageServer()
        let app = XCUIApplication()
        app.ownAccount(server.url)
        app.launchEnvironment["WISP_UPDATE_SITE"] = "http://127.0.0.1:9" // nothing listens there: no notice
        app.launch()
        app.signUp()
        let find = app.textFields["Find or create profile"]
        XCTAssertTrue(find.waitForExistence(timeout: 10))
        app.fill(find, "work\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 10))

        // One profile: straight to the page, over whatever sheet or list was up.
        app.open(URL(string: site.base + "one")!)
        XCTAssertTrue(app.webViews.staticTexts["/one"].waitForExistence(timeout: 10), "the link did not open")
        picture("link-one-profile")

        app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'Show profiles'")).firstMatch.tap()
        app.fill(find, "home\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 10))

        // Two: nothing is asked for until one is tapped.
        app.open(URL(string: site.base + "two")!)
        XCTAssertTrue(app.staticTexts["Tap a profile to open 127.0.0.1 in it."].waitForExistence(timeout: 10))
        XCTAssertNil(site.firstCookies["/two"], "loaded before a profile was chosen")
        picture("link-choose")
        app.buttons["card-work"].tap()
        XCTAssertTrue(app.webViews.staticTexts["/two"].waitForExistence(timeout: 10), "the link did not open in work")
        picture("link-chosen")
    }

    private func picture(_ name: String) {
        sleep(1)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
