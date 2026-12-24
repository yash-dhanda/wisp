package app.wisp

import java.io.InputStream
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Collections
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** The forwarder over real sockets on this machine. */
class ForwarderTest {
    private fun listen(serve: (Socket) -> Unit): Int {
        val s = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        thread(isDaemon = true) { while (true) { val c = s.accept(); thread(isDaemon = true) { runCatching { c.use(serve) } } } }
        return s.localPort
    }

    /** A site that answers every line it gets with the same line. */
    private fun echo() = listen { c -> val i = c.getInputStream(); while (true) { val b = i.read(); if (b < 0) break; c.getOutputStream().write(b) } }

    /** An HTTP proxy that answers CONNECT itself and echoes with "via " in front. `before` runs before it answers. */
    private fun proxy(used: AtomicInteger, before: () -> Unit = {}) = listen { c ->
        used.incrementAndGet()
        readHead(c.getInputStream())
        before()
        c.getOutputStream().write("HTTP/1.1 200 OK\r\n\r\nvia ".toByteArray())
        val i = c.getInputStream(); while (true) { val b = i.read(); if (b < 0) break; c.getOutputStream().write(b) }
    }

    private fun InputStream.take(n: Int) = String(ByteArray(n).also { b -> var at = 0; while (at < n) { val r = read(b, at, n - at); if (r < 0) break; at += r } }).trimEnd('\u0000')

    private fun ask(f: Forwarder, port: Int, id: String): Socket = Socket("127.0.0.1", f.port).apply {
        soTimeout = 5_000
        getOutputStream().write("CONNECT 127.0.0.1:$port HTTP/1.1\r\nProxy-Authorization: ${basicHeader(id, f.token)}\r\n\r\n".toByteArray())
    }

    private fun Socket.ended() = runCatching { getInputStream().read() < 0 }.getOrDefault(true) // closed or reset

    @Test fun aNewProxyEndsTheConnectionsThatWentTheOldWay() {
        val site = echo()
        val used = AtomicInteger()
        val spec = ProxySpec(ProxyKind.Http, "127.0.0.1", proxy(used))
        val routes = Collections.synchronizedMap(hashMapOf<String, Route>("w1" to Route.Direct, "w2" to Route.Direct))
        val f = Forwarder({ routes[it] ?: Route.Refuse("unknown", false) }, { _, _ -> })
        f.start()
        val old = ask(f, site, "w1"); val other = ask(f, site, "w2")
        for (s in listOf(old, other)) {
            assertEquals(200, statusOf(parseHead(readHead(s.getInputStream())!!).first))
            s.getOutputStream().write("hi".toByteArray())
            assertEquals("hi", s.getInputStream().take(2))
        }
        routes["w1"] = Route.Via(spec); f.cut("w1")
        assertTrue("the direct connection is over", old.ended())
        other.getOutputStream().write("still".toByteArray())
        assertEquals("another profile keeps its own", "still", other.getInputStream().take(5))
        val new = ask(f, site, "w1")
        assertEquals(200, statusOf(parseHead(readHead(new.getInputStream())!!).first))
        new.getOutputStream().write("hi".toByteArray())
        assertEquals("via hi", new.getInputStream().take(6))
        assertEquals(1, used.get())
        f.cut("w1")
        assertTrue(new.ended())
        f.stop()
    }

    @Test fun aConnectionStillBeingMadeIsEndedToo() {
        val used = AtomicInteger()
        lateinit var f: Forwarder
        val slow = proxy(used) { f.cut("w1"); Thread.sleep(100) } // the route changes while the old proxy is being asked
        f = Forwarder({ Route.Via(ProxySpec(ProxyKind.Http, "127.0.0.1", slow)) }, { _, _ -> })
        f.start()
        val s = ask(f, 9, "w1")
        assertTrue("nothing comes back over the old way", s.ended())
        assertEquals(1, used.get())
        f.stop()
    }

    @Test fun strangersAndUnknownProfilesGetNothing() {
        val seen = AtomicInteger()
        val site = listen { seen.incrementAndGet() }
        val f = Forwarder({ if (it == "w1") Route.Direct else Route.Refuse("unknown profile", false) }, { _, _ -> })
        f.start()
        fun status(login: String) = Socket("127.0.0.1", f.port).use { s ->
            s.soTimeout = 5_000
            s.getOutputStream().write("GET http://127.0.0.1:$site/ HTTP/1.1\r\nHost: x\r\n$login\r\n".toByteArray())
            statusOf(parseHead(readHead(s.getInputStream())!!).first)
        }
        assertEquals(407, status(""))
        assertEquals(403, status("Proxy-Authorization: ${basicHeader("w1", "wrong")}\r\n"))
        assertEquals(403, status("Proxy-Authorization: ${basicHeader("gone", f.token)}\r\n"))
        assertEquals(0, seen.get())
        f.stop()
    }

    /** A plain page's request goes to the proxy as it is, so the proxy's own 407 must not reach WebView: it would ask wisp for the login again and again. */
    @Test fun aRefusedLoginIsToldForAPlainPageToo() {
        val refuses = listen { c -> readHead(c.getInputStream()); for (part in listOf("HTTP/1.1 4", "07 No\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\n\r\n")) { c.getOutputStream().write(part.toByteArray()); Thread.sleep(50) } }
        val told = Collections.synchronizedList(ArrayList<String>())
        val counted = AtomicInteger()
        val f = Forwarder({ Route.Via(ProxySpec(ProxyKind.Http, "127.0.0.1", refuses, "u", "wrong")) }, { id, text -> told += "$id: $text" }, count = { _, _, n -> counted.addAndGet(n.toInt()) })
        f.start()
        Socket("127.0.0.1", f.port).use { s ->
            s.soTimeout = 5_000
            s.getOutputStream().write("GET http://site.invalid/ HTTP/1.1\r\nHost: site.invalid\r\nProxy-Authorization: ${basicHeader("w1", f.token)}\r\n\r\n".toByteArray())
            assertEquals(502, statusOf(parseHead(readHead(s.getInputStream())!!).first))
        }
        assertEquals(listOf("w1: The proxy wants a login, or did not accept this one (407)."), told.toList())
        assertEquals("a refusal is no sign that the proxy works", 0, counted.get())
        f.stop()
    }

    @Test fun aProfileWithoutAProxyIsLookedUpTheChosenWayAndEveryAddressIsTried() {
        val site = echo()
        val asked = Collections.synchronizedList(ArrayList<String>())
        val told = Collections.synchronizedList(ArrayList<String>())
        val f = Forwarder(
            { Route.Direct }, { p, t -> told.add("report $p $t") },
            lookup = { h ->
                asked.add(h)
                when (h) {
                    "two.example" -> listOf(InetAddress.getByName("::1"), InetAddress.getByName("127.0.0.1")) // the site is not on the first
                    "down.example" -> throw DnsFailure("The DNS service (X) did not answer.")
                    else -> throw java.net.UnknownHostException(h)
                }
            },
            failed = { p, h, t -> told.add("$p $h $t") },
        )
        f.start()
        fun ask(host: String) = Socket("127.0.0.1", f.port).apply { soTimeout = 5_000; getOutputStream().write("CONNECT $host:$site HTTP/1.1\r\nProxy-Authorization: ${basicHeader("w1", f.token)}\r\n\r\n".toByteArray()) }
        ask("two.example").use { s ->
            assertEquals(200, statusOf(parseHead(readHead(s.getInputStream())!!).first))
            s.getOutputStream().write("hi".toByteArray()); assertEquals("hi", s.getInputStream().take(2))
        }
        for (h in listOf("down.example", "none.example")) ask(h).use { s -> assertEquals(502, statusOf(parseHead(readHead(s.getInputStream())!!).first)) }
        assertEquals(listOf("two.example", "down.example", "none.example"), asked)
        assertEquals(listOf("w1 down.example The DNS service (X) did not answer.", "w1 none.example Could not look up the site."), told)
        f.stop()
    }
}
