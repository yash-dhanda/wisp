import XCTest
@testable import Wisp

/// Cookies pasted by the user: the same inputs and answers as desktop (`src/share.rs`) and Android.
final class CookieTests: XCTestCase {
    private let now: Int64 = 1_700_000_000

    private func cookie(_ name: String, _ value: String, _ domain: String, hostOnly: Bool = false, path: String = "/",
                        expires: Int64 = 0, secure: Bool = false, httpOnly: Bool = false, sameSite: String = "") -> WebCookie {
        WebCookie(name: name, value: value, domain: domain, hostOnly: hostOnly, path: path, expires: expires, secure: secure, httpOnly: httpOnly, sameSite: sameSite)
    }

    func testAnOversizedPasteIsRefused() {
        let text = "sid=1;" + String(repeating: " ", count: 16 * 1024 * 1024)
        XCTAssertTrue(parseCookieText(text, site: "https://example.com/", now: 0).isEmpty)
    }

    func testAnExtensionsJSON() {
        let text = """
        [{"domain":".example.com","expirationDate":1900000000.5,"hostOnly":false,"httpOnly":true,"name":"sid","path":"/","sameSite":"no_restriction","secure":true,"session":false,"storeId":"0","value":"v"},
         {"domain":"www.example.com","name":"s","value":"w","session":true,"expirationDate":5},{"domain":"e.com","name":"old","value":"1","expirationDate":1000},{"name":"nowhere","value":"1"}]
        """
        XCTAssertEqual(parseCookieText(text, site: nil, now: now), [
            cookie("sid", "v", "example.com", expires: 1_900_000_000, secure: true, httpOnly: true, sameSite: "none"),
            cookie("s", "w", "www.example.com", hostOnly: true),
        ])
        let state = #"{"cookies":[{"name":"a","value":"1","domain":"e.com","path":"/","expires":-1,"httpOnly":false,"secure":false,"sameSite":"Lax"}],"origins":[]}"#
        XCTAssertEqual(parseCookieText(state, site: nil, now: now), [cookie("a", "1", "e.com", hostOnly: true, sameSite: "lax")])
    }

    func testACookiesTxtFile() {
        let text = "# Netscape HTTP Cookie File\n.example.com\tTRUE\t/\tTRUE\t1900000000\tsid\tv\n#HttpOnly_e.com\tFALSE\t/x\tFALSE\t0\tb\t2\r\n"
        XCTAssertEqual(parseCookieText(text, site: nil, now: now), [
            cookie("sid", "v", "example.com", expires: 1_900_000_000, secure: true),
            cookie("b", "2", "e.com", hostOnly: true, path: "/x", httpOnly: true),
        ])
    }

    func testAPlainLineBelongsToTheSiteGiven() {
        let line = parseCookieText("Cookie: a=1; b=x=y; a=2; =z", site: "https://Shop.example.com", now: now)
        XCTAssertEqual(line.map(\.name), ["a", "b"])
        XCTAssertEqual(line.map(\.value), ["1", "x=y"])
        XCTAssertTrue(line.allSatisfy { $0.secure && !$0.hostOnly && $0.domain == "shop.example.com" })
        let www = parseCookieText("a=1; __Host-b=2", site: "https://www.example.com", now: now)
        XCTAssertEqual(www, [cookie("a", "1", "example.com", secure: true), cookie("__Host-b", "2", "www.example.com", hostOnly: true, secure: true)])
        XCTAssertEqual(parseCookieText("a=1", site: "http://10.0.0.7:8080", now: now), [cookie("a", "1", "10.0.0.7", hostOnly: true)])
        XCTAssertEqual(parseCookieText("a=1", site: "https://www.com", now: now).first?.domain, "www.com")
        for nothing in ["", "a=1", "[", "{}", "hello"] {
            XCTAssertEqual(parseCookieText(nothing, site: nil, now: now), [], nothing)
        }
    }

    func testACookieThatWouldSayMoreThanItShouldIsDropped() {
        XCTAssertFalse(validCookie(cookie("a", "1;domain=.com", "e.com")))
        XCTAssertFalse(validCookie(cookie("a=b", "1", "e.com")))
        XCTAssertFalse(validCookie(cookie("a", "1\n", "e.com")))
        XCTAssertFalse(validCookie(cookie("b", "1", "E com")))
        XCTAssertFalse(validCookie(cookie("c", "1", "e.com", path: "x")))
        XCTAssertTrue(validCookie(cookie("ok", "", "e.com")))
    }

    func testADescriptionNeverShowsTheValue() {
        XCTAssertFalse("\(cookie("sid", "secret-value", "e.com"))".contains("secret-value"))
    }
}
