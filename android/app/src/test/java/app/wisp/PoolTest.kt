package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PoolTest {
    /** "a b c": awake in order of use, a least recently used; a trailing * pins it. */
    private fun awake(spec: String) = spec.split(' ').filter { it.isNotEmpty() }.mapIndexed { i, s ->
        Awake(s.trimEnd('*'), i.toLong(), s.endsWith('*'))
    }
    private fun limits(maxLive: Int = 0, floorKb: Long = 0, freeKb: Long = 0, avgKb: Long = 0) = Limits(maxLive, floorKb, freeKb, avgKb)

    @Test fun capSleepsLeastRecentlyUsedDownToTheCap() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(maxLive = 2)))

    @Test fun capZeroMeansNoCap() = assertEquals(emptyList<String>(), Pool.toSleep(awake("a b c"), null, limits()))

    @Test fun activeAndPinnedAreNeverChosen() =
        assertEquals(listOf("c"), Pool.toSleep(awake("a b* c d"), "a", limits(maxLive = 3)))

    @Test fun floorWithKnownAverageCoversTheDeficitRoundedUp() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(floorKb = 1000, freeKb = 700, avgKb = 200)))

    @Test fun floorWithUnknownAverageSleepsOneAtATime() =
        assertEquals(listOf("a"), Pool.toSleep(awake("a b c"), "c", limits(floorKb = 1000, freeKb = 10)))

    @Test fun unknownFreeRamIgnoresTheFloorButNotTheCap() =
        assertEquals(listOf("a"), Pool.toSleep(awake("a b c"), "c", limits(maxLive = 2, floorKb = 1000, freeKb = 0)))

    @Test fun capAndFloorTakeTheLargerNeed() =
        assertEquals(listOf("a", "b"), Pool.toSleep(awake("a b c d"), "d", limits(maxLive = 3, floorKb = 1000, freeKb = 700, avgKb = 200)))

    @Test fun wakeOrderPutsPinnedFirstWithoutDuplicates() =
        assertEquals(listOf("b", "x", "a", "c"), Pool.wakeOrder(listOf("a", "b", "c", "b"), listOf("b", "x")))

    @Test fun canWakeNeedsRoomUnderBothCapAndFloor() {
        assertFalse(Pool.canWake(limits(maxLive = 2), 2))
        assertTrue(Pool.canWake(limits(maxLive = 3), 2))
        assertFalse(Pool.canWake(limits(floorKb = 1000, freeKb = 1100, avgKb = 200), 1))
        assertTrue(Pool.canWake(limits(floorKb = 1000, freeKb = 1300, avgKb = 200), 1))
        assertTrue(Pool.canWake(limits(floorKb = 1000, freeKb = 0), 5))
    }
}
