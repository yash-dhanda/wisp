package app.wisp

/** One awake profile as the pool sees it. `used`: when it was last shown; lowest is least recently used. */
data class Awake(val name: String, val used: Long, val pinned: Boolean)

/**
 * What the pool works within. `maxLive` 0 means no cap. `floorKb`: free RAM to keep, 0 turns it off.
 * `freeKb` 0 means unknown. `avgKb`: RAM of one awake profile, 0 when unknown (Android cannot read
 * the WebView renderer's memory, so it usually is).
 */
data class Limits(val maxLive: Int, val floorKb: Long, val freeKb: Long, val avgKb: Long)

/** Which profiles stay awake. Pure decisions, ported from desktop `src/pool.rs`; see the comments there. */
object Pool {
    /** Profiles to sleep now, least recently used first. Never `active`, never a pinned one. */
    fun toSleep(awake: List<Awake>, active: String?, limits: Limits): List<String> {
        val live = awake.map { it.name }.toSet().size
        val need = maxOf((live - cap(limits)).coerceAtLeast(0), floorNeed(limits))
        return awake.filter { it.name != active && !it.pinned }
            .sortedBy { it.used }
            .distinctBy { it.name }
            .take(need)
            .map { it.name }
    }

    /** Wake order after a restart: pinned first (last-used order, then the rest of the pins), then the rest. */
    fun wakeOrder(lastAwake: List<String>, pinned: List<String>): List<String> =
        (lastAwake.filter { it in pinned } + pinned + lastAwake.filter { it !in pinned }).distinct()

    /** Whether one more may be woken automatically. The newcomer counts at `avgKb`. */
    fun canWake(limits: Limits, awakeNow: Int): Boolean {
        if (awakeNow >= cap(limits)) return false
        return !floorKnown(limits) || (limits.freeKb - limits.avgKb).coerceAtLeast(0) >= limits.floorKb
    }

    private fun cap(l: Limits) = if (l.maxLive == 0) Int.MAX_VALUE else l.maxLive

    /** Unknown free RAM (0) must not read as "no RAM", which would put everything to sleep. */
    private fun floorKnown(l: Limits) = l.floorKb > 0 && l.freeKb > 0

    private fun floorNeed(l: Limits): Int {
        if (!floorKnown(l) || l.freeKb >= l.floorKb) return 0
        if (l.avgKb == 0L) return 1 // freed RAM shows up a moment later: decide again then
        val deficit = l.floorKb - l.freeKb
        return ((deficit + l.avgKb - 1) / l.avgKb).coerceAtMost(Int.MAX_VALUE.toLong()).toInt()
    }
}
