package app.wisp

import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter

/** "1 cookie", "2 cookies". */
fun plural(n: Int, what: String) = "$n $what" + if (n == 1) "" else "s"

// Cookies as text: what WebView says about its own, what cookie files hold, and what WebView is told. No Android classes here.

/** `domain` has no leading dot; `hostOnly` cookies go to that host alone, others to its subdomains too. `expires` is in seconds, 0 for a session cookie. */
data class WebCookie(
    val name: String, val value: String, val domain: String, val hostOnly: Boolean, val path: String = "/",
    val expires: Long = 0, val secure: Boolean = false, val httpOnly: Boolean = false, val sameSite: String = "",
) {
    /** Never the value: it is a login. */
    override fun toString() = "WebCookie($name for $domain$path)"
    val key get() = Triple(name, domain, path)
}

private val HOST = Regex("(?=.{1,253}$)[a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?(\\.[a-z0-9_]([a-z0-9_-]{0,61}[a-z0-9_])?)*")
private val IP = Regex("[0-9.]+|.*:.*")
const val COOKIES_MAX = 5000

/** A cookie from someone else's file is checked before WebView sees it: no control characters, no `;` that would add attributes. */
fun validCookie(c: WebCookie): Boolean {
    fun clean(s: String) = s.none { it < ' ' || it == '\u007f' || it == ';' }
    return c.name.length + c.value.length in 1..4096 && clean(c.name) && '=' !in c.name && clean(c.value) && HOST.matches(c.domain) &&
        c.path.startsWith("/") && c.path.length <= 1024 && clean(c.path) && c.sameSite in listOf("", "lax", "strict", "none")
}

private fun sameSiteOf(s: String?) = when (s?.trim()?.lowercase()) { "lax" -> "lax"; "strict" -> "strict"; "none", "no_restriction" -> "none"; else -> "" }

// "Fri, 25 Dec 2026 01:36:09 GMT", with its month names built in. A pattern asks the phone's language data, and Android's Locale.ROOT
// says "M12" for December there, which WebView cannot read: the cookie lost its end date.
private val HTTP_DATE = DateTimeFormatter.RFC_1123_DATE_TIME.withZone(ZoneOffset.UTC)

private fun dateOf(s: String): Long? = runCatching { Instant.from(HTTP_DATE.parse(s.replace('-', ' ').trim())).epochSecond }.getOrNull()

/** One line of CookieManagerCompat.getCookieInfo (the form of a Set-Cookie header) for a page on `host`. */
fun parseSetCookie(line: String, host: String): WebCookie? {
    val parts = line.split(';')
    val eq = parts[0].indexOf('=')
    var c = WebCookie(if (eq < 0) "" else parts[0].substring(0, eq).trim(), parts[0].substring(eq + 1).trim(), host.lowercase(), true)
    for (p in parts.drop(1)) {
        val v = p.substringAfter('=', "").trim()
        when (p.substringBefore('=').trim().lowercase()) {
            "domain" -> if (v.isNotEmpty()) c = c.copy(domain = v.trimStart('.').lowercase(), hostOnly = false)
            "path" -> if (v.startsWith("/")) c = c.copy(path = v)
            "expires" -> dateOf(v)?.let { c = c.copy(expires = it) }
            "secure" -> c = c.copy(secure = true)
            "httponly" -> c = c.copy(httpOnly = true)
            "samesite" -> c = c.copy(sameSite = sameSiteOf(v))
        }
    }
    return c.takeIf { validCookie(it) }
}

/** The address WebView sets this cookie for. */
fun cookieUrl(c: WebCookie) = (if (c.secure) "https://" else "http://") + c.domain + c.path

/** The Set-Cookie line for it. A session cookie stays one. */
fun cookieLine(c: WebCookie): String = buildString {
    append(c.name).append('=').append(c.value)
    if (!c.hostOnly) append("; Domain=").append(c.domain)
    append("; Path=").append(c.path)
    if (c.expires > 0) append("; Expires=").append(HTTP_DATE.format(Instant.ofEpochSecond(c.expires.coerceAtMost(253402300799L))))
    if (c.secure) append("; Secure")
    if (c.httpOnly) append("; HttpOnly")
    if (c.sameSite.isNotEmpty()) append("; SameSite=").append(c.sameSite.replaceFirstChar { it.uppercase() })
}

/**
 * Cookies the user pasted: JSON from a cookie extension (Cookie-Editor, EditThisCookie, a Playwright storage state), a Netscape
 * cookies.txt, or a plain `a=1; b=2` line, which belongs to `site` ("https://www.example.com"). Such a line does not say more, so
 * its cookies go to the whole site, with and without www, and to a http:// site as they are. Expired and broken ones are left out.
 */
fun parseCookieText(text: String, site: String?, now: Long): List<WebCookie> {
    val host = site?.let(::hostOf)?.lowercase()
    val t = text.trim()
    val got = when {
        t.isEmpty() -> emptyList()
        t[0] == '[' || t[0] == '{' -> fromJson(t)
        t.lineSequence().any { it.count { c -> c == '\t' } >= 6 } -> t.lineSequence().mapNotNull(::fromNetscape).toList()
        host != null && '=' in t -> t.removePrefix("Cookie:").split(';', '\n').mapNotNull { p ->
            val i = p.indexOf('=').takeIf { it > 0 } ?: return@mapNotNull null
            val name = p.substring(0, i).trim()
            val alone = name.startsWith("__Host-") || IP.matches(host) // the browser takes these for one host only
            val whole = host.removePrefix("www.").takeIf { '.' in it && !alone } ?: host
            WebCookie(name, p.substring(i + 1).trim(), whole, alone, secure = !site.startsWith("http://", true) || name.startsWith("__"))
        }
        else -> emptyList()
    }
    return got.filter { validCookie(it) && (it.expires == 0L || it.expires > now) }.distinctBy { it.key }.take(COOKIES_MAX)
}

private fun fromNetscape(line: String): WebCookie? {
    val only = line.startsWith("#HttpOnly_")
    if (line.startsWith("#") && !only) return null
    val f = line.removePrefix("#HttpOnly_").trimEnd('\r').split('\t')
    if (f.size < 7) return null
    return WebCookie(f[5], f[6], f[0].trimStart('.').lowercase(), !f[1].equals("TRUE", true), f[2], f[4].toDoubleOrNull()?.toLong()?.coerceAtLeast(0) ?: 0, f[3].equals("TRUE", true), only)
}

private fun fromJson(t: String): List<WebCookie> {
    val root = runCatching { Json.read(t) }.getOrNull()
    val list = (root as? List<*>) ?: ((root as? Map<*, *>)?.get("cookies") as? List<*>) ?: return emptyList()
    return list.mapNotNull { e ->
        val m = e as? Map<*, *> ?: return@mapNotNull null
        val raw = (m["domain"] as? String)?.lowercase() ?: return@mapNotNull null
        val until = (m["expirationDate"] ?: m["expires"]) as? Double
        WebCookie(
            m["name"] as? String ?: return@mapNotNull null, m["value"] as? String ?: "", raw.trimStart('.'),
            m["hostOnly"] as? Boolean ?: !raw.startsWith("."), m["path"] as? String ?: "/",
            if (m["session"] == true || until == null || until <= 0) 0 else until.toLong(), m["secure"] == true, m["httpOnly"] == true, sameSiteOf(m["sameSite"] as? String),
        )
    }
}

/** The addresses to ask WebView about so that every cookie of these pages shows up: each page, its host's root, and each parent domain. */
fun cookieQueries(pages: Collection<String>): List<String> {
    val out = LinkedHashSet<String>()
    for (p in pages) {
        val host = hostOf(p)?.lowercase()?.takeIf { HOST.matches(it) } ?: continue
        val scheme = if (p.startsWith("http://")) "http" else "https"
        val path = p.substringAfter("://").substringBefore('?').substringBefore('#').let { "/" + it.substringAfter('/', "") }
        out.add("$scheme://$host$path")
        var h = host
        while ('.' in h && !Regex("[0-9.]+").matches(h)) { out.add("$scheme://$h/"); h = h.substringAfter('.') }
        out.add("$scheme://$host/")
    }
    return out.toList()
}
