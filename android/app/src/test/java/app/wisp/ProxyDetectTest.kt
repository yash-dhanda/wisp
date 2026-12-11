package app.wisp

import java.net.ServerSocket
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class ProxyDetectTest {
    /** A one-shot local server: `reply` gets the bytes the client sent first and returns what to answer (null: stay silent). */
    private fun server(reply: (ByteArray) -> ByteArray?): Int {
        val ss = ServerSocket(0)
        thread(isDaemon = true) {
            ss.use { srv ->
                repeat(2) { // detect may dial twice
                    val s = runCatching { srv.accept() }.getOrNull() ?: return@thread
                    thread(isDaemon = true) {
                        s.use { sock ->
                            val buf = ByteArray(512)
                            val n = sock.getInputStream().read(buf)
                            if (n > 0) reply(buf.copyOf(n))?.let { sock.getOutputStream().write(it); sock.getOutputStream().flush() }
                            else Thread.sleep(500)
                            Thread.sleep(300)
                        }
                    }
                }
            }
        }
        return ss.localPort
    }

    @Test fun socks5ServerIsFound() {
        val port = server { if (it[0].toInt() == 5) byteArrayOf(5, 0) else null }
        assertEquals(ProxyKind.Socks5, Upstream.detect("127.0.0.1", port, "", "", 2000))
    }

    @Test fun socks5ServerThatWantsALoginIsStillSocks5() {
        val port = server { if (it[0].toInt() == 5) byteArrayOf(5, 0xff.toByte()) else null }
        assertEquals(ProxyKind.Socks5, Upstream.detect("127.0.0.1", port, "", "", 2000))
    }

    @Test fun httpProxyIsFoundEvenWhenItAnswers407() {
        val port = server { if (String(it).startsWith("CONNECT")) "HTTP/1.1 407 Proxy Authentication Required\r\n\r\n".toByteArray() else "HTTP/1.1 400 Bad Request\r\n\r\n".toByteArray() }
        assertEquals(ProxyKind.Http, Upstream.detect("127.0.0.1", port, "", "", 2000))
    }

    @Test fun silentServerIsNeither() {
        assertNull(Upstream.detect("127.0.0.1", server { null }, "", "", 500))
    }

    @Test fun nothingListeningThrows() {
        val port = ServerSocket(0).use { it.localPort }
        try { Upstream.detect("127.0.0.1", port, "", "", 500); throw AssertionError("no exception") } catch (_: java.io.IOException) {}
    }

    @Test fun pastedLinesFillTheFields() {
        val a = parsePastedProxy("1.2.3.4:8080")!!
        assertEquals("1.2.3.4", a.host); assertEquals("8080", a.port); assertNull(a.kind); assertEquals("", a.user)
        val b = parsePastedProxy("socks5://me:s3:cret@proxy.example.com:1080/")!!
        assertEquals(ProxyKind.Socks5, b.kind); assertEquals("proxy.example.com", b.host); assertEquals("1080", b.port)
        assertEquals("me", b.user); assertEquals("s3:cret", b.pass)
        val c = parsePastedProxy("http://u:p@[2001:db8::1]:3128")!!
        assertEquals(ProxyKind.Http, c.kind); assertEquals("2001:db8::1", c.host); assertEquals("3128", c.port)
        val d = parsePastedProxy("9.9.9.9:1080:bob:pw:with:colons")!!
        assertEquals("bob", d.user); assertEquals("pw:with:colons", d.pass)
        assertNotNull(parsePastedProxy("user@host.example:80"))
        for (bad in listOf("", "host", "host:99999", "ftp://h:1", "a b:80", "h:80:u", "http://", "[::1:80")) assertNull(bad, parsePastedProxy(bad))
    }
}
