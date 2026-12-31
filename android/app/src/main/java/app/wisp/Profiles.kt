package app.wisp

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.SecureRandom

/** A page by address and title: a bookmark (one list for every profile) or a line of one profile's history. */
data class Bookmark(val url: String, val title: String)

/** What is in `f`, null when there is none. Throws when there is one that cannot be read, which is never a reason to make a new one. */
internal fun readKept(f: File): String? = if (f.exists()) f.readText() else null

/** The profiles on disk: one folder each under [root], named by the profile. Same layout as desktop. */
class Profiles(val root: File) {
    companion object {
        const val PINNED = "pinned"
        const val LITE = "lite"
    }

    init { root.mkdirs() }

    private fun dir(name: String): File {
        require(validName(name)) { "Names use letters, digits, - and _ only." }
        return File(root, name)
    }

    /** A file in a profile's folder. `f` must be a fixed name from the code, never from a user or a file. */
    internal fun fileOf(name: String, f: String) = File(dir(name), f)

    /** Flag and setting names become file names, so they get the same guard as profile names. */
    private fun safeKey(key: String): String {
        require(Regex("[A-Za-z0-9_]{1,32}").matches(key)) { "Flag and setting names use letters, digits and _ only (1-32)." }
        return key
    }

    fun names(): List<String> =
        root.listFiles()?.filter { it.isDirectory && validName(it.name) }?.map { it.name }?.sorted() ?: emptyList()

    fun exists(name: String) = validName(name) && File(root, name).isDirectory

    fun create(name: String) { dir(name).mkdirs() }

    /** A new profile that is there only once its lock is: at no moment could it open without one. */
    fun createLocked(name: String, lock: String) {
        if (exists(name)) return setFlag(name, lock, true)
        val to = dir(name)
        val hidden = File(root, ".new-" + ByteArray(8).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) })
        check(hidden.mkdirs() && File(hidden, safeKey(lock)).createNewFile() && hidden.renameTo(to)) { "Could not make $name." }
    }

    fun rename(old: String, new: String): Boolean {
        if (!validName(old) || !validName(new) || exists(new) || !exists(old)) return false
        return dir(old).renameTo(dir(new))
    }

    fun delete(name: String) { dir(name).deleteRecursively() }

    /**
     * The name of this profile's WebView data (an androidx.webkit profile): random, made once and
     * kept in the folder, so a rename keeps the logins.
     */
    fun existingEngineId(name: String): String? =
        File(dir(name), "engine_id").takeIf { it.isFile }?.readText()?.trim()?.takeIf { Regex("[0-9a-f]{32}").matches(it) }?.let { "w$it" }

    fun engineId(name: String): String {
        existingEngineId(name)?.let { return it }
        val f = File(dir(name), "engine_id")
        val bytes = ByteArray(16).also { SecureRandom().nextBytes(it) }
        val hex = bytes.joinToString("") { "%02x".format(it) }
        dir(name).mkdirs()
        // Write beside the file, then rename: a crash mid-write must never leave a half-written id.
        val tmp = File(dir(name), "engine_id.tmp")
        tmp.writeText(hex)
        Files.move(tmp.toPath(), f.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        return "w$hex"
    }

    /** The WebView data of every profile. */
    fun engineIds(): Set<String> {
        if (root.list() == null) throw IOException("The profiles could not be listed.")
        return names().mapNotNull { existingEngineId(it) }.toSet()
    }

    /** The next wake makes a new, empty WebView profile. Throws when the old id cannot be forgotten. */
    fun forgetEngineId(name: String) { Files.deleteIfExists(File(dir(name), "engine_id").toPath()) }

    /**
     * The profile's look-alike seed (see Fingerprint): 16 random bytes made once and kept in `fp_seed` in the
     * profile's folder, so a rename keeps it and deleting the profile removes it. Same file as desktop.
     */
    fun fpSeed(name: String): ByteArray {
        val f = File(dir(name), "fp_seed")
        f.takeIf { it.isFile }?.readBytes()?.takeIf { it.size == Fingerprint.SEED_BYTES }?.let { return it }
        val seed = ByteArray(Fingerprint.SEED_BYTES).also { SecureRandom().nextBytes(it) }
        dir(name).mkdirs()
        val tmp = File(dir(name), "fp_seed.tmp")
        tmp.writeBytes(seed)
        Files.move(tmp.toPath(), f.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
        return seed
    }

    fun lastUrl(name: String): String? =
        File(dir(name), "last_url").takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.startsWith("http") }

    fun setLastUrl(name: String, url: String) {
        if (url.startsWith("http") && exists(name)) File(dir(name), "last_url").writeText(url)
    }

    fun flag(name: String, flag: String) = File(dir(name), safeKey(flag)).exists()

    fun setFlag(name: String, flag: String, on: Boolean) {
        val f = File(dir(name), safeKey(flag))
        if (on) { dir(name).mkdirs(); f.createNewFile() } else f.delete()
    }

    /** Text size, browser identity and language of a profile: three small files in its folder. */
    fun look(name: String): Look {
        fun text(f: String) = File(dir(name), f).takeIf { it.isFile }?.readText()?.trim().orEmpty()
        return Look(
            zoom = text("zoom").toIntOrNull()?.takeIf { it in 50..300 } ?: 100,
            ua = text("ua").takeIf { it in UserAgents.keys } ?: UserAgents.DEFAULT,
            lang = text("lang").takeIf { validLang(it) } ?: "",
            tz = text("tz").takeIf { validTz(it) } ?: "",
            tzAuto = text("tz_auto").takeIf { validZone(it) } ?: "",
            rtc = text("rtc").takeIf { it == "off" } ?: "",
            geo = text("geo").takeIf { validGeo(it) } ?: "",
        )
    }

    fun setLook(name: String, look: Look) {
        require(look.zoom in 50..300 && look.ua in UserAgents.keys && (look.lang.isEmpty() || validLang(look.lang)))
        require(validTz(look.tz) && (look.tzAuto.isEmpty() || validZone(look.tzAuto)) && look.rtc in listOf("", "off") && (look.geo.isEmpty() || validGeo(look.geo)))
        if (!exists(name)) return
        for ((f, v, off) in listOf(
            Triple("zoom", look.zoom.toString(), look.zoom == 100), Triple("ua", look.ua, look.ua == UserAgents.DEFAULT),
            Triple("lang", look.lang, look.lang.isEmpty()), Triple("tz", look.tz, look.tz.isEmpty()),
            Triple("tz_auto", look.tzAuto, look.tzAuto.isEmpty()), Triple("rtc", look.rtc, look.rtc.isEmpty()),
            Triple("geo", look.geo, look.geo.isEmpty()),
        )) {
            val file = File(dir(name), f)
            if (off) file.delete() else file.writeText(v)
        }
    }

    /** Bytes this profile moved through wisp's helper in earlier runs. */
    fun dataTotal(name: String): Long = File(dir(name), "data").takeIf { it.isFile }?.readText()?.trim()?.toLongOrNull()?.coerceAtLeast(0) ?: 0

    fun setDataTotal(name: String, bytes: Long) { if (exists(name)) File(dir(name), "data").writeText(bytes.toString()) }

    fun snapshot(name: String) = File(dir(name), "snapshot.jpg")

    /** Profiles awake when wisp last stopped, most recently used first. */
    fun lastAwake(): List<String> =
        File(root, ".awake").takeIf { it.isFile }?.readLines()?.map { it.trim() }?.filter { exists(it) } ?: emptyList()

    fun saveAwake(names: List<String>) { File(root, ".awake").writeText(names.joinToString("\n")) }

    fun setting(key: String): Long? = File(root, ".${safeKey(key)}").takeIf { it.isFile }?.readText()?.trim()?.toLongOrNull()

    fun setSetting(key: String, value: Long?) {
        val f = File(root, ".${safeKey(key)}")
        if (value == null) f.delete() else f.writeText(value.toString())
    }

    /** The page new profiles start on, when the user chose one. */
    fun home(): String? = File(root, ".home").takeIf { it.isFile }?.readText()?.trim()?.takeIf { it.startsWith("http") }

    fun setHome(url: String?) {
        val f = File(root, ".home")
        if (url == null || !url.startsWith("http")) f.delete() else f.writeText(url)
    }

    /** The DNS over HTTPS service for pages that go straight out, when the user chose one. */
    fun dns(): String? = File(root, ".dns").takeIf { it.isFile }?.readText()?.let(::dnsUrl)

    fun setDns(url: String?) { val f = File(root, ".dns"); if (url == null) f.delete() else f.writeText(url) }

    /** The websites the script button always runs on: the app's, not a profile's, and kept on this device only. */
    fun scriptSites(): List<String> = File(root, ".script_sites").takeIf { it.isFile }?.let { f -> runCatching { f.readLines() }.getOrNull() }?.filter { it.isNotBlank() } ?: emptyList()

    fun saveScriptSites(list: List<String>) { File(root, ".script_sites").writeText(list.joinToString("\n")) }

    /** The sites this profile shows with their ads and trackers. */
    fun adsOn(name: String): Set<String> = File(dir(name), "ads_on").takeIf { it.isFile }?.readLines()?.filter { it.isNotBlank() }?.toSet() ?: emptySet()

    fun setAdsOn(name: String, sites: Set<String>) {
        val f = File(dir(name), "ads_on")
        if (sites.isEmpty()) f.delete() else if (exists(name)) f.writeText(sites.joinToString("\n"))
    }

    /** One page per line: address, a tab, title. */
    private fun readPages(f: File): List<Bookmark> =
        f.takeIf { it.isFile }?.readLines()?.mapNotNull { line ->
            val url = line.substringBefore('\t').trim()
            if (url.startsWith("http")) Bookmark(url, line.substringAfter('\t', "").trim()) else null
        }?.distinctBy { it.url } ?: emptyList()

    private fun writePages(f: File, list: List<Bookmark>) {
        f.writeText(list.joinToString("\n") { it.url + "\t" + it.title.replace(Regex("\\s+"), " ") })
    }

    fun bookmarks(): List<Bookmark> = readPages(File(root, ".bookmarks"))
    fun saveBookmarks(list: List<Bookmark>) = writePages(File(root, ".bookmarks"), list)

    /** The pages a profile visited, newest first. Lives in the profile's folder, so it goes with the profile. */
    fun history(name: String): List<Bookmark> = readPages(File(dir(name), "history"))
    fun saveHistory(name: String, list: List<Bookmark>) { if (exists(name)) writePages(File(dir(name), "history"), list) }
}
