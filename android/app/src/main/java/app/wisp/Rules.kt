package app.wisp

/** The host of a URL with a `scheme://` part, lowercased, without port, user or trailing dot. */
fun hostOf(url: String): String? {
    val i = url.indexOf("://")
    if (i < 0) return null
    val authority = url.substring(i + 3).split('/', '?', '#').first()
    val hostPort = authority.substringAfterLast('@')
    val host = if (hostPort.startsWith('[')) hostPort.drop(1).substringBefore(']') else hostPort.substringBefore(':')
    return host.trimEnd('.').lowercase()
}

/** The ad and tracker host list (`src/blocked_hosts.txt`, shared with desktop). Immutable, so any thread may ask. */
class Rules(hostsText: String) {
    val hosts: List<String> = hostsText.lines().map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("#") }

    /** Whether `url` goes to a listed host or one of its subdomains. */
    fun blocked(url: String): Boolean {
        val host = hostOf(url) ?: return false
        return hosts.any { host == it || (host.endsWith(it) && host[host.length - it.length - 1] == '.') }
    }
}

enum class Kind { Heavy, Script, Other }

private val HEAVY = setOf("png", "jpg", "jpeg", "gif", "webp", "avif", "svg", "ico", "bmp",
    "mp4", "webm", "m4v", "mov", "mp3", "m4a", "ogg", "opus", "wav", "woff", "woff2", "ttf", "otf")

/**
 * WebView does not say what a request is for, so lite mode guesses from the Accept header and the
 * file extension. shortcut: streamed video without an extension (YouTube's videoplayback) reads as
 * Other and is not blocked; upgrade if lite mode must stop such streams.
 */
fun kindOf(url: String, accept: String?): Kind {
    if (accept != null && (accept.startsWith("image/") || accept.startsWith("video/") || accept.startsWith("audio/") || accept.startsWith("font/"))) return Kind.Heavy
    val path = url.substringBefore('#').substringBefore('?').substringAfterLast('/')
    val ext = path.substringAfterLast('.', "").lowercase()
    return when {
        ext in HEAVY -> Kind.Heavy
        ext == "js" || ext == "mjs" -> Kind.Script
        else -> Kind.Other
    }
}

/** Lite mode's rule, as on desktop: heavy resources always, scripts only from another site. */
fun liteBlocks(kind: Kind, url: String, page: String): Boolean = when (kind) {
    Kind.Heavy -> true
    Kind.Other -> false
    Kind.Script -> {
        val a = hostOf(url)
        val b = hostOf(page)
        a != null && b != null && site(a) != site(b)
    }
}

/** A host's site: its last two labels. shortcut: wrong for two-part suffixes like co.uk; use the public suffix list if that matters. */
internal fun site(host: String): String {
    val parts = host.split('.')
    return if (parts.size <= 2) host else parts.takeLast(2).joinToString(".")
}
