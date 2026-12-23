package app.wisp

import android.annotation.SuppressLint
import android.content.Context
import android.database.sqlite.SQLiteDatabase
import android.os.Handler
import android.os.Looper
import android.webkit.CookieManager
import android.webkit.RenderProcessGoneDetail
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.CookieManagerCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream
import java.io.File

/**
 * A profile's logins, in and out of WebView: cookies through the profile's own cookie manager, site storage (localStorage)
 * through a hidden page. Nothing here touches the network.
 */
object ProfileData {
    /** WebView only answers "which cookies would this address get?". So first: every address that has cookies, in any profile. */
    private class Known(val pages: Set<String>, val hostOnly: Set<Pair<String, String>>, val wide: Set<Pair<String, String>>)

    /**
     * Site names from copies of WebView's cookie files (never the values, and never which profile they belong to). They are only
     * questions to ask: the answers come from one profile's cookie manager. When a file cannot be read, history still names the sites.
     */
    private fun known(context: Context): Known {
        val pages = LinkedHashSet<String>(); val only = HashSet<Pair<String, String>>(); val wide = HashSet<Pair<String, String>>()
        val tmp = File(context.cacheDir, "cookie-names").apply { deleteRecursively(); mkdirs() }
        try {
            val found = context.dataDir.listFiles { f -> f.name.startsWith("app_webview") }.orEmpty().flatMap { r -> r.walkTopDown().maxDepth(4).filter { it.isFile && it.name == "Cookies" } }
            for ((i, f) in found.withIndex()) runCatching {
                for (end in listOf("", "-journal", "-wal")) File(f.path + end).takeIf { it.isFile }?.copyTo(File(tmp, "$i$end"), true)
                SQLiteDatabase.openDatabase(File(tmp, "$i").path, null, SQLiteDatabase.OPEN_READWRITE).use { db ->
                    db.rawQuery("SELECT DISTINCT host_key, path, name FROM cookies", null).use { c ->
                        while (c.moveToNext()) {
                            val key = c.getString(0).lowercase(); val host = key.trimStart('.')
                            pages.add("https://$host${c.getString(1)}")
                            (if (key.startsWith(".")) wide else only).add(host to c.getString(2))
                        }
                    }
                }
            }.onFailure { android.util.Log.w("wisp", "cookie names", it) }
        } finally { tmp.deleteRecursively() }
        return Known(pages, only, wide)
    }

    fun canReadCookies() = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.GET_COOKIE_INFO) }.getOrDefault(false)

    /** Every cookie of the profile `cm` belongs to. `visited`: pages of its history. Call it off the main thread. */
    @SuppressLint("RequiresFeature")
    fun cookies(context: Context, cm: CookieManager, visited: Collection<String>, now: Long): List<WebCookie> {
        cm.flush()
        val known = known(context)
        val out = LinkedHashMap<Any, WebCookie>()
        for (url in known.pages + cookieQueries(visited)) {
            val host = hostOf(url) ?: continue
            for (line in runCatching { CookieManagerCompat.getCookieInfo(cm, url) }.getOrDefault(emptyList())) {
                var c = parseSetCookie(line, host) ?: continue
                val id = c.domain to c.name
                if (c.name.startsWith("__Host-") || (id in known.hostOnly && id !in known.wide)) c = c.copy(hostOnly = true)
                if (c.expires == 0L || c.expires > now) out[c.key] = c
            }
        }
        return out.values.take(COOKIES_MAX)
    }

    /** Put cookies into a profile. `done` gets how many WebView took. Main thread. */
    fun putCookies(cm: CookieManager, list: List<WebCookie>, done: (Int) -> Unit) {
        var left = list.size; var ok = 0
        if (left == 0) return done(0)
        for (c in list) cm.setCookie(cookieUrl(c), cookieLine(c)) { took ->
            if (took == true) ok++
            if (--left == 0) { cm.flush(); done(ok) }
        }
    }

    private const val READ = "(function(){try{var o=[];for(var i=0;i<localStorage.length;i++){var k=localStorage.key(i);o.push([k,localStorage.getItem(k)])}return JSON.stringify(o)}catch(e){return null}})()"

    /** `done` gets what the sites saved, and the sites that did not answer. */
    fun readStorage(context: Context, engineId: String, origins: List<String>, done: (Map<String, Map<String, String>>, List<String>) -> Unit) {
        val out = LinkedHashMap<String, Map<String, String>>()
        visit(context, engineId, origins, { READ }, { origin, raw ->
            val rows = runCatching { Json.read(Json.read(raw.orEmpty()) as String) as List<*> }.getOrNull() ?: return@visit false
            val map = rows.mapNotNull { r -> (r as? List<*>)?.let { (it.getOrNull(0) as? String ?: return@let null) to (it.getOrNull(1) as? String ?: return@let null) } }.toMap()
            if (map.isNotEmpty()) out[origin] = map
            true
        }) { missed -> done(out, missed) }
    }

    /** `done` gets how many sites took their storage. */
    fun writeStorage(context: Context, engineId: String, storage: Map<String, Map<String, String>>, done: (Int) -> Unit) {
        var ok = 0
        visit(context, engineId, storage.keys.toList(), { o ->
            "(function(d){try{d.forEach(function(e){localStorage.setItem(e[0],e[1])});return 1}catch(e){return 0}})(${Json.write(storage.getValue(o).map { listOf(it.key, it.value) })})"
        }, { _, raw -> (raw == "1").also { if (it) ok++ } }) { done(ok) }
    }

    /**
     * Run a script in an empty page of each origin, one after another, in a hidden view of the profile. A site that does not
     * answer in time, or whose answer `got` calls no good, is tried once more at the end; `done` gets those that never did. The page is text handed
     * to WebView with the origin as its address: the site's own code never runs, and every request the view might still make is
     * answered here with nothing, so a profile whose proxy is down stays silent. Main thread.
     */
    @SuppressLint("SetJavaScriptEnabled")
    private fun visit(context: Context, engineId: String, origins: List<String>, js: (String) -> String, got: (String, String?) -> Boolean, done: (List<String>) -> Unit) {
        if (origins.isEmpty()) return done(emptyList())
        val main = Handler(Looper.getMainLooper())
        val view = WebView(context)
        try { WebViewCompat.setProfile(view, engineId) } catch (e: Throwable) { view.destroy(); return done(origins) }
        view.settings.apply { javaScriptEnabled = true; domStorageEnabled = true; blockNetworkLoads = true }
        val todo = ArrayList(origins) // the second tries are added at its end
        val missed = LinkedHashSet<String>()
        var at = -1
        var asked = false
        var over = false
        fun missedOne() { if (missed.add(todo[at])) todo.add(todo[at]) }
        fun next() {
            main.removeCallbacksAndMessages(null)
            if (over) return
            if (++at >= todo.size) { over = true; guarded("storage page") { view.destroy() }; return done(missed.toList()) }
            asked = false
            val here = at
            main.postDelayed({
                if (here == at && !over) { missedOne(); next() } // one stuck site must not hold up the rest
            }, 4_000)
            view.loadDataWithBaseURL(todo[at] + "/", "<!doctype html><title>wisp</title>", "text/html", "utf-8", null)
        }
        view.webViewClient = object : WebViewClient() {
            // The empty page itself comes by here too, as a data: address. Answered with nothing, it would never open.
            override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest) = if (request.url.scheme == "data") null
                else WebResourceResponse("text/plain", "utf-8", 204, "Empty", emptyMap(), ByteArrayInputStream(ByteArray(0)))
            override fun onPageFinished(v: WebView, url: String) {
                val here = at
                if (over || asked || here < 0 || !url.startsWith(todo[here] + "/")) return
                asked = true
                v.evaluateJavascript(js(todo[here])) { raw ->
                    if (over || here != at) return@evaluateJavascript
                    if (runCatching { got(todo[here], raw) }.getOrDefault(false)) missed.remove(todo[here])
                    else { android.util.Log.w("wisp", "a hidden page could not reach its site's storage"); missedOne() }
                    next()
                }
            }
            override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (!over) { over = true; main.removeCallbacksAndMessages(null); guarded("storage page") { v.destroy() }; done((missed + todo.drop(at.coerceAtLeast(0))).distinct()) }
                return true
            }
        }
        next()
    }
}
