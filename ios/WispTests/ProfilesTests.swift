import XCTest
@testable import Wisp

final class ProfilesTests: XCTestCase {
    private var root: URL!
    private var p: Profiles!

    override func setUp() {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-\(UUID().uuidString)")
        p = Profiles(root: root)
    }
    override func tearDown() { try? FileManager.default.removeItem(at: root) }

    func testListsValidFoldersSortedAndSkipsSettings() throws {
        try p.create("work"); try p.create("art")
        try "work".write(to: root.appendingPathComponent(".awake"), atomically: true, encoding: .utf8)
        try FileManager.default.createDirectory(at: root.appendingPathComponent("bad name"), withIntermediateDirectories: true)
        XCTAssertEqual(p.names(), ["art", "work"])
    }

    func testInvalidNamesAreRefused() throws {
        try p.create("work")
        XCTAssertFalse(p.rename("work", "../x"))
        XCTAssertThrowsError(try p.create("../x"))
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.deletingLastPathComponent().appendingPathComponent("x").path))
    }

    /// What is there and cannot be read now (iOS keeps files shut until the first unlock after a restart) is not replaced.
    private func shut(_ path: String, _ body: () throws -> Void) throws {
        let file = root.appendingPathComponent(path).path
        let mode = try XCTUnwrap(FileManager.default.attributesOfItem(atPath: file)[.posixPermissions])
        try FileManager.default.setAttributes([.posixPermissions: 0o200], ofItemAtPath: file)
        try body()
        try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: file)
    }

    func testAnIdOrLookThatCannotBeReadIsNotReplaced() throws {
        try p.create("a")
        let id = try p.storeID("a"), seed = try p.fingerprintSeed("a")
        try shut("a/store_id") { XCTAssertThrowsError(try p.storeID("a")) }
        try shut("a/fp_seed") { XCTAssertThrowsError(try p.fingerprintSeed("a")) }
        XCTAssertEqual(try p.storeID("a"), id)
        XCTAssertEqual(try p.fingerprintSeed("a"), seed)
    }

    func testAListThatCannotBeReadIsNotWrittenOver() throws {
        let a = Page(url: "https://a.test/", title: "a"), b = Page(url: "https://b.test/", title: "b")
        p.saveBookmarks([a])
        try shut(".bookmarks") { p.saveBookmarks([b] + p.bookmarks()) }
        XCTAssertEqual(p.bookmarks(), [a])

        let folder = root.appendingPathComponent(".scripts")
        func script(_ name: String) -> String { "// ==UserScript==\n// @name \(name)\n// @match *://*/*\n// ==/UserScript==\n1" }
        func install(_ name: String) throws { _ = try ScriptStore(root: folder).install(script(name), required: "", sourceUrl: "") }
        try install("one")
        let id = try XCTUnwrap(ScriptStore(root: folder).list().first).id
        try shut(".scripts/index") { try? install("two") }
        try shut(".scripts/\(id).user.js") { try install("three") }
        XCTAssertEqual(Set(ScriptStore(root: folder).list().map(\.meta.name)), ["one", "three"])
    }

    /// Stores that are not in this list are removed when wisp starts.
    func testNoStoreIsLeftOutOfTheOwnedOnesUnseen() throws {
        try p.create("a"); try p.create("b"); try p.create("new")
        let ids = Set([try p.storeID("a"), try p.storeID("b")])
        XCTAssertEqual(try p.ownedStores(), ids)
        try shut("a/store_id") { XCTAssertThrowsError(try p.ownedStores()) }
        try shut("") { XCTAssertThrowsError(try p.ownedStores()) }
        XCTAssertEqual(try p.ownedStores(), ids)
    }

    func testStoreIdIsStablePerProfileAndSurvivesRename() throws {
        try p.create("a"); try p.create("b")
        let id = try p.storeID("a")
        XCTAssertEqual(try p.storeID("a"), id)
        XCTAssertNotEqual(try p.storeID("b"), id)
        XCTAssertTrue(p.rename("a", "z"))
        XCTAssertEqual(try p.storeID("z"), id)
        XCTAssertFalse(p.rename("z", "b"), "renaming onto another profile is refused")
        XCTAssertNil(p.existingStoreID("missing"))
        XCTAssertFalse(p.exists("missing"), "asking for an id never creates a profile")
    }

    func testLastUrlKeepsWebAddressesOnly() throws {
        try p.create("a")
        XCTAssertNil(p.lastUrl("a"))
        p.setLastUrl("a", "https://example.com/x")
        XCTAssertEqual(p.lastUrl("a"), "https://example.com/x")
        p.setLastUrl("a", "about:blank")
        XCTAssertEqual(p.lastUrl("a"), "https://example.com/x")
    }

    func testFlagsAwakeListAndSettings() throws {
        try p.create("a"); try p.create("b")
        p.setFlag("a", Profiles.pinned, true)
        XCTAssertTrue(p.flag("a", Profiles.pinned))
        p.setFlag("a", Profiles.pinned, false)
        XCTAssertFalse(p.flag("a", Profiles.pinned))
        p.saveAwake(["b", "gone", "a"])
        XCTAssertEqual(p.lastAwake(), ["b", "a"])
        XCTAssertNil(p.setting("max_live"))
        p.setSetting("max_live", 9)
        XCTAssertEqual(p.setting("max_live"), 9)
        p.setSetting("max_live", nil)
        XCTAssertNil(p.setting("max_live"))
    }

    func testFlagAndSettingNamesCannotEscape() throws {
        try p.create("a")
        for bad in ["../x", "a/b", ".", ""] {
            p.setFlag("a", bad, true)
            p.setSetting(bad, 1)
            XCTAssertFalse(p.flag("a", bad))
            XCTAssertNil(p.setting(bad))
        }
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("x").path))
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.deletingLastPathComponent().appendingPathComponent("x").path))
    }

    func testDeleteRemovesTheFolder() throws {
        try p.create("a"); p.delete("a")
        XCTAssertFalse(p.exists("a"))
    }

    func testSitesWithAdsAreKeptOneALineAndMoveWithTheProfile() throws {
        let p = Profiles(root: FileManager.default.temporaryDirectory.appendingPathComponent("wisp-adson-\(UUID().uuidString)"))
        defer { try? FileManager.default.removeItem(at: p.root) }
        try p.create("a")
        XCTAssertEqual(p.adsOn("a"), [])
        try p.setAdsOn("a", ["news.example", "bbc.co.uk"])
        XCTAssertEqual(try String(contentsOf: p.root.appendingPathComponent("a/ads_on"), encoding: .utf8), "bbc.co.uk\nnews.example")
        XCTAssertTrue(p.rename("a", "b"))
        XCTAssertEqual(p.adsOn("b"), ["news.example", "bbc.co.uk"])
        try p.setAdsOn("b", [])
        XCTAssertFalse(FileManager.default.fileExists(atPath: p.root.appendingPathComponent("b/ads_on").path))
        XCTAssertThrowsError(try p.setAdsOn("nobody", ["x.example"]))
    }
}
