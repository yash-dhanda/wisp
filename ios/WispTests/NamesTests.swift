import XCTest
@testable import Wisp

final class NamesTests: XCTestCase {
    func testNamesCannotEscapeTheProfileFolder() {
        for ok in ["work", "a-b_2", "X", String(repeating: "x", count: 64)] { XCTAssertTrue(validName(ok), ok) }
        for bad in ["", "..", "a/b", "a\\b", "a b", "a:b", "é", ".awake", String(repeating: "x", count: 65)] { XCTAssertFalse(validName(bad), bad) }
    }

    func testInitialsMatchTheDesktopSidebar() {
        XCTAssertEqual(initials("work"), "W")
        XCTAssertEqual(initials("side-project"), "SP")
        XCTAssertEqual(initials("shop-01"), "S1")
        XCTAssertEqual(initials("shop_012"), "S12")
        XCTAssertEqual(initials("a-00"), "A0")
        XCTAssertEqual(initials("y-"), "Y")
        XCTAssertEqual(initials("-"), "-")
    }

    func testAvatarColoursMatchTheDesktopSidebar() {
        XCTAssertEqual(avatarColour("work"), 0x9A5700)
        XCTAssertEqual(avatarColour("main"), 0xA43B8F)
        XCTAssertEqual(avatarColour("music"), 0x00749E)
        XCTAssertEqual(avatarColour("shop-01"), 0x0B7A58)
        XCTAssertEqual(avatarColour("a"), 0x0F6CBD)
    }

    func testAddressesBecomeUrlsOrSearches() {
        XCTAssertNil(addressOf("   "))
        XCTAssertEqual(addressOf("example.com"), "https://example.com")
        XCTAssertEqual(addressOf("localhost:3000"), "http://localhost:3000")
        XCTAssertEqual(addressOf("https://example.com/x"), "https://example.com/x")
        XCTAssertEqual(addressOf("about:blank"), "about:blank")
        XCTAssertEqual(addressOf("rust lang"), "https://duckduckgo.com/?q=rust%20lang")
        XCTAssertEqual(addressOf("hello"), "https://duckduckgo.com/?q=hello")
    }
}
