import XCTest
@testable import Wisp

/// Reading versions and the site's list. The cases of Android's UpdateTest.kt, and what only JSON can hold.
final class UpdateTests: XCTestCase {
    private let sha = String(repeating: "a", count: 64)

    private func parse(_ json: String) throws -> Release? { try parseRelease(Data(json.utf8)) }
    private func entry(version: String = "0.1.11", file: String = "wisp-ios.ipa", sha: String? = nil) -> String {
        #"{"ios":{"version":"\#(version)","file":"\#(file)","sha256":"\#(sha ?? self.sha)"}}"#
    }

    func testVersionsCompareByNumber() {
        for (a, b) in [("0.1.11", "0.1.10"), ("0.1.10", "0.1.9"), ("0.2.0", "0.1.99"), ("1.0", "0.9.9"), ("0.1.10.1", "0.1.10"), ("v0.2.0", "0.1.10")] {
            XCTAssertTrue(isNewer(a, than: b), "\(a) > \(b)")
        }
        for (a, b) in [("0.1.10", "0.1.10"), ("0.1.10.0", "0.1.10"), ("0.1.9", "0.1.10"), ("", "0.1.10"), ("latest", "0.1.10"),
                       ("0.2.0", "debug"), ("0.2.0-beta", "0.1.10")] {
            XCTAssertFalse(isNewer(a, than: b), "\(a) > \(b)")
        }
        XCTAssertEqual(versionParts("0.1.10"), [0, 1, 10])
        for v in ["1..2", "1.", "1234567", "1.2.3.4.5.6.7", "٣.١", "vv1"] { XCTAssertNil(versionParts(v), v) }
    }

    func testReleasesAreParsed() throws {
        let json = #"{"windows":{"version":"0.5.0","file":"wisp.exe","sha256":"\#(String(repeating: "b", count: 64))"},"ios":{"version":"v0.1.11","file":"wisp-ios.ipa","sha256":"\#(sha.uppercased())","bytes":12}}"#
        XCTAssertEqual(try parse(json), Release(version: "0.1.11", file: "wisp-ios.ipa", sha256: sha)) // lower case, no v
    }

    func testAListWithoutAniPhoneVersion() throws {
        XCTAssertNil(try parse(#"{"windows":{"version":"0.5.0"},"android":{"version":"9.9.9"}}"#))
    }

    func testOddListsAreRefused() {
        let odd = ["", "not json", "<!doctype html><title>502</title>", "[]", "7", #"{"ios":"0.2.0"}"#, #"{"ios":null}"#,
                   #"{"ios":{"version":"0.1.11","file":"wisp-ios.ipa"}}"#, #"{"ios":{"version":1,"file":"wisp-ios.ipa","sha256":"\#(sha)"}}"#,
                   entry(sha: "abc"), entry(sha: String(repeating: "g", count: 64)), entry(version: "soon"),
                   entry(file: "../evil.ipa"), entry(file: "a/b.ipa"), entry(file: "wisp.exe"), entry(file: "x.ipa?y=1"), entry(file: ".ipa"),
                   String(repeating: "[", count: 60_000)]
        for json in odd { XCTAssertThrowsError(try parse(json), String(json.prefix(80))) }
        XCTAssertNoThrow(try parse(entry()))
    }

    /// Info.plist takes its version from project.yml: the test bundle's was made from the same setting.
    func testTheAppKnowsItsVersion() {
        let key = "CFBundleShortVersionString"
        let set = Bundle(for: Self.self).object(forInfoDictionaryKey: key) as? String
        XCTAssertNotNil(set)
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: key) as? String, set)
        XCTAssertNotNil(versionParts(UpdateCheck.installedVersion))
    }
}
