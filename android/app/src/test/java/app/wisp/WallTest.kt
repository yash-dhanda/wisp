package app.wisp

import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.Proxy
import java.net.ProxySelector
import java.net.ServerSocket
import java.net.URI
import java.net.URL
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class WallTest {
    @Test fun aRequestThatNamesNoWayReachesNobodyAndOurOwnDoes() {
        val before = ProxySelector.getDefault()
        val calls = AtomicInteger()
        ServerSocket(0, 10, InetAddress.getLoopbackAddress()).use { server ->
            thread(isDaemon = true) { while (true) { val c = runCatching { server.accept() }.getOrNull() ?: break; calls.incrementAndGet(); c.use { it.getInputStream().read(); it.getOutputStream().write("HTTP/1.1 204 No\r\nConnection: close\r\n\r\n".toByteArray()) } } }
            val url = URL("http://127.0.0.1:${server.localPort}/x.m3u8")
            try {
                ProxySelector.setDefault(Wall.Refuse)
                assertTrue(runCatching { (url.openConnection() as HttpURLConnection).responseCode }.isFailure)
                assertEquals(0, calls.get())
                assertEquals(204, (url.openConnection(Proxy.NO_PROXY) as HttpURLConnection).responseCode)
                assertEquals(1, calls.get())
            } finally { ProxySelector.setDefault(before) }
        }
    }

    @Test fun plainSocketsAreLeftAlone() = assertEquals(listOf(Proxy.NO_PROXY), Wall.Refuse.select(URI("socket://127.0.0.1:1")))
}
