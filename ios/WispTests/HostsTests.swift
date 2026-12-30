import XCTest
@testable import Wisp

final class HostsTests: XCTestCase {
    func testTheHostOfAnAddress() {
        for (url, host) in [("https://Example.com/x", "example.com"), ("http://u:p@a.b.com:80/x@y", "a.b.com"), ("https://a.com.?q", "a.com"),
                            ("http://[::1]:8080/", "::1"), ("https://a.com#x", "a.com")] { XCTAssertEqual(hostOf(url), host, url) }
        XCTAssertNil(hostOf("about:blank"))
    }

    func testAHostsSiteIsAndroids() {
        for (host, site) in [("a.b.example.com", "example.com"), ("example.com", "example.com"), ("www.bbc.co.uk", "bbc.co.uk"), ("bbc.co.uk", "bbc.co.uk"),
                             ("co.uk", "co.uk"), ("t.co", "t.co"), ("a.t.co", "t.co"), ("10.0.1.5", "10.0.1.5"), ("localhost", "localhost")] {
            XCTAssertEqual(siteOf(host), site, host)
        }
    }

    func testNamesOnlyThisNetworkKnows() {
        for n in ["router", "printer.local", "nas.home.arpa"] { XCTAssertTrue(isLocalName(n), n) }
        for n in ["example.com", "local.example.com"] { XCTAssertFalse(isLocalName(n), n) }
    }
}
