package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Test

class TrafficTest {
    @Test fun formatsLikeABill() {
        assertEquals("0 B", formatBytes(0))
        assertEquals("999 B", formatBytes(999))
        assertEquals("1 KB", formatBytes(1_000))
        assertEquals("12.3 MB", formatBytes(12_300_000))
        assertEquals("1.40 GB", formatBytes(1_400_000_000))
    }

    @Test fun countsPerProfileAndPerSite() {
        val t = Traffic()
        t.add("a", "cdn.example.com", 300)
        t.add("a", "www.example.com", 200)
        t.add("a", "ads.tracker.net", 50)
        t.add("b", "example.com", 7)
        t.add("a", "x.com", 0) // nothing moved: nothing counted
        assertEquals(550, t.session("a"))
        assertEquals(557, t.sessionAll())
        assertEquals(listOf("example.com" to 500L, "tracker.net" to 50L), t.top("a"))
    }

    @Test fun renameMovesAndForgetDrops() {
        val t = Traffic()
        t.add("old", "a.com", 10)
        t.rename("old", "new")
        assertEquals(0, t.session("old"))
        assertEquals(10, t.session("new"))
        t.forget("new")
        assertEquals(0, t.sessionAll())
    }

    @Test fun manyThreadsLoseNothing() {
        val t = Traffic()
        val threads = (1..8).map { Thread { repeat(10_000) { t.add("p", "h$it.example.org", 1) } } }
        threads.forEach { it.start() }; threads.forEach { it.join() }
        assertEquals(80_000, t.session("p"))
        assertEquals(80_000L, t.top("p", 5).sumOf { it.second })
    }
}
