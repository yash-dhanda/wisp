package app.wisp

import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.Collections
import kotlin.concurrent.thread
import org.junit.Assert.assertEquals
import org.junit.Test

class Cc3ForwarderTest {
    /** A site that ignores "Connection: close": what the client sends next on the same connection must not reach it as it is. */
    @Test fun aSecondRequestNeverReachesTheSiteWithWispsLogin() {
        val got = Collections.synchronizedList(ArrayList<Head>())
        val site = ServerSocket(0, 10, InetAddress.getLoopbackAddress())
        thread(isDaemon = true) {
            val c = site.accept()
            while (true) {
                got.add(parseHead(readHead(c.getInputStream()) ?: break))
                c.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".toByteArray())
            }
        }
        val f = Forwarder({ Route.Direct }, { _, _ -> })
        val port = f.start()
        val auth = "Proxy-Authorization: " + basicHeader("w0123", f.token)
        Socket(InetAddress.getLoopbackAddress(), port).use { c ->
            c.soTimeout = 3_000
            for (path in listOf("one", "two")) {
                c.getOutputStream().write("GET http://127.0.0.1:${site.localPort}/$path HTTP/1.1\r\nHost: x\r\n$auth\r\n\r\n".toByteArray())
                Thread.sleep(500)
            }
        }
        f.stop()
        assertEquals("requests that carried the login: ${got.map { it.first }}", emptyList<String>(), got.filter { it.header("Proxy-Authorization") != null }.map { it.first })
    }
}
