import WebKit
import XCTest
@testable import Wisp

/// A web link another app hands to wisp, which is the default browser. Real WebKit and a site on this device.
@MainActor
final class HubLinkTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var server: PageServer!

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-link-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        server = try PageServer()
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        try? FileManager.default.removeItem(at: root)
        server = nil
    }

    private func url(_ path: String) -> URL { URL(string: server.base + path)! }
    private func asked(_ path: String) -> Bool { server.firstCookies["/" + path] != nil }
    private var onScreen: String? { hub.state.active.flatMap { hub.live[$0]?.view.url?.path } }

    private func wait(_ what: String, file: StaticString = #filePath, line: UInt = #line, _ done: () -> Bool) async throws {
        for _ in 0..<200 {
            if done() { return }
            try await Task.sleep(for: .milliseconds(50))
        }
        XCTFail("gave up waiting for \(what)", file: file, line: line)
    }

    /// Long enough for a page that was wrongly asked for to reach the site.
    private func settle() async throws { try await Task.sleep(for: .milliseconds(600)) }

    /// A profile that is asleep, with `path` as the page it was on.
    private func asleep(_ name: String, on path: String = "home") throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, url(path).absoluteString)
        hub.noticeNew(name)
    }

    func testWithOneProfileTheLinkOpensStraightAway() async throws {
        try asleep("work", on: "old")
        hub.openLink(url("linked"))
        XCTAssertEqual(hub.state.active, "work")
        XCTAssertNil(hub.state.pending)
        try await wait("the linked page") { onScreen == "/linked" }
        try await settle()
        XCTAssertFalse(asked("old"), "it goes straight to the link")
    }

    func testAPageAlreadyOnScreenGoesToTheLink() async throws {
        try asleep("work", on: "old")
        hub.open("work")
        try await wait("its page") { onScreen == "/old" }
        hub.openLink(url("linked"))
        try await wait("the linked page") { onScreen == "/linked" }
    }

    func testWithSeveralProfilesTheLinkWaitsForOneToBeChosen() async throws {
        try asleep("a", on: "page-a"); try asleep("b", on: "page-b")
        hub.open("a")
        try await wait("a's page") { onScreen == "/page-a" }
        hub.openLink(url("linked"))
        XCTAssertEqual(hub.state.pending, url("linked"))
        try await settle()
        XCTAssertFalse(asked("linked"), "no profile's cookies go to it before one is chosen")
        hub.open("b")
        XCTAssertNil(hub.state.pending)
        try await wait("the linked page in b") { onScreen == "/linked" }
        XCTAssertEqual(hub.live["a"]?.view.url?.path, "/page-a")
        XCTAssertFalse(asked("page-b"), "it goes straight to the link")
    }

    func testWithNoProfileTheLinkWaitsForTheFirstOne() async throws {
        hub.openLink(url("linked"))
        XCTAssertEqual(hub.state.pending, url("linked"))
        XCTAssertNil(hub.state.active)
        hub.open("first")
        XCTAssertNil(hub.state.pending)
        try await wait("the linked page") { onScreen == "/linked" }
    }

    func testAWaitingLinkCanBeDropped() async throws {
        hub.openLink(url("linked"))
        hub.forgetLink()
        XCTAssertNil(hub.state.pending)
        try asleep("work", on: "old")
        hub.open("work")
        try await wait("its own page") { onScreen == "/old" }
        XCTAssertFalse(asked("linked"))
    }

    func testOnlyWebAddressesAreTaken() throws {
        try asleep("work")
        for text in ["file:///etc/hosts", "javascript:alert(1)", "data:text/html,x", "mailto:a@example.com", "wisp://x"] {
            hub.openLink(URL(string: text)!)
            XCTAssertNil(hub.state.pending, text)
            XCTAssertNil(hub.state.active, text)
        }
    }

    func testAShareLinkGoesToSharingNotToASite() throws {
        try asleep("work")
        var offered: [String] = []
        hub.takeShareLink = { text, _ in offered.append(text); return true }
        hub.openLink(url("s"))
        XCTAssertEqual(offered, [url("s").absoluteString])
        XCTAssertNil(hub.state.pending)
        XCTAssertNil(hub.state.active)
    }

    func testAProfileWhoseProxyIsLostLoadsNothingAndTheLinkWaits() async throws {
        try asleep("work")
        try hub.proxies.save("work", ProxySpec(kind: .socks5, host: "127.0.0.1", port: 9, user: "u", pass: "p"))
        hub.proxies.forgetPassword("work")
        hub.openLink(url("linked"))
        XCTAssertNil(hub.state.active)
        XCTAssertEqual(hub.state.pending, url("linked"))
        try await settle()
        XCTAssertFalse(asked("linked"), "never past the proxy")
    }

    func testWhileNobodyIsLoggedInTheLinkWaits() async throws {
        let account = try AccountServer()
        let phone = Phone(account.url, "One")
        defer { phone.end(); account.stop() }
        try phone.make("work", url: url("old").absoluteString)
        phone.hub.openLink(url("linked"))
        XCTAssertEqual(phone.hub.state.pending, nil, "the account's screens are up, nothing of the profiles is shown")
        XCTAssertTrue(phone.hub.live.isEmpty)
        await phone.signUp("yash-1")
        XCTAssertEqual(phone.hub.state.pending, url("linked"))
        phone.hub.deliverLink()
        XCTAssertNil(phone.hub.state.pending)
        try await wait("the linked page") { phone.hub.live["work"]?.view.url?.path == "/linked" }
    }

    /// The account's newer copy takes the place of the profile on screen. Nobody chose it, so it gets no link.
    func testASyncThatRemakesTheProfileOnScreenDoesNotTakeTheLink() async throws {
        try asleep("a", on: "page-a"); try asleep("b")
        hub.open("a")
        try await wait("a's page") { onScreen == "/page-a" }
        hub.openLink(url("linked"))
        let id = String(repeating: "a", count: 32)
        try hub.profiles.setAccountID("a", id)
        try hub.takeIn(ProfileRecord(new: ProfileNow(profile: SharedProfile(name: "a"))), RecordFile(id: id, version: 2, sealed: Data(count: 40)))
        XCTAssertEqual(hub.state.pending, url("linked"))
        try await settle()
        XCTAssertFalse(asked("linked"))
    }

    func testWispCanBeChosenAsTheDefaultBrowser() throws {
        let info = try XCTUnwrap(Bundle.main.infoDictionary)
        let types = info["CFBundleURLTypes"] as? [[String: Any]] ?? []
        let schemes = Set(types.flatMap { $0["CFBundleURLSchemes"] as? [String] ?? [] })
        XCTAssertTrue(schemes.isSuperset(of: ["http", "https"]), "\(schemes)")
        // Apple turns a default browser down for any of these.
        for key in ["NSPhotoLibraryUsageDescription", "NSLocationAlwaysUsageDescription", "NSLocationAlwaysAndWhenInUseUsageDescription",
                    "NSHomeKitUsageDescription", "NSBluetoothAlwaysUsageDescription", "NSHealthShareUsageDescription", "NSHealthUpdateUsageDescription"] {
            XCTAssertNil(info[key], key)
        }
    }
}
