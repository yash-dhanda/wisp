import XCTest

/// Walks through every screen, checks that its controls are on screen and can be tapped, and keeps a picture
/// of each. Run it on the iPhones wisp is made for with ios/screens.sh.
@MainActor
final class ScreensTests: XCTestCase {
    private var app: XCUIApplication!

    override func setUp() async throws {
        continueAfterFailure = true
        app = XCUIApplication()
        XCUIDevice.shared.orientation = .portrait
        app.launch()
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

    private func create(_ name: String) {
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
        if let old = field.value as? String, old.hasPrefix("http") {
            field.coordinate(withNormalizedOffset: CGVector(dx: 0.99, dy: 0.5)).tap()
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: old.count))
        }
        field.typeText(url + "\n")
    }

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
        let add = app.buttons["Add Bookmark"]
        if add.waitForExistence(timeout: 5) { picture("2-menu"); add.tap() } else { picture("2-menu"); app.buttons["Remove Bookmark"].tap(); menu.tap(); app.buttons["Add Bookmark"].tap() }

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
        app.buttons["Proxy for this profile…"].tap()
        check(app.navigationBars.buttons["Cancel"], "proxy: Cancel")
        check(app.navigationBars.buttons["Save"], "proxy: Save")
        picture("7-proxy")
        app.navigationBars.buttons["Cancel"].firstMatch.tap()

        menu.tap()
        app.buttons["Import Cookies…"].tap()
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

        showSwitcher()
        sleep(1)
        check(find, "profiles: the search box")
        check(app.buttons["Back to the page"], "profiles: the close button")
        check(app.buttons["Sleep all"], "profiles: Sleep all")
        check(button(containing: "work"), "profiles: a card")
        picture("8-profiles")
    }
}
