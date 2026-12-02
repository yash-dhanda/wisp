# wisp for iPhone Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** A native iPhone wisp: one isolated `WKWebView` per profile (own `WKWebsiteDataStore`), as many awake as iOS allows, a card-grid switcher, ad blocking and lite mode, and no app crash when iOS kills a page's process.

**Architecture:** Same units as the Android app (`android/`), in Swift: pure `Names`, `Rules`, `Pool`, `Profiles` with XCTest tests; a `@MainActor` `Hub` that owns every awake `WKWebView` and publishes `HubState` to SwiftUI; two SwiftUI screens (browser, switcher). Spec: `docs/superpowers/specs/2026-12-03-phone-apps-design.md`.

**Tech Stack:** Swift 5.9 language mode, SwiftUI, WebKit (iOS 17: `WKWebsiteDataStore(forIdentifier:)`, `WKContentRuleListStore`, `WKDownload`, find interaction), XCTest, XcodeGen. Built on the user's MacBook (Xcode 15+), installed by sideloading an unsigned IPA with iloader/SideStore.

## Global Constraints

- Everything iPhone lives in `ios/`; desktop and Android code are not touched.
- Deployment target iOS 17.0; bundle id `app.wisp.ios` (change it in `ios/project.yml` if Xcode says it is taken); display name `wisp`.
- Profile names: `[A-Za-z0-9_-]{1,64}`, the same rule as desktop and Android; it is also the path guard.
- Each profile's `WKWebView` uses `WKWebsiteDataStore(forIdentifier:)` with the UUID stored in the profile folder's `store_id` file (16 bytes, same file as desktop macOS), so a rename keeps logins.
- No awake cap by default; iOS memory warnings and web-process terminations put profiles to sleep.
- `webViewWebContentProcessDidTerminate` puts that profile to sleep with a message; nothing a page does may crash the app.
- Ad host list comes from `src/blocked_hosts.txt` (bundled as a resource by XcodeGen), never duplicated by hand; content-rule JSON is the same as desktop `src/rules.rs`.
- Initials and avatar colours follow the desktop/Android rule exactly (same palette, FNV-1a).
- Out of scope: per-profile proxies, fingerprint changes, scripted actions across profiles.
- Nothing here can be compiled on the Linux laptop; the first Mac build is the first compile.
- Commits: small, path-limited (`-- ios docs`), no AI attribution lines (user rule).

## File Structure

```
ios/
  project.yml                 XcodeGen project: app target Wisp, test target WispTests
  build-ipa.sh                Mac only: xcodegen + unsigned device build + dist/wisp-ios.ipa
  Wisp/
    WispApp.swift             @main, audio session, builds the Hub
    Names.swift               validName, initials, avatarColour, addressOf, home
    Rules.swift               rulesJSON, liteRulesJSON
    Pool.swift                Awake, Limits, Pool
    Profiles.swift            profile folders on disk, store ids
    Hub.swift                 awake WKWebViews, delegates, memory, HubState
    Views/RootView.swift      browser + switcher overlay
    Views/BrowserView.swift   page host and bottom bar
    Views/SwitcherView.swift  card grid, search, rename/delete
    Views/Parts.swift         Avatar, Banner, Color(hex:)
  WispTests/
    NamesTests.swift, RulesTests.swift, PoolTests.swift, ProfilesTests.swift
```

---

### Task 1: Project and pure logic with tests

**Files:**
- Create: `ios/project.yml`, `ios/.gitignore`, `ios/Wisp/Names.swift`, `ios/Wisp/Rules.swift`, `ios/Wisp/Pool.swift`, `ios/Wisp/Profiles.swift`, `ios/WispTests/NamesTests.swift`, `ios/WispTests/RulesTests.swift`, `ios/WispTests/PoolTests.swift`, `ios/WispTests/ProfilesTests.swift`

**Interfaces:**
- Produces: `let home: String`, `func validName(_:) -> Bool`, `func initials(_:) -> String`, `func avatarColour(_:) -> UInt32`, `func addressOf(_:) -> String?`; `func rulesJSON(hostsText: String) -> String`, `func liteRulesJSON() -> String`; `struct Awake`, `struct Limits`, `enum Pool { static func toSleep(_:active:limits:) -> [String]; static func wakeOrder(_:pinned:) -> [String]; static func canWake(_:awakeNow:) -> Bool }`; `final class Profiles` (API in the code below).

- [ ] **Step 1: `ios/project.yml`**

```yaml
name: Wisp
options:
  bundleIdPrefix: app.wisp
  deploymentTarget:
    iOS: "17.0"
settings:
  base:
    SWIFT_VERSION: "5.9"
    MARKETING_VERSION: "0.1.0"
    CURRENT_PROJECT_VERSION: "1"
    TARGETED_DEVICE_FAMILY: "1,2"
targets:
  Wisp:
    type: application
    platform: iOS
    sources:
      - path: Wisp
      - path: ../src/blocked_hosts.txt
        buildPhase: resources
    info:
      path: Wisp/Info.plist
      properties:
        CFBundleDisplayName: wisp
        UILaunchScreen: {}
        UIBackgroundModes: [audio]
        UIFileSharingEnabled: true
        LSSupportsOpeningDocumentsInPlace: true
        NSCameraUsageDescription: Websites you allow can use the camera, only in the profile you are browsing.
        NSMicrophoneUsageDescription: Websites you allow can use the microphone, only in the profile you are browsing.
        NSAppTransportSecurity:
          NSAllowsArbitraryLoadsInWebContent: true
        UISupportedInterfaceOrientations: [UIInterfaceOrientationPortrait, UIInterfaceOrientationLandscapeLeft, UIInterfaceOrientationLandscapeRight]
        UISupportedInterfaceOrientations~ipad: [UIInterfaceOrientationPortrait, UIInterfaceOrientationPortraitUpsideDown, UIInterfaceOrientationLandscapeLeft, UIInterfaceOrientationLandscapeRight]
    settings:
      base:
        PRODUCT_BUNDLE_IDENTIFIER: app.wisp.ios
  WispTests:
    type: bundle.unit-test
    platform: iOS
    sources: [WispTests]
    dependencies:
      - target: Wisp
```

`ios/.gitignore`:
```
*.xcodeproj/
Wisp/Info.plist
build/
DerivedData/
```

- [ ] **Step 2: `ios/Wisp/Names.swift`**

```swift
import Foundation

let home = "https://duckduckgo.com"

/// Profile names double as folder names, so this is also the path guard. Same rule as desktop and Android.
func validName(_ s: String) -> Bool {
    let scalars = s.unicodeScalars
    return (1...64).contains(scalars.count) && scalars.allSatisfy { c in
        ("a"..."z").contains(c) || ("A"..."Z").contains(c) || ("0"..."9").contains(c) || c == "-" || c == "_"
    }
}

/// "work" W, "side-project" SP, "shop-01" S1: the desktop sidebar's rule, so a profile looks the same everywhere.
func initials(_ n: String) -> String {
    let parts = n.split(whereSeparator: { $0 == "-" || $0 == "_" }).map(String.init)
    guard let a = parts.first else { return String(n.prefix(1)).uppercased() }
    var second = ""
    if parts.count > 1 {
        let b = parts[1]
        if b.allSatisfy({ $0.isASCII && $0.isNumber }) {
            let trimmed = String(b.drop(while: { $0 == "0" }))
            second = String((trimmed.isEmpty ? "0" : trimmed).suffix(2))
        } else {
            second = String(b.prefix(1))
        }
    }
    return (String(a.prefix(1)) + second).uppercased()
}

/// Every colour holds white text at 4.5:1 or better. Same list and hash (FNV-1a over UTF-16) as desktop and Android.
let avatarColours: [UInt32] = [
    0x0F6CBD, 0x6B4CBA, 0xA43B8F, 0xC0392B, 0x9A5700,
    0x0B7A58, 0x00749E, 0x5B6B00, 0x8A4B2D, 0x4558D6,
]

func avatarColour(_ n: String) -> UInt32 {
    var h: UInt32 = 2_166_136_261
    for u in n.utf16 { h = (h ^ UInt32(u)) &* 16_777_619 }
    return avatarColours[Int(h % UInt32(avatarColours.count))]
}

private let queryAllowed = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-._~")

/// What the address box loads: a URL as typed, a host made into https, or a search.
func addressOf(_ input: String) -> String? {
    let v = input.trimmingCharacters(in: .whitespacesAndNewlines)
    if v.isEmpty { return nil }
    if v.contains("://") || v.hasPrefix("about:") { return v }
    let localhost = v.hasPrefix("localhost")
    if v.contains(where: { $0.isWhitespace }) || !(v.contains(".") || localhost) {
        return home + "/?q=" + (v.addingPercentEncoding(withAllowedCharacters: queryAllowed) ?? v)
    }
    return (localhost ? "http://" : "https://") + v
}
```

- [ ] **Step 3: `ios/Wisp/Rules.swift`** (port of desktop `src/rules.rs`)

```swift
import Foundation

/// The ad and tracker hosts as a WebKit content-blocker rule list: one "block" rule per host and its
/// subdomains. The same JSON desktop builds in src/rules.rs.
func rulesJSON(hostsText: String) -> String {
    let rules = hostsText.split(whereSeparator: \.isNewline)
        .map { $0.trimmingCharacters(in: .whitespaces) }
        .filter { !$0.isEmpty && !$0.hasPrefix("#") }
        .map { host -> String in
            let escaped = host.replacingOccurrences(of: ".", with: #"\\."#)
            return #"{"trigger":{"url-filter":"^[^:]+://+([^:/]+\\.)?\#(escaped)[:/]"},"action":{"type":"block"}}"#
        }
    return "[" + rules.joined(separator: ",") + "]"
}

/// Lite mode: blocks images, video and audio, web fonts, and scripts from other sites. Same as desktop.
func liteRulesJSON() -> String {
    #"[{"trigger":{"url-filter":".*","resource-type":["image","media","font"]},"action":{"type":"block"}},"#
        + #"{"trigger":{"url-filter":".*","resource-type":["script"],"load-type":["third-party"]},"action":{"type":"block"}}]"#
}
```

- [ ] **Step 4: `ios/Wisp/Pool.swift`** (port of desktop `src/pool.rs` and Android `Pool.kt`)

```swift
/// One awake profile as the pool sees it. `used`: when it was last shown; lowest is least recently used.
struct Awake { let name: String; let used: Int; let pinned: Bool }

/// `maxLive` 0 means no cap. `floorKb` 0 turns the floor off. `freeKb` 0 means unknown (as on iPhone).
struct Limits { let maxLive: Int; let floorKb: Int; let freeKb: Int; let avgKb: Int }

/// Which profiles stay awake. Pure decisions, the same as desktop and Android.
enum Pool {
    /// Profiles to sleep now, least recently used first. Never `active`, never a pinned one.
    static func toSleep(_ awake: [Awake], active: String?, limits: Limits) -> [String] {
        let live = Set(awake.map(\.name)).count
        let need = max(max(live - cap(limits), 0), floorNeed(limits))
        var seen = Set<String>()
        let ordered = awake.enumerated()
            .filter { $0.element.name != active && !$0.element.pinned }
            .sorted { ($0.element.used, $0.offset) < ($1.element.used, $1.offset) } // stable, as in Rust
            .map(\.element)
            .filter { seen.insert($0.name).inserted }
        return ordered.prefix(need).map(\.name)
    }

    /// Wake order after a restart: pinned first (last-used order, then the other pins), then the rest.
    static func wakeOrder(_ lastAwake: [String], pinned: [String]) -> [String] {
        var seen = Set<String>()
        return (lastAwake.filter { pinned.contains($0) } + pinned + lastAwake.filter { !pinned.contains($0) })
            .filter { seen.insert($0).inserted }
    }

    /// Whether one more may be woken automatically. The newcomer counts at `avgKb`.
    static func canWake(_ limits: Limits, awakeNow: Int) -> Bool {
        if awakeNow >= cap(limits) { return false }
        return !floorKnown(limits) || max(limits.freeKb - limits.avgKb, 0) >= limits.floorKb
    }

    private static func cap(_ l: Limits) -> Int { l.maxLive <= 0 ? Int.max : l.maxLive }
    private static func floorKnown(_ l: Limits) -> Bool { l.floorKb > 0 && l.freeKb > 0 }
    private static func floorNeed(_ l: Limits) -> Int {
        if !floorKnown(l) || l.freeKb >= l.floorKb { return 0 }
        if l.avgKb == 0 { return 1 }
        return (l.floorKb - l.freeKb + l.avgKb - 1) / l.avgKb
    }
}
```

- [ ] **Step 5: `ios/Wisp/Profiles.swift`**

```swift
import Foundation

/// The profiles on disk: one folder each under `root`, named by the profile. Same layout as desktop.
final class Profiles {
    static let pinned = "pinned"
    static let lite = "lite"

    let root: URL
    private let fm = FileManager.default

    init(root: URL) {
        self.root = root
        try? fm.createDirectory(at: root, withIntermediateDirectories: true)
    }

    enum Failure: LocalizedError {
        case badName
        var errorDescription: String? { "Names use letters, digits, - and _ only." }
    }

    private func dir(_ name: String) throws -> URL {
        guard validName(name) else { throw Failure.badName }
        return root.appendingPathComponent(name, isDirectory: true)
    }

    /// Flag and setting names are joined to paths too: letters, digits and _ only.
    private func validKey(_ k: String) -> Bool { k.range(of: "^[A-Za-z0-9_]{1,32}$", options: .regularExpression) != nil }

    func names() -> [String] {
        let items = (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey])) ?? []
        return items
            .filter { (try? $0.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true && validName($0.lastPathComponent) }
            .map(\.lastPathComponent)
            .sorted()
    }

    func exists(_ name: String) -> Bool {
        var isDir: ObjCBool = false
        return validName(name) && fm.fileExists(atPath: root.appendingPathComponent(name).path, isDirectory: &isDir) && isDir.boolValue
    }

    func create(_ name: String) throws { try fm.createDirectory(at: dir(name), withIntermediateDirectories: true) }

    func rename(_ old: String, _ new: String) -> Bool {
        guard validName(old), validName(new), exists(old), !exists(new) else { return false }
        return (try? fm.moveItem(at: dir(old), to: dir(new))) != nil
    }

    func delete(_ name: String) {
        if let d = try? dir(name) { try? fm.removeItem(at: d) }
    }

    /// The profile's WebKit data store id: made once (random) and kept in its folder as 16 bytes, so a
    /// rename keeps its logins. Same `store_id` file as the desktop macOS app.
    func storeID(_ name: String) throws -> UUID {
        if let id = existingStoreID(name) { return id }
        let d = try dir(name)
        try fm.createDirectory(at: d, withIntermediateDirectories: true)
        let id = UUID()
        let data = withUnsafeBytes(of: id.uuid) { Data($0) }
        try data.write(to: d.appendingPathComponent("store_id"), options: .atomic)
        return id
    }

    /// The id if the profile has one; never makes one (deleting must not create files).
    func existingStoreID(_ name: String) -> UUID? {
        guard let d = try? dir(name),
              let data = try? Data(contentsOf: d.appendingPathComponent("store_id")),
              data.count == 16 else { return nil }
        return data.withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
    }

    func lastUrl(_ name: String) -> String? {
        guard let d = try? dir(name),
              let s = try? String(contentsOf: d.appendingPathComponent("last_url"), encoding: .utf8) else { return nil }
        let v = s.trimmingCharacters(in: .whitespacesAndNewlines)
        return v.hasPrefix("http://") || v.hasPrefix("https://") ? v : nil
    }

    func setLastUrl(_ name: String, _ url: String) {
        guard url.hasPrefix("http://") || url.hasPrefix("https://"), exists(name), let d = try? dir(name) else { return }
        try? url.write(to: d.appendingPathComponent("last_url"), atomically: true, encoding: .utf8)
    }

    func flag(_ name: String, _ flag: String) -> Bool {
        guard validKey(flag), let d = try? dir(name) else { return false }
        return fm.fileExists(atPath: d.appendingPathComponent(flag).path)
    }

    func setFlag(_ name: String, _ flag: String, _ on: Bool) {
        guard validKey(flag), exists(name), let d = try? dir(name) else { return }
        let f = d.appendingPathComponent(flag)
        if on { fm.createFile(atPath: f.path, contents: Data()) } else { try? fm.removeItem(at: f) }
    }

    func snapshotURL(_ name: String) -> URL {
        root.appendingPathComponent(validName(name) ? name : "_", isDirectory: true).appendingPathComponent("snapshot.jpg")
    }

    /// Profiles awake when wisp last stopped, most recently used first.
    func lastAwake() -> [String] {
        let s = (try? String(contentsOf: root.appendingPathComponent(".awake"), encoding: .utf8)) ?? ""
        return s.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter(exists)
    }

    func saveAwake(_ names: [String]) {
        try? names.joined(separator: "\n").write(to: root.appendingPathComponent(".awake"), atomically: true, encoding: .utf8)
    }

    func setting(_ key: String) -> Int? {
        guard validKey(key) else { return nil }
        let s = try? String(contentsOf: root.appendingPathComponent(".\(key)"), encoding: .utf8)
        return s.flatMap { Int($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
    }

    func setSetting(_ key: String, _ value: Int?) {
        guard validKey(key) else { return }
        let f = root.appendingPathComponent(".\(key)")
        if let value { try? String(value).write(to: f, atomically: true, encoding: .utf8) } else { try? fm.removeItem(at: f) }
    }
}
```

- [ ] **Step 6: Tests**

`ios/WispTests/NamesTests.swift`:
```swift
import XCTest
@testable import Wisp

final class NamesTests: XCTestCase {
    func testNamesCannotEscapeTheProfileFolder() {
        for ok in ["work", "a-b_2", "X", String(repeating: "x", count: 64)] { XCTAssertTrue(validName(ok), ok) }
        for bad in ["", "..", "a/b", "a\\b", "a b", "a:b", "é", ".awake", String(repeating: "x", count: 65)] { XCTAssertFalse(validName(bad), bad) }
    }

    func testInitialsMatchTheDesktopSidebar() {
        XCTAssertEqual(initials("work"), "W")
        XCTAssertEqual(initials("side-project"), "SP")
        XCTAssertEqual(initials("shop-01"), "S1")
        XCTAssertEqual(initials("shop_012"), "S12")
        XCTAssertEqual(initials("a-00"), "A0")
        XCTAssertEqual(initials("y-"), "Y")
        XCTAssertEqual(initials("-"), "-")
    }

    func testAvatarColoursMatchTheDesktopSidebar() {
        XCTAssertEqual(avatarColour("work"), 0x9A5700)
        XCTAssertEqual(avatarColour("main"), 0xA43B8F)
        XCTAssertEqual(avatarColour("music"), 0x00749E)
        XCTAssertEqual(avatarColour("shop-01"), 0x0B7A58)
        XCTAssertEqual(avatarColour("a"), 0x0F6CBD)
    }

    func testAddressesBecomeUrlsOrSearches() {
        XCTAssertNil(addressOf("   "))
        XCTAssertEqual(addressOf("example.com"), "https://example.com")
        XCTAssertEqual(addressOf("localhost:3000"), "http://localhost:3000")
        XCTAssertEqual(addressOf("https://example.com/x"), "https://example.com/x")
        XCTAssertEqual(addressOf("about:blank"), "about:blank")
        XCTAssertEqual(addressOf("rust lang"), "https://duckduckgo.com/?q=rust%20lang")
        XCTAssertEqual(addressOf("hello"), "https://duckduckgo.com/?q=hello")
    }
}
```

`ios/WispTests/RulesTests.swift`:
```swift
import XCTest
@testable import Wisp

final class RulesTests: XCTestCase {
    private func parsed(_ json: String) throws -> [[String: Any]] {
        try XCTUnwrap(JSONSerialization.jsonObject(with: Data(json.utf8)) as? [[String: Any]])
    }

    func testBlockedHostsBecomeOneEscapedRuleEach() throws {
        let json = rulesJSON(hostsText: "# ads\ndoubleclick.net\n\n  localhost  \n")
        let rules = try parsed(json)
        XCTAssertEqual(rules.count, 2)
        let filter = (rules[0]["trigger"] as? [String: Any])?["url-filter"] as? String
        XCTAssertEqual(filter, #"^[^:]+://+([^:/]+\.)?doubleclick\.net[:/]"#)
        XCTAssertFalse(json.contains("#"), "comment lines must not become rules")
    }

    func testTheRegexMatchesTheHostAndItsSubdomainsOnly() throws {
        let filter = try XCTUnwrap(((try parsed(rulesJSON(hostsText: "doubleclick.net")))[0]["trigger"] as? [String: Any])?["url-filter"] as? String)
        let re = try NSRegularExpression(pattern: filter)
        func hit(_ s: String) -> Bool { re.firstMatch(in: s, range: NSRange(s.startIndex..., in: s)) != nil }
        XCTAssertTrue(hit("https://doubleclick.net/x"))
        XCTAssertTrue(hit("https://ad.doubleclick.net/x"))
        XCTAssertFalse(hit("https://notdoubleclick.net/"))
        XCTAssertFalse(hit("https://doubleclick.net.example.com/"))
        XCTAssertFalse(hit("https://example.com/doubleclick.net"))
    }

    func testLiteBlocksHeavyResourcesAndThirdPartyScriptsOnly() throws {
        let rules = try parsed(liteRulesJSON())
        XCTAssertEqual(rules.count, 2)
        let json = liteRulesJSON()
        for kept in ["document", "style-sheet", "raw", "first-party"] { XCTAssertFalse(json.contains(kept), kept) }
    }
}
```

`ios/WispTests/PoolTests.swift`:
```swift
import XCTest
@testable import Wisp

final class PoolTests: XCTestCase {
    /// "a b c": awake in order of use, a least recently used; a trailing * pins it.
    private func awake(_ spec: String) -> [Awake] {
        spec.split(separator: " ").enumerated().map { i, s in
            Awake(name: s.hasSuffix("*") ? String(s.dropLast()) : String(s), used: i, pinned: s.hasSuffix("*"))
        }
    }
    private func limits(maxLive: Int = 0, floorKb: Int = 0, freeKb: Int = 0, avgKb: Int = 0) -> Limits {
        Limits(maxLive: maxLive, floorKb: floorKb, freeKb: freeKb, avgKb: avgKb)
    }

    func testCapSleepsLeastRecentlyUsedDownToTheCap() {
        XCTAssertEqual(Pool.toSleep(awake("a b c d"), active: "d", limits: limits(maxLive: 2)), ["a", "b"])
    }
    func testCapZeroMeansNoCap() { XCTAssertEqual(Pool.toSleep(awake("a b c"), active: nil, limits: limits()), []) }
    func testActiveAndPinnedAreNeverChosen() {
        XCTAssertEqual(Pool.toSleep(awake("a b* c d"), active: "a", limits: limits(maxLive: 3)), ["c"])
    }
    func testFloorWithKnownAverageCoversTheDeficitRoundedUp() {
        XCTAssertEqual(Pool.toSleep(awake("a b c d"), active: "d", limits: limits(floorKb: 1000, freeKb: 700, avgKb: 200)), ["a", "b"])
    }
    func testFloorWithUnknownAverageSleepsOneAtATime() {
        XCTAssertEqual(Pool.toSleep(awake("a b c"), active: "c", limits: limits(floorKb: 1000, freeKb: 10)), ["a"])
    }
    func testANameListedTwiceCountsAndSleepsOnce() {
        let list = [Awake(name: "a", used: 0, pinned: false), Awake(name: "a", used: 1, pinned: false), Awake(name: "b", used: 2, pinned: false)]
        XCTAssertEqual(Pool.toSleep(list, active: "b", limits: limits(maxLive: 1)), ["a"])
    }
    func testWakeOrderPutsPinnedFirstWithoutDuplicates() {
        XCTAssertEqual(Pool.wakeOrder(["a", "b", "c", "b"], pinned: ["b", "x"]), ["b", "x", "a", "c"])
    }
    func testCanWakeNeedsRoomUnderBothCapAndFloor() {
        XCTAssertFalse(Pool.canWake(limits(maxLive: 2), awakeNow: 2))
        XCTAssertTrue(Pool.canWake(limits(maxLive: 3), awakeNow: 2))
        XCTAssertFalse(Pool.canWake(limits(floorKb: 1000, freeKb: 1100, avgKb: 200), awakeNow: 1))
        XCTAssertTrue(Pool.canWake(limits(floorKb: 1000, freeKb: 1300, avgKb: 200), awakeNow: 1))
        XCTAssertTrue(Pool.canWake(limits(floorKb: 1000, freeKb: 0), awakeNow: 5))
    }
}
```

`ios/WispTests/ProfilesTests.swift`:
```swift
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
```

- [ ] **Step 7: Commit**

```bash
git add ios && git commit -m "iPhone: project, names, rules, pool and profiles with tests" -- ios
```

---

### Task 2: Hub (awake WKWebViews, delegates, memory, crash guard)

**Files:**
- Create: `ios/Wisp/Hub.swift`

**Interfaces:**
- Consumes: everything from Task 1.
- Produces: `struct HubState`, `@MainActor final class Hub: NSObject, ObservableObject` with `profiles`, `state`, `open(_:)`, `sleep(_:)`, `sleepAll()`, `delete(_:)`, `rename(_:_:) -> Bool`, `setPinned(_:_:)`, `setLite(_:_:)`, `go(_:)`, `reload()`, `back()`, `find()`, `mount(into:)`, `snapshotActive()`, `restore()`, `dismissMessage()`.

- [ ] **Step 1: Write `ios/Wisp/Hub.swift`**

```swift
import SwiftUI
import UIKit
import WebKit

struct HubState {
    var all: [String] = []
    var live: Set<String> = []
    var active: String?
    var previous: String?
    var sites: [String: String] = [:]
    var loading: Set<String> = []
    var pinned: Set<String> = []
    var lite: Set<String> = []
    var message: String?
    var snapshots = 0
}

/// Every awake profile's page. Each is a WKWebView with a WKWebsiteDataStore of its own (iOS 17), so
/// cookies, storage and cache never mix. Main actor only.
@MainActor
final class Hub: NSObject, ObservableObject {
    private final class Live {
        let view: WKWebView
        var used: Int
        var watch: [NSKeyValueObservation] = []
        init(view: WKWebView, used: Int) { self.view = view; self.used = used }
    }

    let profiles: Profiles
    @Published private(set) var state = HubState()

    private var live: [String: Live] = [:]
    private var owner: [ObjectIdentifier: String] = [:]   // web view -> profile, for delegate calls
    private var downloads: [ObjectIdentifier: String] = [:] // download -> file name
    private var active: String?
    private var previous: String?
    private var tick = 0
    private var message: String?
    private var snapshots = 0
    private var died = 0
    private var restored = false
    private var pinned: Set<String>
    private var lite: Set<String>
    private var hostsList: WKContentRuleList?
    private var liteList: WKContentRuleList?

    init(profiles: Profiles, hostsText: String) {
        self.profiles = profiles
        let all = profiles.names()
        pinned = Set(all.filter { profiles.flag($0, Profiles.pinned) })
        lite = Set(all.filter { profiles.flag($0, Profiles.lite) })
        super.init()
        compileRules(hostsText)
        NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.memoryWarning() }
        }
        publish()
    }

    // MARK: rules

    private func compileRules(_ hostsText: String) {
        guard let store = WKContentRuleListStore.default() else { return }
        store.compileContentRuleList(forIdentifier: "wisp-hosts", encodedContentRuleList: rulesJSON(hostsText: hostsText)) { [weak self] list, error in
            MainActor.assumeIsolated {
                guard let self, let list else {
                    if let error { print("wisp: ad blocking is off: \(error)") }
                    return
                }
                self.hostsList = list
                for l in self.live.values { l.view.configuration.userContentController.add(list) }
            }
        }
        store.compileContentRuleList(forIdentifier: "wisp-lite", encodedContentRuleList: liteRulesJSON()) { [weak self] list, error in
            MainActor.assumeIsolated {
                guard let self, let list else {
                    if let error { print("wisp: lite mode is off: \(error)") }
                    return
                }
                self.liteList = list
                for (n, l) in self.live where self.lite.contains(n) { l.view.configuration.userContentController.add(list) }
            }
        }
    }

    // MARK: opening, switching, sleeping

    func open(_ name: String) {
        guard validName(name) else {
            message = "Names use letters, digits, - and _ only."
            return publish()
        }
        do { try wake(name) } catch {
            message = "Could not open \(name): \(error.localizedDescription)"
            return publish()
        }
        show(name)
        evict()
        publish()
    }

    private func wake(_ name: String) throws {
        if live[name] != nil { return }
        try profiles.create(name)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = WKWebsiteDataStore(forIdentifier: try profiles.storeID(name))
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = .all
        if let hostsList { config.userContentController.add(hostsList) }
        if lite.contains(name), let liteList { config.userContentController.add(liteList) }
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = self
        view.uiDelegate = self
        view.allowsBackForwardNavigationGestures = true
        view.isFindInteractionEnabled = true
        let l = Live(view: view, used: 0)
        l.watch = [
            view.observe(\.url) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
            view.observe(\.isLoading) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
        ]
        live[name] = l
        owner[ObjectIdentifier(view)] = name
        let url = URL(string: profiles.lastUrl(name) ?? home) ?? URL(string: home)!
        view.load(URLRequest(url: url))
    }

    private func show(_ name: String) {
        if active != name {
            if let a = active { snapshot(a) }
            previous = active
            active = name
        }
        tick += 1
        live[name]?.used = tick
        message = nil
        saveAwake()
    }

    /// Sleep: the address and a snapshot are kept, the page is closed, the login stays.
    func sleep(_ name: String) {
        guard let l = live[name] else { return }
        if let u = l.view.url?.absoluteString { profiles.setLastUrl(name, u) }
        snapshot(name)
        drop(name)
        publish()
    }

    private func drop(_ name: String) {
        guard let l = live.removeValue(forKey: name) else { return }
        l.watch.forEach { $0.invalidate() }
        l.view.stopLoading()
        l.view.removeFromSuperview()
        owner.removeValue(forKey: ObjectIdentifier(l.view))
        if active == name { active = nil }
        saveAwake()
    }

    func sleepAll() {
        for n in live.keys where n != active && !pinned.contains(n) { sleep(n) }
    }

    func delete(_ name: String) {
        guard profiles.exists(name) else { return }
        let id = profiles.existingStoreID(name)
        drop(name)
        if previous == name { previous = nil }
        pinned.remove(name)
        lite.remove(name)
        profiles.delete(name)
        if let id { removeStore(id, tries: 3) }
        publish()
    }

    /// WebKit refuses while a just-closed page still holds the store: try again a little later.
    private func removeStore(_ id: UUID, tries: Int) {
        WKWebsiteDataStore.remove(forIdentifier: id) { [weak self] error in
            guard error != nil, tries > 1 else { return }
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                MainActor.assumeIsolated { self?.removeStore(id, tries: tries - 1) }
            }
        }
    }

    @discardableResult
    func rename(_ old: String, _ new: String) -> Bool {
        guard profiles.exists(old) else {
            message = "No profile named \(old)."
            publish(); return false
        }
        guard validName(new), !profiles.exists(new) else {
            message = validName(new) ? "A profile named \(new) already exists." : "Names use letters, digits, - and _ only."
            publish(); return false
        }
        let wasAwake = live[old] != nil
        let wasActive = active == old
        if wasAwake { sleep(old) } // its delegates know it by the old name
        guard profiles.rename(old, new) else {
            if wasActive { open(old) } else if wasAwake { try? wake(old) }
            message = "Could not rename \(old)."
            publish(); return false
        }
        for set in [\Hub.pinned, \Hub.lite] where self[keyPath: set].remove(old) != nil { self[keyPath: set].insert(new) }
        if previous == old { previous = new }
        if wasActive { open(new) } else if wasAwake { try? wake(new); publish() } else { publish() }
        return true
    }

    func setPinned(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.pinned, on)
        if on { pinned.insert(name) } else { pinned.remove(name); evict() }
        publish()
    }

    func setLite(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.lite, on)
        if on { lite.insert(name) } else { lite.remove(name) }
        if let view = live[name]?.view, let liteList {
            if on { view.configuration.userContentController.add(liteList) } else { view.configuration.userContentController.remove(liteList) }
            view.reload()
        }
        publish()
    }

    // MARK: the page on screen

    private func current() -> WKWebView? { active.flatMap { live[$0]?.view } }

    func go(_ input: String) {
        guard let s = addressOf(input), let url = URL(string: s) else { return }
        current()?.load(URLRequest(url: url))
    }
    func reload() { current()?.reload() }
    func back() { current()?.goBack() }
    func find() { current()?.findInteraction?.presentFindNavigator(showingReplace: false) }

    /// Put the active page, and only it, into `container`. Called by the browser screen on every update.
    func mount(into container: UIView) {
        let view = current()
        for sub in container.subviews where sub !== view { sub.removeFromSuperview() }
        if let view, view.superview !== container {
            view.removeFromSuperview()
            view.frame = container.bounds
            view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            container.addSubview(view)
        }
    }

    func snapshotActive() { if let a = active { snapshot(a) } }

    private func snapshot(_ name: String) {
        guard let view = live[name]?.view, view.window != nil, view.bounds.width > 0 else { return }
        let config = WKSnapshotConfiguration()
        config.snapshotWidth = 320
        let file = profiles.snapshotURL(name)
        view.takeSnapshot(with: config) { [weak self] image, _ in
            MainActor.assumeIsolated {
                guard let self, let data = image?.jpegData(compressionQuality: 0.7) else { return }
                try? data.write(to: file, options: .atomic)
                self.snapshots += 1
                self.publish()
            }
        }
    }

    // MARK: memory

    private func limits() -> Limits {
        // iOS does not say how much RAM WebKit's processes may still take, so only the cap and the
        // system's memory warnings decide; no cap unless the user set one.
        Limits(maxLive: profiles.setting("max_live") ?? 0, floorKb: 0, freeKb: 0, avgKb: 0)
    }

    private func evict() {
        let awake = live.map { Awake(name: $0.key, used: $0.value.used, pinned: pinned.contains($0.key)) }
        for n in Pool.toSleep(awake, active: active, limits: limits()) { sleep(n) }
    }

    /// iOS asks for memory: put the least recently used half of the background profiles to sleep.
    private func memoryWarning() {
        let candidates = live.filter { $0.key != active && !pinned.contains($0.key) }.sorted { $0.value.used < $1.value.used }
        guard !candidates.isEmpty else { return }
        let n = max(1, (candidates.count + 1) / 2)
        candidates.prefix(n).forEach { sleep($0.key) }
        message = "iOS asked for memory: put \(n) profile\(n == 1 ? "" : "s") to sleep. Tap one to wake it."
        publish()
    }

    // MARK: start-up

    /// Wake the profiles that were awake last time, one at a time. Once per launch.
    func restore() {
        guard !restored else { return }
        restored = true
        let order = Pool.wakeOrder(profiles.lastAwake(), pinned: pinned.sorted())
        step(order[...])
    }

    private func step(_ rest: ArraySlice<String>) {
        guard let next = rest.first, Pool.canWake(limits(), awakeNow: live.count) else { return publish() }
        if profiles.exists(next) {
            try? wake(next)
            tick += 1
            live[next]?.used = tick
            publish()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
            MainActor.assumeIsolated { self?.step(rest.dropFirst()) }
        }
    }

    private func saveAwake() {
        profiles.saveAwake(live.sorted { $0.value.used > $1.value.used }.map(\.key))
    }

    private func changed(_ view: WKWebView) {
        if let name = owner[ObjectIdentifier(view)], let u = view.url?.absoluteString { profiles.setLastUrl(name, u) }
        publish()
    }

    func dismissMessage() { message = nil; publish() }

    func publish() {
        state = HubState(
            all: profiles.names(),
            live: Set(live.keys),
            active: active,
            previous: previous,
            sites: live.compactMapValues { $0.view.url?.absoluteString },
            loading: Set(live.filter { $0.value.view.isLoading }.keys),
            pinned: pinned,
            lite: lite,
            message: message,
            snapshots: snapshots
        )
    }
}

// MARK: - WebKit delegates

extension Hub: WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        if navigationAction.shouldPerformDownload { return .download }
        guard let url = navigationAction.request.url, let scheme = url.scheme?.lowercased() else { return .allow }
        if ["http", "https", "about", "data", "blob", "javascript", "file"].contains(scheme) { return .allow }
        // tel:, mailto:, app links: only for a tap in the page itself, never an ad frame's redirect.
        if navigationAction.navigationType == .linkActivated, navigationAction.targetFrame?.isMainFrame ?? true {
            _ = await UIApplication.shared.open(url)
        }
        return .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        navigationResponse.canShowMIMEType ? .allow : .download
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        download.delegate = self
    }

    /// iOS killed or crashed this page's process: put the profile to sleep, never take the app down.
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard let name = owner[ObjectIdentifier(webView)] else { return }
        drop(name)
        died += 1
        message = "iOS stopped \(died) page\(died == 1 ? "" : "s") to free memory. Tap a profile to reload it."
        let seen = died
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(3))
            if self?.died == seen { self?.died = 0 }
        }
        publish()
    }
}

extension Hub: WKUIDelegate {
    /// A profile is one page: links and scripts that ask for a new window load here instead.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if navigationAction.targetFrame == nil { webView.load(navigationAction.request) }
        return nil
    }

    /// Camera and microphone: iOS asks the user, and only for the profile on screen.
    func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                 initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision {
        owner[ObjectIdentifier(webView)] == active ? .prompt : .deny
    }
}

extension Hub: WKDownloadDelegate {
    /// Downloads go to wisp's Documents folder, visible in Files › On My iPhone › wisp.
    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
        let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let clean = (suggestedFilename as NSString).lastPathComponent
        let base = (clean as NSString).deletingPathExtension, ext = (clean as NSString).pathExtension
        var url = dir.appendingPathComponent(clean.isEmpty ? "download" : clean)
        var i = 1
        while FileManager.default.fileExists(atPath: url.path) {
            url = dir.appendingPathComponent("\(base) (\(i))" + (ext.isEmpty ? "" : ".\(ext)"))
            i += 1
        }
        downloads[ObjectIdentifier(download)] = url.lastPathComponent
        return url
    }

    func downloadDidFinish(_ download: WKDownload) {
        let name = downloads.removeValue(forKey: ObjectIdentifier(download)) ?? "the file"
        message = "Downloaded \(name) to Files › On My iPhone › wisp."
        publish()
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        let name = downloads.removeValue(forKey: ObjectIdentifier(download)) ?? "a file"
        message = "Could not download \(name)."
        publish()
    }
}
```

- [ ] **Step 2: Commit**

```bash
git add ios && git commit -m "iPhone: the Hub, one isolated WKWebView per profile, with crash and memory guards" -- ios
```

---

### Task 3: App, screens, IPA script, README

**Files:**
- Create: `ios/Wisp/WispApp.swift`, `ios/Wisp/Views/RootView.swift`, `ios/Wisp/Views/BrowserView.swift`, `ios/Wisp/Views/SwitcherView.swift`, `ios/Wisp/Views/Parts.swift`, `ios/build-ipa.sh`
- Modify: `README.md` (iPhone section)

**Interfaces:**
- Consumes: `Hub`, `HubState`, `Profiles`, `initials`, `avatarColour`, `validName`.

- [ ] **Step 1: `ios/Wisp/WispApp.swift`**

```swift
import AVFoundation
import SwiftUI

@main
struct WispApp: App {
    @StateObject private var hub: Hub

    init() {
        // Pages playing sound keep wisp running in the background (UIBackgroundModes: audio).
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let hosts = Bundle.main.url(forResource: "blocked_hosts", withExtension: "txt")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
        _hub = StateObject(wrappedValue: Hub(profiles: Profiles(root: support.appendingPathComponent("profiles", isDirectory: true)), hostsText: hosts))
    }

    var body: some Scene {
        WindowGroup { RootView().environmentObject(hub) }
    }
}
```

- [ ] **Step 2: `ios/Wisp/Views/Parts.swift`**

```swift
import SwiftUI

extension Color {
    init(hex: UInt32) {
        self.init(red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}

/// A profile's colour and initials, as on desktop and Android. Asleep profiles go grey.
struct Avatar: View {
    let name: String
    let awake: Bool
    var size: CGFloat = 28

    var body: some View {
        Text(initials(name))
            .font(.system(size: size * 0.4, weight: .semibold))
            .foregroundStyle(awake ? Color.white : Color.secondary)
            .frame(width: size, height: size)
            .background(Circle().fill(awake ? Color(hex: avatarColour(name)) : Color(.tertiarySystemFill)))
            .accessibilityHidden(true)
    }
}

struct Banner: View {
    let text: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Text(text).font(.footnote).frame(maxWidth: .infinity, alignment: .leading)
            Button(action: onDismiss) { Image(systemName: "xmark") }
                .accessibilityLabel("Dismiss")
        }
        .padding(12)
        .background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal)
        .padding(.vertical, 4)
    }
}
```

- [ ] **Step 3: `ios/Wisp/Views/RootView.swift`**

```swift
import SwiftUI

struct RootView: View {
    @EnvironmentObject var hub: Hub
    @State private var switcher = false

    var body: some View {
        let s = hub.state
        ZStack {
            BrowserView(openSwitcher: {
                hub.snapshotActive()
                switcher = true
            })
            if switcher || s.active == nil {
                SwitcherView(
                    onOpen: { name in
                        hub.open(name)
                        if hub.state.active == name { switcher = false } // a failed open keeps its message on screen
                    },
                    onClose: s.active == nil ? nil : { switcher = false }
                )
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.18), value: switcher)
        .onAppear { hub.restore() }
    }
}
```

- [ ] **Step 4: `ios/Wisp/Views/BrowserView.swift`**

```swift
import SwiftUI
import UIKit

/// Hosts the active profile's WKWebView. `updateUIView` runs on every Hub update and mounts the right one.
struct WebHost: UIViewRepresentable {
    @ObservedObject var hub: Hub
    func makeUIView(context: Context) -> UIView { UIView() }
    func updateUIView(_ view: UIView, context: Context) { hub.mount(into: view) }
}

struct BrowserView: View {
    @EnvironmentObject var hub: Hub
    let openSwitcher: () -> Void
    @State private var editing = false
    @State private var text = ""
    @FocusState private var focused: Bool

    var body: some View {
        let s = hub.state
        let active = s.active
        VStack(spacing: 0) {
            WebHost(hub: hub)
            if let active, s.loading.contains(active) {
                Rectangle().fill(Color.accentColor).frame(height: 2)
            }
            if let m = s.message, active != nil {
                Banner(text: m) { hub.dismissMessage() }
            }
            HStack(spacing: 14) {
                Button { hub.back() } label: { Image(systemName: "chevron.backward") }
                    .disabled(active == nil)
                    .accessibilityLabel("Back")
                if editing {
                    TextField("Search or type address", text: $text)
                        .focused($focused)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.go)
                        .onSubmit { hub.go(text); editing = false }
                        .onAppear { focused = true }
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .background(Color(.tertiarySystemFill), in: Capsule())
                    Button("Cancel") { editing = false }
                } else {
                    Button {
                        text = active.flatMap { s.sites[$0] } ?? ""
                        editing = true
                    } label: {
                        HStack(spacing: 8) {
                            if let active { Avatar(name: active, awake: true, size: 22) }
                            Text(label(s)).lineLimit(1).truncationMode(.middle)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 10)
                        .frame(height: 38)
                        .background(Color(.tertiarySystemFill), in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(active == nil)
                }
                // The switcher button shows how many profiles are awake, like a browser's tab count.
                Button(action: openSwitcher) {
                    Text("\(s.live.count)")
                        .font(.footnote.bold())
                        .frame(minWidth: 24, minHeight: 24)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(lineWidth: 2))
                }
                .accessibilityLabel("\(s.live.count) profiles awake. Show profiles")
                Menu {
                    Button { hub.reload() } label: { Label("Reload", systemImage: "arrow.clockwise") }
                    Button { hub.find() } label: { Label("Find in Page", systemImage: "magnifyingglass") }
                    if let active {
                        Button { hub.setPinned(active, !s.pinned.contains(active)) } label: {
                            Label(s.pinned.contains(active) ? "Unpin" : "Pin (never sleeps on its own)", systemImage: "pin")
                        }
                        Button { hub.setLite(active, !s.lite.contains(active)) } label: {
                            Label(s.lite.contains(active) ? "Lite mode: off" : "Lite mode: on (no images, video, fonts)", systemImage: "leaf")
                        }
                        Button(role: .destructive) { hub.sleep(active) } label: { Label("Put to sleep", systemImage: "moon") }
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
                .disabled(active == nil)
                .accessibilityLabel("Menu")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(.bar)
        }
    }

    private func label(_ s: HubState) -> String {
        guard let active = s.active else { return "Choose a profile" }
        guard let site = s.sites[active], let host = URL(string: site)?.host() else { return active }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }
}
```

- [ ] **Step 5: `ios/Wisp/Views/SwitcherView.swift`**

```swift
import SwiftUI
import UIKit

struct SwitcherView: View {
    @EnvironmentObject var hub: Hub
    let onOpen: (String) -> Void
    let onClose: (() -> Void)?
    @State private var query = ""
    @State private var renaming: String?
    @State private var newName = ""
    @State private var deleting: String?

    var body: some View {
        let s = hub.state
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let hits = s.all.filter { q.isEmpty || $0.lowercased().contains(q) || site(s, $0).contains(q) }
        let awake = hits.filter { s.live.contains($0) }
        let asleep = hits.filter { !s.live.contains($0) }
        let raw = query.trimmingCharacters(in: .whitespaces)

        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(s.all.isEmpty ? "Welcome to wisp" : "Profiles").font(.largeTitle.bold())
                    Text("\(s.live.count) awake").font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if s.live.count > 1 { Button("Sleep all") { hub.sleepAll() } }
                if let onClose {
                    Button(action: onClose) { Image(systemName: "xmark.circle.fill").font(.title2) }
                        .tint(.secondary)
                        .accessibilityLabel("Back to the page")
                }
            }
            .padding(.horizontal)
            .padding(.top, 8)

            if let m = s.message { Banner(text: m) { hub.dismissMessage() } }

            TextField("Find or create profile", text: $query)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { submit(s, awake: awake, asleep: asleep) }
                .padding(.horizontal, 12)
                .frame(height: 40)
                .background(Color(.tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .padding(.horizontal)
                .padding(.vertical, 8)

            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    if !raw.isEmpty && !s.all.contains(raw) {
                        if validName(raw) {
                            Button { query = ""; onOpen(raw) } label: {
                                Label("Create “\(raw)”", systemImage: "plus").font(.body.weight(.semibold))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(14)
                                    .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                            }
                            .buttonStyle(.plain)
                        } else {
                            Text("Names use letters, digits, - and _ only, up to 64 characters.").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    if !awake.isEmpty { section("Awake", awake) }
                    if !asleep.isEmpty { section("Asleep", asleep) }
                    if s.all.isEmpty && raw.isEmpty {
                        Text("A profile is a browser of its own: its own logins, cookies and history. Type a name above, like work or personal, and press Go.")
                            .foregroundStyle(.secondary)
                    }
                }
                .padding(.horizontal)
                .padding(.bottom, 24)
            }
        }
        .background(Color(.systemGroupedBackground).ignoresSafeArea())
        .alert("Rename \(renaming ?? "")", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("New name", text: $newName)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            Button("Rename") {
                if let old = renaming { hub.rename(old, newName.trimmingCharacters(in: .whitespaces)) }
                renaming = nil
            }
            Button("Cancel", role: .cancel) { renaming = nil }
        }
        .confirmationDialog("Delete \(deleting ?? "")?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                if let d = deleting { hub.delete(d) }
                deleting = nil
            }
        } message: {
            Text("Its logins, cookies and saved data go with it. This cannot be undone.")
        }
    }

    private func site(_ s: HubState, _ n: String) -> String {
        guard let u = s.sites[n], let host = URL(string: u)?.host() else { return "" }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }

    private func submit(_ s: HubState, awake: [String], asleep: [String]) {
        let raw = query.trimmingCharacters(in: .whitespaces)
        let target: String
        if s.all.contains(raw) { target = raw }
        else if let a = awake.first ?? asleep.first { target = a }
        else if validName(raw) { target = raw }
        else { return }
        query = ""
        onOpen(target)
    }

    @ViewBuilder
    private func section(_ title: String, _ names: [String]) -> some View {
        (Text(title).font(.headline) + Text(" \(names.count)").foregroundColor(.secondary)).padding(.top, 6)
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
            ForEach(names, id: \.self) { n in
                ProfileCard(name: n, onOpen: onOpen, onRename: { newName = n; renaming = n }, onDelete: { deleting = n })
            }
        }
    }
}

struct ProfileCard: View {
    @EnvironmentObject var hub: Hub
    let name: String
    let onOpen: (String) -> Void
    let onRename: () -> Void
    let onDelete: () -> Void

    var body: some View {
        let s = hub.state
        let awake = s.live.contains(name)
        let site = s.sites[name].flatMap { URL(string: $0)?.host() }.map { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 } ?? ""
        Button { onOpen(name) } label: {
            VStack(spacing: 0) {
                preview(s)
                    .frame(height: 190)
                    .frame(maxWidth: .infinity)
                    .clipped()
                    .overlay(alignment: .topTrailing) { marks(s) }
                HStack(spacing: 8) {
                    Avatar(name: name, awake: awake, size: 26)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(name).font(.subheadline.weight(name == s.active ? .bold : .medium)).lineLimit(1)
                        if awake && !site.isEmpty { Text(site).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                    }
                    Spacer(minLength: 0)
                    if awake {
                        Circle().fill(s.loading.contains(name) ? Color.orange : Color.green).frame(width: 8, height: 8)
                    }
                }
                .padding(10)
            }
            .background(Color(.secondarySystemGroupedBackground))
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(name == s.active ? Color.accentColor : .clear, lineWidth: 2))
        }
        .buttonStyle(.plain)
        .overlay(alignment: .topLeading) {
            if awake {
                Button { hub.sleep(name) } label: {
                    Image(systemName: "xmark.circle.fill")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(.white, .black.opacity(0.55))
                        .font(.title3)
                }
                .padding(6)
                .accessibilityLabel("Put \(name) to sleep")
            }
        }
        .contextMenu {
            Button { hub.setPinned(name, !s.pinned.contains(name)) } label: { Label(s.pinned.contains(name) ? "Unpin" : "Pin", systemImage: "pin") }
            Button { hub.setLite(name, !s.lite.contains(name)) } label: { Label(s.lite.contains(name) ? "Lite mode off" : "Lite mode on", systemImage: "leaf") }
            if awake { Button { hub.sleep(name) } label: { Label("Put to sleep", systemImage: "moon") } }
            Button(action: onRename) { Label("Rename", systemImage: "pencil") }
            Button(role: .destructive, action: onDelete) { Label("Delete", systemImage: "trash") }
        }
    }

    @ViewBuilder
    private func preview(_ s: HubState) -> some View {
        // `s.snapshots` changes whenever a snapshot is written, so this re-reads the file then.
        let _ = s.snapshots
        if let image = UIImage(contentsOfFile: hub.profiles.snapshotURL(name).path) {
            Image(uiImage: image).resizable().scaledToFill()
        } else {
            let c = Color(hex: avatarColour(name))
            LinearGradient(colors: [c.opacity(0.6), c.opacity(0.22)], startPoint: .top, endPoint: .bottom)
                .overlay(Text(initials(name)).font(.system(size: 34, weight: .bold)).foregroundStyle(.white))
        }
    }

    @ViewBuilder
    private func marks(_ s: HubState) -> some View {
        let tags = [s.pinned.contains(name) ? "PIN" : nil, s.lite.contains(name) ? "LITE" : nil].compactMap { $0 }
        if !tags.isEmpty {
            Text(tags.joined(separator: " · "))
                .font(.caption2.bold())
                .foregroundStyle(.white)
                .padding(.horizontal, 6).padding(.vertical, 2)
                .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 4))
                .padding(6)
        }
    }
}
```

- [ ] **Step 6: `ios/build-ipa.sh`** (runs on the Mac)

```bash
#!/usr/bin/env bash
# Build an unsigned wisp IPA for sideloading (iloader / SideStore sign it with your Apple ID).
# Needs Xcode and XcodeGen (brew install xcodegen). Output: dist/wisp-ios.ipa
set -euo pipefail
cd "$(dirname "$0")"
xcodegen generate
xcodebuild -project Wisp.xcodeproj -scheme Wisp -configuration Release -sdk iphoneos \
  -derivedDataPath build CODE_SIGNING_ALLOWED=NO CODE_SIGNING_REQUIRED=NO CODE_SIGN_IDENTITY="" build
rm -rf build/ipa && mkdir -p build/ipa/Payload ../dist
cp -R build/Build/Products/Release-iphoneos/Wisp.app build/ipa/Payload/
(cd build/ipa && zip -qry ../../../dist/wisp-ios.ipa Payload)
echo "dist/wisp-ios.ipa"
```

- [ ] **Step 7: README iPhone section**

Add under the Android section:

```markdown
## iPhone

Native Swift app in `ios/` (iOS 17 or newer). Each profile is a WebKit view with a data store of its
own, so logins never mix; ad blocking and lite mode use the same rules as desktop.

Build it on a Mac with Xcode 15 or newer:

    brew install xcodegen
    cd ios && xcodegen generate && open Wisp.xcodeproj

Pick your Apple ID team under Signing & Capabilities, plug in the iPhone, and press Run. For a
sideload IPA instead (iloader / SideStore), run `ios/build-ipa.sh`; it writes `dist/wisp-ios.ipa`.
If Xcode says the bundle id `app.wisp.ios` is taken, change `PRODUCT_BUNDLE_IDENTIFIER` in
`ios/project.yml`.

Limits iOS sets: pages in the background run only while one plays audio; everything else pauses
until you come back. Hidden pages are slowed down by WebKit. When iOS needs memory it closes pages;
those profiles go to sleep and reload when tapped. Unit tests: open the project and press Cmd+U.
```

- [ ] **Step 8: Commit**

```bash
chmod +x ios/build-ipa.sh
git add ios README.md && git commit -m "iPhone: app, browser and switcher screens, IPA build script, README" -- ios README.md
```
