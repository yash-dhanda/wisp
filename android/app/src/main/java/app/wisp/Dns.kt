package app.wisp

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.Proxy
import java.net.URI
import java.net.URL
import java.net.UnknownHostException
import java.util.Base64
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask

/** The services wisp offers. Their addresses are numbers, so the phone's own DNS is not even asked where they are. */
val DNS_SERVICES = listOf(
    Triple("Cloudflare", "Fast, blocks nothing", "https://1.1.1.1/dns-query"),
    Triple("AdGuard", "Also blocks ads and trackers", "https://94.140.14.14/dns-query"),
    Triple("Google", "Blocks nothing", "https://8.8.8.8/dns-query"),
)

/** What to call the DNS at `url` (null: the phone's own). */
fun dnsLabel(url: String?): String = when (url) {
    null -> "The phone's own"
    else -> DNS_SERVICES.firstOrNull { it.third == url }?.first ?: URI(url).host
}

/** A DNS over HTTPS address as typed ("dns.example.com", "https://dns.example.com/x{?dns}"), ready to use, or null when it is not one. */
fun dnsUrl(typed: String): String? {
    val t = typed.trim().removeSuffix("{?dns}")
    val u = runCatching { URI(if ("://" in t) t else "https://$t") }.getOrNull() ?: return null
    if (!u.scheme.equals("https", true) || u.host == null || u.rawUserInfo != null || u.rawQuery != null || u.rawFragment != null) return null
    val path = u.rawPath.orEmpty().ifEmpty { "/" }.let { if (it == "/") "/dns-query" else it }
    return "https://" + u.host.lowercase() + (if (u.port > 0 && u.port != 443) ":${u.port}" else "") + path
}

/** The DNS service itself failed: not the same as a name that does not exist. */
class DnsFailure(message: String) : IOException(message)

/**
 * Looks names up at a DNS over HTTPS service (RFC 8484), so the network the phone is on neither sees nor changes them. When the
 * service does not answer, nothing is found: it never falls back to the phone's own DNS. Blocks; any thread.
 * `ask` sends one DNS question and returns the answer.
 */
class Doh(private val url: String, private val ask: (ByteArray) -> ByteArray = { httpAsk(url, it) }, private val nowMs: () -> Long = { System.nanoTime() / 1_000_000 }) {
    private class Found(val at: List<InetAddress>, val until: Long)

    private val known = ConcurrentHashMap<String, Found>()
    private val running = ConcurrentHashMap<String, FutureTask<Found>>()

    /** The addresses of `host`. Throws UnknownHostException when it has none, DnsFailure when the service failed. */
    fun lookup(host: String): List<InetAddress> {
        val name = host.trimEnd('.').lowercase()
        if (isLiteral(name) || isLocalName(name)) return InetAddress.getAllByName(host).toList() // a number, or a name only this network knows
        val found = known[name]?.takeIf { it.until > nowMs() } ?: fresh(name)
        if (found.at.isEmpty()) throw UnknownHostException(host)
        return found.at
    }

    /** A page asks for the same name many times at once: one question goes out for all of them. */
    private fun fresh(name: String): Found {
        val mine = FutureTask { resolve(name).also { if (known.size > 2_000) known.clear(); known[name] = it } }
        val task = running.putIfAbsent(name, mine) ?: mine.also { it.run(); running.remove(name) }
        try { return task.get() } catch (e: ExecutionException) { throw (e.cause as? IOException) ?: DnsFailure("The DNS service failed.") }
    }

    private fun resolve(name: String): Found {
        // IPv4 first; IPv6 only for a name that has nothing else. A phone on an IPv6-only network reaches IPv4 addresses too.
        var got = question(name, TYPE_A)
        if (got.at.isEmpty()) got = question(name, TYPE_AAAA)
        // 0.0.0.0, :: or 127.0.0.1 is how a DNS service says "blocked". Connecting there would reach this phone.
        val real = got.at.filter { !it.isAnyLocalAddress && !it.isLoopbackAddress }
        val keep = if (real.isEmpty()) 30L else got.ttl.coerceIn(60, 3600)
        return Found(real, nowMs() + keep * 1000)
    }

    private fun question(name: String, type: Int): DnsAnswer {
        val q = dnsQuestion(name, type) ?: throw UnknownHostException(name)
        val raw = try { ask(q) } catch (e: IOException) { throw DnsFailure("The DNS service (${dnsLabel(url)}) did not answer.") }
        return try { dnsAnswer(raw, type) } catch (e: IndexOutOfBoundsException) { throw DnsFailure("The DNS service (${dnsLabel(url)}) gave an answer that made no sense.") }
    }

    /** Null when the service works, else what is wrong with it. */
    fun check(): String? = try { lookup("example.com"); null } catch (e: IOException) {
        if (e is DnsFailure) e.message else "The DNS service (${dnsLabel(url)}) does not know example.com."
    }

    companion object {
        private const val MS = 5_000
        internal const val TYPE_A = 1
        internal const val TYPE_AAAA = 28

        /** GET, so that Android asks again by itself when a kept connection turns out to be closed. */
        private fun httpAsk(url: String, q: ByteArray): ByteArray {
            val c = URL(url + "?dns=" + Base64.getUrlEncoder().withoutPadding().encodeToString(q)).openConnection(Proxy.NO_PROXY) as HttpURLConnection
            c.connectTimeout = MS; c.readTimeout = MS
            c.instanceFollowRedirects = false; c.useCaches = false
            c.setRequestProperty("Accept", "application/dns-message")
            c.setRequestProperty("User-Agent", "wisp")
            if (c.responseCode != 200) { c.errorStream?.close(); throw IOException("HTTP ${c.responseCode}") }
            return c.inputStream.use { it.upTo(65_535) } // read to its end and not cut off: the connection is used again
        }
    }
}

internal fun isLiteral(host: String) = ':' in host || Regex("\\d{1,3}(\\.\\d{1,3}){3}").matches(host)

/** Names that only the network the phone is on can know: a router, a printer. */
internal fun isLocalName(name: String) = '.' !in name || listOf(".local", ".lan", ".home", ".internal", ".home.arpa", ".localhost").any { name.endsWith(it) }

internal class DnsAnswer(val at: List<InetAddress>, val ttl: Long)

/** One question as DNS writes it (RFC 1035), or null for a name that cannot be asked. */
internal fun dnsQuestion(name: String, type: Int): ByteArray? {
    val out = ByteArrayOutputStream()
    out.write(byteArrayOf(0, 0, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0)) // id 0, "please look further", one question
    for (label in name.split('.')) {
        val b = label.toByteArray()
        if (b.isEmpty() || b.size > 63) return null
        out.write(b.size); out.write(b)
    }
    out.write(byteArrayOf(0, 0, type.toByte(), 0, 1))
    return out.toByteArray().takeIf { it.size <= 12 + 255 + 4 }
}

/** The addresses of kind `type` in an answer, and how many seconds they hold. Throws IndexOutOfBoundsException when it is cut short. */
internal fun dnsAnswer(b: ByteArray, type: Int): DnsAnswer {
    fun u8(i: Int) = b[i].toInt() and 0xff
    fun u16(i: Int) = u8(i) shl 8 or u8(i + 1)
    if (u8(2) and 0x80 == 0) throw DnsFailure("The DNS service gave an answer that made no sense.")
    when (u8(3) and 15) { 0, 3 -> {} else -> throw DnsFailure("The DNS service could not look up the site.") } // 3: no such name
    fun skipName(from: Int): Int { var i = from; while (true) { val n = u8(i); if (n == 0) return i + 1; if (n >= 0xc0) return i + 2; i += n + 1 } }
    var i = 12
    repeat(u16(4)) { i = skipName(i) + 4 }
    val at = ArrayList<InetAddress>()
    var ttl = Long.MAX_VALUE
    repeat(u16(6)) {
        i = skipName(i)
        val kind = u16(i); val size = u16(i + 8)
        ttl = minOf(ttl, u16(i + 4).toLong() shl 16 or u16(i + 6).toLong())
        i += 10
        if (i + size > b.size) throw IndexOutOfBoundsException()
        if (kind == type && size == (if (type == Doh.TYPE_A) 4 else 16)) at.add(InetAddress.getByAddress(b.copyOfRange(i, i + size)))
        i += size
    }
    return DnsAnswer(at, if (at.isEmpty()) 0 else ttl)
}
