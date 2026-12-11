package app.wisp

import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.LongAdder

/** Bytes as people read them: "840 KB", "12.3 MB", "1.40 GB". Decimal units, like a proxy provider's bill. */
fun formatBytes(n: Long): String = when {
    n < 1_000 -> "$n B"
    n < 1_000_000 -> "${n / 1_000} KB"
    n < 1_000_000_000 -> "%.1f MB".format(n / 1e6)
    else -> "%.2f GB".format(n / 1e9)
}

/**
 * Bytes that went through wisp's local helper (the Forwarder), per profile and per site, since the app started.
 * Both directions, as sent on the wire (secure sites are counted encrypted, as a proxy would bill them).
 * Safe to call from any thread. Totals across runs are kept by the Hub on top of this.
 */
class Traffic {
    private val bytes = ConcurrentHashMap<String, LongAdder>()
    private val sites = ConcurrentHashMap<String, ConcurrentHashMap<String, LongAdder>>()
    @Volatile var dirty = false

    fun add(profile: String, host: String, n: Long) {
        if (n <= 0) return
        bytes.computeIfAbsent(profile) { LongAdder() }.add(n)
        val per = sites.computeIfAbsent(profile) { ConcurrentHashMap() }
        val key = site(host.lowercase().trimEnd('.'))
        if (per.size < MAX_SITES || per.containsKey(key)) per.computeIfAbsent(key) { LongAdder() }.add(n)
        dirty = true
    }

    fun session(profile: String): Long = bytes[profile]?.sum() ?: 0

    fun sessionAll(): Long = bytes.values.sumOf { it.sum() }

    fun all(): Map<String, Long> = bytes.mapValues { it.value.sum() }

    /** This run's biggest sites for a profile, largest first. */
    fun top(profile: String, limit: Int = 20): List<Pair<String, Long>> =
        sites[profile]?.map { it.key to it.value.sum() }?.sortedByDescending { it.second }?.take(limit) ?: emptyList()

    /** A profile was renamed: its counts follow. */
    fun rename(old: String, new: String) {
        bytes.remove(old)?.let { bytes[new] = it }
        sites.remove(old)?.let { sites[new] = it }
    }

    fun forget(profile: String) { bytes.remove(profile); sites.remove(profile) }

    private companion object { const val MAX_SITES = 500 }
}
