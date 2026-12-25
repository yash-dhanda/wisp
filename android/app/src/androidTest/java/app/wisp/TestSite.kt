package app.wisp

import java.net.ServerSocket
import kotlin.concurrent.thread

/**
 * A local site that records every path it is asked for. Each page reports the cookie it arrived
 * with, sets one, and embeds an image from a blocked host (localhost) and an allowed one (its own).
 * It has the phone's own address: wisp gives a page on 127.0.0.1 no way through its helper, which stays when AppTest used a proxy.
 */
class TestSite {
    private val server = ServerSocket(0)
    val port = server.localPort
    private val address = Stage.own
    val seen: MutableList<String> = java.util.Collections.synchronizedList(mutableListOf())

    init {
        thread(isDaemon = true) {
            while (true) {
                val s = runCatching { server.accept() }.getOrNull() ?: break
                s.use { sock ->
                    val line = sock.getInputStream().bufferedReader().readLine() ?: return@use
                    val path = line.split(' ').getOrElse(1) { "" }
                    val body = if (path.startsWith("/page")) {
                        "<img src='http://localhost:$port/hit'><img src='/control'>" +
                            "<script>new Image().src='/ck?'+encodeURIComponent(document.cookie);" +
                            "document.cookie='who='+location.pathname+';max-age=3600'</script>"
                    } else ""
                    val bytes = body.toByteArray()
                    sock.getOutputStream().write(
                        ("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${bytes.size}\r\nConnection: close\r\n\r\n").toByteArray() + bytes,
                    )
                    seen.add(path)
                }
            }
        }
    }

    fun page(name: String) = "http://$address:$port/page-$name"
    fun count(prefix: String) = synchronized(seen) { seen.count { it.startsWith(prefix) } }
    fun exactly(path: String) = synchronized(seen) { seen.count { it == path } }
}
