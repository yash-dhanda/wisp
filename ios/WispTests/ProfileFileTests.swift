import WebKit
import XCTest
@testable import Wisp

/// One profile as a zip file: the same entries as Android's ProfileBundle.kt, so each app reads the other's.
@MainActor
final class ProfileFileTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-file-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
    }

    /// Deflated, with the sizes after each entry, as Java's ZipOutputStream writes on Android.
    private let android = Data(base64Encoded:
        "UEsDBBQACAAIAAAAIQAAAAAAAAAAAAAAAAAEAAAAbmFtZSvPL8oGAFBLBwiAaE5TBgAAAAQAAABQSwMEFAAIAAgAAAAhAAAAAAAAAAAAAAAAAAcAAABmcF9z" +
        "ZWVkY2BkYmZhZWPn4OTi5uHl4wcAUEsHCIjizs4SAAAAEAAAAFBLAwQUAAgACAAAACEAAAAAAAAAAAAAAAAACAAAAGxhc3RfdXJsyygpKSi20tdPrUjMLchJ" +
        "1UvOz9VPBABQSwcIfoVhaRcAAAAVAAAAUEsDBBQACAAIAAAAIQAAAAAAAAAAAAAAAAAHAAAAaGlzdG9yecsoKSkottLXT61IzC3ISdVLzs/VT+R05MrAIp7E" +
        "6QQAUEsHCO3ddeEgAAAALwAAAFBLAwQUAAgACAAAACEAAAAAAAAAAAAAAAAABAAAAHpvb20zNDUAAFBLBwivpABeBQAAAAMAAABQSwMEFAAIAAgAAAAhAAAA" +
        "AAAAAAAAAAAAAAIAAAB1YcvJzCutAABQSwcIT0cRkgcAAAAFAAAAUEsDBBQACAAIAAAAIQAAAAAAAAAAAAAAAAAEAAAAbGFuZ0tJBQBQSwcIiymQfQQAAAAC" +
        "AAAAUEsDBBQACAAIAAAAIQAAAAAAAAAAAAAAAAAGAAAAcGlubmVkAwBQSwcIAAAAAAIAAAAAAAAAUEsDBBQACAAIAAAAIQAAAAAAAAAAAAAAAAAKAAAAcHJv" +
        "eHlfbG9jawMAUEsHCAAAAAACAAAAAAAAAFBLAwQUAAgACAAAACEAAAAAAAAAAAAAAAAABQAAAHByb3h5K85Pzi425TQ00ANBQyDDwoAzNxUAUEsHCBOTxwEV" +
        "AAAAFwAAAFBLAQIUAxQACAAIAAAAIQCAaE5TBgAAAAQAAAAEAAAAAAAAAAAAAACAAQAAAABuYW1lUEsBAhQDFAAIAAgAAAAhAIjizs4SAAAAEAAAAAcAAAAA" +
        "AAAAAAAAAIABOAAAAGZwX3NlZWRQSwECFAMUAAgACAAAACEAfoVhaRcAAAAVAAAACAAAAAAAAAAAAAAAgAF/AAAAbGFzdF91cmxQSwECFAMUAAgACAAAACEA" +
        "7d114SAAAAAvAAAABwAAAAAAAAAAAAAAgAHMAAAAaGlzdG9yeVBLAQIUAxQACAAIAAAAIQCvpABeBQAAAAMAAAAEAAAAAAAAAAAAAACAASEBAAB6b29tUEsB" +
        "AhQDFAAIAAgAAAAhAE9HEZIHAAAABQAAAAIAAAAAAAAAAAAAAIABWAEAAHVhUEsBAhQDFAAIAAgAAAAhAIspkH0EAAAAAgAAAAQAAAAAAAAAAAAAAIABjwEA" +
        "AGxhbmdQSwECFAMUAAgACAAAACEAAAAAAAIAAAAAAAAABgAAAAAAAAAAAAAAgAHFAQAAcGlubmVkUEsBAhQDFAAIAAgAAAAhAAAAAAACAAAAAAAAAAoAAAAA" +
        "AAAAAAAAAIAB+wEAAHByb3h5X2xvY2tQSwECFAMUAAgACAAAACEAE5PHARUAAAAXAAAABQAAAAAAAAAAAAAAgAE1AgAAcHJveHlQSwUGAAAAAAoACgAFAgAA" +
        "fQIAAAAA")!

    private func text(_ entries: [String: Data], _ name: String) -> String? { entries[name].map { String(decoding: $0, as: UTF8.self) } }

    private func zip(_ entries: [(String, String)]) -> Data { ProfileFile.zip(entries.map { ($0.0, Data($0.1.utf8)) }) }

    private func make(_ name: String) throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, "https://example.com/a")
        hub.profiles.saveHistory(name, [Page(url: "https://example.com/a", title: "A")])
        hub.profiles.setFlag(name, Profiles.pinned, true)
        try hub.profiles.setTextSize(name, 120)
    }

    func testAnAndroidFileBecomesAProfile() throws {
        XCTAssertEqual(try hub.importFile(android), "work")
        XCTAssertEqual(try hub.profiles.fingerprintSeed("work"), Array(0..<16))
        XCTAssertEqual(hub.profiles.lastUrl("work"), "https://example.com/a")
        XCTAssertEqual(hub.profiles.history("work").map(\.title), ["A", "B"])
        XCTAssertEqual(hub.profiles.textSize("work"), 150)
        XCTAssertTrue(hub.profiles.flag("work", Profiles.pinned))
        XCTAssertFalse(hub.profiles.flag("work", Profiles.lite))
        XCTAssertEqual(try String(contentsOf: root.appendingPathComponent("work/ua"), encoding: .utf8), "linux")
        XCTAssertEqual(try String(contentsOf: root.appendingPathComponent("work/lang"), encoding: .utf8), "de")
        XCTAssertEqual(try hub.proxies.load("work"), ProxySpec(kind: .socks5, host: "10.0.0.1", port: 1080, user: "me"))
        XCTAssertTrue(hub.state.all.contains("work"))
        XCTAssertFalse(hub.state.live.contains("work"), "nothing loads by itself")
        XCTAssertEqual(hub.state.message, "Imported as work. It starts signed out. Its proxy needs the password again (Proxy).")
        XCTAssertEqual(try hub.importFile(android), "work-2") // importing again does not overwrite
    }

    func testAnExportCarriesSettingsButNoPasswordAndNoLogins() throws {
        try make("work")
        try hub.proxies.save("work", ProxySpec(kind: .http, host: "proxy.example.com", port: 8080, user: "me", pass: "secret-password"))
        let data = try hub.exportFile("work")
        XCTAssertNil(data.range(of: Data("secret-password".utf8)))
        let got = try ProfileFile.entries(data)
        XCTAssertEqual(Set(got.keys), ["name", "fp_seed", "last_url", "history", "zoom", "pinned", "proxy_lock", "proxy"])
        XCTAssertEqual(text(got, "name"), "work")
        XCTAssertEqual(got["fp_seed"].map { [UInt8]($0) }, try hub.profiles.fingerprintSeed("work"))
        XCTAssertEqual(text(got, "history"), "https://example.com/a\tA")
        XCTAssertEqual(text(got, "zoom"), "120")
        XCTAssertEqual(text(got, "proxy"), "http\tproxy.example.com\t8080\tme")
        XCTAssertEqual(try hub.importFile(data), "work-2")
        XCTAssertEqual(hub.profiles.textSize("work-2"), 120)
        XCTAssertEqual(hub.profiles.history("work-2"), hub.profiles.history("work"))
        XCTAssertTrue(hub.proxies.isProxied("work-2"))
    }

    func testAnExplicitLoginExportImportsCookiesWithoutSendingAnything() async throws {
        try make("work")
        let store = try hub.dataStore(for: "work")
        let cookie = try XCTUnwrap(HTTPCookie(properties: [.name: "sid", .value: "saved", .domain: "example.test", .path: "/"]))
        await store.httpCookieStore.setCookie(cookie)
        let archive = try await hub.exportFileWithLogins("work")
        let name = try await hub.importFileWithLogins(archive)
        XCTAssertEqual(name, "work-2")
        let received = try hub.dataStore(for: name)
        let cookies = await received.httpCookieStore.allCookies()
        XCTAssertEqual(cookies.first(where: { $0.name == "sid" })?.value, "saved")
    }

    func testAProfileThatNeverWentDirectIsStillLockedAfterAMove() throws {
        try make("work")
        hub.profiles.setFlag("work", ProxyStore.lock, true) // its proxy settings were lost
        let name = try hub.importFile(try hub.exportFile("work"))
        XCTAssertTrue(hub.profiles.flag(name, ProxyStore.lock))
        XCTAssertThrowsError(try hub.proxies.load(name))
        // A proxy that cannot be read, and a file from before the lock existed: both stay off the open network.
        for line in ["socks5\tbad host\t1\t", "http\t10.0.0.1\t8080\t"] {
            XCTAssertTrue(hub.proxies.isProxied(try hub.importFile(zip([("name", "n"), ("proxy", line)]))), line)
        }
        XCTAssertFalse(hub.proxies.isProxied(try hub.importFile(zip([("name", "free")]))))
    }

    func testHostileAndForeignFilesAreRefusedOrCleaned() throws {
        let name = try hub.importFile(zip([("name", "../../evil"), ("../../wisp-evil.txt", "x"), ("zoom", "9999"), ("ua", "../x"), ("lang", "x'y"),
                                          ("tz", "No/Where"), ("geo", "900,0"), ("fp_seed", "abc")]))
        XCTAssertEqual(name, "imported")
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.deletingLastPathComponent().appendingPathComponent("wisp-evil.txt").path))
        for f in ["zoom", "ua", "lang", "tz", "geo"] { XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("imported/\(f)").path), f) }
        var cut = android; cut.removeLast(40)
        var changed = try hub.exportFile(name); changed[changed.startIndex + 34] ^= 1 // inside the first entry: its checksum no longer fits
        for bad in [Data(), Data(count: 10), Data("hello".utf8), cut, changed, zip([("readme.txt", "hi")]),
                    zip([("name", "big"), ("history", String(repeating: "a", count: (1 << 20) + 1))]),
                    zip((0..<40).map { ("e\($0)", "x") } + [("name", "many")])] {
            XCTAssertThrowsError(try hub.importFile(bad))
        }
        XCTAssertEqual(hub.profiles.names(), ["imported"]) // the failures left nothing behind
    }

    /// Android stops at 1 MiB an entry: a long history must not make a file that it refuses.
    func testAFileNeverHoldsAnEntryTooBigToRead() throws {
        try make("work")
        hub.profiles.saveHistory("work", (0..<200).map { Page(url: "https://example.com/\($0)/" + String(repeating: "q", count: 8000), title: "t") })
        let got = try ProfileFile.entries(try hub.exportFile("work"))
        XCTAssertLessThanOrEqual(got["history"]!.count, 1 << 20)
        XCTAssertTrue(text(got, "history")!.hasPrefix("https://example.com/0/"))
    }
}
