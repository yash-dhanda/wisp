import XCTest

/// Uses the newer features as a person would: a userscript, text size, a profile saved to a file and read back,
/// Follow proxy, and a proxy that is down.
@MainActor
final class FeatureScreens: XCTestCase {
    private var app: XCUIApplication!
    private var accounts: AccountServer!
    private var site: PageServer!

    override func setUp() async throws {
        continueAfterFailure = false
        app = XCUIApplication()
        accounts = try AccountServer()
        site = try PageServer()
        app.ownAccount(accounts.url)
        app.launchEnvironment["WISP_UPDATE_SITE"] = "http://127.0.0.1:1"
        app.launch()
        app.signUp()
    }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    private func tap(_ element: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertTrue(element.firstMatch.waitForExistence(timeout: 10), "\(what) is missing", file: file, line: line)
        element.firstMatch.tap()
    }

    private func button(containing text: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", text)).firstMatch
    }

    private func shows(_ text: String, _ timeout: TimeInterval = 20) -> Bool {
        app.webViews.staticTexts[text].waitForExistence(timeout: timeout)
    }

    private func create(_ name: String) {
        let find = app.textFields["Find or create profile"]
        if !find.exists { button(containing: "Show profiles").tap() }
        tap(find, "the search box")
        find.typeText(name + "\n")
        XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 8))
    }

    private func go(_ url: String) {
        tap(app.buttons["address"], "the address")
        let field = app.textFields["addressField"]
        XCTAssertTrue(field.waitForExistence(timeout: 5))
        let intro = app.buttons["Continue"]
        if intro.waitForExistence(timeout: 1) { intro.tap() }
        if let old = field.value as? String, old.hasPrefix("http") {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count))
        }
        let start = Date()
        field.typeText(url + "\n")
        // See `ScreensTests.go`: XCUITest lost track of the keyboard, and each later step would wait a minute, twice.
        // wisp opens on the profile and page it was on.
        if Date().timeIntervalSince(start) > 45 {
            app.terminate()
            app.launch()
            XCTAssertTrue(app.buttons["address"].waitForExistence(timeout: 10))
        }
    }

    private func settings() {
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Settings…"], "Settings")
    }

    func testTheConsoleOpensUnderThePageRunsCodeAndCloses() {
        create("work")
        go(site.base + "one")
        XCTAssertTrue(shows("/one"))
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Page"], "Page")
        picture("menu")
        tap(app.buttons["Console"], "Console")
        let line = app.textFields["consoleCode"]
        tap(line, "the line to run code")
        let intro = app.buttons["Continue"]
        if intro.waitForExistence(timeout: 1) { intro.tap() }
        line.typeText("console.warn('from ' + \"here\"); 6 * 7\n")
        XCTAssertTrue(app.staticTexts["from here"].waitForExistence(timeout: 8), "what the page said is not shown")
        XCTAssertTrue(app.staticTexts["42"].exists, "the result is not shown")
        XCTAssertFalse(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "Error")).firstMatch.exists, "an error that is not the page's")
        XCTAssertTrue(shows("/one"), "the page is hidden")
        XCTAssertTrue(app.webViews.staticTexts["/one"].isHittable, "the page is covered")
        picture("console with keyboard")
        let close = app.buttons["Close Console"]
        XCTAssertTrue(close.isHittable, "close is out of reach")
        app.swipeDown()
        let handle = app.otherElements["Console height"]
        XCTAssertTrue(handle.waitForExistence(timeout: 5), "nothing to size it with")
        let before = handle.frame.minY
        handle.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.5))
            .press(forDuration: 0.1, thenDragTo: app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.05)))
        XCTAssertLessThan(handle.frame.minY, before - 40, "it did not grow")
        XCTAssertTrue(app.webViews.staticTexts["/one"].isHittable, "the page is covered when the console is tall")
        picture("console tall")
        tap(close, "Close Console")
        XCTAssertFalse(line.exists)
    }

    func testMakingAnAccountAsksAboutTheScriptButton() {
        app.terminate()
        app.ownAccount(accounts.url) // a new home: nobody is logged in
        app.launch()
        for way in ["Log In", "Make an Account"] {
            tap(app.buttons[way], way)
            let have = app.switches["Have it"]
            XCTAssertTrue(have.waitForExistence(timeout: 8), "\(way) does not ask")
            for _ in 0..<4 where !have.isHittable { app.swipeUp() }
            XCTAssertEqual(have.value as? String, "1", "yes is chosen")
            XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "also Buy, Send or Delete")).firstMatch.exists,
                          "it does not say what it presses")
            picture(way)
            if way == "Log In" { tap(app.navigationBars.buttons.element(boundBy: 0), "back") }
        }
        let have = app.switches["Have it"]
        have.switches.firstMatch.tap()
        XCTAssertEqual(have.value as? String, "0")
        app.terminate()
        app.launch()
        app.signUp("yash-2") // setUp has the first name
        create("work")
        go(site.base + "one")
        XCTAssertFalse(app.buttons["Page script"].exists, "no was not kept")
    }

    func testTheScriptButtonPressesOnlyWhenAskedAndOnListedWebsites() {
        create("work")
        go(site.base + "button")
        XCTAssertTrue(shows("/button"))
        let pressed = app.webViews.buttons["pressed"]
        XCTAssertFalse(pressed.waitForExistence(timeout: 3), "it ran unasked")
        let button = app.buttons["Page script"]
        XCTAssertEqual(button.value as? String, "Off")
        tap(button, "the script button")
        XCTAssertEqual(button.value as? String, "Running")
        XCTAssertTrue(pressed.waitForExistence(timeout: 8), "nothing was pressed")
        picture("running")
        tap(button, "the script button")
        XCTAssertEqual(button.value as? String, "Off")
        settings()
        let link = app.textFields["Paste a link"]
        for _ in 0..<4 where !link.isHittable { app.swipeUp() }
        tap(link, "the link box")
        let intro = app.buttons["Continue"]
        if intro.waitForExistence(timeout: 1) { intro.tap() }
        link.typeText(site.base + "anything\n")
        XCTAssertTrue(app.staticTexts["127.0.0.1"].waitForExistence(timeout: 5), "not listed")
        picture("listed")
        tap(app.buttons["Done"], "Done")
        XCTAssertEqual(button.value as? String, "Running")
        settings()
        let have = app.switches["Have it"]
        for _ in 0..<4 where !have.isHittable { app.swipeUp() }
        have.switches.firstMatch.tap()
        XCTAssertFalse(app.textFields["Paste a link"].exists, "the list is offered without the button")
        tap(app.buttons["Done"], "Done")
        XCTAssertFalse(button.exists, "the button is still there")
    }

    func testThePageMenuTheCardAndSettingsHaveWhatAndroidHas() {
        create("work")
        go(site.base + "one")
        XCTAssertTrue(shows("/one"))
        create("home")
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Page"], "Page")
        for item in ["Forward", "Open in Another Profile", "Print or Save as PDF…", "Downloads…", "Userscripts…"] {
            XCTAssertTrue(app.buttons[item].waitForExistence(timeout: 5), "\(item) is missing")
        }
        picture("page menu")
        app.coordinate(withNormalizedOffset: CGVector(dx: 0.05, dy: 0.1)).tap()
        settings()
        let downloads = app.buttons["Downloads…"]
        for _ in 0..<4 where !downloads.isHittable { app.swipeUp() }
        XCTAssertTrue(app.switches["Search with Google"].exists, "no search switch")
        XCTAssertTrue(app.switches["Pull down to refresh"].exists, "no pull switch")
        tap(downloads, "Downloads")
        XCTAssertTrue(app.navigationBars["Downloads"].waitForExistence(timeout: 5))
        tap(app.navigationBars.buttons.element(boundBy: 0), "back")
        tap(app.buttons["Done"], "Done")
        button(containing: "Show profiles").tap()
        app.buttons["card-work"].press(forDuration: 1.2)
        tap(app.buttons["Clear Data"], "Clear Data")
        picture("clear")
        tap(app.buttons["Clear Data"], "Clear Data, again")
        XCTAssertTrue(app.staticTexts.matching(NSPredicate(format: "label CONTAINS %@", "signed out of every site")).firstMatch.waitForExistence(timeout: 8))
    }

    func testAUserscriptIsInstalledRunsAndCanBeTurnedOff() {
        create("work")
        go(site.base + "one")
        XCTAssertTrue(shows("/one"))
        settings()
        tap(app.buttons["Userscripts…"], "Userscripts")
        let source = app.textViews["Userscript source"]
        tap(source, "the source box")
        let intro = app.buttons["Continue"]
        if intro.waitForExistence(timeout: 1) { intro.tap() }
        source.typeText("// ==UserScript==\n// @name Marker\n// @match http://127.0.0.1/*\n// ==/UserScript==\ndocument.body.append('script ran')")
        tap(app.buttons["Review Script"], "Review Script")
        tap(app.buttons["Install"], "Install")
        XCTAssertTrue(app.buttons["Marker"].firstMatch.waitForExistence(timeout: 8), "not listed")
        picture("installed")
        tap(app.navigationBars.buttons.element(boundBy: 0), "back")
        tap(app.navigationBars.buttons["Done"], "Done")
        go(site.base + "two")
        XCTAssertTrue(shows("script ran"), "the script did not run")
        picture("ran")

        settings()
        tap(app.buttons["Userscripts…"], "Userscripts")
        tap(app.buttons["Marker"], "the script")
        let on = app.switches["work"].firstMatch
        XCTAssertTrue(on.waitForExistence(timeout: 8), "no switch for the profile")
        on.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        tap(app.navigationBars.buttons.element(boundBy: 0), "back")
        tap(app.navigationBars.buttons.element(boundBy: 0), "back")
        tap(app.navigationBars.buttons["Done"], "Done")
        go(site.base + "three")
        XCTAssertTrue(shows("/three"))
        XCTAssertFalse(shows("script ran", 3), "it still runs")
    }

    func testTextSizeIsKeptOverARestart() {
        create("work")
        go(site.base + "words")
        XCTAssertTrue(shows("/words"))
        let small = app.webViews.staticTexts["/words"].frame.height
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Page"], "Page")
        tap(button(containing: "Text Size"), "Text Size")
        tap(app.buttons["200%"], "200%")
        sleep(1)
        XCTAssertGreaterThan(app.webViews.staticTexts["/words"].frame.height, small * 1.5, "the page did not grow")
        picture("large")
        app.terminate()
        app.launch()
        XCTAssertTrue(shows("/words"))
        XCTAssertGreaterThan(app.webViews.staticTexts["/words"].frame.height, small * 1.5, "not kept")
    }

    func testAProfileIsSavedToAFileAndReadBack() {
        create("walked")
        go(site.base + "signin")
        XCTAssertTrue(shows("/signin"))
        for logins in [false, true] {
            button(containing: "Show profiles").tap()
            let card = app.buttons["card-walked"]
            XCTAssertTrue(card.waitForExistence(timeout: 8))
            card.press(forDuration: 1.2)
            tap(app.buttons["Export to a File…"], "Export")
            tap(app.buttons[logins ? "Include Logins" : "Settings Only"], "the choice")
            picture(logins ? "exporter-logins" : "exporter")
            // The system's file screen. A second file of the same name asks whether to replace it.
            tap(app.buttons["DOCPicker.actionButton"], "the file screen's Save")
            if app.buttons["Replace"].waitForExistence(timeout: 3) { app.buttons["Replace"].tap() }
            XCTAssertTrue(app.staticTexts["Saved walked as a file."].waitForExistence(timeout: 10), "not saved")
            tap(app.buttons["Add a shared profile…"], "add")
            tap(app.buttons["Choose a File…"], "Choose a File")
            picture(logins ? "picker-logins" : "picker")
            let file = app.cells.matching(NSPredicate(format: "label CONTAINS[c] %@", "wisp-walked")).firstMatch
            // The file screen opens in wisp's own folder; what was just saved elsewhere is under Recents.
            if !file.waitForExistence(timeout: 3) { tap(app.buttons["Recents"], "Recents") }
            tap(file, "the saved file")
            if logins { tap(app.alerts.buttons["Import"], "the warning's Import") }
            let name = logins ? "walked-3" : "walked-2"
            XCTAssertTrue(app.buttons["card-\(name)"].waitForExistence(timeout: 15) || app.buttons["address"].waitForExistence(timeout: 2),
                          "\(name) was not made")
            picture(logins ? "imported-logins" : "imported")
            if app.buttons["card-walked"].exists { app.buttons["card-walked"].tap() }
        }
    }

    func testAProxyThatIsDownSaysSoAndNothingGoesAround() {
        create("work")
        go(site.base + "before")
        XCTAssertTrue(shows("/before"))
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Proxy…"], "Proxy")
        tap(app.segmentedControls.buttons["HTTP"], "HTTP")
        let host = app.textFields["Host (or paste the whole proxy)"]
        tap(host, "host")
        let intro = app.buttons["Continue"]
        if intro.waitForExistence(timeout: 1) { intro.tap() }
        host.typeText("127.0.0.1")
        let port = app.textFields["Port"]
        port.tap()
        port.typeText("1")
        tap(app.navigationBars.buttons["Save"], "Save")
        // Follow proxy too: with no answer from the proxy there is nothing to follow, and nothing goes direct.
        tap(app.buttons["Menu"], "Menu")
        tap(app.buttons["Page"], "Page")
        tap(app.buttons["Identity…"], "Identity")
        let follow = app.switches["Follow proxy"].firstMatch
        XCTAssertTrue(follow.waitForExistence(timeout: 8))
        follow.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        tap(app.navigationBars.buttons["Save"], "Save")
        // The Mac by its name: this iPhone's own addresses are never proxied.
        let port4 = URL(string: site.base)!.port!
        go("http://\(ProcessInfo.processInfo.hostName):\(port4)/after")
        XCTAssertTrue(app.staticTexts["Proxy down for work"].waitForExistence(timeout: 45), "not said")
        picture("down")
        XCTAssertNil(site.firstCookies["/after"], "it went around the proxy")
        button(containing: "Show profiles").tap()
        XCTAssertTrue(button(containing: "PROXY DOWN").waitForExistence(timeout: 8), "the card does not say it")
        picture("down-card")
    }
}
