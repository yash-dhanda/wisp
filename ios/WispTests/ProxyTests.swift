import XCTest
@testable import Wisp

/// The Keychain in memory.
final class FakeSecrets: SecretStore {
    var items: [String: String] = [:]
    var refuse = false
    func get(account: String) -> String? { items[account] }
    func set(_ secret: String, account: String) throws {
        if refuse { throw KeychainError(status: -34018) }
        items[account] = secret
    }
    func delete(account: String) { items.removeValue(forKey: account) }
    func accounts() -> [String] { Array(items.keys) }
}

final class ProxyTests: XCTestCase {
    private func check(_ kind: ProxyKind = .socks5, host: String = "proxy.example.com", port: String = "1080",
                       user: String = "", pass: String = "") throws -> ProxySettings {
        try ProxySettings.check(kind: kind, host: host, port: port, user: user, pass: pass)
    }

    func testNoProxyIgnoresTheOtherFields() throws {
        XCTAssertEqual(try check(.none, host: "bad host", port: "x", user: "\n", pass: "p"), .none)
        XCTAssertFalse(ProxySettings.none.isOn)
        XCTAssertNil(ProxySettings.none.summary)
    }

    func testAGoodProxyIsKeptAndTheHostTrimmed() throws {
        let p = try check(.http, host: "  10.0.0.2 \n", port: " 8080 ", user: "al ice", pass: "p@ss word")
        XCTAssertEqual(p, ProxySettings(kind: .http, host: "10.0.0.2", port: 8080, user: "al ice", pass: "p@ss word"))
        XCTAssertTrue(p.isOn)
        XCTAssertEqual(p.summary, "http 10.0.0.2:8080")
        XCTAssertEqual(try check(host: "::1").summary, "socks5 [::1]:1080")
    }

    func testHostRules() {
        XCTAssertThrowsError(try check(host: "")) { XCTAssertEqual($0 as? ProxyError, .hostMissing) }
        XCTAssertThrowsError(try check(host: "   ")) { XCTAssertEqual($0 as? ProxyError, .hostMissing) }
        for bad in ["a b", "a\tb", "a\nb", "a\u{0}b", "a\u{7F}b", "a\u{A0}b", "a\u{200B}b", "a\u{2028}b"] {
            XCTAssertThrowsError(try check(host: bad), bad.debugDescription) { XCTAssertEqual($0 as? ProxyError, .hostBad) }
        }
        XCTAssertNoThrow(try check(host: String(repeating: "a", count: ProxyLimits.host)))
        XCTAssertThrowsError(try check(host: String(repeating: "a", count: ProxyLimits.host + 1))) {
            XCTAssertEqual($0 as? ProxyError, .hostTooLong)
        }
    }

    func testPortRules() throws {
        XCTAssertEqual(try check(port: "1").port, 1)
        XCTAssertEqual(try check(port: "65535").port, 65535)
        for bad in ["", "0", "65536", "-1", "+80", "1e3", "80.0", "8 0", "１０８０", "000001", "123456", "abc"] {
            XCTAssertThrowsError(try check(port: bad), bad) { XCTAssertEqual($0 as? ProxyError, .portBad) }
        }
    }

    func testLoginRules() {
        XCTAssertThrowsError(try check(user: "a\nb")) { XCTAssertEqual($0 as? ProxyError, .userBad) }
        XCTAssertThrowsError(try check(user: "a", pass: "b\tc")) { XCTAssertEqual($0 as? ProxyError, .passBad) }
        XCTAssertThrowsError(try check(user: String(repeating: "u", count: 256))) { XCTAssertEqual($0 as? ProxyError, .userTooLong) }
        XCTAssertThrowsError(try check(user: "u", pass: String(repeating: "p", count: 256))) { XCTAssertEqual($0 as? ProxyError, .passTooLong) }
        XCTAssertThrowsError(try check(user: "", pass: "secret")) { XCTAssertEqual($0 as? ProxyError, .passWithoutUser) }
        // The limit is in bytes (a SOCKS5 login field is one length byte): 128 two-byte letters are too many.
        XCTAssertThrowsError(try check(user: String(repeating: "é", count: 128))) { XCTAssertEqual($0 as? ProxyError, .userTooLong) }
        XCTAssertNoThrow(try check(user: String(repeating: "u", count: 255), pass: String(repeating: "p", count: 255)))
        XCTAssertNoThrow(try check(user: "name only"))
    }

    func testFileTextIsPlainLinesWithoutThePassword() throws {
        let p = try check(.socks5, host: "proxy.example.com", port: "1080", user: "alice", pass: "hunter2")
        XCTAssertEqual(p.fileText, "kind=socks5\nhost=proxy.example.com\nport=1080\nuser=alice\n")
        XCTAssertFalse(p.fileText.contains("hunter2"))
        XCTAssertFalse(p.fileText.contains("pass"))
    }

    func testFileRoundTrip() throws {
        for p in [
            ProxySettings(kind: .http, host: "h.example", port: 3128, user: "", pass: ""),
            ProxySettings(kind: .socks5, host: "10.1.2.3", port: 65535, user: "a=b c", pass: ""),
            ProxySettings(kind: .socks5, host: "::1", port: 1, user: "é", pass: ""),
        ] {
            XCTAssertEqual(try ProxySettings.parse(fileText: p.fileText), p)
        }
        // The password is not in the file, so it does not come back from it.
        let withPass = ProxySettings(kind: .http, host: "h", port: 80, user: "u", pass: "secret")
        XCTAssertEqual(try ProxySettings.parse(fileText: withPass.fileText).pass, "")
    }

    func testReadingIsTolerantOfLayout() throws {
        let text = "# saved by wisp\r\n\r\n kind = socks5 \r\nhost=h.example\nport=1080\nflavour=mint\nuser=\nport=1081\n"
        XCTAssertEqual(try ProxySettings.parse(fileText: text), ProxySettings(kind: .socks5, host: "h.example", port: 1081))
        XCTAssertEqual(try ProxySettings.parse(fileText: ""), .none)
        XCTAssertEqual(try ProxySettings.parse(fileText: "\n# nothing\n"), .none)
        XCTAssertEqual(try ProxySettings.parse(fileText: "kind=none\nhost=ignored\nport=zero\n"), .none)
        // A value may hold "=": only the first one splits.
        XCTAssertEqual(try ProxySettings.parse(fileText: "kind=http\nhost=h\nport=80\nuser=a=b\n").user, "a=b")
    }

    func testADamagedFileIsAnErrorNeverNoProxy() {
        for bad in [
            "kind=ftp\nhost=h\nport=1\n", "host=h\nport=1\n", "kind=\nhost=h\nport=1\n",
            "kind=http\nport=80\n", "kind=http\nhost=h\n", "kind=http\nhost=h\nport=0\n",
            "kind=http\nhost=h h\nport=80\n", "kind=socks5\nhost=h\nport=99999\n",
            "kind=http\nhost=h\nport=80\nuser=a\u{1}b\n",
        ] {
            XCTAssertThrowsError(try ProxySettings.parse(fileText: bad), bad.debugDescription) {
                guard case .file = $0 as? ProxyError else { return XCTFail("not a file error: \($0)") }
            }
        }
        XCTAssertEqual((try? ProxySettings.parse(fileText: "kind=http\nhost=h\nport=0\n")) == nil, true)
    }

    func testTestPageAnswersMeanWhatTheySay() {
        XCTAssertEqual(ProxyTest.outcome(status: 200, ms: 142), .connected(ms: 142))
        XCTAssertEqual(ProxyTest.outcome(status: 200, ms: 142).text, "Connected in 142 ms")
        XCTAssertEqual(ProxyTest.outcome(status: nil, ms: 5), .connected(ms: 5))
        XCTAssertTrue(ProxyTest.outcome(status: 407, ms: 5).text.contains("407"))
        XCTAssertTrue(ProxyTest.outcome(status: 403, ms: 5).text.contains("403"))
        XCTAssertEqual(ProxyTest.outcome(status: 404, ms: 5), .failed("Connected through the proxy, but the test page answered 404."))
    }

    func testTestFailuresAreExplained() {
        let p = ProxySettings(kind: .socks5, host: "p.example", port: 1080)
        XCTAssertTrue(ProxyTest.explain(URLError(.timedOut), p).hasPrefix("No answer from p.example:1080 within 10 seconds."))
        XCTAssertTrue(ProxyTest.explain(URLError(.timedOut), p).contains("try adding one"), "no login typed: say so")
        var withLogin = p; withLogin.user = "u"
        XCTAssertEqual(ProxyTest.explain(URLError(.timedOut), withLogin), "No answer from p.example:1080 within 10 seconds.")
        // As seen from local proxies on macOS: a refused login, and a SOCKS5 proxy that wanted one.
        XCTAssertEqual(ProxyTest.explain(NSError(domain: NSPOSIXErrorDomain, code: 80), p), "The proxy refused the login. Check the username and password.")
        XCTAssertTrue(ProxyTest.explain(URLError(.badURL), p).contains("add a username and password"))
        XCTAssertTrue(ProxyTest.explain(URLError(.cannotConnectToHost), p).hasPrefix("Could not connect to p.example:1080."))
        XCTAssertTrue(ProxyTest.explain(URLError(.cannotFindHost), p).contains("p.example"))
        XCTAssertEqual(ProxyTest.explain(URLError(.notConnectedToInternet), p), "This iPhone is offline.")
        XCTAssertTrue(ProxyTest.explain(URLError(.secureConnectionFailed), p).contains("secure connection"))
        XCTAssertEqual(ProxyTest.explain(NSError(domain: "x", code: 1, userInfo: [NSLocalizedDescriptionKey: "odd"]), p), "odd")
    }
}

final class ProfileNetworkTests: XCTestCase {
    private var root: URL!
    private var secrets: FakeSecrets!
    private var p: Profiles!
    private let socks = ProxySettings(kind: .socks5, host: "proxy.example.com", port: 1080, user: "alice", pass: "hunter2")

    override func setUp() {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-\(UUID().uuidString)")
        secrets = FakeSecrets()
        p = Profiles(root: root, secrets: secrets)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    private func file(_ name: String) -> URL { root.appendingPathComponent(name).appendingPathComponent("network") }

    func testAProfileWithoutAFileHasNoProxy() throws {
        try p.create("a")
        XCTAssertEqual(try p.network("a"), .none)
        XCTAssertNil(p.networkLabel("a"))
        XCTAssertTrue(secrets.items.isEmpty)
    }

    func testSaveThenLoadKeepsThePasswordInTheKeychainOnly() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        XCTAssertEqual(try p.network("a"), socks)
        XCTAssertEqual(p.networkLabel("a"), "socks5 proxy.example.com:1080")
        let id = try XCTUnwrap(p.existingStoreID("a")).uuidString
        XCTAssertEqual(secrets.items, [id: "hunter2"], "the account is the store id")
        let text = try String(contentsOf: file("a"), encoding: .utf8)
        XCTAssertEqual(text, "kind=socks5\nhost=proxy.example.com\nport=1080\nuser=alice\n")
        XCTAssertFalse(text.contains("hunter2"))
        // Nothing else in the profile's folder holds it either.
        for f in try FileManager.default.contentsOfDirectory(at: root.appendingPathComponent("a"), includingPropertiesForKeys: nil) {
            XCTAssertFalse(((try? String(contentsOf: f, encoding: .utf8)) ?? "").contains("hunter2"), f.lastPathComponent)
        }
    }

    func testRenameKeepsTheProxyAndItsPassword() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        XCTAssertTrue(p.rename("a", "z"))
        XCTAssertEqual(try p.network("z"), socks)
        XCTAssertEqual(p.networkLabel("z"), "socks5 proxy.example.com:1080")
    }

    func testChangingTheLoginReplacesOrDropsThePassword() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        var changed = socks; changed.pass = "new"
        try p.setNetwork("a", changed)
        XCTAssertEqual(try p.network("a").pass, "new")
        XCTAssertEqual(secrets.items.count, 1)
        var open = socks; open.user = ""; open.pass = ""
        try p.setNetwork("a", open)
        XCTAssertTrue(secrets.items.isEmpty, "no login, no password kept")
        XCTAssertEqual(try p.network("a"), open)
        var nameOnly = socks; nameOnly.pass = ""
        try p.setNetwork("a", nameOnly)
        XCTAssertEqual(try p.network("a"), nameOnly)
        XCTAssertTrue(secrets.items.isEmpty)
    }

    func testSettingNoProxyRemovesTheFileAndThePassword() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        try p.setNetwork("a", .none)
        XCTAssertFalse(FileManager.default.fileExists(atPath: file("a").path))
        XCTAssertTrue(secrets.items.isEmpty)
        XCTAssertEqual(try p.network("a"), .none)
        XCTAssertNil(p.networkLabel("a"))
        XCTAssertNoThrow(try p.setNetwork("a", .none), "again, with nothing there")
    }

    func testDeletingAProfileRemovesBoth() throws {
        try p.create("a"); try p.create("b")
        try p.setNetwork("a", socks)
        try p.setNetwork("b", socks)
        XCTAssertEqual(secrets.items.count, 2)
        p.delete("a")
        XCTAssertFalse(p.exists("a"))
        XCTAssertEqual(secrets.items.count, 1)
        XCTAssertEqual(try p.network("b"), socks)
    }

    func testBadSettingsAreRefusedAndChangeNothing() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        var bad = socks; bad.host = "has space"
        XCTAssertThrowsError(try p.setNetwork("a", bad))
        bad = socks; bad.port = 0
        XCTAssertThrowsError(try p.setNetwork("a", bad))
        XCTAssertEqual(try p.network("a"), socks)
        XCTAssertThrowsError(try p.setNetwork("missing", socks))
        XCTAssertFalse(p.exists("missing"))
        XCTAssertThrowsError(try p.setNetwork("../x", socks))
    }

    func testAKeychainThatRefusesLeavesNoHalfSavedProxy() throws {
        try p.create("a")
        secrets.refuse = true
        XCTAssertThrowsError(try p.setNetwork("a", socks))
        XCTAssertFalse(FileManager.default.fileExists(atPath: file("a").path), "no file without its password")
        XCTAssertEqual(try p.network("a"), .none)
    }

    func testADamagedFileIsAnErrorNotNoProxy() throws {
        try p.create("a")
        try "kind=socks5\nhost=\nport=1080\n".write(to: file("a"), atomically: true, encoding: .utf8)
        XCTAssertThrowsError(try p.network("a"))
        XCTAssertEqual(p.networkLabel("a"), "settings not valid", "the card still shows that it has a proxy")
    }

    func testStrayPasswordsAreForgottenAndOwnedOnesKept() throws {
        try p.create("a"); try p.create("b")
        try p.setNetwork("a", socks)
        secrets.items["00000000-0000-0000-0000-00000000dead"] = "orphan"
        p.forgetStrayPasswords()
        XCTAssertEqual(secrets.items.count, 1)
        XCTAssertEqual(try p.network("a"), socks)
    }

    func testStrayPasswordsStayWhenAStoreIdCannotBeRead() throws {
        try p.create("a")
        try p.setNetwork("a", socks)
        try p.create("b")
        try Data(count: 3).write(to: root.appendingPathComponent("b").appendingPathComponent("store_id"))
        secrets.items["stray"] = "x"
        p.forgetStrayPasswords()
        XCTAssertEqual(secrets.items.count, 2, "nothing is deleted when a profile's id is unreadable")
    }
}
