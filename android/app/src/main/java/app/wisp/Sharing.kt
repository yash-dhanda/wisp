package app.wisp

import android.app.Application
import android.content.Context
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.webkit.ProfileStore
import java.io.File
import java.io.IOException
import java.util.Base64

/** What goes along when a profile is shared. */
data class ShareChoice(val logins: Boolean = true, val history: Boolean = true, val proxy: Boolean = true, val hours: Int = 24)

/** The Share sheet of `profile`. `busy`: what is happening; `link`: ready to send. */
data class ShareOut(
    val profile: String, val hasProxy: Boolean, val busy: String? = null, val link: String? = null, val expires: Long = 0,
    val summary: String = "", val error: String? = null, val cancelled: Boolean = false,
)

/** One profile of a share of several. No link and no error: not made yet. */
data class ShareRow(
    val name: String, val link: String? = null, val expires: Long = 0, val summary: String = "",
    val error: String? = null, val cancelled: Boolean = false,
)

/** The Share sheet of several profiles. `started`: the user said yes, and `rows` fills up one profile at a time. */
data class ShareMany(
    val names: List<String>, val hasProxy: Boolean, val rows: List<ShareRow> = emptyList(),
    val started: Boolean = false, val busy: String? = null, val error: String? = null,
) {
    /** "name: link" for every link that still works. */
    fun allLinks() = rows.filter { it.link != null && !it.cancelled }.joinToString("\n") { "${it.name}: ${it.link}" }
}

/**
 * A share link someone sent. `got` is what was in it, waiting for the user's yes. When several came in one paste, this is
 * number `at` of `of`.
 */
/** `taken`: the link is used up, and what it held is kept on this phone until it is added or thrown away. */
data class ShareIn(val busy: String? = null, val got: SharedProfile? = null, val error: String? = null, val at: Int = 1, val of: Int = 1, val taken: Boolean = false)

/**
 * Sending a whole profile to someone, and taking one in. The profile is encrypted here; the site browser.yashnas.xyz holds the
 * sealed bytes until they are fetched once, and never gets the key (it is in the link, after #). Main thread only.
 */
class Sharing(private val app: Application, private val context: Context, private val hub: Hub) {
    /** Where shares wait. The tests on a device put a server of their own here. */
    internal var api = "https://browser.yashnas.xyz/api/share"

    private companion object {
        const val STORAGE_MAX = 4_000_000 // characters of site storage in one share
        const val WAIT_MS = 10_000L // before a refused request is tried again: the server takes 5 new links a minute
        const val TRIES = 30
    }

    /** The server said 429: the same request works a little later. */
    private class TooMany(why: String) : IOException(why)

    private val main = Handler(Looper.getMainLooper())
    @Volatile private var sent = 0 // a closed Share sheet must not be filled in by work that was still running
    private var gen = 0 // the same for the dialog of a link taken in
    private var revoke: Pair<String, String>? = null // the last share's id and the token that cancels it
    private val revokes = HashMap<String, Pair<String, String>>() // the same per profile, for a share of several
    private var link: Pair<String, ByteArray>? = null // the link being taken in
    private class Waiting(val link: Pair<String, ByteArray>, val from: String?)
    private val waiting = ArrayDeque<Waiting>() // links that come after it, each with the profile it was found in
    private var total = 0
    private var via: String? = null // the profile the link was found in
    var out: ShareOut? = null; private set
    var many: ShareMany? = null; private set
    var incoming: ShareIn? = null; private set

    private fun background(work: () -> Unit) = Thread(work).apply { isDaemon = true }.start()

    // ---- sending ----

    fun start(name: String) {
        if (!hub.profiles.exists(name)) return
        sent++; revoke = null; many = null
        out = ShareOut(name, hub.isProxied(name))
        hub.publish()
    }

    /** Several profiles get one sheet and one warning; a single one the usual sheet. */
    fun startMany(names: List<String>) {
        val here = names.filter { hub.profiles.exists(it) }.distinct()
        if (here.size < 2) { here.firstOrNull()?.let(::start); return }
        sent++; revoke = null; revokes.clear(); out = null
        many = ShareMany(here, here.any { hub.isProxied(it) })
        hub.publish()
    }

    fun close() { sent++; out = null; many = null; revoke = null; revokes.clear(); hub.publish() }

    fun create(choice: ShareChoice) {
        val o = out ?: return
        if (o.busy != null || o.link != null) return
        val me = ++sent
        make(o.profile, choice, me, wait = false, step = { out = o.copy(busy = it, error = null); hub.publish() }) { made ->
            made.fold(
                { revoke = it.id to it.revoke; out = o.copy(busy = null, error = null, link = it.link, expires = it.expires, summary = it.summary) },
                { out = o.copy(busy = null, error = it.message) },
            )
            hub.publish()
        }
    }

    /** One link per profile, one after another. One that fails says why, and the others go on. */
    fun createMany(choice: ShareChoice) {
        val start = many ?: return
        if (start.started) return
        if (choice.logins && !ProfileData.canReadCookies()) { many = start.copy(error = NO_COOKIES); hub.publish(); return }
        val me = ++sent
        val names = start.names
        fun next(i: Int) {
            val m = many ?: return
            if (me != sent) return
            if (i == names.size) { many = m.copy(busy = null); hub.publish(); return }
            val name = names[i]
            fun progress(doing: String) {
                val now = many ?: return
                many = now.copy(started = true, error = null, busy = "${now.rows.count { it.link != null }} of ${names.size} ready. $doing")
                hub.publish()
            }
            fun row(r: ShareRow) {
                val now = many ?: return
                many = now.copy(rows = now.rows + r); hub.publish()
                main.post { next(i + 1) }
            }
            progress("Packing $name...")
            if (!hub.profiles.exists(name)) return row(ShareRow(name, error = "This profile is gone."))
            make(name, choice, me, wait = true, step = ::progress) { made ->
                made.fold(
                    { revokes[name] = it.id to it.revoke; row(ShareRow(name, it.link, it.expires, it.summary)) },
                    { row(ShareRow(name, error = it.message)) },
                )
            }
        }
        next(0)
    }

    /** Stop making links. The ones already made stay on screen. */
    fun stopMany() {
        val m = many ?: return
        sent++
        if (m.rows.none { it.link != null }) return close()
        val done = m.rows.map { it.name }.toSet()
        many = m.copy(busy = null, rows = m.rows + m.names.filter { it !in done }.map { ShareRow(it, error = "Stopped before its link was made.") })
        hub.publish()
    }

    private class Made(val id: String, val revoke: String, val expires: Long, val link: String, val summary: String)

    /**
     * Collect, seal and upload profile `name`. `step` says what is happening, `done` gets the link or words for the user. Neither
     * is called once `sent` is no longer `me`. `wait`: when the server has had too many, try again later instead of giving up.
     */
    private fun make(name: String, choice: ShareChoice, me: Int, wait: Boolean, step: (String) -> Unit, done: (Result<Made>) -> Unit) {
        fun say(text: String) { if (me == sent) step(text) }
        fun fail(why: String) { if (me == sent) done(Result.failure(IOException(why))) }
        if (choice.logins && !ProfileData.canReadCookies()) return fail(NO_COOKIES)
        if (choice.logins && hub.account.pending(name)) return hub.account.place(name) {
            if (!hub.profiles.exists(name) || hub.account.pending(name)) fail("Could not put $name's logins in place.") else make(name, choice, me, wait, step, done)
        }
        say(if (choice.logins) "Collecting $name's logins..." else "Packing $name...")
        val history = hub.historyOf(name)
        val visited = history.map { it.url } + listOfNotNull(hub.profiles.lastUrl(name))
        val engine = hub.profiles.engineId(name)
        fun finish(cookies: List<WebCookie>, storage: Map<String, Map<String, String>>, dropped: Int, silent: List<String>) {
            if (me != sent) return
            val shared = try { pack(name, choice, cookies, storage, history) } catch (e: Exception) { return fail("Could not read the profile: ${e.message}") }
            say("Encrypting and uploading...")
            background {
                val result = runCatching {
                    upload(name, shared, choice.hours) { call ->
                        if (wait) patient({ me == sent }, { main.post { say("The server takes 5 new links a minute. Waiting to make $name's...") } }, call) else call()
                    }
                }
                main.post {
                    val up = result.getOrElse { return@post fail("Could not make the link. ${explain(it, name)}") }
                    if (me != sent) { cancel(up.id, up.revoke, name); return@post } // the sheet was closed meanwhile: nobody has this link
                    val parts = listOfNotNull(
                        "${plural(cookies.size, "cookie")} from ${plural(shared.sites().size, "site")}".takeIf { choice.logins }, "${plural(history.size, "page")} of history".takeIf { choice.history },
                        "the proxy and its login".takeIf { shared.proxy.kind != ProxyKind.None }, "$dropped sites' saved data was too big and stayed out".takeIf { dropped > 0 },
                        "what ${silent.take(5).joinToString { hostOf(it) ?: it }} saved could not be read and stayed out".takeIf { silent.isNotEmpty() },
                    )
                    done(Result.success(Made(up.id, up.revoke, up.expires, up.link, parts.joinToString(", "))))
                }
            }
        }
        if (!choice.logins) return finish(emptyList(), emptyMap(), 0, emptyList())
        val profile = try { ProfileStore.getInstance().getOrCreateProfile(engine) } catch (e: Throwable) { return fail("Could not open the profile: ${e.message}") }
        val cm = profile.cookieManager
        background {
            val cookies = runCatching { ProfileData.cookies(app, cm, visited, System.currentTimeMillis() / 1000) }
            main.post {
                if (me != sent) return@post
                val list = cookies.getOrElse { return@post fail("Could not read the cookies: ${it.message}") }
                say("Collecting what sites saved...")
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

    /** Run `call`, and again every little while as long as the server answers 429. Never on the main thread. */
    private fun <T> patient(alive: () -> Boolean, onWait: () -> Unit, call: () -> T): T {
        var tries = 1
        while (true) {
            try { return call() } catch (e: TooMany) {
                if (tries++ >= TRIES || !alive()) throw e
                onWait()
                var left = WAIT_MS
                while (left > 0 && alive()) { Thread.sleep(250); left -= 250 }
                if (!alive()) throw e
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
    private fun upload(name: String, shared: SharedProfile, hours: Int, again: (() -> Uploaded) -> Uploaded): Uploaded {
        val key = SharedProfile.newKey()
        val sealed = SharedProfile.seal(shared, key)
        if (sealed.size > SharedProfile.MAX_BYTES) throw IOException("The profile is too big to share by link (${sealed.size / 1_000_000} MB). Share it without history, or clear some sites first.")
        return again {
            // The route is asked for every time: the proxy may have been changed while this waited.
            Http.send(hub.routeOf(name), "POST", api, listOf("X-Wisp-Hours" to "$hours", "Content-Type" to "application/octet-stream", "User-Agent" to "wisp"), sealed).use { r ->
                val m = answer(r)
                val id = m["id"] as? String ?: throw IOException("The server's answer made no sense.")
                Uploaded(id, m["revoke"] as? String ?: "", (m["expires"] as? Double)?.toLong() ?: 0, SharedProfile.link(id, key))
            }
        }
    }

    private fun answer(r: Http.Reply): Map<*, *> {
        val m = runCatching { Json.read(String(r.bytes(65_536), Charsets.UTF_8)) as Map<*, *> }.getOrDefault(emptyMap<Any, Any>())
        if (r.status !in 200..299) {
            val why = m["error"] as? String ?: "The server answered ${r.status}."
            throw if (r.status == 429) TooMany(why) else IOException(why)
        }
        return m
    }

    /** The user cancels the link that is on screen. */
    fun cancelLink() {
        val o = out ?: return
        val (id, token) = revoke ?: return
        val me = sent
        out = o.copy(busy = "Cancelling the link..."); hub.publish()
        cancel(id, token, o.profile) { why ->
            if (me == sent) { out = if (why == null) o.copy(link = null, cancelled = true) else o.copy(error = "Could not cancel it: $why"); hub.publish() }
        }
    }

    /** The user cancels every link of the share of several. */
    fun cancelMany() {
        val start = many ?: return
        if (start.busy != null) return
        val todo = start.rows.filter { it.link != null && !it.cancelled }.mapNotNull { r -> revokes[r.name]?.let { r.name to it } }
        if (todo.isEmpty()) return
        val me = sent
        fun next(i: Int) {
            val m = many ?: return
            if (me != sent) return
            if (i == todo.size) { many = m.copy(busy = null); hub.publish(); return }
            val (name, key) = todo[i]
            many = m.copy(busy = "Cancelling link ${i + 1} of ${todo.size}..."); hub.publish()
            cancel(key.first, key.second, name) { why ->
                val now = many
                if (me == sent && now != null) {
                    many = now.copy(rows = now.rows.map { if (it.name != name) it else it.copy(cancelled = why == null, error = why?.let { w -> "Could not cancel it: $w" }) })
                    next(i + 1)
                }
            }
        }
        next(0)
    }

    private fun cancel(id: String, token: String, name: String, done: (String?) -> Unit = {}) = background {
        val why = runCatching {
            patient({ true }, {}) { Http.send(hub.routeOf(name), "DELETE", "$api/$id", listOf("X-Wisp-Revoke" to token, "User-Agent" to "wisp")).use { answer(it) } }
        }.exceptionOrNull()?.let { explain(it, name) }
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
        val found = SharedProfile.parseLinks(text)
        if (found.isEmpty()) return false
        val more = found.map { Waiting(it, from) }
        // One that is waiting for a yes is never replaced: these come after it.
        val now = incoming
        if (now != null) {
            val new = more.filter { m -> m.link.first != link?.first && waiting.none { it.link.first == m.link.first } }
            waiting.addAll(new); total += new.size
            incoming = now.copy(of = total); hub.publish()
            return true
        }
        waiting.clear(); waiting.addAll(more); total = found.size
        following()
        return true
    }

    /** Ask about the next link of the paste, or close the dialog when there is none. */
    private fun following() {
        gen++
        val next = waiting.removeFirstOrNull()
        link = next?.link; via = next?.from
        incoming = link?.let { ShareIn(at = total - waiting.size, of = total) }
        hub.publish()
    }

    /** Not this one: on to the next, if there is one. */
    fun dismiss() {
        // Not while it is being fetched: the server deletes it as it hands it over, and what arrives is the only copy.
        if (incoming?.let { it.busy != null && it.got == null } == true) return
        if (incoming?.taken == true) forget()
        following()
    }

    // What a link held, from when the server let go of it until it is in a profile: wisp may be stopped in between.
    private val keptBytes get() = File(app.filesDir, "share_taken")
    private val keptKey get() = File(app.filesDir, "share_taken_key")
    private val keptInto get() = File(app.filesDir, "share_taken_into") // the profile already made for it

    private fun keep(sealed: ByteArray, key: ByteArray) {
        forget()
        keptKey.writeText(Vault.seal(Base64.getEncoder().encodeToString(key)))
        val part = File(app.filesDir, "share_taken.part")
        part.writeBytes(sealed); part.renameTo(keptBytes)
    }

    private fun forget() { keptBytes.delete(); keptKey.delete(); keptInto.delete() }

    /** Show again what was taken and is not in a profile yet. */
    private fun restore() {
        if (!keptBytes.isFile) return
        val key = runCatching { Base64.getDecoder().decode(Vault.unseal(keptKey.readText())!!) }.getOrNull() ?: return // not now: the link works once, so it is tried again
        incoming = runCatching { SharedProfile.open(keptBytes.readBytes(), key) }
            .fold({ ShareIn(got = it, taken = true) }, { ShareIn(error = it.message, taken = true) })
    }

    init { restore() }

    /** The user said open: fetch the sealed profile (which deletes it from the server) and show what is in it. */
    fun fetch() {
        val (id, key) = link ?: return
        val from = via
        val asked = incoming ?: return
        if (asked.busy != null || asked.got != null) return
        val me = ++gen
        incoming = asked.copy(busy = "Opening...", error = null); hub.publish()
        background {
            val got = runCatching {
                // The way of the profile it was found in, so one with a proxy does not show the phone's own address here either.
                Http.send(from?.let(hub::routeOf) ?: Route.Direct, "POST", "$api/$id/take", listOf("User-Agent" to "wisp")).use { r ->
                    if (r.status != 200) answer(r)
                    r.bytes(SharedProfile.MAX_BYTES + 1024)
                }
            }
            val opened = got.mapCatching { SharedProfile.open(it, key) }
            main.post {
                if (me != gen) return@post
                val now = incoming ?: return@post
                got.onSuccess { link = null; runCatching { keep(it, key) }.onFailure { e -> Log.w("wisp", "could not keep a shared profile: ${e.javaClass.simpleName}") } }
                incoming = opened.fold({ now.copy(busy = null, got = it, error = null, taken = true) }, { now.copy(busy = null, error = explain(it, from), taken = got.isSuccess) })
                hub.publish()
            }
        }
    }

    /** The user said add it. Its logins are in place before any page of it loads. */
    fun accept() {
        val asked = incoming ?: return
        val got = asked.got ?: return
        if (asked.busy != null) return
        val me = ++gen
        incoming = asked.copy(busy = "Adding ${got.name}...", error = null); hub.publish()
        // A second try goes into the profile the first one made.
        val made = keptInto.takeIf { it.isFile }?.readText()?.takeIf(hub.profiles::exists)
        val name = made ?: try { hub.adopt(got) } catch (e: Exception) { incoming = asked.copy(error = "Could not add it: ${e.message}"); return hub.publish() }
        runCatching { keptInto.writeText(name) }
        fun end(note: String, whole: Boolean) {
            if (me != gen) return
            val now = incoming ?: return
            // Not all of it went in: the dialog stays, and the link's contents with it, until the user tries again or throws them away.
            if (!whole) { incoming = now.copy(busy = null, error = note); hub.publish(); return }
            forget(); following(); hub.open(name); hub.say(note)
        }
        try {
            val engine = hub.profiles.engineId(name)
            ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(engine).cookieManager, got.cookies) { n ->
                ProfileData.writeStorage(context, engine, got.storage) { stored ->
                    val lost = got.storage.size - stored
                    end("Added $name with $n of ${plural(got.cookies.size, "cookie")}" + (if (lost > 0) "; what ${plural(lost, "site")} had saved could not be put in place" else "") + ". Sites that keep the login elsewhere will ask you to sign in.", n == got.cookies.size && lost <= 0)
                }
            }
        } catch (e: Throwable) { end("Added $name, but its logins could not be put in place: ${e.message}", false) }
    }
}

private const val NO_COOKIES = "This phone's Android System WebView cannot hand out cookies. Update it from the Play Store."

/** "https://host:port" of a page, or null when it is not a web page. */
internal fun originOf(url: String): String? {
    val m = Regex("(https?)://([^/?#]+).*", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL)).matchEntire(url) ?: return null
    val at = m.groupValues[2].substringAfterLast('@').lowercase()
    return (m.groupValues[1].lowercase() + "://" + at).takeIf { Regex("https?://[a-z0-9._-]{1,253}(:[0-9]{1,5})?").matches(it) }
}
