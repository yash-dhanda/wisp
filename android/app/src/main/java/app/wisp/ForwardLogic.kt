package app.wisp

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.Base64

// Pure parsing and routing for the loopback forwarder. No Android classes, so it is unit-tested on the JVM.

private const val HEAD_MAX = 16 * 1024

/** A request or response head: the first line and the header lines, in order. */
class Head(val first: String, val headers: List<Pair<String, String>>) {
    fun header(name: String): String? = headers.firstOrNull { it.first.equals(name, ignoreCase = true) }?.second
}

/** Bytes up to and including the blank line, read one at a time so nothing after the head is consumed. Null on EOF before any byte. */
fun readHead(input: InputStream, max: Int = HEAD_MAX): ByteArray? {
    val buf = ByteArrayOutputStream()
    var state = 0 // progress through \r\n\r\n
    while (true) {
        val b = input.read()
        if (b < 0) {
            if (buf.size() == 0) return null
            throw IOException("connection closed inside a header")
        }
        buf.write(b)
        if (buf.size() > max) throw IOException("header too large")
        state = when {
            b == '\r'.code && (state == 0 || state == 2) -> state + 1
            b == '\n'.code && (state == 1 || state == 3) -> state + 1
            b == '\r'.code -> 1
            else -> 0
        }
        if (state == 4) return buf.toByteArray()
    }
}

fun parseHead(raw: ByteArray): Head {
    val lines = String(raw, Charsets.ISO_8859_1).split("\r\n").dropLastWhile { it.isEmpty() }
    if (lines.isEmpty() || lines[0].isEmpty()) throw IOException("empty request")
    val headers = lines.drop(1).map {
        val i = it.indexOf(':')
        if (i <= 0) throw IOException("bad header line")
        it.substring(0, i).trim() to it.substring(i + 1).trim()
    }
    return Head(lines[0], headers)
}

/** The status code of "HTTP/1.1 200 OK", or null. */
fun statusOf(first: String): Int? {
    if (!first.startsWith("HTTP/")) return null
    return first.split(' ', limit = 3).getOrNull(1)?.toIntOrNull()?.takeIf { it in 100..599 }
}

/** "host", "host:port", "[v6]" or "[v6]:port" to a checked host and port. `defaultPort` null means the port is required. */
fun splitHostPort(auth: String, defaultPort: Int?): Pair<String, Int>? {
    val host: String
    val portText: String?
    if (auth.startsWith("[")) {
        val end = auth.indexOf(']')
        if (end < 0) return null
        host = auth.substring(0, end + 1)
        val rest = auth.substring(end + 1)
        portText = when {
            rest.isEmpty() -> null
            rest.startsWith(":") -> rest.substring(1)
            else -> return null
        }
    } else {
        val c = auth.indexOf(':')
        if (c < 0) { host = auth; portText = null }
        else {
            if (auth.indexOf(':', c + 1) >= 0) return null
            host = auth.substring(0, c); portText = auth.substring(c + 1)
        }
    }
    val h = proxyHost(host) ?: return null
    val p = if (portText == null) (defaultPort ?: return null) else (proxyPort(portText) ?: return null)
    return h to p
}

/** "host:port" for a CONNECT line, brackets around an IPv6 literal. */
fun hostPort(host: String, port: Int) = (if (host.contains(':')) "[$host]" else host) + ":$port"

sealed interface Request {
    class Tunnel(val host: String, val port: Int) : Request
    class Plain(val host: String, val port: Int, val method: String, val path: String, val headers: List<Pair<String, String>>) : Request
    class Bad(val why: String) : Request
}

/** CONNECT host:port, or an absolute http:// request. Anything else (origin-form, https://, userinfo) is Bad. */
fun classify(h: Head): Request {
    val parts = h.first.split(' ')
    if (parts.size != 3 || !parts[2].startsWith("HTTP/1.")) return Request.Bad("not an HTTP proxy request")
    val (method, target) = parts
    if (method.equals("CONNECT", ignoreCase = true)) {
        val hp = splitHostPort(target, null) ?: return Request.Bad("bad CONNECT target")
        return Request.Tunnel(hp.first, hp.second)
    }
    if (method.isEmpty() || !method.all { it in 'A'..'Z' }) return Request.Bad("bad method")
    if (!target.regionMatches(0, "http://", 0, 7, ignoreCase = true)) return Request.Bad("not an absolute http:// address")
    val rest = target.substring(7)
    val slash = rest.indexOfFirst { it == '/' || it == '?' }
    val auth = if (slash < 0) rest else rest.substring(0, slash)
    if (auth.contains('@')) return Request.Bad("address with a login")
    val path = when {
        slash < 0 -> "/"
        rest[slash] == '?' -> "/" + rest.substring(slash)
        else -> rest.substring(slash)
    }
    if (path.any { it.code <= 0x20 || it.code == 0x7f }) return Request.Bad("bad path")
    val hp = splitHostPort(auth, 80) ?: return Request.Bad("bad host")
    return Request.Plain(hp.first, hp.second, method, path, h.headers)
}

private val DROP = setOf("proxy-authorization", "proxy-connection", "connection", "keep-alive", "te", "upgrade", "proxy-authenticate")

/**
 * The head to send on for a plain request. Our own login (and hop-by-hop headers) are removed; Connection: close makes the
 * exchange one request long. Through an HTTP proxy the address stays absolute and the profile's login is added.
 */
fun plainHead(r: Request.Plain, viaHttp: ProxySpec?): ByteArray {
    val sb = StringBuilder()
    val target = if (viaHttp != null) "http://" + hostPort(r.host, r.port).let { if (r.port == 80) it.removeSuffix(":80") else it } + r.path else r.path
    sb.append(r.method).append(' ').append(target).append(" HTTP/1.1\r\n")
    if (r.headers.none { it.first.equals("host", ignoreCase = true) }) sb.append("Host: ").append(hostPort(r.host, r.port).removeSuffix(":80")).append("\r\n")
    for ((k, v) in r.headers) if (k.lowercase() !in DROP) sb.append(k).append(": ").append(v).append("\r\n")
    if (viaHttp != null && viaHttp.user.isNotEmpty()) sb.append("Proxy-Authorization: ").append(basicHeader(viaHttp.user, viaHttp.pass)).append("\r\n")
    sb.append("Connection: close\r\n\r\n")
    return sb.toString().toByteArray(Charsets.ISO_8859_1)
}

fun basicHeader(user: String, pass: String) = "Basic " + Base64.getEncoder().encodeToString("$user:$pass".toByteArray(Charsets.UTF_8))

/** The id and secret in a `Basic` header value, or null. */
fun parseBasic(value: String?): Pair<String, String>? {
    val v = value?.trim() ?: return null
    if (!v.startsWith("Basic ", ignoreCase = true)) return null
    val text = runCatching { String(Base64.getDecoder().decode(v.substring(6).trim()), Charsets.UTF_8) }.getOrNull() ?: return null
    val i = text.indexOf(':')
    return if (i < 0) null else text.substring(0, i) to text.substring(i + 1)
}

fun tokenMatches(given: String, expected: String): Boolean =
    expected.isNotEmpty() && MessageDigest.isEqual(given.toByteArray(Charsets.UTF_8), expected.toByteArray(Charsets.UTF_8))

sealed interface Gate {
    /** No usable login yet: answer 407 so WebView asks the app for one. */
    object AskLogin : Gate
    class Deny(val why: String) : Gate
    class Pass(val profile: String) : Gate
}

/** The first check of every connection. Without the right per-run token nothing is forwarded. */
fun gate(proxyAuthorization: String?, token: String): Gate {
    val login = parseBasic(proxyAuthorization) ?: return Gate.AskLogin
    if (!tokenMatches(login.second, token)) return Gate.Deny("wrong token")
    if (!validName(login.first)) return Gate.Deny("bad profile id")
    return Gate.Pass(login.first)
}

sealed interface Route {
    object Direct : Route
    class Via(val spec: ProxySpec) : Route
    /** Never sent direct. `loud`: worth telling the user (their settings are broken), not a stray caller. */
    class Refuse(val why: String, val loud: Boolean) : Route
}

/** Where a profile's connections go. An unknown profile or unusable settings are refused, never sent direct. */
/**
 * `locked`: the profile was given a proxy and the user has not set it back to None. Such a profile never goes direct, even when
 * its proxy settings can no longer be read: only choosing None in its Network settings takes the lock away.
 */
fun chooseRoute(profileExists: Boolean, spec: ProxySpec?, locked: Boolean = false): Route = when {
    !profileExists -> Route.Refuse("unknown profile", false)
    (spec == null || spec.kind == ProxyKind.None) && locked -> Route.Refuse(LOCK_LOST, true)
    spec == null || spec.kind == ProxyKind.None -> Route.Direct
    proxyProblem(spec) != null -> Route.Refuse("The saved proxy settings are not valid, so this profile loads nothing. Open its Network settings.", true)
    else -> Route.Via(spec)
}

fun responseBytes(code: Int, reason: String, text: String, extra: String = ""): ByteArray {
    val body = text.toByteArray(Charsets.UTF_8)
    val head = "HTTP/1.1 $code $reason\r\n$extra" + "Content-Type: text/plain; charset=utf-8\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
    return head.toByteArray(Charsets.ISO_8859_1) + body
}

const val LOCK_LOST = "This profile has a proxy, but its settings could not be read, so it loads nothing. Set the proxy again, or choose None in its Network settings to let it go direct."

/** The file in a profile's folder that says it has a proxy. Only choosing None in the profile's settings removes it. */
const val PROXY_LOCK = "proxy_lock"
