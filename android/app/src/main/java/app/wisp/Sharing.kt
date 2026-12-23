package app.wisp

import android.app.Application
import android.content.Context
import android.os.Handler
import android.os.Looper
import androidx.webkit.ProfileStore
import java.io.IOException

/** What goes along when a profile is shared. */
data class ShareChoice(val logins: Boolean = true, val history: Boolean = true, val proxy: Boolean = true, val hours: Int = 24)

/** The Share sheet of `profile`. `busy`: what is happening; `link`: ready to send. */
data class ShareOut(
    val profile: String, val hasProxy: Boolean, val busy: String? = null, val link: String? = null, val expires: Long = 0,
    val summary: String = "", val error: String? = null, val cancelled: Boolean = false,
)

/** A share link someone sent. `got` is what was in it, waiting for the user's yes. */
data class ShareIn(val busy: String? = null, val got: SharedProfile? = null, val error: String? = null)

/**
 * Sending a whole profile to someone, and taking one in. The profile is encrypted here; the site browser.yashnas.xyz holds the
 * sealed bytes until they are fetched once, and never gets the key (it is in the link, after #). Main thread only.
 */
class Sharing(private val app: Application, private val context: Context, private val hub: Hub) {
    /** Where shares wait. The tests on a device put a server of their own here. */
    internal var api = "https://browser.yashnas.xyz/api/share"

    private companion object {
        const val STORAGE_MAX = 4_000_000 // characters of site storage in one share
    }

    private val main = Handler(Looper.getMainLooper())
    private var gen = 0 // a closed sheet must not be filled in by work that was still running
    private var revoke: Pair<String, String>? = null // the last share's id and the token that cancels it
    private var link: Pair<String, ByteArray>? = null // the link being taken in
    private var via: String? = null // the profile the link was found in
    var out: ShareOut? = null; private set
    var incoming: ShareIn? = null; private set

    private fun background(work: () -> Unit) = Thread(work).apply { isDaemon = true }.start()

    // ---- sending ----

    fun start(name: String) {
        if (!hub.profiles.exists(name)) return
        gen++; revoke = null
        out = ShareOut(name, hub.isProxied(name))
        hub.publish()
    }

    fun close() { gen++; out = null; revoke = null; hub.publish() }

    fun create(choice: ShareChoice) {
        val o = out ?: return
        if (o.busy != null || o.link != null) return
        val name = o.profile
        val me = ++gen
        fun step(text: String) { if (me == gen) { out = o.copy(busy = text, error = null); hub.publish() } }
        fun fail(why: String) { if (me == gen) { out = o.copy(busy = null, error = why); hub.publish() } }
        if (choice.logins && !ProfileData.canReadCookies()) return fail("This phone's Android System WebView cannot hand out cookies. Update it from the Play Store.")
        step(if (choice.logins) "Collecting $name's logins..." else "Packing $name...")
        val history = hub.historyOf(name)
        val visited = history.map { it.url } + listOfNotNull(hub.profiles.lastUrl(name))
        val engine = hub.profiles.engineId(name)
        fun finish(cookies: List<WebCookie>, storage: Map<String, Map<String, String>>, dropped: Int, silent: List<String>) {
            if (me != gen) return
            val shared = try { pack(name, choice, cookies, storage, history) } catch (e: Exception) { return fail("Could not read the profile: ${e.message}") }
            step("Encrypting and uploading...")
            background {
                val result = runCatching { upload(name, shared, choice.hours) }
                main.post {
                    val up = result.getOrElse { return@post fail("Could not make the link. ${explain(it, name)}") }
                    if (me != gen) { cancel(up.id, up.revoke, name); return@post } // the sheet was closed meanwhile: nobody has this link
                    revoke = up.id to up.revoke
                    val parts = listOfNotNull(
                        "${plural(cookies.size, "cookie")} from ${plural(shared.sites().size, "site")}".takeIf { choice.logins }, "${plural(history.size, "page")} of history".takeIf { choice.history },
                        "the proxy and its login".takeIf { shared.proxy.kind != ProxyKind.None }, "$dropped sites' saved data was too big and stayed out".takeIf { dropped > 0 },
                        "what ${silent.take(5).joinToString { hostOf(it) ?: it }} saved could not be read and stayed out".takeIf { silent.isNotEmpty() },
                    )
                    out = o.copy(busy = null, error = null, link = up.link, expires = up.expires, summary = parts.joinToString(", "))
                    hub.publish()
                }
            }
        }
        if (!choice.logins) return finish(emptyList(), emptyMap(), 0, emptyList())
        val profile = try { ProfileStore.getInstance().getOrCreateProfile(engine) } catch (e: Throwable) { return fail("Could not open the profile: ${e.message}") }
        val cm = profile.cookieManager
        background {
            val cookies = runCatching { ProfileData.cookies(app, cm, visited, System.currentTimeMillis() / 1000) }
            main.post {
                if (me != gen) return@post
                val list = cookies.getOrElse { return@post fail("Could not read the cookies: ${it.message}") }
                step("Collecting what sites saved...")
                profile.webStorage.getOrigins { map ->
                    val sites = (visited.mapNotNull(::originOf) + map.orEmpty().keys.mapNotNull { originOf(it.toString()) }).distinct().take(100)
                    ProfileData.readStorage(context, engine, sites) { all, silent ->
                        var room = STORAGE_MAX
                        val fits = all.entries.sortedBy { e -> size(e.value) }.takeWhile { e -> room -= size(e.value); room >= 0 }.associate { it.key to it.value }
                        finish(list, fits, all.size - fits.size, silent)
                    }
                }
            }
        }
    }

    private fun size(m: Map<String, String>) = m.entries.sumOf { it.key.length + it.value.length }

    private fun pack(name: String, choice: ShareChoice, cookies: List<WebCookie>, storage: Map<String, Map<String, String>>, history: List<Bookmark>): SharedProfile {
        val p = hub.profiles
        val files = SharedProfile.FILES.mapNotNull { f -> p.fileOf(name, f).takeIf { it.isFile }?.let { f to it.readText().trim() } }.toMap()
        return SharedProfile(
            name, cookies, storage, if (choice.history) history else emptyList(), if (choice.history) files else files - "last_url", p.fpSeed(name),
            if (choice.proxy) hub.secretProxyOf(name) else ProxySpec(), hub.isProxied(name),
        )
    }

    private class Uploaded(val id: String, val revoke: String, val expires: Long, val link: String)

    /** A profile with a proxy sends its share through that proxy too, or not at all. */
    private fun upload(name: String, shared: SharedProfile, hours: Int): Uploaded {
        val key = SharedProfile.newKey()
        val sealed = SharedProfile.seal(shared, key)
        if (sealed.size > SharedProfile.MAX_BYTES) throw IOException("The profile is too big to share by link (${sealed.size / 1_000_000} MB). Share it without history, or clear some sites first.")
        Http.send(hub.routeOf(name), "POST", api, listOf("X-Wisp-Hours" to "$hours", "Content-Type" to "application/octet-stream", "User-Agent" to "wisp"), sealed).use { r ->
            val m = answer(r)
            val id = m["id"] as? String ?: throw IOException("The server's answer made no sense.")
            return Uploaded(id, m["revoke"] as? String ?: "", (m["expires"] as? Double)?.toLong() ?: 0, SharedProfile.link(id, key))
        }
    }

    private fun answer(r: Http.Reply): Map<*, *> {
        val m = runCatching { Json.read(String(r.bytes(65_536), Charsets.UTF_8)) as Map<*, *> }.getOrDefault(emptyMap<Any, Any>())
        if (r.status !in 200..299) throw IOException(m["error"] as? String ?: "The server answered ${r.status}.")
        return m
    }

    /** The user cancels the link that is on screen. */
    fun cancelLink() {
        val o = out ?: return
        val (id, token) = revoke ?: return
        val me = gen
        out = o.copy(busy = "Cancelling the link..."); hub.publish()
        cancel(id, token, o.profile) { why ->
            if (me == gen) { out = if (why == null) o.copy(link = null, cancelled = true) else o.copy(error = "Could not cancel it: $why"); hub.publish() }
        }
    }

    private fun cancel(id: String, token: String, name: String, done: (String?) -> Unit = {}) = background {
        val why = runCatching { Http.send(hub.routeOf(name), "DELETE", "$api/$id", listOf("X-Wisp-Revoke" to token, "User-Agent" to "wisp")).use { answer(it) } }.exceptionOrNull()?.let { explain(it, name) }
        main.post { done(why) }
    }

    private fun explain(e: Throwable, name: String?): String {
        val spec = name?.let { hub.secretProxyOf(it) } ?: ProxySpec()
        return if (e is Exception) (if (spec.kind != ProxyKind.None) "Through $name's proxy: " else "") + ProxyNet.explain(e, spec) else e.toString()
    }

    // ---- taking one in ----

    /**
     * A share link was opened or pasted, in the page or address box of profile `from` if there is one. Nothing is fetched yet:
     * opening it uses it up, so the user is asked first.
     */
    fun offer(text: String, from: String? = null): Boolean {
        link = SharedProfile.parseLink(text) ?: return false
        via = from
        gen++
        incoming = ShareIn()
        hub.publish()
        return true
    }

    fun dismiss() { gen++; incoming = null; link = null; hub.publish() }

    /** The user said open: fetch the sealed profile (which deletes it from the server) and show what is in it. */
    fun fetch() {
        val (id, key) = link ?: return
        val from = via
        if (incoming?.busy != null || incoming?.got != null) return
        val me = ++gen
        incoming = ShareIn(busy = "Opening..."); hub.publish()
        background {
            val got = runCatching {
                // The way of the profile it was found in, so one with a proxy does not show the phone's own address here either.
                Http.send(from?.let(hub::routeOf) ?: Route.Direct, "POST", "$api/$id/take", listOf("User-Agent" to "wisp")).use { r ->
                    if (r.status != 200) answer(r)
                    SharedProfile.open(r.bytes(SharedProfile.MAX_BYTES + 1024), key)
                }
            }
            main.post {
                if (me != gen) return@post
                incoming = got.fold({ link = null; ShareIn(got = it) }, { ShareIn(error = explain(it, from)) })
                hub.publish()
            }
        }
    }

    /** The user said add it. Its logins are in place before any page of it loads. */
    fun accept() {
        val got = incoming?.got ?: return
        if (incoming?.busy != null) return
        gen++
        incoming = ShareIn(busy = "Adding ${got.name}...", got = got); hub.publish()
        val name = try { hub.adopt(got) } catch (e: Exception) { incoming = ShareIn(got = got, error = "Could not add it: ${e.message}"); return hub.publish() }
        fun end(note: String) { incoming = null; hub.open(name); hub.say(note) }
        try {
            val engine = hub.profiles.engineId(name)
            ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(engine).cookieManager, got.cookies) { n ->
                ProfileData.writeStorage(context, engine, got.storage) { stored ->
                    val lost = got.storage.size - stored
                    end("Added $name with $n of ${plural(got.cookies.size, "cookie")}" + (if (lost > 0) "; what ${plural(lost, "site")} had saved could not be put in place" else "") + ". Sites that keep the login elsewhere will ask you to sign in.")
                }
            }
        } catch (e: Throwable) { end("Added $name, but its logins could not be put in place: ${e.message}") }
    }
}

/** "https://host:port" of a page, or null when it is not a web page. */
internal fun originOf(url: String): String? {
    val m = Regex("(https?)://([^/?#]+).*", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL)).matchEntire(url) ?: return null
    val at = m.groupValues[2].substringAfterLast('@').lowercase()
    return (m.groupValues[1].lowercase() + "://" + at).takeIf { Regex("https?://[a-z0-9._-]{1,253}(:[0-9]{1,5})?").matches(it) }
}
