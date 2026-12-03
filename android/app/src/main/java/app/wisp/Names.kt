package app.wisp

import java.net.URLEncoder

const val HOME = "https://duckduckgo.com"
const val GOOGLE = "https://www.google.com"

/** Profile names double as folder names, so this is also the path guard. Same rule as desktop. */
fun validName(s: String): Boolean =
    s.length in 1..64 && s.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' || it == '_' }

/** "work" W, "side-project" SP, "shop-01" S1: the desktop sidebar's rule, so a profile looks the same everywhere. */
fun initials(n: String): String {
    val parts = n.split('-', '_').filter { it.isNotEmpty() }
    val a = parts.getOrNull(0) ?: return n.take(1).uppercase()
    val b = parts.getOrNull(1)
    val second = when {
        b == null -> ""
        b.all { it.isDigit() } -> b.trimStart('0').ifEmpty { "0" }.takeLast(2)
        else -> b.take(1)
    }
    return (a.take(1) + second).uppercase()
}

/** Every colour holds white text at 4.5:1 or better. Same list and hash (FNV-1a) as the desktop sidebar. */
private val AVATAR_COLOURS = longArrayOf(
    0xFF0F6CBD, 0xFF6B4CBA, 0xFFA43B8F, 0xFFC0392B, 0xFF9A5700,
    0xFF0B7A58, 0xFF00749E, 0xFF5B6B00, 0xFF8A4B2D, 0xFF4558D6,
)

fun avatarColour(n: String): Long {
    var h = 0x811C9DC5.toInt()
    for (c in n) h = (h xor c.code) * 16777619
    return AVATAR_COLOURS[(h.toUInt() % AVATAR_COLOURS.size.toUInt()).toInt()]
}

/** What the address box sends to the page: a URL as typed, a host made into https, or a search. */
fun addressOf(input: String, google: Boolean = false): String? {
    val v = input.trim()
    if (v.isEmpty()) return null
    if (v.contains("://") || v.startsWith("about:")) return v
    val localhost = v.startsWith("localhost")
    if (v.any { it.isWhitespace() } || !(v.contains('.') || localhost)) {
        return (if (google) "$GOOGLE/search?q=" else "$HOME/?q=") + URLEncoder.encode(v, "UTF-8").replace("+", "%20")
    }
    return (if (localhost) "http://" else "https://") + v
}
