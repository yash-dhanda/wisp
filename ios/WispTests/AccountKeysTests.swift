import CryptoKit
import XCTest
@testable import Wisp

/// Every step of the account's keys against the example that all platforms share (site/worker/account-vectors.json).
final class AccountKeysTests: XCTestCase {
    private var v: [String: Any] = [:]

    override func setUpWithError() throws {
        let file = try XCTUnwrap(Bundle(for: Self.self).url(forResource: "account-vectors", withExtension: "json"))
        v = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any])
    }

    private func text(_ key: String) -> String { v[key] as! String }
    private func bytes(_ key: String) -> Data { hex(text(key)) }
    private func hex(_ s: String) -> Data {
        Data(stride(from: 0, to: s.count, by: 2).map { UInt8(s.dropFirst($0).prefix(2), radix: 16)! })
    }

    func testThePasswordsKeys() {
        let root = AccountKeys.root(user: text("user"), password: text("password"))
        XCTAssertEqual(root, bytes("root"))
        XCTAssertEqual(AccountKeys.root(user: text("user"), password: text("password_decomposed")), root, "é typed in two pieces is the same password")
        let keys = LoginKeys(root: root)
        XCTAssertEqual(keys.auth, bytes("auth"))
        XCTAssertEqual(keys.wrap, bytes("wrap"))
    }

    func testTheDataKeyWrappedAndOpened() throws {
        XCTAssertEqual(try AccountKeys.open(bytes("wrap"), bytes("wrapped"), AccountKeys.dataKey), bytes("data"))
        XCTAssertEqual(try AccountKeys.open(bytes("recovery_wrap"), bytes("wrapped_recovery"), AccountKeys.dataKey), bytes("data"))
        for name in ["wrapped", "wrapped_recovery"] {
            let sealed = bytes(name)
            let key = bytes(name == "wrapped" ? "wrap" : "recovery_wrap")
            XCTAssertEqual(try AccountKeys.seal(key, bytes("data"), AccountKeys.dataKey, nonce: sealed[4..<16]), sealed)
        }
    }

    func testTheRecoveryCode() {
        let code = bytes("recovery")
        XCTAssertEqual(RecoveryCode.text(code), text("recovery_text"))
        XCTAssertEqual(RecoveryCode.read(text("recovery_typed")), code)
        XCTAssertEqual(RecoveryCode.read(" " + text("recovery_text").replacingOccurrences(of: "-", with: "\u{2013}") + "\n"), code, "dashes a keyboard made longer")
        XCTAssertEqual(LoginKeys(recovery: code).auth, bytes("recovery_auth"))
        XCTAssertEqual(LoginKeys(recovery: code).wrap, bytes("recovery_wrap"))
        for wrong in ["", "CHJP", text("recovery_text") + "A", text("recovery_text").replacingOccurrences(of: "C", with: "U")] {
            XCTAssertNil(RecoveryCode.read(wrong), wrong)
        }
        XCTAssertEqual(RecoveryCode.read("il0o" + String(repeating: "0", count: 28)), RecoveryCode.read("1100" + String(repeating: "0", count: 28)))
        for _ in 0..<50 { let new = AccountKeys.random(20); XCTAssertEqual(RecoveryCode.read(RecoveryCode.text(new)), new) }
    }

    func testARecord() throws {
        let r = v["record"] as! [String: Any]
        let id = r["id"] as! String, version = r["version"] as! Int, sealed = hex(r["sealed"] as! String), plain = Data((r["text"] as! String).utf8)
        let data = bytes("data")
        XCTAssertEqual(AccountKeys.recordKey(data, id), hex(r["key"] as! String))
        XCTAssertEqual(try RecordFile(id: id, version: version, sealed: sealed).open(data), plain)
        XCTAssertEqual(try RecordFile(id: id, version: version, plain: plain, data: data, nonce: sealed[4..<16]).sealed, sealed)
        XCTAssertThrowsError(try RecordFile(id: id, version: version + 1, sealed: sealed).open(data), "an old version passed off as a new one")
        XCTAssertThrowsError(try RecordFile(id: String(id.reversed()), version: version, sealed: sealed).open(data), "another record")
        XCTAssertThrowsError(try RecordFile(id: id, version: version, sealed: sealed.dropLast()).open(data))
        XCTAssertThrowsError(try RecordFile(id: id, version: version, sealed: Data("<html>".utf8)).open(data))
        XCTAssertNotEqual(try RecordFile(id: id, version: 1, plain: plain, data: data).sealed, try RecordFile(id: id, version: 1, plain: plain, data: data).sealed, "a nonce is used once")
    }

    func testUserNames() {
        XCTAssertEqual(AccountKeys.user("  Demo.User-1\n"), "demo.user-1")
        for ok in ["abc", "a.b", "0_0", String(repeating: "a", count: 32)] { XCTAssertTrue(AccountKeys.validUser(ok), ok) }
        for no in ["", "ab", ".abc", "-abc", "_ab", "a b", "Abc", "abc\n", "caf\u{e9}", String(repeating: "a", count: 33)] { XCTAssertFalse(AccountKeys.validUser(no), no) }
    }

    func testBase64WithoutPadding() {
        let b = Data([0xfb, 0xff, 0xfe, 0x01])
        XCTAssertEqual(base64url(b), "-__-AQ")
        XCTAssertEqual(fromBase64url("-__-AQ"), b)
        XCTAssertNil(fromBase64url("a b"))
    }

    /// A key, a password and a code must not come out where something is printed.
    func testNothingSecretIsDescribed() {
        let s = AccountSecrets(install: "i", user: "someone", session: "tokentoken", data: Data(repeating: 65, count: 32), old: [], recovery: nil)
        for said in ["\(s)", String(reflecting: s), "\(LoginKeys(root: Data(repeating: 65, count: 32)))"] {
            XCTAssertFalse(said.contains("token") || said.contains("someone") || said.contains("bytes"), said)
        }
    }
}
