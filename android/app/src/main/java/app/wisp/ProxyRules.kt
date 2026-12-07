package app.wisp

/** What the proxy speaks. Android's WebView takes HTTP and SOCKS5 here; it has no login for SOCKS5. */
enum class ProxyKind(val label: String) { None("none"), Http("http"), Socks5("socks5") }

private const val HOST_MAX = 253
const val LOGIN_MAX = 255

/**
 * The one proxy every profile's pages use: WebView has a single proxy setting for the whole app, not one per profile.
 * `pass` never reaches a log or a message: toString leaves it out.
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
 * Check the dialog's fields. None is always fine and forgets the rest. A user name goes with an HTTP proxy only:
 * Android has no way to send a login to a SOCKS5 one, so that is refused rather than saved and ignored.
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
    if (kind == ProxyKind.Socks5 && (u.isNotEmpty() || pass.isNotEmpty())) {
        return no("Android cannot send a login to a SOCKS5 proxy. Clear the user name and password, or use an HTTP proxy.")
    }
    return ProxyForm(ProxySpec(kind, h, p, u, pass), null)
}

/** Why a spec cannot be used (for one read back from disk, or filled in from a saved password), or null. */
fun proxyProblem(spec: ProxySpec): String? = proxyForm(spec.kind, spec.host, spec.port.toString(), spec.user, spec.pass).problem

private fun hostForUrl(host: String) = if (host.contains(':')) "[$host]" else host

/** The rule for `ProxyConfig.Builder.addProxyRule`, or null for no proxy. Only this rule is added: no fallback to a direct connection. */
fun proxyRule(spec: ProxySpec): String? {
    val scheme = when (spec.kind) {
        ProxyKind.None -> return null
        ProxyKind.Http -> "http"
        ProxyKind.Socks5 -> "socks5"
    }
    return "$scheme://${hostForUrl(spec.host)}:${spec.port}"
}

/** "socks5 proxy.example.com:1080" for the screen, or null for no proxy. */
fun proxyLabel(spec: ProxySpec): String? =
    if (spec.kind == ProxyKind.None) null else "${spec.kind.label} ${hostForUrl(spec.host)}:${spec.port}"

/**
 * Whether a login request from `authHost` (the `host` WebView passes to `onReceivedHttpAuthRequest`, with or without a
 * port) is the HTTP proxy's own. Only then may the stored proxy login be sent: never to a site.
 */
fun sameProxyHost(authHost: String?, spec: ProxySpec): Boolean {
    if (authHost == null || spec.kind != ProxyKind.Http || spec.host.isEmpty()) return false
    val v = authHost.trim().lowercase()
    val host: String
    val port: Int?
    if (v.startsWith("[")) {
        val end = v.indexOf(']')
        if (end < 0) return false
        host = v.substring(1, end)
        port = v.substring(end + 1).removePrefix(":").toIntOrNull()
    } else if (v.count { it == ':' } == 1) {
        host = v.substringBefore(':')
        port = v.substringAfter(':').toIntOrNull()
    } else {
        host = v
        port = null
    }
    return host.trimEnd('.') == spec.host.lowercase().trimEnd('.') && (port == null || port == spec.port)
}
