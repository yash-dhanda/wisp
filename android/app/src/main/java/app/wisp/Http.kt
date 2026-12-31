package app.wisp

import java.io.ByteArrayInputStream
import java.io.Closeable
import java.io.IOException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.UnknownHostException
import java.io.InputStream
import java.net.Socket
import java.net.URI
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/**
 * One HTTP request over a connection wisp opens itself, so it is certain which way it goes: straight out, or through one
 * profile's proxy. A route that may not go direct never does; there is no fallback. Blocks: call it off the main thread.
 */
object Http {
    private const val MS = 30_000

    class Reply(val status: Int, val headers: List<Pair<String, String>>, val body: InputStream, private val sock: Socket) : Closeable {
        fun header(name: String): String? = headers.firstOrNull { it.first.equals(name, true) }?.second
        override fun close() { runCatching { sock.close() } }

        /** The whole answer, up to `max` bytes. */
        fun bytes(max: Int): ByteArray {
            val out = java.io.ByteArrayOutputStream()
            val buf = ByteArray(16_384)
            while (true) {
                val n = body.read(buf)
                if (n < 0) return out.toByteArray()
                out.write(buf, 0, n)
                if (out.size() > max) throw IOException("the answer is too big")
            }
        }
    }

    /** Each address of the site gets a try, for on many networks one kind of them (IPv4 or IPv6) leads nowhere. */
    private fun direct(host: String, port: Int, lookup: ((String) -> List<InetAddress>)?): Socket {
        val at = (lookup?.invoke(host) ?: InetAddress.getAllByName(host).toList()).take(4)
        var last: IOException = UnknownHostException(host)
        for (a in at) try { return Upstream.tcp(InetSocketAddress(a, port), MS / at.size) } catch (e: IOException) { last = e }
        throw last
    }

    /** `lookup`: who looks a name up straight out, when the user chose someone other than the phone. */
    fun send(route: Route, method: String, url: String, headers: List<Pair<String, String>> = emptyList(), body: ByteArray? = null, lookup: ((String) -> List<InetAddress>)? = null): Reply {
        val u = URI(url)
        val tls = u.scheme.equals("https", true)
        if (!tls && !u.scheme.equals("http", true)) throw IOException("not a web address")
        val host = u.host ?: throw IOException("not a web address")
        val port = if (u.port > 0) u.port else if (tls) 443 else 80
        var sock = when (route) {
            is Route.Refuse -> throw IOException(route.why)
            is Route.Via -> Upstream.open(route.spec, host.trim('[', ']'), port, MS)
            // `lookup`: who looks the name up straight out, when the user chose someone other than the phone.
            Route.Direct -> direct(host.trim('[', ']'), port, lookup)
        }
        try {
            sock.soTimeout = MS
            if (tls) {
                val ssl = (SSLSocketFactory.getDefault() as SSLSocketFactory).createSocket(sock, host, port, true) as SSLSocket
                sock = ssl
                ssl.sslParameters = ssl.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
                ssl.startHandshake()
            }
            val path = (u.rawPath.orEmpty().ifEmpty { "/" }) + (u.rawQuery?.let { "?$it" } ?: "")
            val at = if (port == (if (tls) 443 else 80)) host else "$host:$port"
            val head = StringBuilder("$method $path HTTP/1.1\r\nHost: $at\r\nConnection: close\r\nAccept-Encoding: identity\r\n")
            for ((k, v) in headers) head.append(k).append(": ").append(v.filter { it >= ' ' }).append("\r\n") // a value can never add a header of its own
            if (body != null || method != "GET") head.append("Content-Length: ${body?.size ?: 0}\r\n")
            sock.getOutputStream().apply { write(head.append("\r\n").toString().toByteArray(Charsets.ISO_8859_1)); if (body != null) write(body); flush() }
            val input = sock.getInputStream().buffered(32_768)
            var h: Head
            var status: Int
            do {
                h = parseHead(readHead(input) ?: throw IOException("the server closed the connection"))
                status = statusOf(h.first) ?: throw IOException("the answer made no sense")
            } while (status in 100..199)
            fun value(k: String) = h.headers.firstOrNull { it.first.equals(k, true) }?.second
            val stream = when {
                method == "HEAD" || status == 204 || status == 304 -> ByteArrayInputStream(ByteArray(0))
                value("Transfer-Encoding").orEmpty().contains("chunked", true) -> Chunked(input)
                else -> value("Content-Length")?.trim()?.toLongOrNull()?.let { Exactly(input, it) } ?: input
            }
            return Reply(status, h.headers, stream, sock)
        } catch (e: Throwable) { runCatching { sock.close() }; throw e }
    }

    /** `left` bytes and not one fewer: a connection that drops half way is an error, not a short file. */
    internal class Exactly(private val from: InputStream, private var left: Long) : InputStream() {
        override fun read(): Int { val b = ByteArray(1); return if (read(b, 0, 1) < 0) -1 else b[0].toInt() and 0xff }
        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (left <= 0) return -1
            if (len == 0) return 0
            val n = from.read(b, off, minOf(len.toLong(), left).toInt())
            if (n < 0) throw IOException("the connection dropped before the end")
            left -= n
            return n
        }
    }

    internal class Chunked(private val from: InputStream) : InputStream() {
        private var left = 0L
        private var first = true
        private var ended = false
        override fun read(): Int { val b = ByteArray(1); return if (read(b, 0, 1) < 0) -1 else b[0].toInt() and 0xff }

        private fun line(): String {
            val s = StringBuilder()
            while (true) {
                val c = from.read()
                if (c < 0) throw IOException("the connection dropped before the end")
                if (c == '\n'.code) return s.toString().trimEnd('\r')
                if (s.length > 1000) throw IOException("the answer made no sense")
                s.append(c.toChar())
            }
        }

        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (ended) return -1
            if (len == 0) return 0
            if (left == 0L) {
                if (!first) line() // the line end after the last piece
                first = false
                left = line().substringBefore(';').trim().toLongOrNull(16)?.takeIf { it >= 0 } ?: throw IOException("the answer made no sense")
                if (left == 0L) { ended = true; return -1 }
            }
            val n = from.read(b, off, minOf(len.toLong(), left).toInt())
            if (n < 0) throw IOException("the connection dropped before the end")
            left -= n
            return n
        }
    }
}

/** At most `max` bytes. (InputStream.readNBytes does the same, but only from Android 13 on.) */
internal fun InputStream.upTo(max: Int): ByteArray {
    val out = java.io.ByteArrayOutputStream()
    val buf = ByteArray(minOf(max, 16_384).coerceAtLeast(1))
    while (out.size() < max) {
        val n = read(buf, 0, minOf(buf.size, max - out.size()))
        if (n < 0) break
        out.write(buf, 0, n)
    }
    return out.toByteArray()
}
