import XCTest
@testable import Wisp

/// The DNS setting: one for the whole app, there from the first page, and never lost without a word.
@MainActor
final class HubDnsTests: XCTestCase {
    private var root: URL!
    private var file: URL { root.appendingPathComponent(".dns") }

    override func setUp() async throws { root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-dns-\(UUID().uuidString)") }
    override func tearDown() async throws { try? FileManager.default.removeItem(at: root) }

    private func hub() -> Hub { Hub(profiles: Profiles(root: root), hostsText: "") }

    func testTheChoiceIsUsedAtOnceAndByTheNextStart() throws {
        let h = hub()
        XCTAssertNil(h.lookup)
        XCTAssertNil(h.state.dns)
        XCTAssertNil(h.setDns("dns.example.com"))
        XCTAssertEqual((h.lookup as? Doh)?.url, "https://dns.example.com/dns-query")
        XCTAssertEqual(h.state.dns, "https://dns.example.com/dns-query")

        let next = hub()
        XCTAssertEqual((next.lookup as? Doh)?.url, "https://dns.example.com/dns-query")
        XCTAssertEqual(next.state.dns, "https://dns.example.com/dns-query")
        XCTAssertEqual(next.state.all, [], "the setting is not a profile")

        XCTAssertNil(next.setDns(nil))
        XCTAssertNil(next.lookup)
        XCTAssertNil(next.state.dns)
        XCTAssertNil(hub().lookup)
        XCTAssertNil(next.setDns(nil), "nothing to take away is no problem")
    }

    func testSavingTheSameAgainKeepsWhatIsKnown() throws {
        let h = hub()
        XCTAssertNil(h.setDns(dnsServices[0].url))
        let first = try XCTUnwrap(h.lookup)
        XCTAssertNil(h.setDns(dnsServices[0].url))
        XCTAssertTrue(h.lookup === first)
    }

    func testAnAddressThatIsNoneIsRefusedAndChangesNothing() throws {
        let h = hub()
        XCTAssertNil(h.setDns(dnsServices[1].url))
        XCTAssertNotNil(h.setDns("http://dns.example.com"))
        XCTAssertEqual(h.state.dns, dnsServices[1].url)
        XCTAssertEqual(hub().state.dns, dnsServices[1].url)
    }

    func testASettingThatCannotBeReadStopsLookupsUntilItIsPutRight() async throws {
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        for bad in [Data("what is this".utf8), Data(), Data([0xff, 0xfe, 0]), Data("http://1.1.1.1/dns-query".utf8)] {
            try bad.write(to: file)
            let h = hub()
            let lookup = try XCTUnwrap(h.lookup, "not the phone's DNS")
            for host in ["example.com", "router"] {
                do { _ = try await lookup.addresses(of: host); XCTFail("found") } catch { XCTAssertTrue(error is DnsFailure, "\(error)") }
            }
            XCTAssertEqual(h.state.dns, "", "shown as a setting that cannot be read")
            XCTAssertEqual(dnsLabel(h.state.dns), "Cannot be read")
            XCTAssertNil(h.setDns(nil))
            XCTAssertNil(h.lookup)
            XCTAssertNil(hub().lookup)
        }
    }

    func testWhatCannotBeSavedIsSaidAndNotUsed() throws {
        // a folder in the way of the file: it can be neither read nor written over
        try FileManager.default.createDirectory(at: file.appendingPathComponent("x"), withIntermediateDirectories: true)
        let h = hub()
        XCTAssertNotNil(h.lookup)
        let before = h.lookup
        XCTAssertTrue(h.setDns(dnsServices[0].url)?.hasPrefix("Could not save") == true)
        XCTAssertTrue(h.lookup === before)
    }
}
