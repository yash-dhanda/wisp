package app.wisp

import android.webkit.JavascriptInterface
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit

/**
 * The userscripts, shared by every profile, in one folder: `index` (one line per script: id, enabled, the profiles it is off in,
 * where it came from), `<id>.user.js`, `<id>.req` and `<id>.res`. Safe to call from any thread.
 */
class ScriptStore(private val root: File) {
    private val scripts = LinkedHashMap<String, UserScript>()
    private val tokens = ConcurrentHashMap<String, String>() // per script, made this run, never written to disk

    private val unread = ArrayList<String>() // lines of the index whose script is there and could not be read: they stay in it
    private var closed = false // the index itself could not be read: it is not written over

    init { load() }

    private fun load() {
        val lines = try { readKept(File(root, "index"))?.split('\n') ?: return } catch (e: IOException) { closed = true; return }
        for (line in lines) {
            val p = line.split('\t')
            val id = p.getOrNull(0)?.takeIf { validId(it) } ?: continue
            val source: String
            val req: String
            val res: String
            try {
                source = readKept(File(root, "$id.user.js")) ?: continue
                req = readKept(File(root, "$id.req")).orEmpty()
                res = readKept(File(root, "$id.res")).orEmpty()
            } catch (e: IOException) { unread.add(line); continue }
            val meta = parseMetadata(source) ?: continue
            val off = p.getOrNull(2).orEmpty().split(',').filter { validName(it) }.toSet()
            scripts[id] = UserScript(id, meta, source, req, p.getOrNull(1) != "0", off, p.getOrNull(3).orEmpty(), res)
        }
    }

    private fun saveIndex() {
        if (closed) return
        val kept = unread.filter { line -> scripts.keys.none { line.startsWith(it) } }
        root.mkdirs()
        File(root, "index.tmp").also {
            it.writeText((scripts.values.map { s -> listOf(s.id, if (s.enabled) "1" else "0", s.off.sorted().joinToString(","), s.sourceUrl.replace(Regex("[\\t\\r\\n]"), "")).joinToString("\t") } + kept).joinToString("\n"))
            Files.move(it.toPath(), File(root, "index").toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING) // File.renameTo would not replace it everywhere
        }
    }

    @Synchronized fun list(): List<UserScript> = scripts.values.toList()
    @Synchronized fun get(id: String): UserScript? = scripts[id]

    /** The scripts that run in `profile`. */
    @Synchronized fun activeFor(profile: String): List<UserScript> = scripts.values.filter { it.enabled && profile !in it.off }

    /** The script a token belongs to, if it is still switched on for `profile`. */
    @Synchronized fun byToken(token: String, profile: String): UserScript? {
        val id = tokens.entries.firstOrNull { it.value == token }?.key ?: return null
        return scripts[id]?.takeIf { it.enabled && profile !in it.off }
    }

    @Synchronized fun tokenFor(id: String): String = tokens.getOrPut(id) {
        ByteArray(16).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
    }

    /** Add a script, or replace the one with the same @name and @namespace (keeping its switches). Throws with the reason when it cannot. */
    @Synchronized fun install(source: String, required: String, sourceUrl: String, resources: String = ""): UserScript {
        val meta = parseMetadata(source) ?: throw IllegalArgumentException("There is no ==UserScript== block.")
        check(!closed) { "wisp could not read its list of scripts when it started. Close wisp and open it again." }
        require(source.toByteArray().size <= SCRIPT_MAX_BYTES) { "The script is over 2 MB." }
        require(required.toByteArray().size <= 2 * SCRIPT_MAX_BYTES) { "The @require files are over 4 MB." }
        require(resources.length <= 3 * SCRIPT_MAX_BYTES) { "The @resource files are over 4 MB." }
        val old = scripts.values.firstOrNull { it.meta.name == meta.name && it.meta.namespace == meta.namespace }
        val id = old?.id ?: ByteArray(6).also { SecureRandom().nextBytes(it) }.joinToString("") { "%02x".format(it) }
        root.mkdirs()
        File(root, "$id.user.js").writeText(source)
        val req = File(root, "$id.req")
        if (required.isEmpty()) req.delete() else req.writeText(required)
        val res = File(root, "$id.res")
        if (resources.isEmpty()) res.delete() else res.writeText(resources)
        val s = UserScript(id, meta, source, required, old?.enabled ?: true, old?.off ?: emptySet(), sourceUrl.ifEmpty { old?.sourceUrl.orEmpty() }, resources)
        scripts[id] = s
        saveIndex()
        return s
    }

    @Synchronized fun setEnabled(id: String, on: Boolean) { scripts[id]?.let { scripts[id] = it.copy(enabled = on); saveIndex() } }

    @Synchronized fun setOff(id: String, profile: String, off: Boolean) {
        val s = scripts[id] ?: return
        scripts[id] = s.copy(off = if (off) s.off + profile else s.off - profile)
        saveIndex()
    }

    @Synchronized fun remove(id: String) {
        if (scripts.remove(id) == null) return
        tokens.remove(id)
        File(root, "$id.user.js").delete(); File(root, "$id.req").delete(); File(root, "$id.res").delete()
        saveIndex()
    }

    @Synchronized fun renameProfile(old: String, new: String) {
        var changed = false
        for ((id, s) in scripts.entries.toList()) if (old in s.off) { scripts[id] = s.copy(off = s.off - old + new); changed = true }
        if (changed) saveIndex()
    }

    @Synchronized fun forgetProfile(name: String) {
        var changed = false
        for ((id, s) in scripts.entries.toList()) if (name in s.off) { scripts[id] = s.copy(off = s.off - name); changed = true }
        if (changed) saveIndex()
    }

    companion object {
        fun validId(s: String) = Regex("[0-9a-f]{12}").matches(s)
    }
}

/**
 * One script's saved values in one profile: a file of `key<TAB>value` lines (values are the JSON the script's own JSON.stringify
 * made), at most [VALUES_MAX_CHARS] in all. Kept in the profile's folder, never in the page's storage.
 */
class ScriptValues(private val file: File) {
    private val map = LinkedHashMap<String, String>()
    private var dirty = false
    /** The file is there and could not be read: it is not written over. */
    var closed = false
        private set

    init {
        try {
            for (line in readKept(file)?.split('\n').orEmpty()) {
                val t = line.indexOf('\t')
                if (t > 0) map[unescape(line.substring(0, t))] = unescape(line.substring(t + 1))
            }
        } catch (e: IOException) { closed = true }
    }

    @Synchronized fun get(key: String): String? = map[key]

    /** False when the value would take the script over its limit. */
    @Synchronized fun set(key: String, value: String): Boolean {
        val used = map.entries.sumOf { (k, v) -> if (k == key) 0L else (k.length + v.length).toLong() }
        if (closed || used + key.length + value.length > VALUES_MAX_CHARS) return false
        map[key] = value; dirty = true
        return true
    }

    @Synchronized fun delete(key: String) { if (map.remove(key) != null) dirty = true }
    @Synchronized fun keys(): List<String> = map.keys.toList()

    /** Write to disk if anything changed. Never makes a profile's folder: a deleted profile stays deleted. */
    @Synchronized fun flush() {
        if (!dirty) return
        val dir = file.parentFile ?: return
        if (!dir.isDirectory && !(dir.parentFile?.isDirectory == true && dir.mkdir())) return
        file.writeText(map.entries.joinToString("\n") { (k, v) -> escape(k) + "\t" + escape(v) })
        dirty = false
    }

    companion object {
        fun escape(s: String) = s.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n").replace("\r", "\\r")
        fun unescape(s: String): String {
            val b = StringBuilder()
            var i = 0
            while (i < s.length) {
                val c = s[i]
                if (c == '\\' && i + 1 < s.length) {
                    b.append(when (s[i + 1]) { 't' -> '\t'; 'n' -> '\n'; 'r' -> '\r'; else -> s[i + 1] }); i += 2
                } else { b.append(c); i++ }
            }
            return b.toString()
        }
    }
}

/**
 * What a page's scripts reach their saved values through, for one profile. WebView offers a JavascriptInterface to every frame
 * of the page and does not say which frame calls, so each call must carry the script's secret token. The token is written only
 * into that script's own wrapper, which runs only where its @match rules say, and never leaves the wrapper's closure.
 */
class ScriptBridge(private val store: ScriptStore, private val profile: String, private val valuesDir: File, private val openUrl: (String) -> Unit) {
    private val values = ConcurrentHashMap<String, ScriptValues>()
    private val flusher: ScheduledExecutorService by lazy { Executors.newSingleThreadScheduledExecutor { r -> Thread(r, "wisp-values").apply { isDaemon = true } } }
    @Volatile private var pending = false

    private fun valuesOf(token: String): ScriptValues? {
        val s = store.byToken(token, profile) ?: return null
        // One that could not be read is read again at the next call.
        return values.getOrPut(s.id) { ScriptValues(File(valuesDir, s.id + ".v")) }.also { if (it.closed) values.remove(s.id) }
    }

    private fun later() {
        if (pending) return
        pending = true
        flusher.schedule({ pending = false; flush() }, 300, TimeUnit.MILLISECONDS)
    }

    fun flush() { for (v in values.values) runCatching { v.flush() } }

    @JavascriptInterface fun get(token: String, key: String): String? = valuesOf(token)?.get(key)

    @JavascriptInterface fun set(token: String, key: String, json: String): Boolean {
        val ok = valuesOf(token)?.set(key, json) ?: false
        if (ok) later()
        return ok
    }

    @JavascriptInterface fun del(token: String, key: String) { valuesOf(token)?.let { it.delete(key); later() } }

    @JavascriptInterface fun keys(token: String): String = (valuesOf(token)?.keys() ?: emptyList()).joinToString(",", "[", "]") { UserscriptJs.jsString(it) }

    /** GM_openInTab: a profile has one page, so it opens there. Web addresses only. */
    @JavascriptInterface fun open(token: String, url: String) {
        if (store.byToken(token, profile) == null) return
        if (url.startsWith("http://") || url.startsWith("https://")) openUrl(url)
    }
}
