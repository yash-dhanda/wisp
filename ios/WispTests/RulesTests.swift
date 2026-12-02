import XCTest
@testable import Wisp

final class RulesTests: XCTestCase {
    private func parsed(_ json: String) throws -> [[String: Any]] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [[String: Any]])
    }

    func testBlockedHostsBecomeOneEscapedRuleEach() throws {
        let json = rulesJSON(hostsText: "# ads\ndoubleclick.net\n\n  localhost  \n")
        let rules = try parsed(json)
        XCTAssertEqual(rules.count, 2)
        let filter = (rules[0]["trigger"] as? [String: Any])?["url-filter"] as? String
        XCTAssertEqual(filter, #"^[^:]+://+([^:/]+\.)?doubleclick\.net[:/]"#)
        XCTAssertFalse(json.contains("#"), "comment lines must not become rules")
    }

    func testTheRegexMatchesTheHostAndItsSubdomainsOnly() throws {
        let filter = try XCTUnwrap(((try parsed(rulesJSON(hostsText: "doubleclick.net")))[0]["trigger"] as? [String: Any])?["url-filter"] as? String)
        let re = try NSRegularExpression(pattern: filter)
        func hit(_ s: String) -> Bool { re.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) != nil }
        XCTAssertTrue(hit("https://doubleclick.net/x"))
        XCTAssertTrue(hit("https://ad.doubleclick.net/x"))
        XCTAssertFalse(hit("https://notdoubleclick.net/"))
        XCTAssertFalse(hit("https://doubleclick.net.example.com/"))
        XCTAssertFalse(hit("https://example.com/doubleclick.net"))
    }

    func testLiteBlocksHeavyResourcesAndThirdPartyScriptsOnly() throws {
        let rules = try parsed(liteRulesJSON())
        XCTAssertEqual(rules.count, 2)
        let json = liteRulesJSON()
        for kept in ["document", "style-sheet", "raw", "first-party"] { XCTAssertFalse(json.contains(kept), kept) }
    }
}
