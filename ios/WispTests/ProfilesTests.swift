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
}
