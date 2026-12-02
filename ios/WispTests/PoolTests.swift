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
