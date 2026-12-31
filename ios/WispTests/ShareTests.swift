import CryptoKit
import XCTest
@testable import Wisp

/// The shared-profile format: the same one as desktop (`src/share.rs`) and Android (`Share.kt`).
final class ShareTests: XCTestCase {
    private let id = "abcdefghijklmnopqrstuv"

    /// The profile desktop's and Android's tests use.
    static let sample = SharedProfile(
        name: "work",
        cookies: [
            WebCookie(name: "sid", value: "a\"b\\c=é", domain: "example.com", hostOnly: false, expires: 1_900_000_000, secure: true, httpOnly: true, sameSite: "lax"),
            WebCookie(name: "x", value: "", domain: "www.example.com", hostOnly: true, path: "/app", sameSite: "strict"),
            WebCookie(name: "t", value: "1", domain: "other.org", hostOnly: false),
        ],
        storage: ["https://example.com": ["k": "line\n<b>\u{1f600}"]],
        lastURL: "https://example.com/in",
        lite: true,
        seed: [UInt8](repeating: 0xab, count: 16),
        proxy: ProxySpec(kind: .socks5, host: "p.example", port: 1080, user: "u", pass: "p w"),
        locked: true)

    private func repoFile(_ path: String) -> URL {
        URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent(path)
    }

    private func bytes(hex: Substring) -> Data {
        var out = Data(), i = hex.startIndex
        while i < hex.endIndex {
            let j = hex.index(i, offsetBy: 2)
            out.append(UInt8(hex[i..<j], radix: 16)!)
            i = j
        }
        return out
    }

    func testOpensWhatAndroidSealed() throws {
        let file = try String(contentsOf: repoFile("src/share_android.txt"), encoding: .utf8).split(whereSeparator: \.isNewline)
        let link = try XCTUnwrap(parseLinks(String(file[1])).first)
        let p = try SharedProfile.open(bytes(hex: file[0]), key: link.key)
        XCTAssertEqual(p.name, "work")
        XCTAssertEqual(p.cookies, Self.sample.cookies)
        XCTAssertEqual(p.storage, Self.sample.storage)
        XCTAssertEqual(p.seed, Self.sample.seed)
        XCTAssertEqual(p.proxy, Self.sample.proxy)
        XCTAssertEqual(p.lastURL, Self.sample.lastURL)
        XCTAssertEqual(p.history.count, 1)
        XCTAssertTrue(p.lite && p.locked && !p.pinned)
    }

    /// Writes a sample for desktop's side of the same check: `TEST_RUNNER_WISP_SEAL=file xcodebuild test …`.
    func testSealsForDesktop() throws {
        guard let out = ProcessInfo.processInfo.environment["WISP_SEAL"] else { return }
        let key = newShareKey()
        let hex = try Self.sample.seal(key: key).map { String(format: "%02x", $0) }.joined()
        try "\(hex)\n\(shareLink(id: id, key: key))\n".write(toFile: out, atomically: true, encoding: .utf8)
    }

    func testASealedProfileOpensWithItsKeyOnly() throws {
        var p = Self.sample
        p.history = [Page(url: "https://example.com/a", title: "A")]
        p.pinned = true
        let key = newShareKey()
        let sealed = try p.seal(key: key)
        XCTAssertEqual(sealed.prefix(4), Data("WSP1".utf8))
        XCTAssertNil(sealed.range(of: Data("example".utf8)))
        XCTAssertEqual(try SharedProfile.open(sealed, key: key), p)
        XCTAssertThrowsError(try SharedProfile.open(sealed, key: newShareKey()))
        for at in [0, 5, 20, sealed.count - 1] {
            var bad = sealed
            bad[at] ^= 1
            XCTAssertThrowsError(try SharedProfile.open(bad, key: key), "byte \(at) changed")
        }
        XCTAssertThrowsError(try SharedProfile.open(Data("WSP1".utf8), key: key))
        XCTAssertFalse("\(p)".contains("sid"))
    }

    func testAnOverLimitShareIsRefusedEvenWithAValidSeal() throws {
        var profile = SharedProfile(name: "work")
        profile.storage["https://example.test"] = ["big": String(repeating: "x", count: SharedProfile.maxBytes)]
        let key = newShareKey()
        let sealed = try profile.seal(key: key)
        XCTAssertThrowsError(try SharedProfile.open(sealed, key: key))
    }

    func testLinks() throws {
        let key = Data((0..<32).map { UInt8($0 * 7) })
        let url = shareLink(id: id, key: key)
        XCTAssertTrue(url.hasPrefix("https://browser.yashnas.xyz/p/#\(id)."))
        XCTAssertEqual(url.count, "https://browser.yashnas.xyz/p/#".count + 22 + 1 + 43)
        XCTAssertEqual(parseLinks("look: \(url) ok"), [ShareLinkParts(id: id, key: key)])
        XCTAssertEqual(parseLinks(url.replacingOccurrences(of: "/p/#", with: "/p#")), [ShareLinkParts(id: id, key: key)])
        let other = shareLink(id: "ABCDEFGHIJKLMNOPQRSTUV", key: key)
        XCTAssertEqual(parseLinks("work: \(url)\nshop: \(other)\nagain: \(url)").map(\.id), [id, "ABCDEFGHIJKLMNOPQRSTUV"])
        for bad in [url + "A", url.replacingOccurrences(of: "yashnas", with: "yashnaz"), String(url.dropLast()), url.replacingOccurrences(of: "https", with: "http"), ""] {
            XCTAssertEqual(parseLinks(bad), [], bad)
        }
    }

    func testAStrangersProfileIsCheckedPartByPart() throws {
        let p = try SharedProfile(json: Data(#"""
        {"wisp":"1","name":"../x","flags":"lock pinned what","seed":"zz","proxy":["http","a b","1","",""],
        "cookies":[["a","1;domain=.com","e.com","/","0",""],["ok","1","e.com","/","-5","so"],["b","1","E com","/","0",""],["c","1","e.com","x","0",""],["short"],7],
        "storage":[["https://e.com/path",[["a","b"]]],["javascript://e",[]],["https://e.com",[["a","b"],["c"],["d",4]]]],"last_url":"file:///etc","history":[["http://e","t"],["file:///x","t"]]}
        """#.utf8))
        XCTAssertEqual(p.name, "shared")
        XCTAssertEqual(p.cookies, [WebCookie(name: "ok", value: "1", domain: "e.com", hostOnly: true, secure: true)])
        XCTAssertEqual(p.storage, ["https://e.com": ["a": "b"]])
        XCTAssertEqual(p.history, [Page(url: "http://e", title: "t")])
        XCTAssertTrue(p.pinned && !p.lite)
        XCTAssertNil(p.seed)
        XCTAssertNil(p.lastURL)
        XCTAssertTrue(p.locked && p.proxy.kind == ProxyKind.none, "a broken proxy still means never direct")
        XCTAssertThrowsError(try SharedProfile(json: Data(#"{"wisp":"2"}"#.utf8)))
        XCTAssertThrowsError(try SharedProfile(json: Data("[]".utf8)))
    }

    func testTheSitesItSignsInTo() {
        XCTAssertEqual(Self.sample.sites(), ["example.com", "other.org"])
    }

    func testSitesThatOnlyKeepALoginInStorageAreListedToo() {
        let p = SharedProfile(name: "a", cookies: [WebCookie(name: "s", value: "1", domain: "example.com", hostOnly: true)],
                              storage: ["https://www.example.com": ["k": "v"], "https://discord.com": ["token": "t"], "https://empty.org": [:]])
        XCTAssertEqual(p.sites(), ["example.com", "discord.com"])
    }
}
