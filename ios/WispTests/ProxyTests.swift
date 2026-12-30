import XCTest
@testable import Wisp

/// The same cases as Android's ProxyRules, plus how a profile keeps its proxy on disk.
final class ProxyTests: XCTestCase {
    private var root: URL!
    private var p: Profiles!
    private var store: ProxyStore!

    override func setUp() {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-\(UUID().uuidString)")
        p = Profiles(root: root)
        store = ProxyStore(profiles: p)
    }
    override func tearDown() {
        for n in p.names() { store.forget(n) }
        try? FileManager.default.removeItem(at: root)
    }

    func testPastedFormsAllParse() {
        let plain = PastedProxy(kind: nil, host: "1.2.3.4", port: 1080, user: "", pass: "")
        XCTAssertEqual(parsePastedProxy("1.2.3.4:1080"), plain)
        let login = PastedProxy(kind: nil, host: "p.example.com", port: 8000, user: "bob", pass: "s3cret")
        XCTAssertEqual(parsePastedProxy("bob:s3cret@p.example.com:8000"), login)
        XCTAssertEqual(parsePastedProxy("p.example.com:8000:bob:s3cret"), login)
        XCTAssertEqual(parsePastedProxy("socks5://bob:s3cret@p.example.com:8000")?.kind, .socks5)
        XCTAssertEqual(parsePastedProxy("http://p.example.com:8000/")?.kind, .http)
        XCTAssertEqual(parsePastedProxy("[2001:db8::1]:1080")?.host, "2001:db8::1")
        XCTAssertEqual(parsePastedProxy("u:p:a:ss@h.example:1")?.pass, "p:a:ss", "colons stay in the password")
    }

    func testPastedRubbishIsRefused() {
        for bad in ["", "host", "host:", "host:99999", "ftp://h:1", "h h:1", "h:1:u", "http://h/path:1", ":1080"] {
            XCTAssertNil(parsePastedProxy(bad), bad)
        }
    }

    func testFormChecksEveryField() {
        XCTAssertEqual(proxyForm(.none, "junk here", "x", "u", "p"), .success(ProxySpec()))
        XCTAssertEqual(proxyForm(.socks5, " p.example.com ", "1080", "u", "pw"),
                       .success(ProxySpec(kind: .socks5, host: "p.example.com", port: 1080, user: "u", pass: "pw")))
        for bad in [proxyForm(.http, "http://h", "80", "", ""), proxyForm(.http, "h", "0", "", ""),
                    proxyForm(.http, "h", "80", "a:b", ""), proxyForm(.http, "h", "80", "", "pw"),
                    proxyForm(.http, "h", "80", "u", "a\nb")] {
            if case .success = bad { XCTFail("accepted a bad field") }
        }
    }

    func testDescriptionNeverShowsThePassword() {
        let s = ProxySpec(kind: .http, host: "h", port: 1, user: "u", pass: "topsecret")
        XCTAssertFalse("\(s)".contains("topsecret"))
        XCTAssertFalse(String(reflecting: s).contains("topsecret"))
    }

    func testSavedProxyComesBackAndThePasswordIsNotInTheFolder() throws {
        try p.create("a")
        let spec = ProxySpec(kind: .socks5, host: "h.example", port: 1080, user: "u", pass: "topsecret")
        try store.save("a", spec)
        XCTAssertEqual(try store.load("a"), spec)
        let dir = root.appendingPathComponent("a")
        for f in try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil) {
            let text = String(decoding: try Data(contentsOf: f), as: UTF8.self)
            XCTAssertFalse(text.contains("topsecret"), f.lastPathComponent)
        }
        XCTAssertTrue(p.rename("a", "b"))
        XCTAssertEqual(try store.load("b"), spec, "a rename keeps the proxy and its password")
    }

    func testAProxiedProfileNeverBecomesDirectByAccident() throws {
        try p.create("a")
        try store.save("a", ProxySpec(kind: .http, host: "h", port: 80))
        let dir = root.appendingPathComponent("a")
        try FileManager.default.removeItem(at: dir.appendingPathComponent("proxy.json"))
        XCTAssertThrowsError(try store.load("a"), "lost settings: the profile must load nothing")
        try "not json".write(to: dir.appendingPathComponent("proxy.json"), atomically: true, encoding: .utf8)
        XCTAssertThrowsError(try store.load("a"))
        try store.save("a", ProxySpec())
        XCTAssertEqual(try store.load("a"), ProxySpec(), "only the user's own None takes the lock off")
    }

    func testAMissingPasswordIsAnErrorNotAnEmptyOne() throws {
        try p.create("a")
        try store.save("a", ProxySpec(kind: .http, host: "h", port: 80, user: "u", pass: "pw"))
        store.forgetPassword("a")
        XCTAssertThrowsError(try store.load("a"))
    }
}
