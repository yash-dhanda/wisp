import XCTest
@testable import Wisp

final class TrafficTests: XCTestCase {
    func testBytesReadLikeABill() {
        XCTAssertEqual(formatBytes(0), "0 B")
        XCTAssertEqual(formatBytes(999), "999 B")
        XCTAssertEqual(formatBytes(1_000), "1 KB")
        XCTAssertEqual(formatBytes(12_300_000), "12.3 MB")
        XCTAssertEqual(formatBytes(1_400_000_000), "1.40 GB")
    }

    func testCountsPerProfileAndPerSite() {
        let t = Traffic()
        t.add("a", "cdn.example.com", 300)
        t.add("a", "WWW.example.com.", 200)
        t.add("a", "ads.tracker.net", 50)
        t.add("b", "example.com", 7)
        t.add("a", "x.com", 0) // nothing moved: nothing counted
        XCTAssertEqual(t.session("a"), 550)
        XCTAssertEqual(t.sessionAll(), 557)
        XCTAssertEqual(t.top("a").map(\.site), ["example.com", "tracker.net"])
        XCTAssertEqual(t.top("a").map(\.bytes), [500, 50])
    }

    func testRenameMovesAndForgetDrops() {
        let t = Traffic()
        t.add("old", "a.com", 10)
        t.rename("old", "new")
        XCTAssertEqual(t.session("old"), 0)
        XCTAssertEqual(t.session("new"), 10)
        XCTAssertEqual(t.top("new").first?.site, "a.com")
        t.forget("new")
        XCTAssertEqual(t.sessionAll(), 0)
    }

    func testAPageThatInventsHostsCannotFillTheMemory() {
        let t = Traffic()
        for i in 0..<600 { t.add("a", "site\(i).com", 1) }
        t.add("a", "site3.com", 5)
        XCTAssertEqual(t.session("a"), 605, "every byte is in the total")
        XCTAssertEqual(t.top("a", 1_000).count, 500)
        XCTAssertEqual(t.top("a", 1).first?.bytes, 6)
    }

    func testNewsIsToldOnce() {
        let t = Traffic()
        XCTAssertFalse(t.takeNews())
        t.add("a", "a.com", 1)
        XCTAssertTrue(t.takeNews())
        XCTAssertFalse(t.takeNews())
    }

    func testManyThreadsLoseNothing() {
        let t = Traffic()
        DispatchQueue.concurrentPerform(iterations: 8) { i in for _ in 0..<10_000 { t.add("p", "h\(i).example.org", 1) } }
        XCTAssertEqual(t.session("p"), 80_000)
    }
}
