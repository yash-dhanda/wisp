import XCTest

extension XCUIApplication {
    /// Profiles and a login of this test's own, and an account server that is not the real one.
    func ownAccount(_ api: URL) {
        launchEnvironment["WISP_ACCOUNT_API"] = api.absoluteString
        launchEnvironment["WISP_HOME"] = "t" + UUID().uuidString.prefix(8).lowercased()
    }

    /// Tap a field, past what iOS may put over it, and type.
    func fill(_ field: XCUIElement, _ text: String) {
        // A long form does not make what is far below until it is scrolled to.
        _ = field.waitForExistence(timeout: 8)
        for n in 0..<20 where !(field.exists && field.isHittable) { n < 6 ? swipeUp() : swipeDown() }
        XCTAssertTrue(field.exists, "\(field) is missing")
        field.tap()
        if buttons["Continue"].firstMatch.waitForExistence(timeout: 0.7), keyboards.buttons["Continue"].exists { keyboards.buttons["Continue"].tap() }
        noStrongPassword(field)
        field.typeText(text)
    }

    /// Over a new password iOS offers one of its own, and takes what is typed until that is closed.
    private func noStrongPassword(_ field: XCUIElement) {
        guard field.elementType == .secureTextField, buttons["Fill Strong Password"].firstMatch.waitForExistence(timeout: 1.5) else { return }
        buttons["Close"].firstMatch.tap()
        field.tap()
    }

    /// iOS asks to save a password whenever a form with one goes away.
    func noSaving() {
        for place in [self, XCUIApplication(bundleIdentifier: "com.apple.springboard")] {
            let no = place.buttons["Not Now"].firstMatch
            if no.waitForExistence(timeout: 1.5) { no.tap(); return }
        }
    }

    /// From the first screen to the profiles, with an account made on the way.
    func signUp(_ user: String = "yash-1", atCode: () -> Void = {}) {
        buttons["Make an Account"].firstMatch.tap()
        fill(textFields["user"], user)
        fill(secureTextFields["newPassword"], "correct horse")
        fill(secureTextFields["newPasswordAgain"], "correct horse\n")
        let make = buttons["Make the Account"].firstMatch
        for _ in 0..<6 where !(make.exists && make.isHittable) { swipeUp() }
        make.tap()
        noSaving()
        saveCode(atCode)
    }

    func saveCode(_ first: () -> Void = {}) {
        XCTAssertTrue(staticTexts["code"].firstMatch.waitForExistence(timeout: 15), "no recovery code came")
        first()
        let saved = switches["saved"].firstMatch
        // It can call itself hittable while it is still below the screen, and a tap there misses.
        for _ in 0..<8 where !(saved.exists && saved.frame.maxY < windows.firstMatch.frame.maxY - 20) { swipeUp() }
        sleep(1) // and one while the page slides only stops it
        for _ in 0..<3 where "\(saved.value ?? "")" != "1" {
            saved.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
            sleep(1)
        }
        let go = buttons["Continue"].firstMatch
        for _ in 0..<6 where !go.isHittable { swipeUp() }
        go.tap()
        XCTAssertTrue(textFields["Find or create profile"].waitForExistence(timeout: 10), "wisp did not open")
    }
}

/// Every screen of the account, with an account server in this process: usual, dark and very large text.
@MainActor
final class AccountScreens: XCTestCase {
    private var app: XCUIApplication!
    private var server: AccountServer!

    override func setUp() async throws {
        continueAfterFailure = true
        XCUIDevice.shared.orientation = .portrait
        server = try AccountServer()
    }

    override func tearDown() async throws { XCUIDevice.shared.appearance = .light }

    private func launch(text: String? = nil) {
        app = XCUIApplication()
        app.ownAccount(server.url)
        app.launchEnvironment["WISP_UPDATE_SITE"] = "http://127.0.0.1:9" // nothing listens there: no notice
        if let text { app.launchArguments = ["-UIPreferredContentSizeCategoryName", "UICTContentSizeCategory\(text)"] }
        app.launch()
    }

    private func picture(_ name: String) {
        sleep(1)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
        // What VoiceOver reads: every control has a name and says what it is.
        // Behind an alert VoiceOver rightly reads nothing, and the text seen there would count as missed.
        var kinds: XCUIAccessibilityAuditType = [.sufficientElementDescription, .trait]
        if !app.alerts.firstMatch.exists { kinds.insert(.elementDetection) }
        do { try app.performAccessibilityAudit(for: kinds) }
        catch { XCTFail("\(name): the audit did not run: \(error)") }
    }

    private func reach(_ element: XCUIElement) {
        _ = element.waitForExistence(timeout: 3)
        for _ in 0..<12 where !(element.exists && element.isHittable) { app.swipeUp() }
    }

    /// There, wholly on screen once scrolled to, and big enough to tap.
    private func check(_ query: XCUIElement, _ what: String, target: Bool = true, file: StaticString = #filePath, line: UInt = #line) {
        let element = query.firstMatch
        reach(element)
        guard element.exists else { return XCTFail("\(what) is missing", file: file, line: line) }
        let screen = app.windows.firstMatch.frame, f = element.frame
        XCTAssertTrue(f.minX >= -1 && f.maxX <= screen.maxX + 1, "\(what) is wider than the screen: \(f)", file: file, line: line)
        XCTAssertTrue(element.isHittable, "\(what) cannot be tapped", file: file, line: line)
        if target { XCTAssertGreaterThanOrEqual(f.height, 43.5, "\(what) is small: \(f)", file: file, line: line) }
    }

    private func text(_ part: String) -> XCUIElement { app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", part)).firstMatch }

    private func settings() {
        let settings = app.buttons["Settings…"].firstMatch // under the last profile
        reach(settings)
        settings.tap()
        XCTAssertTrue(app.navigationBars["Settings"].waitForExistence(timeout: 5))
    }

    private func back() { app.navigationBars.buttons.element(boundBy: 0).tap() }

    private func walk(_ look: String) {
        check(app.buttons["Make an Account"], "first: Make an Account")
        check(app.buttons["Log In"], "first: Log In")
        picture("\(look)-01-start")
        app.buttons["Make an Account"].firstMatch.tap()
        XCTAssertTrue(text("Do not share it").waitForExistence(timeout: 5), "the warning")
        picture("\(look)-02-make")
        app.fill(app.textFields["user"], "yash-1")
        app.fill(app.secureTextFields["newPassword"], "short")
        picture("\(look)-03-typing")
        reach(app.buttons["Make the Account"].firstMatch)
        app.buttons["Make the Account"].firstMatch.tap()
        check(app.staticTexts["problem"], "make: why not", target: false)
        picture("\(look)-04-make-problem")
        back()

        app.signUp(atCode: { picture("\(look)-05-code") })
        settings()
        picture("\(look)-06-settings")
        check(app.buttons["syncNow"], "settings: Back Up")
        for name in ["Change Password", "Delete Account", "Log Out"] {
            check(app.buttons[name], "settings: \(name)")
            app.buttons[name].firstMatch.tap()
            XCTAssertTrue(app.navigationBars[name].waitForExistence(timeout: 5))
            picture("\(look)-07-\(name)")
            if name != "Log Out" { back() }
        }
        // Without the server, what is not saved is named.
        back()
        app.navigationBars.buttons["Done"].firstMatch.tap()
        let find = app.textFields["Find or create profile"]
        _ = find.waitForExistence(timeout: 5)
        server.play { _ in .breakBefore }
        find.tap()
        find.typeText("work\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 8))
        app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Show profiles")).firstMatch.tap()
        _ = find.waitForExistence(timeout: 5)
        settings()
        reach(app.buttons["Log Out"].firstMatch)
        app.buttons["Log Out"].firstMatch.tap()
        reach(app.collectionViews.buttons["Log Out"].firstMatch)
        app.collectionViews.buttons["Log Out"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["unsaved"].waitForExistence(timeout: 20), "the names of what is not saved")
        XCTAssertTrue(app.staticTexts["unsaved"].label.contains("work"), app.staticTexts["unsaved"].label)
        check(app.buttons["Try Again"], "log out: Try Again")
        check(app.buttons["Log Out Anyway"], "log out: Log Out Anyway")
        picture("\(look)-08-unsaved")
        // Losing something takes a second yes.
        app.buttons["Log Out Anyway"].firstMatch.tap()
        XCTAssertTrue(app.alerts["Lose these changes?"].waitForExistence(timeout: 5), "no second question")
        picture("\(look)-08b-sure")
        app.alerts.buttons["Cancel"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["unsaved"].waitForExistence(timeout: 5), "Cancel keeps everything")
        server.play(nil)
        app.buttons["Try Again"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Make an Account"].firstMatch.waitForExistence(timeout: 20), "logged out")

        // Another device has it: logging in takes over at once.
        server.change("yash-1") { $0!.sessions = ["other": .init(state: "active", device: "Yash’s old iPhone", at: 0)] }
        app.buttons["Log In"].firstMatch.tap()
        XCTAssertTrue(app.navigationBars["Log In"].waitForExistence(timeout: 5))
        let before = text("Press Back Up on your other device first")
        for _ in 0..<6 where !before.exists { app.swipeUp() } // at large text it is under the fold
        XCTAssertTrue(before.waitForExistence(timeout: 5), "login: what to do before")
        picture("\(look)-09-login")
        app.fill(app.textFields["user"], "yash-1")
        app.fill(app.secureTextFields["password"], "correct horse\n")
        app.noSaving()
        XCTAssertTrue(find.waitForExistence(timeout: 20), "the profiles came")
        XCTAssertTrue(app.buttons["card-work"].waitForExistence(timeout: 5), "work is back")

        // And another one takes over, while a new profile here is too big.
        server.play { $0.hasPrefix("PUT") ? .answer(413, #"{"error":"This profile is too big to back up (6 MB at most).","code":"big"}"#) : nil }
        find.tap()
        find.typeText("huge\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 8))
        server.change("yash-1") { a in
            for id in a!.sessions.keys { a!.sessions[id]!.state = "replaced" }
            a!.sessions["other"] = .init(state: "active", device: "iPad", at: 0)
        }
        XCUIDevice.shared.press(.home)
        app.activate()
        XCTAssertTrue(text("You logged in on iPad").waitForExistence(timeout: 40), "it says that the profiles moved")
        XCTAssertTrue(app.staticTexts["huge"].waitForExistence(timeout: 20), "what stayed is named")
        XCTAssertFalse(app.staticTexts["work"].exists)
        check(app.buttons["Log In"], "moved: Log In")
        check(app.buttons["Make Another Account"], "moved: Make Another Account")
        picture("\(look)-11-moved")

        // The one that stayed can go into another account.
        server.play(nil)
        app.buttons["Make Another Account"].firstMatch.tap()
        app.fill(app.textFields["user"], "yash-2")
        back()
        app.buttons["Log In"].firstMatch.tap()
        reach(app.buttons["Forgot Password?"].firstMatch)
        app.buttons["Forgot Password?"].firstMatch.tap()
        XCTAssertTrue(app.navigationBars["Forgot Password"].waitForExistence(timeout: 5))
        picture("\(look)-12-forgot")
    }

    func testLight() { launch(); walk("light") }
    func testDark() throws {
        XCUIDevice.shared.appearance = .dark
        launch()
        _ = app.buttons["Log In"].firstMatch.waitForExistence(timeout: 8)
        // wisp started from here can stay light: then there is nothing to look at, and no light pictures named dark.
        try XCTSkipIf(brightness() >= 0.3, "the Simulator would not go dark: restart it, or `xcrun simctl ui <id> appearance dark`")
        walk("dark")
    }

    /// Of the dot near the left edge, half way down: the background.
    private func brightness() -> Double {
        sleep(1)
        guard let image = XCUIScreen.main.screenshot().image.cgImage?.cropping(to: CGRect(x: 8, y: 900, width: 1, height: 1)) else { return 1 }
        var rgba = [UInt8](repeating: 0, count: 4)
        CGContext(data: &rgba, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4, space: CGColorSpaceCreateDeviceRGB(),
                  bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)?.draw(image, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        return Double(Int(rgba[0]) + Int(rgba[1]) + Int(rgba[2])) / 765
    }
    func testLargeText() { launch(text: "AccessibilityXXXL"); walk("large") }

    /// The code is what the server knows, and profiles without an account are told where they go.
    func testTheCodeAndProfilesWithoutAnAccount() {
        launch()
        app.buttons["Make an Account"].firstMatch.tap()
        app.fill(app.textFields["user"], "yash-1")
        app.fill(app.secureTextFields["newPassword"], "correct horse")
        app.fill(app.secureTextFields["newPasswordAgain"], "correct horse")
        reach(app.buttons["Make the Account"].firstMatch)
        app.buttons["Make the Account"].firstMatch.tap()
        app.noSaving()
        let code = app.staticTexts["code"].firstMatch
        XCTAssertTrue(code.waitForExistence(timeout: 15))
        XCTAssertFalse(app.buttons["Continue"].firstMatch.isEnabled, "not before the tick")
        picture("code")
        app.buttons["Copy"].firstMatch.tap()
        XCTAssertTrue(app.buttons["Copied"].firstMatch.waitForExistence(timeout: 3))
        app.terminate(); app.launch()
        XCTAssertTrue(code.waitForExistence(timeout: 8), "shown again until it is saved")
        app.saveCode()
        app.fill(app.textFields["Find or create profile"], "work\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 8))
        app.buttons.matching(NSPredicate(format: "label CONTAINS %@", "Show profiles")).firstMatch.tap()
        _ = app.textFields["Find or create profile"].waitForExistence(timeout: 5)
        settings()
        reach(app.buttons["Delete Account"].firstMatch)
        app.buttons["Delete Account"].firstMatch.tap()
        app.fill(app.secureTextFields["password"], "correct horse")
        app.collectionViews.buttons["Delete Account"].firstMatch.tap()
        picture("delete-sure")
        app.alerts.buttons["Delete"].firstMatch.tap()
        app.noSaving()
        XCTAssertTrue(text("Your profile moves into it").waitForExistence(timeout: 15))
        picture("start-with-profiles")
        XCTAssertNil(server.account("yash-1"))
    }
}
