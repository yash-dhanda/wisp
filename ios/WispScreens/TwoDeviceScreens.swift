import XCTest

/// Two Simulators as two devices, against the Worker on this Mac. `ios/twosims.py` starts everything and runs
/// `testFirst` on one and `testSecond` on the other at the same time; they wait for each other through flags on the test
/// site. Skipped when run any other way.
@MainActor
final class TwoDeviceScreens: XCTestCase {
    private var app: XCUIApplication!
    private var given: [String: String] { ProcessInfo.processInfo.environment }
    private var site: String { given["WISP_TWO_SITE"] ?? "" }
    private var flags: String { given["WISP_TWO_FLAGS"] ?? "" }
    private var user: String { given["WISP_TWO_USER"] ?? "" }
    private var seeded: Int { Int(given["WISP_TWO_SEEDED"] ?? "") ?? 0 }

    override func setUp() async throws {
        continueAfterFailure = false
        try XCTSkipIf(given["WISP_TWO_SITE"] == nil, "ios/twosims.py runs this")
        XCUIDevice.shared.orientation = .portrait
    }

    private func launch(_ home: String) {
        app = XCUIApplication()
        app.launchEnvironment["WISP_ACCOUNT_API"] = "http://127.0.0.1:8802/api/account"
        app.launchEnvironment["WISP_UPDATE_SITE"] = "http://127.0.0.1:9" // nothing listens there: no notice
        app.launchEnvironment["WISP_HOME"] = home
        app.launch()
    }

    // MARK: flags

    private func ask(_ path: String) -> String {
        let done = expectation(description: path)
        let answer = Box()
        URLSession(configuration: .ephemeral).dataTask(with: URL(string: flags + path)!) { data, _, _ in
            answer.text = data.map { String(decoding: $0, as: UTF8.self) } ?? ""
            done.fulfill()
        }.resume()
        wait(for: [done], timeout: 20)
        return answer.text
    }

    private final class Box: @unchecked Sendable { var text = "" }

    private func set(_ flag: String) { _ = ask("/set/" + flag) }

    private func waitFor(_ flag: String, _ seconds: Int = 600) {
        for _ in 0..<seconds {
            if ask("/has/" + flag) == "1" { return }
            sleep(1)
        }
        XCTFail("the other side never said \(flag)")
    }

    // MARK: the app

    private var find: XCUIElement { app.textFields["Find or create profile"] }
    private var address: XCUIElement { app.buttons["address"] }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func text(_ part: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", part)).firstMatch }

    private func showSwitcher() {
        // While the list is up, what is under it is still found: a tap there would hit a card.
        if !find.waitForExistence(timeout: 2) {
            app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Show profiles")).firstMatch.tap()
            XCTAssertTrue(find.waitForExistence(timeout: 10), "no profile list")
        }
        // It may still be fading in, or be scrolled to the end of a long list.
        for n in 0..<80 where !find.isHittable {
            if n < 3 { sleep(1) } else { app.swipeDown(velocity: .fast) }
        }
        XCTAssertTrue(find.isHittable, "the profile list does not answer")
    }

    private func search(_ name: String) {
        showSwitcher()
        find.tap()
        if app.buttons["Continue"].firstMatch.waitForExistence(timeout: 0.7), app.keyboards.buttons["Continue"].exists { app.keyboards.buttons["Continue"].tap() }
        if let old = find.value as? String, old != "Find or create profile" { find.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count)) }
        find.typeText(name)
    }

    private func create(_ name: String) {
        search(name)
        find.typeText("\n")
        XCTAssertTrue(address.waitForExistence(timeout: 10), "\(name) did not open")
    }

    private func go(_ url: String) {
        address.tap()
        let field = app.textFields["addressField"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        if app.buttons["Continue"].firstMatch.waitForExistence(timeout: 0.7), app.keyboards.buttons["Continue"].exists { app.keyboards.buttons["Continue"].tap() }
        if let old = field.value as? String, old.hasPrefix("http") {
            field.coordinate(withNormalizedOffset: CGVector(dx: 0.99, dy: 0.5)).tap()
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count))
        }
        field.typeText(url + "\n")
    }

    private func settings() {
        showSwitcher()
        if let old = find.value as? String, old != "Find or create profile" { search("") }
        if app.keyboards.firstMatch.exists { app.swipeDown() }
        let button = app.buttons["Settings…"].firstMatch // under the last profile
        for _ in 0..<80 where !(button.exists && button.isHittable) { app.swipeUp(velocity: .fast) }
        button.tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
    }

    private func closeSettings() { app.navigationBars.buttons["Done"].firstMatch.tap() }

    private var syncButton: XCUIElement { app.buttons["syncNow"].firstMatch }

    /// The button says "Back Up" again, and can be tapped.
    private func waitSynced(_ seconds: TimeInterval) {
        let idle = NSPredicate(format: "label == %@ AND enabled == true", "Back Up")
        expectation(for: idle, evaluatedWith: syncButton)
        waitForExpectations(timeout: seconds)
    }

    private func syncNow(_ seconds: TimeInterval = 180) {
        waitSynced(seconds)
        syncButton.tap()
        sleep(2)
        waitSynced(seconds)
    }

    private var signedIn: XCUIElement { app.webViews.staticTexts["Signed in"].firstMatch }

    // MARK: the first device

    func testFirst() {
        launch("twoa")
        XCTAssertTrue(text("Your \(seeded) profiles move into it").waitForExistence(timeout: 30), "the profiles that were here")
        picture("a1-start")
        app.signUp(user)

        // wisp is closed in the middle of the first upload, and started again.
        settings()
        let sending = app.buttons.matching(NSPredicate(format: "label BEGINSWITH %@", "Sending your profiles")).firstMatch
        XCTAssertTrue(sending.waitForExistence(timeout: 60), "no upload was seen")
        sleep(8)
        picture("a2-sending")
        set("a-closing")
        app.terminate()
        set("a-closed")
        app.launch()
        XCTAssertTrue(find.waitForExistence(timeout: 30), "it opens again, logged in")
        settings()
        syncNow(600)
        XCTAssertFalse(app.staticTexts["syncProblem"].exists, app.staticTexts["syncProblem"].label)
        closeSettings()
        set("a-uploaded")

        // A login in a plain profile, and one in a profile with a proxy.
        create("work")
        go(site + "/login")
        XCTAssertTrue(signedIn.waitForExistence(timeout: 15), "no login page")
        go(site + "/me")
        XCTAssertTrue(app.webViews.staticTexts["token kept"].waitForExistence(timeout: 15))

        search("far")
        app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "with a proxy")).firstMatch.tap()
        app.buttons["HTTP"].firstMatch.tap()
        let port = given["WISP_TWO_PROXY"] ?? ""
        app.fill(app.textFields["Host (or paste the whole proxy)"], "127.0.0.1")
        app.fill(app.textFields["Port"], port)
        app.fill(app.textFields["User name (optional)"], "wisp")
        app.fill(app.secureTextFields["Password (optional)"], "s3cret")
        app.navigationBars.buttons["Create"].firstMatch.tap()
        app.noSaving()
        XCTAssertTrue(address.waitForExistence(timeout: 10))
        go(site + "/login?far")
        XCTAssertTrue(signedIn.waitForExistence(timeout: 20), "no login through the proxy")
        go(site + "/me?far")
        XCTAssertTrue(app.webViews.staticTexts["token kept"].waitForExistence(timeout: 15))

        settings()
        syncNow()
        closeSettings()
        set("a-ready")

        // The other one logs in. This one hears it the next time it comes to the front.
        waitFor("b-arrived", 600)
        XCUIDevice.shared.press(.home)
        sleep(2)
        app.activate()
        XCTAssertTrue(text("You logged in on").waitForExistence(timeout: 600), "it says that the profiles moved")
        XCTAssertFalse(find.exists)
        XCTAssertFalse(app.webViews.firstMatch.exists)
        XCTAssertFalse(text("Still on this iPhone").waitForExistence(timeout: 30), "all of them went")
        picture("a3-moved")
        set("a-moved")
    }

    // MARK: the second device

    func testSecond() {
        waitFor("a-ready", 1200)
        launch("twob")
        app.buttons["Log In"].firstMatch.tap()
        app.fill(app.textFields["user"], user)
        app.fill(app.secureTextFields["password"], "correct horse\n")
        app.noSaving()
        if text("Getting").waitForExistence(timeout: 10) { picture("b1-joining") }
        XCTAssertTrue(find.waitForExistence(timeout: 180), "the profiles came")
        set("b-arrived")
        waitFor("a-moved", 300)
        picture("b2-arrived")

        // Signed in, from the first request.
        search("work")
        app.buttons["card-work"].tap()
        XCTAssertTrue(signedIn.waitForExistence(timeout: 30), "work is not signed in")
        XCTAssertTrue(app.webViews.staticTexts["token kept"].waitForExistence(timeout: 15), "its storage did not come")
        picture("b3-work")
        search("far")
        app.buttons["card-far"].tap()
        XCTAssertTrue(signedIn.waitForExistence(timeout: 30), "far is not signed in")
        XCTAssertTrue(app.webViews.staticTexts["token kept"].waitForExistence(timeout: 15))
        picture("b4-far")
        search("p-\(seeded - 1)")
        XCTAssertTrue(app.buttons["card-p-\(seeded - 1)"].waitForExistence(timeout: 10), "the last of the \(seeded)")

        // No server: the phone goes on, and saves later.
        set("b-offline")
        waitFor("server-down", 120)
        create("made-offline")
        go(site + "/me?offline")
        XCTAssertTrue(app.webViews.staticTexts["Signed out"].waitForExistence(timeout: 15), "browsing goes on")
        settings()
        waitSynced(60)
        syncButton.tap()
        XCTAssertTrue(app.staticTexts["syncProblem"].waitForExistence(timeout: 90), "it says that it could not sync")
        picture("b5-no-server")
        closeSettings()
        set("b-tried")
        waitFor("server-up", 120)
        settings()
        syncNow()
        XCTAssertTrue(app.staticTexts["syncProblem"].waitForNonExistence(timeout: 60))

        // Log out takes them all away, and logging in brings them back.
        let out = app.buttons["Log Out"].firstMatch
        for _ in 0..<6 where !(out.exists && out.isHittable) { app.swipeUp() }
        out.tap()
        let sure = app.collectionViews.buttons["Log Out"].firstMatch
        XCTAssertTrue(sure.waitForExistence(timeout: 5))
        sure.tap()
        XCTAssertTrue(app.buttons["Log In"].firstMatch.waitForExistence(timeout: 180), "logged out")
        picture("b6-logged-out")
        app.buttons["Log In"].firstMatch.tap()
        app.fill(app.textFields["user"], user)
        app.fill(app.secureTextFields["password"], "correct horse\n")
        app.noSaving()
        XCTAssertTrue(find.waitForExistence(timeout: 180))
        search("made-offline")
        XCTAssertTrue(app.buttons["card-made-offline"].waitForExistence(timeout: 10), "what was made without the server was saved")
        search("work")
        app.buttons["card-work"].tap()
        XCTAssertTrue(signedIn.waitForExistence(timeout: 30), "work is still signed in")
        set("b-done")
    }
}
