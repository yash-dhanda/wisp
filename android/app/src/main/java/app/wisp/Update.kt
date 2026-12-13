package app.wisp

const val RELEASES_URL = "https://browser.yashnas.xyz/releases.json"
const val DOWNLOADS_URL = "https://browser.yashnas.xyz/downloads/"

/** The newest Android build the download site lists. */
data class Release(val version: String, val file: String, val sha256: String)

/** "0.1.10" as [0, 1, 10], or null when it is not dotted numbers. */
fun versionParts(v: String): List<Int>? {
    val t = v.trim().removePrefix("v")
    if (!Regex("[0-9]{1,6}(\\.[0-9]{1,6}){0,5}").matches(t)) return null
    return t.split('.').map { it.toInt() }
}

/** Whether `remote` is a newer version than `local`, comparing each number (so 0.1.10 is newer than 0.1.9). False when either is unreadable. */
fun isNewer(remote: String, local: String): Boolean {
    val a = versionParts(remote) ?: return false
    val b = versionParts(local) ?: return false
    for (i in 0 until maxOf(a.size, b.size)) {
        val x = a.getOrElse(i) { 0 }
        val y = b.getOrElse(i) { 0 }
        if (x != y) return x > y
    }
    return false
}

/**
 * The "android" entry of releases.json, or null when it is missing or odd: the version must be dotted numbers, the file a plain
 * name ending in .apk (it becomes part of an address, so no slashes), the hash 64 hex digits.
 */
fun parseRelease(json: String): Release? {
    val body = Regex("\"android\"\\s*:\\s*\\{([^{}]*)\\}").find(json)?.groupValues?.get(1) ?: return null
    fun field(k: String) = Regex("\"$k\"\\s*:\\s*\"([^\"\\\\]*)\"").find(body)?.groupValues?.get(1)?.trim()
    val version = field("version")?.takeIf { versionParts(it) != null } ?: return null
    val file = field("file")?.takeIf { Regex("[A-Za-z0-9][A-Za-z0-9._-]{0,80}\\.apk").matches(it) } ?: return null
    val sha = field("sha256")?.lowercase()?.takeIf { Regex("[0-9a-f]{64}").matches(it) } ?: return null
    return Release(version.removePrefix("v"), file, sha)
}
