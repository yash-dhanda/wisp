package app.wisp

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.IOException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class ForwardLogicTest {
    private fun head(text: String) = parseHead(text.replace("\n", "\r\n").toByteArray())
    private fun login(id: String, secret: String) = basicHeader(id, secret)

    @Test fun readsHeadWithoutConsumingTheBody() {
        val input = ByteArrayInputStream("GET / HTTP/1.1\r\nA: b\r\n\r\nBODY".toByteArray())
        assertEquals("GET / HTTP/1.1\r\nA: b\r\n\r\n", String(readHead(input)!!))
        assertEquals("BODY", String(input.readBytes()))
        assertNull(readHead(ByteArrayInputStream(ByteArray(0))))
        try { readHead(ByteArrayInputStream("GET / HT".toByteArray())); fail() } catch (_: IOException) {}
        try { readHead(ByteArrayInputStream(ByteArray(40000) { 'a'.code.toByte() })); fail() } catch (_: IOException) {}
    }

    @Test fun classifiesRequests() {
        val t = classify(head("CONNECT example.com:443 HTTP/1.1\nHost: example.com:443\n\n")) as Request.Tunnel
        assertEquals("example.com" to 443, t.host to t.port)
        val v6 = classify(head("CONNECT [::1]:8443 HTTP/1.1\n\n")) as Request.Tunnel
        assertEquals("::1" to 8443, v6.host to v6.port)
        val p = classify(head("GET http://example.com:8080/a?b=1 HTTP/1.1\nHost: example.com:8080\n\n")) as Request.Plain
        assertEquals(listOf("example.com", "8080", "/a?b=1"), listOf(p.host, p.port.toString(), p.path))
        assertEquals("/?x", (classify(head("GET http://h.example?x HTTP/1.1\n\n")) as Request.Plain).path)
        assertEquals(80, (classify(head("GET http://h.example/ HTTP/1.1\n\n")) as Request.Plain).port)
        for (bad in listOf("CONNECT example.com HTTP/1.1", "CONNECT a b:1 HTTP/1.1", "GET / HTTP/1.1", "GET https://h.example/ HTTP/1.1",
            "GET http://u:p@h.example/ HTTP/1.1", "GET http://h.example/ HTTP/2", "get http://h.example/ HTTP/1.1", "CONNECT h:0 HTTP/1.1")) {
            assertTrue(bad, classify(head("$bad\n\n")) is Request.Bad)
        }
    }

    @Test fun gateNeedsTheTokenAndAValidProfile() {
        assertTrue(gate(null, "tok") === Gate.AskLogin)
        assertTrue(gate("Bearer x", "tok") === Gate.AskLogin)
        assertTrue(gate(login("work", "wrong"), "tok") is Gate.Deny)
        assertTrue(gate(login("../x", "tok"), "tok") is Gate.Deny)
        assertTrue(gate(login("", "tok"), "tok") is Gate.Deny)
        assertEquals("work", (gate(login("work", "tok"), "tok") as Gate.Pass).profile)
        assertTrue("an empty token never matches", gate(login("work", ""), "") is Gate.Deny)
        assertFalse(tokenMatches("a", "ab"))
    }

    @Test fun routingNeverFallsBackToDirect() {
        assertTrue(chooseRoute(false, null) is Route.Refuse)
        assertTrue(chooseRoute(false, ProxySpec(ProxyKind.Http, "h.example", 80)) is Route.Refuse)
        assertTrue(chooseRoute(true, null) === Route.Direct)
        assertTrue(chooseRoute(true, ProxySpec()) === Route.Direct)
        val spec = ProxySpec(ProxyKind.Socks5, "h.example", 1080, "u", "p")
        assertEquals(spec, (chooseRoute(true, spec) as Route.Via).spec)
        val broken = chooseRoute(true, ProxySpec(ProxyKind.Http, "", 0)) as Route.Refuse
        assertTrue(broken.loud)
    }

    @Test fun aLockedProfileNeverGoesDirect() {
        // Its proxy settings were lost or cannot be read: it loads nothing, and says why.
        val gone = chooseRoute(true, null, locked = true) as Route.Refuse
        assertTrue(gone.loud)
        assertEquals(LOCK_LOST, gone.why)
        assertTrue(chooseRoute(true, ProxySpec(), locked = true) is Route.Refuse)
        // A good proxy is used as usual, and a broken one is still refused.
        val spec = ProxySpec(ProxyKind.Http, "h.example", 8080)
        assertEquals(spec, (chooseRoute(true, spec, locked = true) as Route.Via).spec)
        assertTrue(chooseRoute(true, ProxySpec(ProxyKind.Http, "", 0), locked = true) is Route.Refuse)
        // Only a profile without the lock may go direct.
        assertTrue(chooseRoute(true, null, locked = false) === Route.Direct)
    }

    @Test fun plainHeadDropsOurLoginAndForcesClose() {
        val r = classify(head("GET http://h.example/p HTTP/1.1\nHost: h.example\nProxy-Authorization: Basic x\nProxy-Connection: keep-alive\nAccept: */*\n\n")) as Request.Plain
        val direct = String(plainHead(r, null))
        assertEquals("GET /p HTTP/1.1\r\nHost: h.example\r\nAccept: */*\r\nConnection: close\r\n\r\n", direct)
        val via = String(plainHead(r, ProxySpec(ProxyKind.Http, "px.example", 3128, "me", "pw")))
        assertTrue(via, via.startsWith("GET http://h.example/p HTTP/1.1\r\n"))
        assertTrue(via, via.contains("Proxy-Authorization: ${basicHeader("me", "pw")}\r\n"))
        assertFalse(via.contains("Basic x"))
    }

    @Test fun httpConnectSendsLoginAndReadsStatus() {
        val out = ByteArrayOutputStream()
        Upstream.httpConnect(ByteArrayInputStream("HTTP/1.1 200 OK\r\n\r\n".toByteArray()), out, "example.com", 443, "me", "pw")
        val sent = out.toString()
        assertTrue(sent, sent.startsWith("CONNECT example.com:443 HTTP/1.1\r\n"))
        assertTrue(sent.contains("Proxy-Authorization: ${basicHeader("me", "pw")}"))
        try { Upstream.httpConnect(ByteArrayInputStream("HTTP/1.1 407 Auth\r\n\r\n".toByteArray()), ByteArrayOutputStream(), "h", 1, "", ""); fail() }
        catch (e: UpstreamFailure) { assertTrue(e.message!!.contains("407")) }
    }

    @Test fun socks5WithLogin() {
        val reply = byteArrayOf(5, 2, 1, 0, 5, 0, 0, 1, 1, 2, 3, 4, 0, 80)
        val out = ByteArrayOutputStream()
        Upstream.socks5(ByteArrayInputStream(reply), out, "example.com", 443, "me", "pw")
        val expected = byteArrayOf(5, 2, 0, 2) + byteArrayOf(1, 2) + "me".toByteArray() + byteArrayOf(2) + "pw".toByteArray() +
            byteArrayOf(5, 1, 0, 3, 11) + "example.com".toByteArray() + byteArrayOf(1, 0xbb.toByte())
        assertArrayEquals(expected, out.toByteArray())
    }

    @Test fun socks5WithoutLoginAndFailures() {
        val out = ByteArrayOutputStream()
        Upstream.socks5(ByteArrayInputStream(byteArrayOf(5, 0, 5, 0, 0, 3, 1, 'a'.code.toByte(), 0, 1)), out, "10.0.0.1", 80, "", "")
        assertArrayEquals(byteArrayOf(5, 1, 0, 5, 1, 0, 1, 10, 0, 0, 1, 0, 80), out.toByteArray())
        for (reply in listOf(byteArrayOf(5, 0xff.toByte()), byteArrayOf(5, 2, 1, 1), byteArrayOf(5, 0, 5, 5, 0, 1), byteArrayOf(4, 0))) {
            try { Upstream.socks5(ByteArrayInputStream(reply), ByteArrayOutputStream(), "h.example", 1, "u", "p"); fail() } catch (_: UpstreamFailure) {}
        }
    }

    @Test fun responsesCarryLengthAndClose() {
        val text = String(responseBytes(407, "Proxy Authentication Required", "hi", "Proxy-Authenticate: Basic realm=\"wisp\"\r\n"))
        assertTrue(text.startsWith("HTTP/1.1 407 "))
        assertTrue(text.contains("Content-Length: 2\r\n"))
        assertTrue(text.endsWith("\r\n\r\nhi"))
    }
}
