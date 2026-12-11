package app.wisp

/** What a profile's upstream proxy speaks. wisp's own forwarder dials it, so both kinds can carry a login. */
enum class ProxyKind(val label: String) { None("none"), Http("http"), Socks5("socks5") }

private const val HOST_MAX = 253
const val LOGIN_MAX = 255

/**
 * One profile's upstream proxy. `pass` never reaches a log or a message: toString leaves it out.
 */
data class ProxySpec(
    val kind: ProxyKind = ProxyKind.None,
    val host: String = "",
    val port: Int = 0,
    val user: String = "",
    val pass: String = "",
) {
    override fun toString() = "ProxySpec(${kind.label} $host:$port, login ${if (user.isEmpty()) "no" else "yes"})"
}

/** What the dialog's fields make: a [ProxySpec], or the reason they cannot be saved. Exactly one is set. */
class ProxyForm(val spec: ProxySpec?, val problem: String?)

/**
 * A host name or an IP address: letters, digits, `.`, `-`, `_`, and `:` for an IPv6 literal (its brackets are dropped).
 * Anything else, such as spaces, control characters, `http://`, a path or `host:port`, gives null.
 */
fun proxyHost(raw: String): String? {
    var h = raw.trim()
    if (h.length >= 2 && h.startsWith("[") && h.endsWith("]")) h = h.substring(1, h.length - 1)
    if (h.isEmpty() || h.length > HOST_MAX) return null
    if (!h.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '.' || it == '-' || it == '_' || it == ':' }) return null
    if (h.startsWith(".") || h.contains("..")) return null
    if (h.contains(':')) { // an IPv6 literal: two colons or more, hex digits and dots only
        if (h.count { it == ':' } < 2) return null
        if (!h.all { it in '0'..'9' || it in 'a'..'f' || it in 'A'..'F' || it == ':' || it == '.' }) return null
    }
    return h
}

/** 1 to 65535, digits only. */
fun proxyPort(raw: String): Int? {
    val t = raw.trim()
    if (t.isEmpty() || t.length > 5 || !t.all { it in '0'..'9' }) return null
    return t.toInt().takeIf { it in 1..65535 }
}

/**
 * Check the dialog's fields. None is always fine and forgets the rest. A login is optional for both kinds.
 */
fun proxyForm(kind: ProxyKind, host: String, port: String, user: String, pass: String): ProxyForm {
    if (kind == ProxyKind.None) return ProxyForm(ProxySpec(), null)
    fun no(why: String) = ProxyForm(null, why)
    val h = proxyHost(host) ?: return no("Host: a name or address like proxy.example.com or 10.0.0.2, with no http://, path, port or spaces.")
    val p = proxyPort(port) ?: return no("Port: a number from 1 to 65535.")
    val u = user.trim()
    if (u.length > LOGIN_MAX || u.any { it.isISOControl() || it == ':' }) return no("User name: up to $LOGIN_MAX characters, with no colon.")
    if (pass.length > LOGIN_MAX || pass.any { it.isISOControl() }) return no("Password: up to $LOGIN_MAX characters, with no control characters.")
    if (u.isEmpty() && pass.isNotEmpty()) return no("A password needs a user name.")
    return ProxyForm(ProxySpec(kind, h, p, u, pass), null)
}

/** What a pasted proxy line says. `kind` is set only when the line names a scheme (socks5://, http://). */
class PastedProxy(val kind: ProxyKind?, val host: String, val port: String, val user: String, val pass: String)

/**
 * A proxy as people paste it: `host:port`, `user:pass@host:port`, `host:port:user:pass`, optionally behind `socks5://`,
 * `socks5h://`, `socks://`, `http://` or `https://`, an IPv6 host in brackets. Null when it is none of these.
 * Percent-escapes in a user name or password are not decoded.
 */
fun parsePastedProxy(raw: String): PastedProxy? {
    var t = raw.trim()
    if (t.isEmpty() || t.any { it.isWhitespace() || it.isISOControl() }) return null
    var kind: ProxyKind? = null
    if (t.contains("://")) {
        kind = when (t.substringBefore("://").lowercase()) {
            "socks5", "socks5h", "socks" -> ProxyKind.Socks5
            "http", "https" -> ProxyKind.Http
            else -> return null
        }
        t = t.substringAfter("://").trimEnd('/')
    }
    var user = ""
    var pass = ""
    var hasLogin = false
    if (t.contains('@')) {
        val cred = t.substringBeforeLast('@')
        t = t.substringAfterLast('@')
        user = cred.substringBefore(':')
        pass = cred.substringAfter(':', "")
        hasLogin = true
    }
    val host: String
    val rest: List<String>
    if (t.startsWith("[")) {
        val end = t.indexOf(']')
        if (end < 0) return null
        host = t.substring(0, end + 1)
        rest = t.substring(end + 1).removePrefix(":").split(':', limit = 3)
    } else {
        val parts = t.split(':', limit = 4)
        host = parts[0]
        rest = parts.drop(1)
    }
    val port = rest.getOrNull(0) ?: return null
    if (!hasLogin && rest.size == 3) { user = rest[1]; pass = rest[2] } else if (rest.size != 1) return null
    if (proxyHost(host) == null || proxyPort(port) == null) return null
    return PastedProxy(kind, proxyHost(host)!!, port.trim(), user, pass)
}

/** Why a spec cannot be used (for one read back from disk, or filled in from a saved password), or null. */
fun proxyProblem(spec: ProxySpec): String? = proxyForm(spec.kind, spec.host, spec.port.toString(), spec.user, spec.pass).problem

private fun hostForUrl(host: String) = if (host.contains(':')) "[$host]" else host

/** The one app-wide rule for `ProxyConfig.Builder.addProxyRule`: wisp's own loopback forwarder. No direct fallback. */
fun forwarderRule(port: Int): String = "http://127.0.0.1:$port"

/** The override is needed only when some profile has a proxy; otherwise pages go out as before. */
fun needsOverride(specs: Collection<ProxySpec>): Boolean = specs.any { it.kind != ProxyKind.None }

/** "socks5 proxy.example.com:1080" for the screen, or null for no proxy. */
fun proxyLabel(spec: ProxySpec): String? =
    if (spec.kind == ProxyKind.None) null else "${spec.kind.label} ${hostForUrl(spec.host)}:${spec.port}"

/** Whether `host` (what WebView passes to `onReceivedHttpAuthRequest`, with or without a port) is the forwarder at `port`. */
fun isForwarderHost(host: String?, port: Int): Boolean {
    val v = host?.trim()?.lowercase() ?: return false
    return v == "127.0.0.1" || v == "127.0.0.1:$port"
}

/** A page on the loopback could be impersonating the forwarder: it never gets the token. */
fun isLoopbackHost(host: String?): Boolean {
    val h = host?.trim()?.lowercase()?.removePrefix("[")?.substringBefore("]") ?: return false
    return h == "localhost" || h.startsWith("localhost:") || h.startsWith("127.") || h == "::1"
}

/** What to tell the user when a page fails with a proxy error. `answered`: WebView has answered the forwarder's login this run. */
fun proxyErrorAdvice(description: String?, answered: Boolean): String? {
    val d = description.orEmpty().uppercase()
    if (!(d.contains("PROXY") || d.contains("TUNNEL"))) return null
    return if (answered) "This page could not load through the profile's proxy. Check the proxy in the profile's Network settings."
    else "This page could not load through the proxy, and WebView never answered wisp's local login. Some Android WebViews do not do that for secure (HTTPS) pages. Update Android System WebView, or set this profile's proxy to None."
}

/** Reads the answer of the exit-address service: `"ip"`, `"country_code"` and the zone in `"timezone":{"id":...}`. */
fun parseExit(body: String): ProxyNet.Exit? {
    val ip = Regex("\"ip\"\\s*:\\s*\"([0-9a-fA-F.:]{3,45})\"").find(body)?.groupValues?.get(1) ?: return null
    val cc = Regex("\"country_code\"\\s*:\\s*\"([A-Z]{2})\"").find(body)?.groupValues?.get(1) ?: ""
    val zone = Regex("\"timezone\"\\s*:\\s*\\{[^}]*?\"id\"\\s*:\\s*\"([^\"]+)\"").find(body)?.groupValues?.get(1) ?: return null
    val lat = Regex("\"latitude\"\\s*:\\s*(-?[0-9.]+)").find(body)?.groupValues?.get(1)?.toDoubleOrNull()
    val lon = Regex("\"longitude\"\\s*:\\s*(-?[0-9.]+)").find(body)?.groupValues?.get(1)?.toDoubleOrNull()
    return if (validZone(zone)) ProxyNet.Exit(ip, cc, zone, lat, lon) else null
}
