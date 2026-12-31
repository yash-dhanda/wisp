package app.wisp

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.net.ConnectException
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.security.SecureRandom
import java.util.concurrent.Executors

/** Why an upstream proxy did not take a connection. The text is fixed wording: never a password. */
class UpstreamFailure(message: String) : IOException(message)

/** Dialing a profile's own upstream proxy: HTTP CONNECT (RFC 7231) or SOCKS5 (RFC 1928, login RFC 1929). */
object Upstream {
    fun tcp(host: String, port: Int, timeoutMs: Int): Socket = tcp(InetSocketAddress(host, port), timeoutMs)

    fun tcp(at: InetSocketAddress, timeoutMs: Int): Socket {
        val s = Socket()
        try {
            s.connect(at, timeoutMs)
            s.tcpNoDelay = true
            return s
        } catch (e: Throwable) { runCatching { s.close() }; throw e }
    }

    /** A socket already tunnelled to host:port through `spec`, ready for the page's bytes. */
    fun open(spec: ProxySpec, host: String, port: Int, timeoutMs: Int): Socket {
        val s = tcp(spec.host, spec.port, timeoutMs)
        try {
            s.soTimeout = timeoutMs
            when (spec.kind) {
                ProxyKind.Http -> httpConnect(s.getInputStream(), s.getOutputStream(), host, port, spec.user, spec.pass)
                ProxyKind.Socks5 -> socks5(s.getInputStream(), s.getOutputStream(), host, port, spec.user, spec.pass)
                ProxyKind.None -> throw UpstreamFailure("No proxy is set.")
            }
            s.soTimeout = 0
            return s
        } catch (e: Throwable) { runCatching { s.close() }; throw e }
    }

    fun httpConnect(input: InputStream, output: OutputStream, host: String, port: Int, user: String, pass: String) {
        val hp = hostPort(host, port)
        val auth = if (user.isNotEmpty()) "Proxy-Authorization: ${basicHeader(user, pass)}\r\n" else ""
        output.write("CONNECT $hp HTTP/1.1\r\nHost: $hp\r\n${auth}Proxy-Connection: keep-alive\r\n\r\n".toByteArray(Charsets.ISO_8859_1))
        output.flush()
        val raw = readHead(input) ?: throw UpstreamFailure("The proxy closed the connection.")
        when (val status = statusOf(parseHead(raw).first) ?: throw UpstreamFailure("The proxy gave an answer wisp could not read.")) {
            in 200..299 -> return
            407 -> throw UpstreamFailure(ProxyNet.NEEDS_LOGIN)
            else -> throw UpstreamFailure("The proxy refused the connection (HTTP $status).")
        }
    }

    /**
     * Which kind of proxy answers at host:port: SOCKS5 (it answers a SOCKS greeting with a first byte of 5) or HTTP (it answers a
     * CONNECT line with an HTTP status, even a 407 or 403). Null when neither does. A host that cannot be reached throws.
     */
    fun detect(host: String, port: Int, user: String, pass: String, timeoutMs: Int = 5_000): ProxyKind? {
        try {
            tcp(host, port, timeoutMs).use { s ->
                s.soTimeout = timeoutMs
                s.getOutputStream().apply { write(byteArrayOf(5, 1, 0)); flush() }
                if (s.getInputStream().read() == 5) return ProxyKind.Socks5
            }
        } catch (_: SocketTimeoutException) { // an HTTP proxy waiting for a request line says nothing to a SOCKS greeting
        } catch (_: IOException) { // it hung up on the greeting: try HTTP below, a refused connection fails there too
        }
        tcp(host, port, timeoutMs).use { s ->
            s.soTimeout = timeoutMs
            val hp = hostPort("example.com", 443)
            val auth = if (user.isNotEmpty()) "Proxy-Authorization: ${basicHeader(user, pass)}\r\n" else ""
            s.getOutputStream().apply { write("CONNECT $hp HTTP/1.1\r\nHost: $hp\r\n$auth\r\n".toByteArray(Charsets.ISO_8859_1)); flush() }
            val raw = try { readHead(s.getInputStream()) } catch (_: IOException) { null }
            if (raw != null && statusOf(runCatching { parseHead(raw).first }.getOrDefault("")) != null) return ProxyKind.Http
        }
        return null
    }

    private fun readFully(input: InputStream, buf: ByteArray) {
        var n = 0
        while (n < buf.size) {
            val r = input.read(buf, n, buf.size - n)
            if (r < 0) throw UpstreamFailure("The proxy closed the connection.")
            n += r
        }
    }

    /** ATYP and address bytes for a host name or literal. */
    fun socksAddress(host: String): ByteArray {
        val v4 = Regex("(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})\\.(\\d{1,3})").matchEntire(host)
        if (v4 != null && v4.groupValues.drop(1).all { it.toInt() <= 255 }) return byteArrayOf(1) + v4.groupValues.drop(1).map { it.toInt().toByte() }.toByteArray()
        if (host.contains(':')) { // a literal: getByName does no lookup for one
            val b = InetAddress.getByName(host).address
            return byteArrayOf(if (b.size == 4) 1 else 4) + b
        }
        val name = host.toByteArray(Charsets.UTF_8)
        if (name.isEmpty() || name.size > 255) throw UpstreamFailure("The host name is too long for SOCKS5.")
        return byteArrayOf(3, name.size.toByte()) + name // the proxy looks it up, not this phone
    }

    fun socks5(input: InputStream, output: OutputStream, host: String, port: Int, user: String, pass: String) {
        val login = user.isNotEmpty()
        val u = user.toByteArray(Charsets.UTF_8)
        val p = pass.toByteArray(Charsets.UTF_8)
        if (login && (u.size > 255 || p.size > 255)) throw UpstreamFailure("The login is too long for SOCKS5 (255 bytes).")
        output.write(if (login) byteArrayOf(5, 2, 0, 2) else byteArrayOf(5, 1, 0))
        output.flush()
        val choice = ByteArray(2).also { readFully(input, it) }
        if (choice[0].toInt() != 5) throw UpstreamFailure("That is not a SOCKS5 proxy.")
        when (choice[1].toInt() and 0xff) {
            0 -> {}
            2 -> {
                if (!login) throw UpstreamFailure("The SOCKS5 proxy wants a login.")
                output.write(byteArrayOf(1, u.size.toByte()) + u + byteArrayOf(p.size.toByte()) + p)
                output.flush()
                val ok = ByteArray(2).also { readFully(input, it) }
                if (ok[1].toInt() != 0) throw UpstreamFailure("The SOCKS5 proxy did not accept the login.")
            }
            0xff -> throw UpstreamFailure(if (login) "The SOCKS5 proxy accepts none of wisp's login methods." else "The SOCKS5 proxy wants a login.")
            else -> throw UpstreamFailure("The SOCKS5 proxy chose a method wisp does not support.")
        }
        output.write(byteArrayOf(5, 1, 0) + socksAddress(host) + byteArrayOf((port shr 8).toByte(), port.toByte()))
        output.flush()
        val head = ByteArray(4).also { readFully(input, it) }
        val rep = head[1].toInt() and 0xff
        if (head[0].toInt() != 5) throw UpstreamFailure("That is not a SOCKS5 proxy.")
        if (rep != 0) throw UpstreamFailure(
            when (rep) {
                2 -> "The SOCKS5 proxy's rules do not allow this connection."
                3 -> "The SOCKS5 proxy cannot reach that network."
                4 -> "The SOCKS5 proxy cannot reach that host."
                5 -> "The SOCKS5 proxy: the site refused the connection."
                else -> "The SOCKS5 proxy failed (code $rep)."
            },
        )
        val skip = when (head[3].toInt() and 0xff) {
            1 -> 4
            4 -> 16
            3 -> ByteArray(1).also { readFully(input, it) }.let { it[0].toInt() and 0xff }
            else -> throw UpstreamFailure("The SOCKS5 proxy sent an answer wisp could not read.")
        }
        readFully(input, ByteArray(skip + 2))
    }
}

private const val ANSWER_HEAD_MAX = 256 * 1024 // a site's cookies and rules can be long

/**
 * A tiny proxy on 127.0.0.1 (random port). Every connection must carry the per-run token as its proxy password; the user
 * name is the id of a profile's WebView data, which picks that profile's upstream proxy (or a direct connection). Not the
 * profile's name: WebView keeps using the login it was given, and a name can later belong to another profile. Nothing here
 * touches Android.
 */
class Forwarder(
    private val routeOf: (String) -> Route,
    private val report: (profile: String, text: String) -> Unit,
    val token: String = newToken(),
    /** Bytes that passed for `profile` to or from `host`: called for every chunk, from many threads. */
    private val count: (profile: String, host: String, bytes: Long) -> Unit = { _, _, _ -> },
    /** The addresses of a site for a profile that goes straight out. Through a proxy, the proxy looks it up. */
    private val lookup: (host: String) -> List<InetAddress> = { InetAddress.getAllByName(it).toList() },
    /** Why a connection straight out to `host` failed. */
    private val failed: (profile: String, host: String, text: String) -> Unit = { _, _, _ -> },
) {
    companion object {
        private const val SETUP_MS = 15_000
        fun newToken(): String = ByteArray(32).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    }

    @Volatile private var server: ServerSocket? = null
    @Volatile private var up = false
    private val pool = Executors.newCachedThreadPool { r -> Thread(r, "wisp-fwd").apply { isDaemon = true } }

    private val open = HashMap<String, MutableSet<Socket>>() // by login id; its own lock

    private fun keep(id: String, s: Socket) = synchronized(open) { open.getOrPut(id) { HashSet() }.add(s) }
    private fun forget(id: String, s: Socket) = synchronized(open) { open[id]?.let { it.remove(s); if (it.isEmpty()) open.remove(id) } }

    /**
     * Close every connection of `id`: call it when its route has changed. WebView keeps connections for minutes and would send
     * new pages down one that still goes the old way. The sockets close inside the lock, so none that is being set up slips by.
     */
    fun cut(id: String) = synchronized(open) { open.remove(id)?.forEach { runCatching { it.close() } } }

    val port: Int get() = server?.localPort ?: 0
    fun isUp(): Boolean = up && server?.isClosed == false

    /** Listen on the loopback only. Returns the port. */
    @Synchronized fun start(): Int {
        if (isUp()) return port
        val s = ServerSocket(0, 64, InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1)))
        server = s
        up = true
        Thread({ acceptLoop(s) }, "wisp-fwd-accept").apply { isDaemon = true; start() }
        return s.localPort
    }

    @Synchronized fun stop() { up = false; runCatching { server?.close() }; pool.shutdownNow() }

    private fun acceptLoop(s: ServerSocket) {
        try {
            while (true) {
                val c = s.accept()
                if (!c.inetAddress.isLoopbackAddress) { runCatching { c.close() }; continue }
                pool.execute { handle(c) }
            }
        } catch (_: IOException) {
        } finally {
            up = false
            runCatching { s.close() }
        }
    }

    private fun send(out: OutputStream, code: Int, reason: String, text: String, extra: String = "") {
        out.write(responseBytes(code, reason, text, extra)); out.flush()
    }

    private fun handle(client: Socket) {
        var upstream: Socket? = null
        var id: String? = null
        try {
            client.soTimeout = SETUP_MS
            client.tcpNoDelay = true
            val cin = client.getInputStream()
            val cout = client.getOutputStream()
            val head = parseHead(readHead(cin) ?: return)
            val profile = when (val g = gate(head.header("Proxy-Authorization"), token)) {
                Gate.AskLogin -> return send(cout, 407, "Proxy Authentication Required", "wisp: login needed", "Proxy-Authenticate: Basic realm=\"wisp\"\r\n").also { drain(client) }
                is Gate.Deny -> return send(cout, 403, "Forbidden", "wisp: refused").also { drain(client) }
                is Gate.Pass -> g.profile
            }
            id = profile
            keep(profile, client) // before the route is read: from here on, a change of route closes this connection
            val route = routeOf(profile)
            if (route is Route.Refuse) {
                if (route.loud) report(profile, route.why)
                send(cout, 403, "Forbidden", "wisp: refused"); drain(client); return
            }
            when (val req = classify(head)) {
                is Request.Bad -> { send(cout, 400, "Bad Request", "wisp: ${req.why}"); drain(client) }
                is Request.Tunnel -> {
                    upstream = dial(profile, route, req.host, req.port, cout) ?: return
                    keep(profile, upstream)
                    if (client.isClosed) return
                    cout.write("HTTP/1.1 200 Connection Established\r\n\r\n".toByteArray()); cout.flush()
                    client.soTimeout = 0
                    pipe(client, upstream, profile, req.host)
                }
                is Request.Plain -> {
                    val via = (route as? Route.Via)?.spec?.takeIf { it.kind == ProxyKind.Http }
                    upstream = if (via != null) tcpOrFail(profile, via.host, via.port, cout) else dial(profile, route, req.host, req.port, cout)
                    if (upstream == null) return
                    keep(profile, upstream)
                    if (client.isClosed) return // cut off while the proxy was being dialled: nothing is sent the old way
                    upstream.getOutputStream().apply { write(plainHead(req, via)); flush() }
                    client.soTimeout = 0
                    exchange(client, upstream, req, profile, via != null)
                }
            }
        } catch (_: IOException) {
        } catch (e: Throwable) {
            // nothing is logged: never a host, user or password
        } finally {
            runCatching { upstream?.close() }
            runCatching { client.close() }
            id?.let { i -> forget(i, client); upstream?.let { forget(i, it) } }
        }
    }

    private fun tcpOrFail(profile: String, host: String, port: Int, cout: OutputStream): Socket? =
        try { Upstream.tcp(host, port, SETUP_MS) } catch (e: IOException) { fail(profile, e, cout); null }

    /** A connection to host:port by the route, or null after answering 502 and telling the user why. */
    private fun dial(profile: String, route: Route, host: String, port: Int, cout: OutputStream): Socket? =
        try {
            when (route) {
                is Route.Via -> Upstream.open(route.spec, host, port, SETUP_MS)
                else -> direct(host, port)
            }
        } catch (e: IOException) { fail(profile, e, cout, if (route is Route.Via) null else host); null }

    /** Straight out. Each address of the site gets a try, for on many networks one kind of them (IPv4 or IPv6) leads nowhere. */
    private fun direct(host: String, port: Int): Socket {
        val at = lookup(host).take(4)
        var last: IOException = UnknownHostException(host)
        for (a in at) try { return Upstream.tcp(InetSocketAddress(a, port), SETUP_MS / at.size) } catch (e: IOException) { last = e }
        throw last
    }

    /** `site`: the site that a connection straight out was for, or null when it was the proxy that failed. */
    private fun fail(profile: String, e: IOException, cout: OutputStream, site: String? = null) {
        val viaProxy = site == null
        val text = when (e) {
            is UpstreamFailure, is DnsFailure -> e.message.orEmpty()
            is SocketTimeoutException -> "No answer within ${SETUP_MS / 1000} seconds."
            is UnknownHostException -> if (viaProxy) "Could not look up the proxy's host name." else "Could not look up the site."
            is ConnectException -> if (viaProxy) "The proxy refused the connection. Check its host and port." else "The site refused the connection."
            else -> "The connection failed."
        }
        if (site == null) report(profile, text) else failed(profile, site, text)
        runCatching { send(cout, 502, "Bad Gateway", "wisp: $text") }
    }

    /** After an early answer, read what the client still sends for a moment so closing does not reset the connection under the answer. */
    private fun drain(c: Socket) {
        runCatching {
            c.shutdownOutput(); c.soTimeout = 500
            val buf = ByteArray(4096); var total = 0
            while (total < 65536) { val n = c.getInputStream().read(buf); if (n < 0) break; total += n }
        }
    }

    private fun pipe(client: Socket, upstream: Socket, profile: String, host: String) {
        val t = Thread({ copy(client, upstream, profile, host) }, "wisp-fwd-up").apply { isDaemon = true; start() }
        copy(upstream, client, profile, host)
        t.join()
    }

    /**
     * One plain request and its answer. Only the request's own body goes up, and the answer says the connection ends with it:
     * what WebView sent next on this one would reach the site or the proxy with wisp's login in it. As in src/relay.rs.
     */
    private fun exchange(client: Socket, upstream: Socket, r: Request.Plain, profile: String, viaProxy: Boolean) {
        fun header(name: String) = r.headers.firstOrNull { it.first.equals(name, ignoreCase = true) }?.second
        val body = if (header("Transfer-Encoding") != null) Long.MAX_VALUE else header("Content-Length")?.toLongOrNull() ?: 0
        val up = Thread({ copy(client, upstream, profile, r.host, body) }, "wisp-fwd-up").apply { isDaemon = true; start() }
        val from = upstream.getInputStream().buffered()
        val to = client.getOutputStream()
        fun next() = readHead(from, ANSWER_HEAD_MAX)?.let { String(it, Charsets.ISO_8859_1) }
        fun passed(head: String) = head.split("\r\n").filter { line -> line.isNotEmpty() && listOf("connection", "proxy-connection", "keep-alive").none { line.startsWith("$it:", ignoreCase = true) } }
            .joinToString("") { "$it\r\n" }
        fun send(text: String) { val bytes = text.toByteArray(Charsets.ISO_8859_1); to.write(bytes); to.flush(); count(profile, r.host, bytes.size.toLong()) }
        var head = next() ?: return
        // "100 Continue" and "103 Early Hints" come before the answer. (101 is one: the connection is another thing from there.)
        while (statusOf(head.substringBefore("\r\n")).let { it != null && it in 100..199 && it != 101 }) { send(passed(head) + "\r\n"); head = next() ?: return }
        // An HTTP proxy's own 407: WebView would take it for wisp's and give the same login until it gives up, and the user
        // would not hear that the password is wrong.
        if (viaProxy && statusOf(head.substringBefore("\r\n")) == 407) return fail(profile, UpstreamFailure(ProxyNet.NEEDS_LOGIN), to)
        send(passed(head) + "Connection: close\r\n\r\n")
        val buf = ByteArray(16 * 1024)
        while (true) {
            val n = from.read(buf)
            if (n < 0) break
            to.write(buf, 0, n); to.flush()
            count(profile, r.host, n.toLong())
        }
        runCatching { client.shutdownOutput() }
        up.join(500) // what the client still sends is read, so closing does not reset the connection under the answer
    }

    /** Copy until `from` ends, passing on only the first `left` bytes; then tell `to` so. */
    private fun copy(from: Socket, to: Socket, profile: String, host: String, left: Long = Long.MAX_VALUE) {
        try {
            val buf = ByteArray(16 * 1024)
            val i = from.getInputStream()
            val o = to.getOutputStream()
            var rest = left
            while (true) {
                val n = i.read(buf)
                if (n < 0) break
                val pass = minOf(rest, n.toLong()).toInt()
                if (pass == 0) continue
                o.write(buf, 0, pass); o.flush()
                rest -= pass
                count(profile, host, pass.toLong())
            }
            runCatching { to.shutdownOutput() }
        } catch (_: IOException) {
            runCatching { from.close() }; runCatching { to.close() }
        }
    }
}
