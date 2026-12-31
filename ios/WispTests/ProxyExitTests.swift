import WebKit
import XCTest
@testable import Wisp

final class ProxyExitTests: XCTestCase {
    private let response = #"{"ip":"192.0.2.8","country_code":"US","timezone":{"id":"America/New_York"},"latitude":40.72,"longitude":-74.01}"#

    func testOnlyAValidAddressAndTimeZoneAreUsed() throws {
        let exit = try XCTUnwrap(ProxyExit.read(Data(response.utf8)))
        XCTAssertEqual(exit.ip, "192.0.2.8")
        XCTAssertEqual(exit.language, "en-US")
        for invalid in [response.replacingOccurrences(of: "192.0.2.8", with: "example.test"),
                        response.replacingOccurrences(of: "America/New_York", with: "No/Zone"),
                        String(response.dropLast()), response + String(repeating: " ", count: 16_384)] {
            XCTAssertNil(ProxyExit.read(Data(invalid.utf8)))
        }
    }

    @MainActor
    func testPageGetsTheExitLanguageAndLocalTime() async throws {
        let exit = try XCTUnwrap(ProxyExit.read(Data(response.utf8)))
        let view = WKWebView()
        let source = ProxyExit.script(exit).source
        let result = try await view.evaluateJavaScript(source + """
            [navigator.language, Intl.DateTimeFormat().resolvedOptions().timeZone,
             new Date('2026-07-01T12:00:00Z').getHours(),
             new Date('2026-01-01T12:00:00Z').getTimezoneOffset()].join(',')
            """) as? String
        XCTAssertEqual(result, "en-US,America/New_York,8,300")
    }

    @MainActor
    func testWithNoExitKnownThePageSeesUTCAndEnglishNotThePhones() async throws {
        let result = try await WKWebView().evaluateJavaScript(ProxyExit.script(nil).source + """
            [navigator.language, Intl.DateTimeFormat().resolvedOptions().timeZone,
             new Date('2026-07-01T12:00:00Z').getTimezoneOffset()].join(',')
            """) as? String
        XCTAssertEqual(result, "en-US,UTC,0")
    }
}
