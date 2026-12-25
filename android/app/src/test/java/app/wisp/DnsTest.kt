package app.wisp

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.net.InetAddress
import java.net.UnknownHostException
import java.util.Collections
import kotlin.concurrent.thread
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class DnsTest {
    private val asked = Collections.synchronizedList(ArrayList<String>())
    private var now = 0L

    /** An answer to `q` with these records (type, seconds, data), the name written as a pointer to the question. */
    private fun answer(q: ByteArray, code: Int, vararg records: Triple<Int, Int, ByteArray>): ByteArray {
        val out = ByteArrayOutputStream()
        out.write(byteArrayOf(0, 0, 0x81.toByte(), (0x80 or code).toByte(), 0, 1, 0, records.size.toByte(), 0, 0, 0, 0))
        out.write(q, 12, q.size - 12)
        for ((type, ttl, data) in records) {
            out.write(byteArrayOf(0xc0.toByte(), 12, 0, type.toByte(), 0, 1, (ttl shr 24).toByte(), (ttl shr 16).toByte(), (ttl shr 8).toByte(), ttl.toByte(), 0, data.size.toByte()))
            out.write(data)
        }
        return out.toByteArray()
    }

    private fun nameIn(q: ByteArray): Pair<String, Int> {
        val s = StringBuilder(); var i = 12
        while (q[i].toInt() != 0) { val n = q[i].toInt(); if (s.isNotEmpty()) s.append('.'); s.append(String(q, i + 1, n)); i += n + 1 }
        return s.toString() to q[i + 2].toInt()
    }

    private fun ip(vararg b: Int) = ByteArray(b.size) { b[it].toByte() }
    private val six = ByteArray(16).also { it[0] = 0x20; it[1] = 1; it[15] = 9 }

    private fun doh(service: (String, Int, ByteArray) -> ByteArray) = Doh("https://1.1.1.1/dns-query", { q -> val (n, t) = nameIn(q); asked.add("$n $t"); service(n, t, q) }, { now })

    @Test fun theQuestionIsWrittenAsTheRfcShows() {
        // RFC 8484, 4.1.1: www.example.com, type A.
        val rfc = "00000100000100000000000003777777076578616d706c6503636f6d0000010001"
        assertEquals(rfc, dnsQuestion("www.example.com", 1)!!.joinToString("") { "%02x".format(it) })
        assertNull(dnsQuestion("a..b", 1)); assertNull(dnsQuestion("x".repeat(64) + ".com", 1)); assertNull(dnsQuestion(List(80) { "abc" }.joinToString("."), 1))
    }

    @Test fun addressesAreFoundThroughAliasesAndKeptAsLongAsTheySay() {
        val d = doh { _, _, q -> answer(q, 0, Triple(5, 300, byteArrayOf(1, 'x'.code.toByte(), 0)), Triple(1, 120, ip(93, 184, 215, 14)), Triple(1, 500, ip(93, 184, 215, 15))) }
        assertEquals(listOf("93.184.215.14", "93.184.215.15"), d.lookup("Example.com.").map { it.hostAddress })
        now += 119_000; d.lookup("example.com")
        assertEquals("answered from memory", listOf("example.com 1"), asked)
        now += 2_000; d.lookup("example.com")
        assertEquals("asked again once it ran out", 2, asked.size)
    }

    @Test fun ipv6IsOnlyAskedForWhenThereIsNoIpv4() {
        val d = doh { _, t, q -> if (t == 28) answer(q, 0, Triple(28, 60, six)) else answer(q, 0) }
        assertArrayEquals(six, d.lookup("six.example.com").single().address)
        assertEquals(listOf("six.example.com 1", "six.example.com 28"), asked)
    }

    @Test fun anUnknownOrBlockedNameHasNoAddressAndNeverMeansThisPhone() {
        val d = doh { n, t, q -> if (n == "none.example.com") answer(q, 3) else if (t == 1) answer(q, 0, Triple(1, 3600, if (n[0] == 'a') ip(0, 0, 0, 0) else ip(127, 0, 0, 1))) else answer(q, 0) }
        for (n in listOf("none.example.com", "ads.example.com", "loop.example.com")) assertThrows(UnknownHostException::class.java) { d.lookup(n) }
        val before = asked.size
        assertThrows(UnknownHostException::class.java) { d.lookup("ads.example.com") }
        assertEquals("that is remembered for a moment too", before, asked.size)
    }

    @Test fun aServiceThatFailsIsSaidSoAndNothingElseIsAsked() {
        var broken = true
        val d = doh { _, _, q -> if (broken) throw IOException("no route") else answer(q, 0, Triple(1, 60, ip(1, 2, 3, 4))) }
        assertTrue(assertThrows(DnsFailure::class.java) { d.lookup("example.com") }.message!!.contains("Cloudflare"))
        assertTrue(d.check()!!.contains("did not answer"))
        broken = false
        assertEquals("a failure is not remembered", "1.2.3.4", d.lookup("example.com").single().hostAddress)
        assertNull(d.check())
        for (junk in listOf(ByteArray(0), ByteArray(5), ByteArray(12), "HTTP/1.1 200 OK and more text".toByteArray())) assertThrows(DnsFailure::class.java) { doh { _, _, _ -> junk }.lookup("example.com") }
        val whole = answer(dnsQuestion("example.com", 1)!!, 0, Triple(1, 60, ip(1, 2, 3, 4)))
        for (n in 0 until whole.size) assertThrows("cut at $n", DnsFailure::class.java) { doh { _, _, _ -> whole.copyOf(n) }.lookup("example.com") }
        assertThrows("a server error is not an unknown name", DnsFailure::class.java) { doh { _, _, q -> answer(q, 2) }.lookup("example.com") }
    }

    @Test fun manyPagesAskingAtOnceAskOnce() {
        val d = doh { _, _, q -> Thread.sleep(200); answer(q, 0, Triple(1, 60, ip(1, 2, 3, 4))) }
        val got = Collections.synchronizedList(ArrayList<String>())
        List(20) { thread { got.add(d.lookup("example.com").single().hostAddress!!) } }.forEach { it.join() }
        assertEquals(List(20) { "1.2.3.4" }, got)
        assertEquals(1, asked.size)
    }

    @Test fun numbersAndNamesOfTheOwnNetworkAreNotSentAnywhere() {
        val d = doh { _, _, _ -> throw IOException("asked") }
        assertEquals(InetAddress.getByName("10.0.0.1"), d.lookup("10.0.0.1").single())
        assertEquals("::1", 1, d.lookup("::1").size)
        assertTrue(d.lookup("localhost").all { it.isLoopbackAddress })
        assertEquals(emptyList<String>(), asked)
        assertTrue(isLocalName("router") && isLocalName("printer.local") && isLocalName("nas.home.arpa") && !isLocalName("example.com") && !isLocalName("local.example.com"))
    }

    @Test fun anAddressIsTidiedOrRefused() {
        assertEquals("https://dns.example.com/dns-query", dnsUrl(" dns.example.com "))
        assertEquals("https://1.1.1.1/dns-query", dnsUrl("1.1.1.1"))
        assertEquals("https://dns.nextdns.io/abc123", dnsUrl("https://DNS.nextdns.io/abc123{?dns}"))
        assertEquals("https://dns.example.com:8443/q", dnsUrl("https://dns.example.com:8443/q"))
        for (bad in listOf("", "http://dns.example.com/", "ftp://x.com", "https://", "https://u:p@x.com/", "https://x.com/q?a=1", "a b.com", "https://x.com/#a")) assertNull(bad, dnsUrl(bad))
        for ((_, _, url) in DNS_SERVICES) assertEquals(url, dnsUrl(url))
        assertEquals("AdGuard", dnsLabel("https://94.140.14.14/dns-query")); assertEquals("dns.example.com", dnsLabel("https://dns.example.com/q")); assertEquals("The phone's own", dnsLabel(null))
    }
}
