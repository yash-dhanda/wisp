package app.wisp

import java.io.IOException
import java.net.InetAddress
import java.net.ServerSocket
import java.util.Collections
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HttpTest {
    private val server = ServerSocket(0, 20, InetAddress.getByName("127.0.0.1"))
    private val heads = Collections.synchronizedList(ArrayList<String>())
    private var bodies = ArrayList<ByteArray>()

    /** Answers each connection with the next of `answers`; as a proxy it first accepts a CONNECT. */
    private fun serve(vararg answers: String, proxy: Boolean = false) = thread(isDaemon = true) {
        for (a in answers) server.accept().use { s ->
            val i = s.getInputStream()
            if (proxy) { heads.add(String(readHead(i)!!)); s.getOutputStream().write("HTTP/1.1 200 OK\r\n\r\n".toByteArray()) }
            val h = String(readHead(i)!!); heads.add(h)
            Regex("Content-Length: (\\d+)").find(h)?.let { bodies.add(i.upTo(it.groupValues[1].toInt())) }
            s.getOutputStream().apply { write(a.toByteArray(Charsets.ISO_8859_1)); flush() }
        }
    }

    @After fun stop() = server.close()
    private val base get() = "http://127.0.0.1:${server.localPort}"

    @Test fun readsPlainAndChunkedAnswers() {
        serve("HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello-extra", "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3;x=1\r\nabc\r\nA\r\n0123456789\r\n0\r\n\r\n", "HTTP/1.0 200 OK\r\n\r\nto the end")
        for (want in listOf("hello", "abc0123456789", "to the end")) Http.send(Route.Direct, "GET", "$base/a?b=c#d").use { assertEquals(want, String(it.bytes(100))) }
        assertTrue(heads[0].startsWith("GET /a?b=c HTTP/1.1\r\nHost: 127.0.0.1:${server.localPort}\r\n"))
    }

    @Test fun sendsABodyAndKeepsHeadersApart() {
        serve("HTTP/1.1 201 Created\r\nX-A: 1\r\nContent-Length: 0\r\n\r\n")
        val body = ByteArray(70_000) { it.toByte() }
        Http.send(Route.Direct, "POST", base, listOf("X-B" to "1\r\nEvil: 2"), body).use { assertEquals(201, it.status); assertEquals("1", it.header("x-a")) }
        assertArrayEquals(body, bodies[0])
        assertTrue(heads[0].contains("X-B: 1Evil: 2\r\n"))
    }

    @Test fun aShortAnswerIsAnError() {
        serve("HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\nhalf", "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nA\r\nhalf", "HTTP/1.1 200 OK\r\nContent-Length: 50\r\n\r\n" + "x".repeat(50))
        repeat(2) { Http.send(Route.Direct, "GET", base).use { r -> assertTrue(runCatching { r.bytes(100) }.exceptionOrNull() is IOException) } }
        Http.send(Route.Direct, "GET", base).use { r -> assertTrue("over the limit", runCatching { r.bytes(20) }.exceptionOrNull() is IOException) }
    }

    @Test fun aProxiedRequestOnlyTalksToItsProxy() {
        serve("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok", proxy = true)
        val via = Route.Via(ProxySpec(ProxyKind.Http, "127.0.0.1", server.localPort, "u", "p"))
        // The name cannot be looked up here: that the request works shows the proxy was given the name and nothing went direct.
        Http.send(via, "GET", "http://no-such-host.invalid/x").use { assertEquals("ok", String(it.bytes(10))) }
        assertTrue(heads[0].startsWith("CONNECT no-such-host.invalid:80 HTTP/1.1")); assertTrue(heads[0].contains("Proxy-Authorization: Basic "))
        assertTrue(heads[1].contains("Host: no-such-host.invalid\r\n")); assertTrue("the login is for the proxy alone", !heads[1].contains("Proxy-Authorization"))
    }

    @Test fun aLockedProfileWithNoProxyIsRefusedBeforeAnyConnection() {
        val e = runCatching { Http.send(chooseRoute(true, null, locked = true), "GET", base) }.exceptionOrNull()
        assertEquals(LOCK_LOST, e?.message)
        assertTrue(heads.isEmpty())
    }

    @Test fun origins() {
        assertEquals("https://a.example.com:8443", originOf("https://user:pw@A.example.com:8443/x?y=https://z"))
        assertEquals("http://10.0.0.1", originOf("http://10.0.0.1"))
        for (bad in listOf("about:blank", "javascript:1", "https://a b/", "https://[::1]/", "")) assertEquals(bad, null, originOf(bad))
    }
}
