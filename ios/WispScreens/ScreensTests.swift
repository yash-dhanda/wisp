import XCTest

/// Walks through every screen, checks that its controls are on screen and can be tapped, and keeps a picture
/// of each. Run it on the iPhones wisp is made for with ios/screens.sh.
@MainActor
final class ScreensTests: XCTestCase {
    private var app: XCUIApplication!
    private var shares: ShareServer!
    private var accounts: AccountServer!

    override func setUp() async throws {
        continueAfterFailure = true
        app = XCUIApplication()
        shares = try ShareServer() // share links are made and opened here, never on the real server
        app.launchEnvironment["WISP_SHARE_API"] = "http://127.0.0.1:\(shares.port)/api/share"
        app.launchEnvironment["WISP_UPDATE_SITE"] = "http://127.0.0.1:\(shares.port)" // answers 404: no notice
        accounts = try AccountServer()
        app.ownAccount(accounts.url)
        XCUIDevice.shared.orientation = .portrait
        app.launch()
        app.signUp()
    }

    override func tearDown() async throws { XCUIDevice.shared.orientation = .portrait }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }

    /// There, wholly on screen, above the keyboard if one is up, and not covered.
    private func check(_ query: XCUIElement, _ what: String, file: StaticString = #filePath, line: UInt = #line) {
        let element = query.firstMatch // iOS lists some bar buttons twice
        guard element.waitForExistence(timeout: 8) else { return XCTFail("\(what) is missing", file: file, line: line) }
        let screen = app.windows.firstMatch.frame, f = element.frame
        XCTAssertTrue(screen.insetBy(dx: -1, dy: -1).contains(f), "\(what) is partly off screen: \(f) in \(screen)", file: file, line: line)
        let keyboard = app.keyboards.firstMatch
        if keyboard.exists { XCTAssertLessThanOrEqual(f.maxY, keyboard.frame.minY + 1, "\(what) is under the keyboard", file: file, line: line) }
        XCTAssertTrue(element.isHittable, "\(what) cannot be tapped", file: file, line: line)
    }

    private func button(containing text: String) -> XCUIElement {
        app.buttons.matching(NSPredicate(format: "label CONTAINS[c] %@", text)).firstMatch
    }

    private var find: XCUIElement { app.textFields["Find or create profile"] }
    private var address: XCUIElement { app.buttons["address"] }
    private var menu: XCUIElement { app.buttons["Menu"] }

    private func showSwitcher() {
        if find.exists { return }
        button(containing: "Show profiles").tap()
        _ = find.waitForExistence(timeout: 5)
    }

    /// The profile that was opened last, to come back to after a restart.
    private var opened = ""

    private func create(_ name: String) {
        opened = name
        showSwitcher()
        find.tap()
        find.typeText(name + "\n")
        _ = address.waitForExistence(timeout: 8)
    }

    private func go(_ url: String) {
        address.tap()
        let field = app.textFields["addressField"]
        _ = field.waitForExistence(timeout: 5)
        dismissKeyboardIntro()
        // The cursor is at the end already. A tap there opens iOS's edit menu, and when typing closes that XCUITest
        // can lose track of the animation and wait a minute before every step that follows.
        if let old = field.value as? String, old.hasPrefix("http") {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count))
        }
        let start = Date()
        field.typeText(url + "\n")
        // Now and then XCUITest misses the end of the keyboard's closing (two phones of five on 2026-12-31, both here). wisp goes
        // on as ever, but each later step then waits a minute, twice. Only a new start of the app sets that right.
        if Date().timeIntervalSince(start) > Self.lost {
            XCTContext.runActivity(named: "XCUITest lost track of the keyboard; wisp is started again") { _ in
                app.terminate()
                app.launch()
                create(opened)
            }
        }
    }
    private static let lost = 45.0

    /// A new simulator explains slide-to-type over the keyboard the first time.
    private func dismissKeyboardIntro() {
        let go = app.buttons["Continue"]
        if go.waitForExistence(timeout: 1) { go.tap() }
    }

    private func bar(_ when: String) {
        check(app.buttons["Back"], "\(when): Back")
        check(address, "\(when): the address")
        check(button(containing: "Show profiles"), "\(when): the profiles button")
        check(menu, "\(when): Menu")
    }

    func testIdentityAndUserscriptsFit() {
        create("tools")
        menu.tap()
        app.buttons["Page Settings"].tap()
        check(button(containing: "Text Size"), "page settings: Text Size")
        app.buttons["Identity…"].tap()
        check(button(containing: "Browser"), "identity: browser picker")
        check(app.switches["Follow proxy"], "identity: follow proxy")
        picture("identity")
        button(containing: "Browser").tap()
        check(app.buttons["Windows Chrome"], "identity: the choices")
        picture("identity-choices")
        app.buttons["Phone default"].firstMatch.tap()
        app.buttons["Cancel"].tap()

        menu.tap()
        app.buttons["Settings…"].tap()
        check(app.buttons["Userscripts…"], "settings: Userscripts")
        app.buttons["Userscripts…"].tap()
        check(app.staticTexts["No userscripts installed."], "userscripts: empty list")
        XCTAssertTrue(app.buttons["Review Script"].exists, "userscripts: review")
        picture("userscripts")
    }

    func testEveryScreenFits() throws {
        let server = try PageServer()
        // Four profiles, one with a name too long for its card.
        for name in ["work", "personal", "a-shop-account-with-a-very-long-name", "social"] where !button(containing: name).exists {
            create(name)
        }
        create("work")

        go(server.base + "a-page-with-a-rather-long-title-so-that-it-has-to-be-cut-off-somewhere")
        for n in 1...6 { go(server.base + "page-number-\(n)") }
        _ = app.webViews.staticTexts["/page-number-6"].waitForExistence(timeout: 8)
        bar("browsing")
        picture("1-browser")

        menu.tap()
        check(button(containing: "Block Ads"), "menu: the ad switch")
        for item in ["Reload", "Settings…", "Put to sleep"] { check(app.buttons[item], "menu, without scrolling: \(item)") }
        picture("2-menu")
        let add = app.buttons["Bookmark"], marked = app.buttons["Bookmarked"]
        if marked.exists { marked.tap(); menu.tap(); _ = add.waitForExistence(timeout: 5) } // from an earlier run
        add.tap()

        address.tap()
        check(app.textFields["addressField"], "typing: the address field")
        check(app.buttons["Cancel"], "typing: Cancel")
        check(app.buttons["Remove bookmark"].firstMatch, "typing: the first suggestion's X")
        picture("3-suggestions")

        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        check(app.textFields["addressField"], "typing sideways: the address field")
        check(app.buttons["Cancel"], "typing sideways: Cancel")
        check(app.buttons["Remove bookmark"].firstMatch, "typing sideways: the first suggestion's X")
        picture("4-suggestions-sideways")
        app.buttons["Cancel"].tap()
        sleep(1)
        bar("sideways")
        picture("5-browser-sideways")
        XCUIDevice.shared.orientation = .portrait
        sleep(2)

        menu.tap()
        app.buttons["Bookmarks and History"].tap()
        check(app.buttons["Done"], "the list: Done")
        check(app.searchFields.firstMatch, "the list: search")
        app.segmentedControls.buttons.element(boundBy: 1).tap()
        check(app.buttons["Clear this history"], "the list: Clear")
        picture("6-history")
        app.buttons["Done"].tap()

        menu.tap()
        app.buttons["Proxy…"].tap()
        check(app.navigationBars.buttons["Cancel"], "proxy: Cancel")
        check(app.navigationBars.buttons["Save"], "proxy: Save")
        picture("7-proxy")
        app.navigationBars.buttons["Cancel"].firstMatch.tap()

        menu.tap()
        app.buttons["Cookies…"].tap()
        let box = app.textViews["cookieText"]
        check(box, "cookies: the box")
        check(app.buttons["Choose a File…"], "cookies: the file button")
        box.tap()
        dismissKeyboardIntro()
        box.typeText("sid=1")
        check(app.navigationBars.buttons["Cancel"], "cookies, typing: Cancel")
        check(app.navigationBars.buttons["Import"], "cookies, typing: Import")
        picture("7b-cookies")
        app.navigationBars.buttons["Import"].firstMatch.tap()
        XCTAssertTrue(app.staticTexts["Added 1 cookie to work."].waitForExistence(timeout: 8), "the cookie was not added")

        menu.tap()
        app.buttons["Data Used…"].tap()
        let count = app.switches["countData"].firstMatch
        check(count, "data: the switch, while counting is off")
        picture("7c-data-off")
        count.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
        XCTAssertTrue(count.waitForNonExistence(timeout: 5), "data: counting did not start")
        check(app.navigationBars.buttons["Done"], "data: Done")
        picture("7d-data")
        app.navigationBars.buttons["Done"].firstMatch.tap()
        XCTAssertTrue(address.waitForExistence(timeout: 8), "the page did not open again")
        menu.tap()
        check(button(containing: "Data Used: "), "menu: the amount")
        app.buttons["Settings…"].tap()
        for _ in 0..<6 where !(count.exists && count.isHittable && count.frame.maxY < app.windows.firstMatch.frame.maxY) { app.swipeUp() }
        check(count, "settings: Count data")
        picture("7e-settings")
        count.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap() // off again for the next run
        app.navigationBars.buttons["Done"].firstMatch.tap()
        _ = address.waitForExistence(timeout: 8)

        showSwitcher()
        sleep(1)
        check(find, "profiles: the search box")
        check(app.buttons["Back to the page"], "profiles: the close button")
        check(app.buttons["Sleep all"], "profiles: Sleep all")
        check(button(containing: "work"), "profiles: a card")
        picture("8-profiles")

        // one profile: a link for it, then take it in
        app.buttons["card-work"].press(forDuration: 1.2)
        app.buttons["Share…"].tap()
        check(app.navigationBars.buttons["Cancel"], "share: Cancel")
        check(app.navigationBars.buttons["Make Link"], "share: Make Link")
        XCTAssertFalse(app.navigationBars.buttons["Make Link"].firstMatch.isEnabled, "no link before the trust tick")
        picture("9-share")
        trust()
        app.navigationBars.buttons["Make Link"].firstMatch.tap()
        let link = app.staticTexts["link-work"]
        check(link, "link ready: the link")
        check(app.navigationBars.buttons["Done"], "link ready: Done")
        picture("10-link")
        let text = link.label
        app.navigationBars.buttons["Done"].firstMatch.tap()

        app.buttons["Add a shared profile…"].tap()
        let paste = app.textViews["shareText"]
        check(paste, "adding: the box")
        paste.tap()
        paste.typeText(text)
        check(app.navigationBars.buttons["Open"], "adding: Open")
        app.navigationBars.buttons["Open"].firstMatch.tap()
        check(app.buttons["Open the Link"], "asked: Open the Link")
        check(app.buttons["Not Now"], "asked: Not Now")
        picture("11-open")
        app.buttons["Open the Link"].tap()
        check(app.buttons["Add Profile"], "inside: Add Profile")
        check(app.buttons["Close"], "inside: Close")
        picture("12-inside")
        app.buttons["Add Profile"].tap()
        let added = app.staticTexts.matching(NSPredicate(format: "label BEGINSWITH %@", "Added work-"))
        XCTAssertTrue(added.firstMatch.waitForExistence(timeout: 10), "the shared profile was not added")

        // several at once
        for _ in 0..<2 { app.scrollViews.firstMatch.swipeDown() } // from the first card on
        app.buttons["Select"].tap()
        // two cards that are wholly in view, by name: by place, a tap can land on another one when the list moves
        sleep(1)
        let top = find.frame.maxY, bottom = app.frame.maxY - 150
        let names = app.buttons.matching(NSPredicate(format: "identifier BEGINSWITH %@", "card-")).allElementsBoundByIndex
            .filter { $0.frame.minY >= top && $0.frame.maxY <= bottom }.prefix(2).map { String($0.identifier.dropFirst(5)) }
        XCTAssertEqual(names.count, 2, "two profile cards")
        for name in names {
            app.buttons["card-\(name)"].tap()
            XCTAssertTrue(app.buttons["card-\(name)"].isSelected, "choosing: \(name) is not ticked")
        }
        check(app.buttons["Share 2 Profiles…"], "choosing: the share button")
        check(app.buttons["Cancel"], "choosing: Cancel")
        picture("13-choosing")
        app.buttons["Share 2 Profiles…"].tap()
        check(app.navigationBars.buttons["Make Links"], "several: Make Links")
        trust()
        app.navigationBars.buttons["Make Links"].firstMatch.tap()
        for name in names {
            XCTAssertTrue(app.staticTexts["link-\(name)"].waitForExistence(timeout: 10), "several: no link for \(name)")
        }
        check(app.staticTexts["link-\(names.first ?? "")"], "several: the first link")
        picture("14-links")
        app.navigationBars.buttons["Done"].firstMatch.tap()
    }

    /// Closed as a swipe in the app switcher does it, and opened again. A cookie with no end date is only in WebKit's
    /// memory, so without wisp's own copy the site would not know who this is.
    func testStaysSignedInAfterWispIsClosed() throws {
        let server = try PageServer()
        func shows(_ path: String) -> Bool { app.webViews.staticTexts[path].waitForExistence(timeout: 20) }
        create("work")
        go(server.base + "signin")
        XCTAssertTrue(shows("/signin"))
        go(server.base + "home")
        XCTAssertTrue(shows("/home"))
        XCTAssertEqual(server.lastCookies, "sid=screen")

        app.terminate()
        server.lastCookies = "not asked"
        app.launch()
        XCTAssertTrue(shows("/home"), "the page of before is back")
        XCTAssertEqual(server.lastCookies, "sid=screen", "signed in from its first request")
        picture("16-still-signed-in")

        go(server.base + "signout")
        XCTAssertTrue(shows("/signout"))
        go(server.base + "after")
        XCTAssertTrue(shows("/after"))
        app.terminate()
        server.lastCookies = "not asked"
        app.launch()
        XCTAssertTrue(shows("/after"))
        XCTAssertEqual(server.lastCookies, "", "signed out stays signed out")
    }

    /// A page's picture is wide when it was taken sideways; its card must keep the size of the others.
    func testCardsSideways() {
        create("work")
        create("social")
        XCUIDevice.shared.orientation = .landscapeLeft
        sleep(2)
        showSwitcher()
        sleep(1)
        picture("15-profiles-sideways")
        let one = app.buttons["card-work"].frame, other = app.buttons["card-social"].frame
        XCTAssertEqual(one.width, other.width, accuracy: 3, // the open one has a border
                        "cards sideways: \(one) \(other)")
        XCTAssertGreaterThanOrEqual(min(one.minX, other.minX), app.windows.firstMatch.frame.minX + 15, "cards sideways: past the edge")
    }

    /// Scroll to the trust switch and turn it on.
    private func trust() {
        let toggle = app.switches["trust"].firstMatch
        for _ in 0..<4 where !(toggle.exists && toggle.isHittable) { app.swipeUp() }
        check(toggle, "share: the trust switch")
        toggle.coordinate(withNormalizedOffset: CGVector(dx: 0.93, dy: 0.5)).tap()
    }
}
