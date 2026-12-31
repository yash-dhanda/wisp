package app.wisp

import java.security.MessageDigest

/**
 * The JSON inside a record: a shared profile ("WSP1", see Share.kt) plus `ads_on`. `base` is the record as the server last had
 * it: keys and flags this version does not know are written back unchanged, so Android never erases what another platform knows.
 */
object AccountRecord {
    /** The record of what belongs to no profile: bookmarks, home page, search. */
    const val SHARED_ID = "00000000000000000000000000000001"
    private val KNOWN = setOf("wisp", "name", "from", "flags", "seed", "proxy", "history", "cookies", "storage", "ads_on") + SharedProfile.FILES
    private val FLAGS = setOf(Profiles.PINNED, Profiles.LITE, "lock")

    private fun map(text: String?): Map<*, *> = text?.let { runCatching { Json.read(it) as? Map<*, *> }.getOrNull() } ?: emptyMap<Any, Any>()

    /** A setting Android would refuse to apply. It is not the user who removed it, so it stays. */
    private fun usable(key: String, v: String) = when (key) {
        "last_url" -> v.startsWith("http")
        "zoom" -> v.toIntOrNull()?.let { it in 50..300 } == true
        "ua" -> v in UserAgents.keys
        "lang" -> validLang(v)
        "tz" -> validTz(v)
        "tz_auto" -> validZone(v)
        "rtc" -> v == "off"
        "geo" -> validGeo(v)
        else -> true
    }

    fun write(p: SharedProfile, adsOn: Set<String>, base: String?): String {
        val old = map(base)
        val now = LinkedHashMap<Any?, Any?>(map(p.toJson()))
        for ((k, v) in old) if (k !in KNOWN) now[k] = v
        for (k in SharedProfile.FILES) {
            val was = old[k] as? String ?: continue
            if (k !in now && !usable(k, was)) now[k] = was
        }
        val strange = (old["flags"] as? String).orEmpty().split(' ').filter { it.isNotEmpty() && it !in FLAGS }
        now["flags"] = ((now["flags"] as? String).orEmpty().split(' ').filter { it.isNotEmpty() } + strange).joinToString(" ")
        // A proxy this phone could not read left the profile locked and without one.
        if (p.proxy.kind == ProxyKind.None && p.locked) old["proxy"]?.let { now["proxy"] = it }
        if (adsOn.isNotEmpty()) now["ads_on"] = adsOn.sorted().joinToString("\n")
        now["cookies"] = (now["cookies"] as? List<*>).orEmpty().sortedBy { Json.write(it).toString() }
        now["storage"] = (now["storage"] as? List<*>).orEmpty().map { s ->
            val (origin, rows) = s as List<*>
            listOf(origin, (rows as List<*>).sortedBy { Json.write(it).toString() })
        }.sortedBy { it[0] as String }
        return Json.write(now).toString()
    }

    fun adsOn(text: String): Set<String> = (map(text)["ads_on"] as? String).orEmpty().split('\n').filter { it.isNotBlank() }.toSet()

    /** `theirs`, with what was added here or removed here since `base`, the last backup. */
    fun mergeBookmarks(base: List<Bookmark>, mine: List<Bookmark>, theirs: List<Bookmark>): List<Bookmark> {
        val removed = base.map { it.url }.toSet() - mine.map { it.url }.toSet()
        val added = mine.filter { m -> base.none { it.url == m.url } && theirs.none { it.url == m.url } }
        return theirs.filter { it.url !in removed } + added
    }

    fun writeShared(bookmarks: List<Bookmark>, home: String?, search: String, base: String?): String {
        val now = LinkedHashMap<Any?, Any?>(map(base))
        now["wisp"] = "1"
        now["bookmarks"] = bookmarks.map { listOf(it.url, it.title) }
        if (home == null) now.remove("home") else now["home"] = home
        now["search"] = search
        return Json.write(now).toString()
    }

    class Shared(val bookmarks: List<Bookmark>, val home: String?, val search: String?)

    fun readShared(text: String): Shared {
        val m = map(text)
        val pages = (m["bookmarks"] as? List<*>).orEmpty().mapNotNull { r ->
            val f = r as? List<*> ?: return@mapNotNull null
            val url = (f.getOrNull(0) as? String)?.takeIf { it.startsWith("http") } ?: return@mapNotNull null
            Bookmark(url, f.getOrNull(1) as? String ?: "")
        }
        return Shared(pages, m["home"] as? String, m["search"] as? String)
    }

    /** The sites to ask for their storage. */
    fun origins(record: Collection<String>, cookied: List<String>, other: List<String>): List<String> = (record + cookied + other).distinct().take(MAX_ORIGINS)

    /** What goes in the record: what was read, and what the record already had where it could not be read. */
    fun storage(old: Map<String, Map<String, String>>, read: Map<String, Map<String, String>>, asked: Collection<String>, silent: Collection<String>): Map<String, Map<String, String>> =
        read + old.filterKeys { it in silent || it !in asked }

    const val MAX_ORIGINS = 200

    fun hash(text: String): String = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
}
