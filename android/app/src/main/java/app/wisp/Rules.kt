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

/** Very many host names, as sorted 64-bit hashes: 92,000 of them take 0.7 MB instead of 10. */
class HostSet private constructor(private val sorted: LongArray) {
    val size: Int get() = sorted.size
    operator fun contains(host: String): Boolean = java.util.Arrays.binarySearch(sorted, hash(host)) >= 0

    companion object {
        /** One host per line; # starts a comment line. */
        fun read(from: java.io.InputStream): HostSet {
            var all = LongArray(100_000)
            var n = 0
            from.bufferedReader().useLines { lines ->
                for (l in lines) {
                    if (l.isEmpty() || l[0] == '#') continue
                    if (n == all.size) all = all.copyOf(n * 2)
                    all[n++] = hash(l)
                }
            }
            return HostSet(all.copyOf(n).apply { sort() })
        }

        private fun hash(s: String): Long { // FNV-1a
            var h = -0x340d631b7bdddcdbL
            for (c in s) h = (h xor c.code.toLong()) * 0x100000001b3L
            return h
        }
    }
}

/** The ad and tracker hosts. Any thread may ask. */
class Rules(hostsText: String) {
    /** `src/blocked_hosts.txt`, shared with desktop: these and all their subdomains, everywhere. */
    val hosts: List<String> = hostsText.lines().map { it.trim() }.filter { it.isNotEmpty() && !it.startsWith("#") }
    private val short = hosts.toHashSet()

    /** The big list (assets/adlist.txt, see scripts/update-adlist.sh), once it is read: exactly these hosts, and not on their own site. */
    @Volatile var more: HostSet? = null

    /** Whether `url`, asked for by the page at `page`, goes to a listed host. */
    fun blocked(url: String, page: String? = null): Boolean {
        val host = hostOf(url) ?: return false
        var part = host
        while (true) {
            if (part in short) return true
            val dot = part.indexOf('.')
            if (dot < 0) break
            part = part.substring(dot + 1)
        }
        if (more?.contains(host) != true) return false
        val at = page?.let(::hostOf) ?: return true
        return site(at) != site(host)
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

private val SECOND_LEVEL = setOf("co", "com", "net", "org", "gov", "edu", "ac", "go", "ne", "or", "gob", "gen", "firm", "ind")

/**
 * A host's site: its last two labels, or three under a country's co.uk, com.br and the like.
 * shortcut: a fixed set of those instead of the public suffix list; use that list if it matters.
 */
internal fun site(host: String): String {
    if (isLiteral(host)) return host
    val parts = host.split('.')
    val n = if (parts.size > 2 && parts.last().length == 2 && parts[parts.size - 2] in SECOND_LEVEL) 3 else 2
    return if (parts.size <= n) host else parts.takeLast(n).joinToString(".")
}
