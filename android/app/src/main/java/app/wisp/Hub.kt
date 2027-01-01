package app.wisp

import android.app.Activity
import android.app.ActivityManager
import android.app.Application
import android.app.DownloadManager
import android.os.Environment
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.HttpAuthHandler
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.core.content.ContextCompat
import androidx.core.view.drawToBitmap
import androidx.webkit.Profile
import androidx.webkit.ProfileStore
import java.io.File
import java.net.InetAddress
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Executors
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

private const val HISTORY_MAX = 200
private const val HEALTH_MS = 300_000L
private const val TEST_GAP_MS = 1_500L // between the tests of two profiles
private const val RETEST_MS = 20_000L // a failed test is tried again this much later
private const val DATA_MS = 5_000L
private const val LOGIN_MS = 1_000L // cookies are on the disk this long after a page changed them
private const val NO_PROXY_HERE = "it uses a proxy, and this phone's Android System WebView cannot. Update it from the Play Store."
private const val NOTE_MS = 1_500L // WebView tells late that a page has started: what came this shortly before belongs to that page
private const val UPDATE_MS = 12 * 60 * 60 * 1000L

/** The activity's side of things the Hub cannot do alone. */
interface HubHost {
    fun chooseFiles(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun askPermission(profile: String, request: PermissionRequest)
    /** The site at `host` wants a name and password. `safe`: the page is an https one. `done` gets what was typed, or null. */
    fun askLogin(profile: String, host: String, safe: Boolean, done: (Pair<String, String>?) -> Unit)
    /** Take away what a page of `profile` asked up to `until` (askPermission, askLogin): that page is gone or not on screen any more. */
    fun closeQuestions(profile: String, until: Long = Long.MAX_VALUE)
    fun showFullscreen(view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun download(profile: String, engineId: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
    /** Open a link in another app. `from`: the profile with a proxy it comes from, whose user is asked first, since the other app does not use that proxy. */
    fun openExternal(uri: Uri, from: String?)
    fun linkMenu(profile: String, link: String?, image: String?)
    /** Whether Android lets wisp install apps (the update), and the screen where the user allows it. */
    fun canInstallApps(): Boolean
    fun askInstallPermission()
    /** Open Android's installer for a downloaded, checked update. The user confirms there. */
    fun installApk(file: File)
}

/** A script in the Scripts screen. `off` are the profiles it is switched off in. */
data class ScriptInfo(val id: String, val name: String, val version: String, val description: String, val enabled: Boolean, val off: Set<String>, val canUpdate: Boolean)

/** A script waiting for the user's yes: what the install sheet shows. `text` is the script as read from the page or pasted. */
data class ScriptOffer(
    val name: String, val version: String, val description: String,
    val matches: List<String>, val excludes: List<String>, val grants: List<String>, val requires: List<String>,
    val runAt: String, val noFrames: Boolean, val runsNowhere: Boolean,
    val installedVersion: String?, val text: String, val sourceUrl: String, val profile: String?,
) {
    /** The script asks for GM_xmlhttpRequest, which here is the page's own fetch: CORS applies, unlike in Violentmonkey. */
    val usesXhr: Boolean get() = grants.any { it == "GM_xmlhttpRequest" || it == "GM.xmlHttpRequest" }
}

/** A command a script put in wisp's menu, by GM_registerMenuCommand. */
data class ScriptCommand(val number: Int, val script: String, val text: String)

data class HubState(
    val all: List<String> = emptyList(),
    val live: Set<String> = emptySet(),
    /** Awake profiles, most recently used first. */
    val recent: List<String> = emptyList(),
    val active: String? = null,
    val previous: String? = null,
    /** Address per profile: the page's for an awake one, the last one visited for an asleep one. */
    val sites: Map<String, String> = emptyMap(),
    val titles: Map<String, String> = emptyMap(),
    /** A link from another app, or from "Open in another profile", waiting for the user to pick a profile. */
    val pending: String? = null,
    val bookmarks: List<Bookmark> = emptyList(),
    /** The page new profiles start on, or null for the search page. */
    val home: String? = null,
    /** The pages the profile on screen visited, newest first. */
    val history: List<Bookmark> = emptyList(),
    /** How far the page on screen has loaded, 0-100. */
    val progress: Int = 0,
    /** Searches go to Google instead of DuckDuckGo. */
    val google: Boolean = false,
    val loading: Set<String> = emptySet(),
    val pinned: Set<String> = emptySet(),
    val lite: Set<String> = emptySet(),
    val freeMb: Long = 0,
    val floorMb: Long = 0,
    val message: String? = null,
    val snapshots: Long = 0,
    val supported: Boolean = true,
    /** Per profile that has a proxy: like "socks5 host:1080". */
    val proxies: Map<String, String> = emptyMap(),
    /** Per profile whose proxy has been tried lately: whether it answered. */
    val proxyHealth: Map<String, Boolean> = emptyMap(),
    /** Text size of the profile on screen, in percent. */
    val zoom: Int = 100,
    /** Bytes through wisp's helper this run, and over every run, per profile; `dataAll` is every profile ever, deleted ones too. */
    val dataSession: Map<String, Long> = emptyMap(),
    val dataTotal: Map<String, Long> = emptyMap(),
    val dataSessionAll: Long = 0,
    val dataAll: Long = 0,
    /** Whether traffic goes through the helper now, so it is counted: some profile has or had a proxy in this run, counting is on for all, or wisp looks names up. */
    val counting: Boolean = false,
    val countAll: Boolean = false,
    /** The page on screen: its site shows no ads, and how many requests for ads and trackers were stopped. */
    val adsBlocked: Boolean = true,
    val stopped: Int = 0,
    /** Who looks names up for profiles without a proxy (see [dnsLabel]): a DNS over HTTPS address, or null for the phone. */
    val dns: String? = null,
    /** Pull down at the top of a page to reload it. */
    val pullRefresh: Boolean = true,
    val scripts: List<ScriptInfo> = emptyList(),
    val offer: ScriptOffer? = null,
    /** The menu commands of the scripts on the page on screen, as last read. */
    val commands: List<ScriptCommand> = emptyList(),
    /** What the script screen is waiting for (fetching @require files, an update), or null. */
    val scriptBusy: String? = null,
    /** The newer version of wisp that is out, if the user has not dismissed it. */
    val update: String? = null,
    val updating: Boolean = false,
    val updateChecks: Boolean = true,
    /** Whether the script button is there, the websites it always runs on, and whether it runs on the page on screen. */
    val scriptButton: Boolean = true,
    val scriptSites: List<String> = emptyList(),
    val scriptRunning: Boolean = false,
    /** The Share sheet, and a shared profile that someone sent. */
    val shareOut: ShareOut? = null,
    val shareIn: ShareIn? = null,
    val shareMany: ShareMany? = null,
    val account: AccountState = AccountState(),
)

/**
 * Every awake profile's page, kept for the life of the process (not of an activity), so pages keep
 * running when the app is closed. Main thread only. `keeper`: start the foreground service.
 */
class Hub(private val app: Application, val profiles: Profiles, private val rules: Rules, private val keeper: Boolean) : PageEvents {
    private class Live(val page: Page, var used: Long, val history: MutableList<Bookmark>) { var loading = true; var title = ""; var progress = 0 }

    private val main = Handler(Looper.getMainLooper())
    private val context = MutableContextWrapper(app)
    private val live = LinkedHashMap<String, Live>()
    private var active: String? = null
    private var previous: String? = null
    private var tick = 0L
    private var message: String? = null
    private var died = 0
    private var snapshots = 0L
    private var freeKb = 0L
    private var floorKb = 0L
    private val pinned = profiles.names().filter { profiles.flag(it, Profiles.PINNED) }.toMutableSet()
    private val lite = profiles.names().filter { profiles.flag(it, Profiles.LITE) }.toMutableSet()
    private var restored = false
    private var restoring = false
    private var pending: String? = null
    // Asleep profiles' addresses, kept in memory: reading a file per profile on every state change is too slow.
    private val lastUrls = HashMap<String, String>().also { m -> profiles.names().forEach { n -> profiles.lastUrl(n)?.let { m[n] = it } } }
    private val bookmarks = profiles.bookmarks().toMutableList()
    // Proxy per profile: WebView has one app-wide setting, so it points at wisp's loopback Forwarder, which routes by profile.
    private val proxyStore = ProxyStore(app)
    private val proxies = ConcurrentHashMap<String, ProxySpec>().also { m ->
        profiles.names().forEach { n -> proxyStore.load(n).takeIf { it.kind != ProxyKind.None }?.let { m[n] = it } }
    }
    // Profiles that were given a proxy and not set back to None by the user (a file in their folder). They never go direct,
    // even if the proxy settings above are lost or cannot be read; nothing but the user's own None removes the lock.
    private val locked: MutableSet<String> = ConcurrentHashMap.newKeySet<String>().also { s ->
        profiles.names().forEach { n ->
            // Profiles given a proxy before the lock existed get theirs now.
            if (proxies.containsKey(n) && !profiles.flag(n, PROXY_LOCK)) runCatching { profiles.setFlag(n, PROXY_LOCK, true) }
            if (profiles.flag(n, PROXY_LOCK) || proxies.containsKey(n)) s.add(n)
        }
    }
    /** Which profile each forwarder login means now. The login is the id of the profile's WebView data, never its name: WebView
     *  repeats a login long after it was given one, when the name may already belong to another profile. */
    private val owners = ConcurrentHashMap<String, String>()
    internal fun isProxied(name: String) = proxies.containsKey(name) || name in locked
    private val health = ConcurrentHashMap<String, Boolean>()
    private val strikes = HashMap<String, Int>() // failed proxy tests in a row (main thread only)
    private val bytesAtTest = HashMap<String, Long>() // a profile's traffic when its last test started (main thread only)
    private val testing = HashSet<String>() // proxies being tried right now (main thread only)
    private val healthTick: Runnable = Runnable { checkProxies(); if (proxies.isNotEmpty()) main.postDelayed(healthTick, HEALTH_MS) }
    private val looks = HashMap<String, Look>()
    val traffic = Traffic()
    private val dataBase = HashMap<String, Long>() // bytes of earlier runs, read from the profile's folder on first use
    private var dataBaseAll = profiles.setting("data_total") ?: 0L
    private var dataTicks = 0
    private val dataTick: Runnable = Runnable {
        if (traffic.dirty) { traffic.dirty = false; publish() }
        if (++dataTicks % 6 == 0) saveData() // every 30 s, and when a profile sleeps
        main.postDelayed(dataTick, DATA_MS)
    }
    @Volatile private var doh: Doh? = profiles.dns()?.let { Doh(it) } // null: the phone's own DNS
    private val lastFail = ConcurrentHashMap<String, Pair<String, String>>() // per profile without a proxy: the last site that could not be reached, and why
    private var pageNote: Triple<String, String, Long>? = null // the profile whose page did not load, what wisp said about it, and when
    private val unsaved = LinkedHashSet<String>() // profiles whose cookies may not be on the disk yet (main thread only)
    private val saver = Executors.newSingleThreadExecutor { r -> Thread(r, "wisp-logins").apply { isDaemon = true } }
    private val saveTick: Runnable = Runnable { saveLogins(unsaved.toList()) }
    private var forwarder: Forwarder? = null
    private var overrideOn = false // WebView has been told to use the forwarder
    private var loginAnswered = false // WebView has answered a forwarder login this run
    private var proxyWait = false // handed to WebView, not yet confirmed: no page loads until it is
    private var proxyFailed = false // set but could not be applied: no page loads, rather than loading unproxied
    private var proxyGen = 0
    private val proxyTimeout = Runnable {
        proxyWait = false; proxyFailed = true
        message = "WebView did not confirm the proxy, so wisp is not loading pages. Save a profile's proxy again, or set it to None."
        publish()
    }
    // ---- userscripts, pull to refresh and updates (state) ----
    val scripts = ScriptStore(File(app.filesDir, "scripts"))
    private var offer: ScriptOffer? = null
    private var commands: List<ScriptCommand> = emptyList() // here: publish() runs before the class is through
    private var scriptBusy: String? = null
    private var offerGen = 0
    private var fullscreenOn = false
    // ---- the script button and the console (state) ----
    // Either that cannot be read: it may say "off", so nothing runs, and nothing is written over it.
    private var buttonOn = runCatching { profiles.setting("script_button") != 0L }.getOrDefault(false)
    private var buttonSites = runCatching { profiles.scriptSites() }.getOrDefault(emptyList())
    /** Per profile: what a click of the button chose, and on which website. Gone when the profile leaves it. */
    private val clicked = HashMap<String, Pair<String, Boolean>>()
    private val _consoleSeq = MutableStateFlow(0L)
    /** Changes when a console has a new line. */
    val consoleSeq: StateFlow<Long> = _consoleSeq
    private var consoleQueued = false
    private val consoleTick = Runnable { consoleQueued = false; _consoleSeq.value++ }
    internal var updateSite = UPDATE_SITE
    private var release: Release? = null
    private var dismissedUpdate: String? = null
    private var downloadId = -1L
    private var updating = false
    private val updateTick: Runnable = Runnable { checkUpdate(); main.postDelayed(updateTick, UPDATE_MS) }
    private val downloadTick: Runnable = Runnable { watchDownload() }
    /** Sending a profile to someone, and taking one in. */
    val sharing = Sharing(app, context, this)
    val account = Account(app, context, this)
    private val _state = MutableStateFlow(HubState())
    val state: StateFlow<HubState> = _state
    var host: HubHost? = null
    fun active(): String? = active
    /** Awake right now. The state is published a moment later, so the keeper asks here. */
    fun awake(): Int = live.size

    init { measure(); if (keeper && updatesOn()) main.postDelayed(updateTick, 4000); if (wantOverride()) applyOverride(); if (proxies.isNotEmpty()) main.postDelayed(healthTick, 5000); main.postDelayed(dataTick, DATA_MS); publish() }

    /** Pages show popups (selects, alerts) through their context: point it at the activity while there is one. */
    fun attachActivity(a: Activity) { context.baseContext = a }
    fun detachActivity() { context.baseContext = app }

    fun pageOf(name: String): WebView? = live[name]?.page?.view

    // ---- opening, switching, sleeping ----

    fun open(name: String) {
        if (proxyWait) { main.postDelayed({ open(name) }, 50); return } // the proxy setting is being confirmed (at most 5 s)
        if (!Engine.supported()) {
            message = "Update Android System WebView from the Play Store: this one cannot keep profiles apart."
            return publish()
        }
        if (!validName(name)) {
            message = "Names use letters, digits, - and _ only."
            return publish()
        }
        if (account.pending(name) && !account.openWithout(name)) return account.place(name) {
            if (!profiles.exists(name)) return@place // renamed or deleted meanwhile: there is nothing to open
            if (!account.pending(name)) open(name)
            else if (account.tell(name)) say("Could not put $name's site data in place. Open it again to open it without: your account keeps its copy.")
            else say("Could not put $name's logins in place.")
        }
        val link = pending
        val wasAwake = live.containsKey(name)
        runCatching { wake(name, link) }.onFailure {
            message = "Could not open $name: ${it.message}"
            return publish()
        }
        if (link != null) { pending = null; if (wasAwake) live[name]?.page?.view?.loadUrl(link) }
        show(name)
        evict()
        publish()
    }

    private fun wake(name: String, first: String? = null) {
        if (live.containsKey(name)) return
        requireNetwork(name)
        check(!account.pending(name)) { "its logins are still being put in place." }
        profiles.create(name)
        account.touched(name)
        val page = Engine.create(context, name, profiles.engineId(name), profiles.fpSeed(name), rules, name in lite, lookOf(name), isProxied(name), this)
        page.adsOn = profiles.adsOn(name)
        live[name] = Live(page, 0, profiles.history(name).toMutableList())
        guarded("userscripts") { installScriptsIn(name, page) }
        if (proxies.containsKey(name)) checkProxies(name)
        try { page.view.loadUrl(first ?: profiles.lastUrl(name) ?: profiles.home() ?: if (google()) GOOGLE else HOME) } catch (e: Throwable) {
            live.remove(name); runCatching { page.view.destroy() }; throw e
        }
        guarded("saveAwake") { saveAwake() }
        keeperUpdate()
    }

    /** Throws unless pages of `name` can load without going direct when they must not. Every load for a profile asks first. */
    private fun requireNetwork(name: String) {
        check(!proxyFailed && !proxyWait) { "the proxy is not ready, so no page loads. See the profile's Network settings." }
        if (overrideOn && forwarder?.isUp() != true) { // fail closed: with the override on, no forwarder means no page, never a direct one
            applyOverride()
            throw IllegalStateException("wisp's proxy helper stopped, so no page loads. It is restarting: try again in a moment.")
        }
        if (isProxied(name) && !overrideOn) throw IllegalStateException("the proxy is not in place, so this profile loads nothing.")
        if (isProxied(name)) Wall.raise()?.let { throw IllegalStateException(it) }
    }

    private fun show(name: String) {
        if (active != name) {
            active?.let { snapshot(it); host?.closeQuestions(it) }
            previous = active
            active = name
        }
        live[name]?.used = ++tick
        message = null
        saveAwake()
    }

    /** Put a profile to sleep: its address and a snapshot are kept, its page is destroyed, its login stays. */
    fun sleep(name: String) {
        val l = live[name] ?: return
        guarded("saveData") { saveData() }
        l.page.view.url?.takeIf { it.startsWith("http") }?.let { lastUrls[name] = it; profiles.setLastUrl(name, it) }
        snapshot(name)
        drop(name)
        saveLogins(listOf(name))
        publish()
    }

    /** WebView writes cookies to the disk up to 30 seconds late. If Android stops wisp before that, a new login is gone. */
    private fun loginsChanged(name: String) { if (unsaved.isEmpty()) main.postDelayed(saveTick, LOGIN_MS); unsaved.add(name) }

    /** Write the cookies of these profiles to the disk now: all awake ones when wisp leaves the screen. */
    fun saveLogins(names: Collection<String> = live.keys.toList()) {
        unsaved.removeAll(names.toSet())
        for (n in names) {
            val cm = runCatching { profiles.existingEngineId(n)?.let { ProfileStore.getInstance().getProfile(it)?.cookieManager } }.getOrNull() ?: continue
            saver.execute { runCatching { cm.flush() } } // it waits for the disk
        }
    }

    private fun drop(name: String) {
        val l = live.remove(name) ?: return
        clicked.remove(name)
        guarded("flushValues") { l.page.bridge?.flush() }
        guarded("removeView") { (l.page.view.parent as? ViewGroup)?.removeView(l.page.view) }
        l.page.view.destroy() // first: a dead WebView must never be left alive by a later failure
        guarded("touched") { account.touched(name) } // what was signed in to while it was awake is still to be backed up
        if (active == name) { active = null; fullscreenOn = false; host?.showFullscreen(null, null); host?.closeQuestions(name) }
        guarded("saveAwake") { saveAwake() }
        guarded("keeperUpdate") { keeperUpdate() }
    }

    fun sleepAll() {
        live.keys.filter { it != active && it !in pinned }.forEach { sleep(it) }
    }

    /** Sleep every awake profile, pinned and active too (the notification's "Sleep all"). */
    fun sleepEverything() { live.keys.toList().forEach { sleep(it) } }

    fun delete(name: String) = delete(name, forAccount = false)

    private fun delete(name: String, forAccount: Boolean) {
        if (!profiles.exists(name)) return
        val id = profiles.engineId(name)
        if (!forAccount) account.deleting(name)
        drop(name)
        if (previous == name) previous = null
        cutOff(name, forget = true)
        pinned.remove(name); lite.remove(name); lastUrls.remove(name); looks.remove(name); dataBase.remove(name)
        dataBaseAll += traffic.session(name); traffic.forget(name) // the profile goes, its bytes stay in the grand total
        guarded("saveData") { saveData() }
        profiles.delete(name)
        scripts.forgetProfile(name)
        forgetProxy(name)
        deleteEngine(id)
        publish()
    }

    fun rename(old: String, new: String): Boolean {
        if (!validName(new) || profiles.exists(new) || !profiles.exists(old)) {
            message = when {
                !validName(new) -> "Names use letters, digits, - and _ only."
                !profiles.exists(old) -> "No profile named $old."
                else -> "A profile named $new already exists."
            }
            publish(); return false
        }
        val wasAwake = live.containsKey(old)
        val wasActive = active == old
        if (wasAwake) sleep(old) // the page's callbacks carry its old name
        if (!profiles.rename(old, new)) {
            if (wasActive) open(old) else if (wasAwake) guarded("wake after failed rename") { wake(old) }
            message = "Could not rename $old." // set after open(), which clears the message
            publish(); return false
        }
        scripts.renameProfile(old, new)
        proxies.remove(old)?.let { proxies[new] = it; proxyStore.rename(old, new) }
        if (locked.remove(old)) locked.add(new) // the lock file moved with the folder
        account.touched(new)
        for ((id, n) in owners) if (n == old) owners[id] = new // last: until here its connections are refused
        health.remove(old); looks.remove(old)?.let { looks[new] = it }
        dataBase.remove(old)?.let { dataBase[new] = it }; traffic.rename(old, new)
        for (set in listOf(pinned, lite)) if (set.remove(old)) set.add(new)
        if (previous == old) previous = new
        lastUrls.remove(old)?.let { lastUrls[new] = it }
        if (wasActive) open(new) else if (wasAwake) { guarded("wake after rename") { wake(new) }; publish() } else publish()
        return true
    }

    fun setPinned(name: String, on: Boolean) {
        account.touched(name)
        profiles.setFlag(name, Profiles.PINNED, on)
        if (on) pinned.add(name) else pinned.remove(name)
        if (!on) evict()
        publish()
    }

    fun lookOf(name: String): Look = looks.getOrPut(name) { profiles.look(name) }

    /** Text size for one profile, applied to its page at once. */
    fun setZoom(name: String, percent: Int) {
        if (!profiles.exists(name)) return
        account.touched(name)
        val look = lookOf(name).copy(zoom = percent)
        runCatching { profiles.setLook(name, look) }.onSuccess { looks[name] = look; live[name]?.page?.view?.settings?.textZoom = percent }
        publish()
    }

    /** Step the text size of the profile on screen through [ZOOMS]. */
    fun cycleZoom() { active?.let { setZoom(it, nextZoom(lookOf(it).zoom)) } }

    /** Browser identity and language. An awake profile is put to sleep and woken again: both are read when its page is made. */
    fun setLook(name: String, look: Look, note: String? = null) {
        if (!profiles.exists(name)) return
        account.touched(name)
        runCatching { profiles.setLook(name, look) }.onFailure { message = "Could not save: ${it.message}"; return publish() }
        looks[name] = look
        val wasAwake = live.containsKey(name)
        val wasActive = active == name
        if (wasAwake) sleep(name)
        if (wasActive) open(name) else if (wasAwake) { guarded("wake after look") { wake(name) }; publish() } else publish()
        if (note != null) { message = note; publish() }
    }

    /** Find where the profile's proxy comes out on the internet and make the profile's timezone follow it. */
    fun matchProxy(name: String) {
        val spec = proxies[name] ?: run { message = "$name has no proxy."; return publish() }
        message = "$name: looking up where its proxy comes out..."; publish()
        Thread {
            val (exit, why) = ProxyNet.exitInfo(spec)
            main.post {
                if (proxies[name] !== spec) return@post // the proxy changed meanwhile
                if (exit == null) { message = "$name: could not find the proxy's timezone. $why"; return@post publish() }
                val where = exit.ip + if (exit.country.isNotEmpty()) " (${exit.country})" else ""
                val geo = if (exit.lat != null && exit.lon != null) "%.4f,%.4f".format(java.util.Locale.ROOT, exit.lat, exit.lon).takeIf { validGeo(it) } ?: "" else ""
                setLook(name, lookOf(name).copy(tz = "auto", tzAuto = exit.zone, geo = geo), "$name: its proxy comes out at $where, so its timezone is ${exit.zone}.")
            }
        }.apply { isDaemon = true }.start()
    }

    /** Write profile `name` as a zip file to `out`, closing it. */
    fun exportProfile(name: String, out: java.io.OutputStream) {
        message = runCatching { ProfileBundle.export(profiles, name, proxyOf(name), out); "Saved $name as a file. It holds settings and history, not logins. To send the logins too, use Share profile." }
            .getOrElse { "Could not save $name: ${it.message}" }
        publish()
    }

    /** Make a profile from a file written by [exportProfile]. */
    fun importProfile(input: java.io.InputStream) {
        val got = runCatching { input.use { ProfileBundle.import(profiles, it) } }.getOrElse { message = "Could not import: ${it.message}"; return publish() }
        val n = got.name
        if (profiles.flag(n, PROXY_LOCK) && !ProxyNet.supported()) { profiles.delete(n); return say("Not imported: $NO_PROXY_HERE") }
        noticeNew(n)
        val err = if (got.proxy.kind != ProxyKind.None) setProxy(n, got.proxy) else null
        message = "Imported as $n. It starts signed out." + (if (got.proxy.kind != ProxyKind.None && err == null) " Its proxy needs the password again (Network)." else "") + (err?.let { " Proxy not set: $it" } ?: "")
        publish()
    }

    /** A profile's folder was filled in from a file or a share: pick up its flags. The proxy lock first of all. */
    private fun noticeNew(n: String) {
        if (profiles.flag(n, PROXY_LOCK)) { locked.add(n); applyOverride() } // also when it is on: only the strict one keeps a locked profile off this phone's own addresses
        if (profiles.flag(n, Profiles.PINNED)) pinned.add(n)
        if (profiles.flag(n, Profiles.LITE)) lite.add(n)
        profiles.lastUrl(n)?.let { lastUrls[n] = it }
    }

    /** The proxy with its password: only for the profile's own connections and for a share the user asked for. */
    internal fun secretProxyOf(name: String): ProxySpec = proxies[name] ?: ProxySpec()

    internal fun historyOf(name: String): List<Bookmark> = live[name]?.history?.toList() ?: profiles.history(name)

    internal fun say(text: String) { message = text; publish() }

    /**
     * Make a profile from one that was shared, without its logins yet and without loading anything. Returns its name. The lock is
     * on before the proxy is tried: if the proxy cannot be set here, the profile loads nothing instead of going direct.
     */
    internal fun adopt(got: SharedProfile): String {
        check(!got.locked || ProxyNet.supported()) { NO_PROXY_HERE } // else its lock would stop every other profile here too
        val n = ProfileBundle.freeName(profiles, got.name)
        try {
            if (got.locked) profiles.createLocked(n, PROXY_LOCK) else profiles.create(n)
            got.seed?.let { profiles.fileOf(n, "fp_seed").writeBytes(it) }
            ProfileBundle.applySettings(profiles, n, got.files.keys) { got.files[it].orEmpty() }
            profiles.saveHistory(n, got.history)
        } catch (e: Exception) { profiles.delete(n); throw e }
        noticeNew(n)
        if (got.proxy.kind != ProxyKind.None) setProxy(n, got.proxy)?.let { message = "$n: its proxy could not be set, so it loads nothing. $it" }
        return n
    }

    /** Cookies the user pasted, into profile `name`: from a cookie extension, a cookies.txt, or a plain "a=1; b=2" line for `site`. Returns why not, or null. */
    fun importCookies(name: String, text: String, site: String): String? {
        val at = site.trim().let { if ("://" in it) it else "https://$it" }.takeIf { '.' in hostOf(it).orEmpty() }
        val list = parseCookieText(text, at, System.currentTimeMillis() / 1000)
        if (list.isEmpty()) return "wisp found no cookies in that. It reads the JSON a cookie extension exports, a cookies.txt file, or name=value pairs with the site filled in."
        // A backup reads logins that are still waiting from their record, so they go in first and the new cookies join them there.
        if (account.pending(name)) {
            account.place(name) {
                if (account.pending(name)) say("Could not put $name's logins in place, so no cookies were added.")
                else if (profiles.exists(name)) importCookies(name, text, site)?.let(::say)
            }
            return null
        }
        val cm = try { ProfileStore.getInstance().getOrCreateProfile(profiles.engineId(name)).cookieManager } catch (e: Throwable) { return "Could not open the profile: ${e.message}" }
        account.touched(name)
        ProfileData.putCookies(cm, list) { n ->
            account.touched(name) // a backup that ran meanwhile did not have them
            live[name]?.page?.view?.reload()
            say(if (n == list.size) "Added ${plural(n, "cookie")} to $name." else "Added $n of ${plural(list.size, "cookie")} to $name. WebView refused the others.")
        }
        return null
    }

    fun setLite(name: String, on: Boolean) {
        account.touched(name)
        profiles.setFlag(name, Profiles.LITE, on)
        if (on) lite.add(name) else lite.remove(name)
        live[name]?.page?.let { it.lite = on; it.view.reload() } // applies from the next load
        publish()
    }

    /** Stop ads and trackers on the site that `name` shows now, or let it have them (some sites do not work without). */
    fun setAdsBlocked(name: String, blocked: Boolean) {
        val page = live[name]?.page ?: return
        val here = site(hostOf(page.url) ?: return)
        val sites = if (blocked) page.adsOn - here else page.adsOn + here
        runCatching { profiles.setAdsOn(name, sites) }.onFailure { return say("Could not save: ${it.message}") }
        page.adsOn = sites
        account.touched(name)
        page.view.reload()
        publish()
    }

    // ---- the account ----

    internal fun isAwake(name: String) = live.containsKey(name)

    /** What a record holds of profile `name`, apart from its logins. `called` is its name in the account. */
    internal fun pack(name: String, called: String, cookies: List<WebCookie>, storage: Map<String, Map<String, String>>): SharedProfile {
        val files = SharedProfile.FILES.mapNotNull { f -> profiles.fileOf(name, f).takeIf { it.isFile }?.let { f to it.readText().trim() } }.toMap()
        // Without its password it is no proxy to tell the account of: locked and without one keeps what the account has.
        val proxy = if (proxyUnread(name)) ProxySpec() else secretProxyOf(name)
        return SharedProfile(called, cookies, storage, historyOf(name).take(200), files, profiles.fpSeed(name), proxy, isProxied(name))
    }

    /**
     * Put a record's settings on profile `name`, a new one or one that was changed on another device. An existing one loses its
     * page and its old logins first. A profile with a proxy is locked before the proxy is tried, so it never goes direct.
     */
    internal fun applyRecord(name: String, got: SharedProfile, adsOn: Set<String>, isNew: Boolean, keepProxy: Boolean = false) {
        val wasActive = active == name
        val lock = got.locked || got.proxy.kind != ProxyKind.None
        if (isNew) { if (lock) profiles.createLocked(name, PROXY_LOCK) else profiles.create(name) } else {
            drop(name)
            profiles.existingEngineId(name)?.let { profiles.forgetEngineId(name); deleteEngine(it) }
            for (f in listOf(Profiles.PINNED, Profiles.LITE, "last_url")) profiles.fileOf(name, f).delete()
        }
        if (lock) lockProxy(name)
        got.seed?.let { profiles.fileOf(name, "fp_seed").writeBytes(it) }
        ProfileBundle.applySettings(profiles, name, got.files.keys) { got.files[it].orEmpty() }
        profiles.saveHistory(name, got.history)
        profiles.setAdsOn(name, adsOn)
        looks.remove(name); lastUrls.remove(name); pinned.remove(name); lite.remove(name)
        noticeNew(name)
        if (got.proxy.kind != ProxyKind.None) setProxy(name, got.proxy)?.let { message = "$name: its proxy could not be set, so it loads nothing. $it" }
        else if (!lock && !keepProxy && (proxies.containsKey(name) || name in locked)) setProxy(name, ProxySpec())
        if (wasActive) message = "$name was changed on another device. Open it again."
        publish()
    }

    /** `name` loads nothing until it has a proxy. */
    internal fun lockProxy(name: String) { profiles.setFlag(name, PROXY_LOCK, true); locked.add(name) }

    /** Take profiles off this phone because they are with the account: the server is not told to delete them. */
    internal fun forgetAccountProfiles(names: List<String>, keepShared: Boolean = false) {
        for (n in names) delete(n, forAccount = true)
        if (profiles.names().isEmpty()) {
            // What the server never got of these stays, and joins the account at the next login.
            if (!keepShared) { bookmarks.clear(); profiles.saveBookmarks(bookmarks); profiles.setHome(null); setGoogle(false) }
            pending = null
        }
        publish()
    }

    internal fun sharedContent(base: String?) = AccountRecord.writeShared(bookmarks, profiles.home(), if (google()) "google" else "duckduckgo", base)

    /** `merge`: this phone is joining the account, so what it had stays beside the account's. */
    internal fun applyShared(got: AccountRecord.Shared, merge: Boolean) {
        val all = if (merge) (got.bookmarks + bookmarks).distinctBy { it.url } else got.bookmarks
        bookmarks.clear(); bookmarks.addAll(all); profiles.saveBookmarks(bookmarks)
        if (!merge || got.home != null) profiles.setHome(got.home)
        profiles.setSetting("google", if (got.search == "google") 1 else null)
        publish()
    }

    // ---- the page on screen ----

    private fun current(): WebView? = active?.let { live[it]?.page?.view }

    private fun google() = profiles.setting("google") == 1L
    fun setGoogle(on: Boolean) { profiles.setSetting("google", if (on) 1 else null); publish() }
    fun go(input: String) { if (!sharing.offer(input, active)) addressOf(input, google())?.let { current()?.loadUrl(it) } }
    fun reload() { current()?.reload() }
    fun forward() { current()?.takeIf { it.canGoForward() }?.goForward() }
    fun currentUrl(): String? = current()?.url?.takeIf { it.startsWith("http") }

    /** Step to the next (+1) or previous (-1) awake profile, in name order, wrapping round. */
    fun cycle(step: Int) {
        val names = live.keys.sorted()
        if (names.size < 2) return
        val i = names.indexOf(active).coerceAtLeast(0)
        open(names[Math.floorMod(i + step, names.size)])
    }

    /** Back to the profile that was on screen before this one. */
    fun openPrevious() { previous?.takeIf { profiles.exists(it) }?.let { open(it) } }

    /** Hold a link until the user picks the profile to open it in. `null` forgets it. */
    fun setPending(url: String?) { if (url != null && sharing.offer(url)) return; pending = url?.takeIf { it.startsWith("http://") || it.startsWith("https://") }; publish() }

    /** Save the page on screen, or forget it when it is saved already. */
    fun toggleBookmark() {
        val url = currentUrl() ?: return
        if (!bookmarks.removeAll { it.url == url }) bookmarks.add(0, Bookmark(url, active?.let { live[it]?.title }.orEmpty()))
        profiles.saveBookmarks(bookmarks)
        publish()
    }

    fun removeBookmark(url: String) { if (bookmarks.removeAll { it.url == url }) { profiles.saveBookmarks(bookmarks); publish() } }

    /** Forget one page of the history of the profile on screen. */
    fun removeHistory(url: String) {
        val name = active ?: return
        val l = live[name] ?: return
        if (l.history.removeAll { it.url == url }) { profiles.saveHistory(name, l.history); publish() }
    }

    /** Forget every page the profile on screen visited. Its logins stay. */
    fun clearHistory() {
        val name = active ?: return
        val l = live[name] ?: return
        l.history.clear()
        profiles.saveHistory(name, l.history)
        publish()
    }

    /** New profiles start on `url`; `null` goes back to the search page. */
    fun setHome(url: String?) { profiles.setHome(url); publish() }

    /**
     * Sign a profile out of every site. It gets a new, empty WebView profile, so nothing can be left behind: not cookies, site
     * storage or cache, and not a site's background workers either. Its name, settings and last address stay.
     */
    fun clearData(name: String) {
        if (!profiles.exists(name)) return
        account.signedOut(name)
        val wasAwake = live.containsKey(name)
        val wasActive = active == name
        if (wasAwake) sleep(name)
        cutOff(name, forget = true) // the old data's workers are not this profile any more
        val note = runCatching {
            profiles.existingEngineId(name)?.let { old ->
                profiles.forgetEngineId(name)
                // The old one is emptied now and deleted as soon as WebView lets go of it (at the latest when wisp next starts).
                guarded("empty the old data") { ProfileStore.getInstance().getProfile(old)?.let { it.cookieManager.removeAllCookies(null); it.cookieManager.flush(); it.webStorage.deleteAllData() } }
                deleteEngine(old)
            }
            profiles.saveHistory(name, emptyList())
            profiles.snapshot(name).delete(); snapshots++
            "Cleared $name: it is signed out of every site."
        }.getOrElse { "Could not clear $name: ${it.message}" }
        if (wasActive) open(name) else if (wasAwake) guarded("wake after clear") { wake(name) }
        say(note)
    }

    /** WebView may still hold a profile for a moment after its last page is destroyed: retry once later. */
    private fun deleteEngine(id: String) {
        if (runCatching { ProfileStore.getInstance().deleteProfile(id) }.isFailure) main.postDelayed({ runCatching { ProfileStore.getInstance().deleteProfile(id) } }, 2000)
    }

    fun canGoBack(): Boolean = current()?.canGoBack() == true
    fun back(): Boolean = current()?.takeIf { it.canGoBack() }?.let { it.goBack(); true } ?: false
    fun find(text: String, forward: Boolean) {
        val v = current() ?: return
        if (forward) v.findAllAsync(text) else v.findNext(false)
    }
    fun findNext(forward: Boolean) { current()?.findNext(forward) }
    fun findClear() { current()?.clearMatches() }

    /** Put the active page, and only it, into `frame`. Called by the browser screen on every state change. */
    fun mount(frame: FrameLayout) {
        val view = current()
        for (i in frame.childCount - 1 downTo 0) {
            val child = frame.getChildAt(i)
            if (child !== view) frame.removeViewAt(i)
        }
        if (view != null && view.parent !== frame) {
            (view.parent as? ViewGroup)?.removeView(view)
            frame.addView(view, FrameLayout.LayoutParams(FrameLayout.LayoutParams.MATCH_PARENT, FrameLayout.LayoutParams.MATCH_PARENT))
        }
    }

    /** Snapshot the page on screen, so its card shows it once the switcher covers it. */
    fun snapshotActive() { active?.let { snapshot(it) } }

    /** Take the page out of its frame, so a destroyed activity does not stay referenced by it. */
    fun unmount() { current()?.let { (it.parent as? ViewGroup)?.removeView(it) } }

    private fun snapshot(name: String) {
        val view = live[name]?.page?.view ?: return
        if (!view.isAttachedToWindow || view.width == 0 || view.height == 0) return
        runCatching {
            val full = view.drawToBitmap(Bitmap.Config.RGB_565)
            val small = Bitmap.createScaledBitmap(full, full.width / 3, full.height / 3, true)
            profiles.snapshot(name).outputStream().use { small.compress(Bitmap.CompressFormat.JPEG, 70, it) }
            snapshots++
        }
    }

    // ---- memory ----

    private fun measure() {
        val am = app.getSystemService(Context.ACTIVITY_SERVICE) as ActivityManager
        val mi = ActivityManager.MemoryInfo().also { am.getMemoryInfo(it) }
        freeKb = mi.availMem / 1024
        floorKb = (profiles.setting("floor_mb") ?: (mi.threshold / (1024 * 1024) + 400)) * 1024
    }

    private fun limits() = Limits((profiles.setting("max_live") ?: 0).toInt(), floorKb, freeKb, 0)

    private fun evict() {
        measure()
        val awake = live.map { (n, l) -> Awake(n, l.used, n in pinned) }
        val names = Pool.toSleep(awake, active, limits())
        for (n in names) sleep(n)
        if (names.isNotEmpty()) {
            message = "Low on memory: put ${names.joinToString()} to sleep. Tap a profile to wake it."
            publish()
        }
        main.removeCallbacks(check)
        if (live.isNotEmpty()) main.postDelayed(check, 10_000)
    }

    private val check = Runnable { evict(); publish() }

    /** Android asks for memory back: sleep the least recently used, more the harder it asks. */
    fun onTrim(level: Int) {
        evict() // Android 14+ only sends UI_HIDDEN and BACKGROUND, so always measure and enforce the floor
        val share = when {
            level >= ComponentCallbacks2.TRIM_MEMORY_COMPLETE -> 2
            level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> 2
            level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> 4
            else -> return
        }
        val candidates = live.filter { (n, _) -> n != active && n !in pinned }.entries.sortedBy { it.value.used }
        val n = (candidates.size + share - 1) / share
        candidates.take(n).forEach { sleep(it.key) }
        if (n > 0) { message = "Android asked for memory: put $n profiles to sleep."; publish() }
    }

    // ---- start-up ----

    /** Wake the profiles that were awake last time, a few at a time, while RAM allows. Once per process. */
    fun restore() {
        if (restored || !Engine.supported() || proxyFailed) return
        if (proxyWait) { main.postDelayed({ restore() }, 50); return } // the saved proxy must be in place before any page loads
        restored = true
        runCatching {
            val keep = profiles.engineIds() + Profile.DEFAULT_PROFILE_NAME // throws rather than leave one out
            val store = ProfileStore.getInstance()
            store.allProfileNames.filter { it !in keep }.forEach { runCatching { store.deleteProfile(it) } }
        }
        val order = Pool.wakeOrder(profiles.lastAwake(), pinned.toList())
        fun next(rest: List<String>) {
            measure()
            if (rest.isEmpty() || !Pool.canWake(limits(), live.size)) {
                restoring = false; guarded("saveAwake") { saveAwake() }
                evict(); return publish()
            }
            val name = rest.first()
            if (profiles.exists(name)) { // deleted or renamed meanwhile: do not recreate it empty
                runCatching { wake(name) }
                // Earlier in the list means used more recently: it must stay awake longer than the ones after it.
                live[name]?.let { if (it.used == 0L) it.used = rest.size.toLong() }
                publish()
            }
            main.postDelayed({ next(rest.drop(1)) }, 400)
        }
        restoring = true
        tick = order.size.toLong()
        // Back on the page that was on screen last time, before the rest wake up behind it.
        profiles.lastAwake().firstOrNull()?.let { last ->
            measure()
            if (active == null && Pool.canWake(limits(), live.size)) {
                runCatching { wake(last) }
                if (live.containsKey(last)) show(last)
                publish()
            }
        }
        next(order)
    }

    // Not while waking last time's profiles one by one: a stop half way would forget the rest.
    private fun saveAwake() { if (!restoring) writeAwake() }
    private fun writeAwake() = profiles.saveAwake(live.entries.sortedByDescending { it.value.used }.map { it.key })

    // ---- keeper ----

    fun keeperUpdate() { if (keeper) KeeperService.update(app, live.size) }

    // ---- PageEvents ----

    // With no activity there is no window to show a page's dialog in.
    override fun isActive(profile: String) = profile == active && host != null
    override fun onLoading(profile: String, loading: Boolean) {
        val l = live[profile]
        l?.loading = loading
        if (loading) {
            host?.closeQuestions(profile, SystemClock.uptimeMillis() - NOTE_MS) // the page before this one asked them
            forgetNote(profile)
        }
        // A reload or a step back sends no new title: the end of the load counts as the visit too.
        if (l != null && !loading) { visited(profile, l, l.page.view.title.orEmpty()); loginsChanged(profile) }
        publish()
    }

    /** Newest first, each address once. */
    private fun visited(profile: String, l: Live, title: String) {
        val url = l.page.url.takeIf { it.startsWith("http") } ?: return
        if (l.history.firstOrNull() == Bookmark(url, title)) return
        l.history.removeAll { it.url == url }
        l.history.add(0, Bookmark(url, title))
        while (l.history.size > HISTORY_MAX) l.history.removeAt(l.history.size - 1)
        guarded("saveHistory") { profiles.saveHistory(profile, l.history) }
    }
    override fun onUrl(profile: String, url: String) {
        if (url.startsWith("http") && lastUrls[profile] != url) { lastUrls[profile] = url; profiles.setLastUrl(profile, url); loginsChanged(profile) }
        syncButton(profile)
        publish()
    }
    override fun onProgress(profile: String, percent: Int) { live[profile]?.progress = percent; if (profile == active) publish() }
    override fun onTitle(profile: String, title: String) {
        val l = live[profile] ?: return
        l.title = title
        visited(profile, l, title)
        publish()
    }
    override fun onLongPress(profile: String, link: String?, image: String?) { if (profile == active) host?.linkMenu(profile, link, image) }

    override fun onBadCertificate(profile: String, host: String) {
        if (profile != active) return
        message = "wisp did not open $host: its security certificate is not trusted."
        publish()
    }

    override fun onDied(profile: String, crashed: Boolean) {
        if (!live.containsKey(profile)) return
        drop(profile)
        saveLogins(listOf(profile))
        died++
        message = (if (crashed) "A page crashed" else "Android stopped pages to free memory") +
            ": $died profile(s) went to sleep. Tap one to reload it."
        main.removeCallbacks(resetDied)
        main.postDelayed(resetDied, 3000)
        publish()
    }

    private val resetDied = Runnable { died = 0 }

    override fun onExternal(profile: String, uri: Uri) { host?.openExternal(uri, profile.takeIf(::isProxied)) }
    // A page can send itself to a share link with no tap: it never takes the place of one that is waiting.
    override fun onShareLink(profile: String, url: String) { if (profile == active && sharing.incoming == null) sharing.offer(url, profile) }
    override fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams) =
        host?.chooseFiles(callback, params) ?: false
    override fun onPermission(profile: String, request: PermissionRequest) {
        val h = host
        if (h == null || profile != active) request.deny() else h.askPermission(profile, request)
    }
    override fun onPermissionGone(profile: String) { host?.closeQuestions(profile) }
    override fun onSiteLogin(profile: String, handler: HttpAuthHandler, host: String?) {
        val h = this.host
        val page = live[profile]?.page?.asked.orEmpty() // a page's own login is asked for before the page is there
        val name = host?.trim()?.lowercase()
        // Only the site of the page itself may ask, and only on screen. wisp's own helper never does: its login is answered elsewhere.
        if (h == null || profile != active || name == null || forwarder?.let { isForwarderHost(name, it.port) } == true || splitHostPort(name, 80)?.first != hostOf(page)) return handler.cancel()
        h.askLogin(profile, name, page.startsWith("https://")) { got -> if (got == null) handler.cancel() else handler.proceed(got.first, got.second) }
    }
    override fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?) {
        fullscreenOn = view != null && profile == active
        if (view == null) host?.showFullscreen(null, null)
        else if (profile == active) host?.showFullscreen(view, callback) ?: callback?.onCustomViewHidden()
        else callback?.onCustomViewHidden()
    }
    override fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String) {
        val data = url.startsWith("data:")
        if (!data && !url.startsWith("http://") && !url.startsWith("https://")) return say("$profile: this kind of download is not supported yet.")
        val cm = runCatching { ProfileStore.getInstance().getProfile(profiles.engineId(profile))?.cookieManager }.getOrNull()
        // Android's downloader fetches a file from the phone's own address: never for a profile with a proxy. It also sends a
        // cookie it is given on to wherever a redirect leads: never for a download that has one. wisp does those itself.
        if (!data && !isProxied(profile) && runCatching { cm?.getCookie(url) }.getOrNull() == null) { host?.download(profile, profiles.engineId(profile), url, userAgent, contentDisposition, mimeType); return }
        if (!data) say(if (isProxied(profile)) "$profile: downloading through its proxy..." else "$profile: downloading...")
        val dns = doh
        Thread {
            val done = runCatching {
                if (data) Downloads.saveData(app, url)
                else Downloads.fetch(app, url, { at -> listOfNotNull("User-Agent" to userAgent, "Accept" to "*/*", cm?.getCookie(at)?.let { "Cookie" to it }) }, contentDisposition, mimeType, { routeOf(profile) }, dns?.let { d -> d::lookup }) { h, n -> traffic.add(profile, h, n) }
            }
            main.post { say(done.fold({ "$profile: saved $it to Downloads." }, { "$profile: the download failed. " + if (it is Exception) ProxyNet.explain(it, secretProxyOf(profile)) else it.toString() })) }
        }.apply { isDaemon = true }.start()
    }

    fun dismissMessage() { message = null; publish() }

    // ---- proxy ----

    /** The forwarder's answer for a profile: never direct for an unknown profile or unusable settings. Runs on forwarder threads. */
    internal fun routeOf(name: String): Route = chooseRoute(profiles.exists(name), proxies[name], name in locked)

    /** Close what `name` has open: its route changed. `forget`: its logins mean nothing from now on. */
    private fun cutOff(name: String, forget: Boolean = false) {
        for ((id, n) in owners) if (n == name) { if (forget) owners.remove(id); forwarder?.cut(id) }
    }

    private fun reportProxy(profile: String, text: String) = main.post {
        val m = "$profile: $text"
        if (message != m) { message = m; publish() }
    }

    /** WebView asks for a login: only the forwarder's 407 gets one (profile id and the per-run token), never a site. */
    override fun proxyLogin(profile: String, host: String?, pageHost: String?): Pair<String, String>? {
        val f = forwarder ?: return null
        if (!overrideOn || !f.isUp() || !isForwarderHost(host, f.port) || isLoopbackHost(pageHost)) return null
        val id = profiles.existingEngineId(profile) ?: return null
        owners[id] = profile
        loginAnswered = true
        return id to f.token
    }

    // ---- the script button ----

    private fun websiteOf(name: String) = live[name]?.page?.url?.takeIf { it.startsWith("http") }?.let(::hostOf)?.let(::bareHost)

    private fun runsButton(name: String): Boolean {
        val host = websiteOf(name) ?: return false
        return buttonOn && (clicked[name]?.takeIf { it.first == host }?.second ?: (host in buttonSites))
    }

    /** Start or stop the script in `name`'s page, as the button and the list say now. */
    private fun syncButton(name: String) {
        val page = live[name]?.page ?: return
        val host = websiteOf(name)
        if (clicked[name]?.first != host) clicked.remove(name)
        guarded("script button") { page.view.evaluateJavascript(if (host != null && runsButton(name)) scriptStartJs(host, page.buttonKey) else scriptStopJs(page.buttonKey), null) }
    }

    /** A click of the button: the page on screen, in this profile only, while it stays on this website. */
    fun toggleScriptButton() {
        val name = active ?: return
        val host = websiteOf(name) ?: return
        if (!buttonOn) return
        clicked[name] = host to !runsButton(name)
        syncButton(name)
        publish()
    }

    fun setScriptButton(on: Boolean) {
        profiles.setSetting("script_button", if (on) null else 0)
        buttonOn = on
        clicked.clear()
        live.keys.toList().forEach(::syncButton)
        publish()
    }

    /** Add the website of a pasted link to the list. Returns why not, or null. */
    fun addScriptSite(typed: String): String? {
        val host = listedHost(typed) ?: return "That is not the address of a website."
        saveScriptSites(host) { (it + host).distinct().sorted() }
        return null
    }

    fun removeScriptSite(host: String) = saveScriptSites(host) { it - host }

    private fun saveScriptSites(changed: String, change: (List<String>) -> List<String>) {
        // Read again first: a list that cannot be read is not written over.
        val next = runCatching { change(profiles.scriptSites()).also(profiles::saveScriptSites) }
            .getOrElse { message = "Could not save the list: ${it.message}"; return publish() }
        buttonSites = next
        for (n in live.keys.toList()) { if (clicked[n]?.first == changed) clicked.remove(n); syncButton(n) }
        publish()
    }

    // ---- the console ----

    override fun onConsole(profile: String, kind: String, text: String) {
        val page = live[profile]?.page ?: return
        page.console.add(kind, text)
        // A page can write thousands of lines a second: the screen hears of them ten times a second.
        if (!consoleQueued) { consoleQueued = true; main.postDelayed(consoleTick, 100) }
    }

    fun consoleLines(name: String): List<ConsoleLine> = live[name]?.page?.console?.all().orEmpty()
    fun clearConsole() { live[active]?.page?.console?.clear(); _consoleSeq.value++ }

    /** Run what was typed in the page on screen, as its own code. An error in it arrives as a line of the console. */
    fun runInConsole(code: String) {
        val name = active ?: return
        val page = live[name]?.page ?: return
        if (code.isBlank()) return
        onConsole(name, "in", code)
        page.view.evaluateJavascript(code) { value -> if (value != null && value != "null") onConsole(name, "out", value) }
    }

    override fun onScriptText(profile: String, url: String, text: String?) {
        if (profile != active) return
        if (text != null) return offerScript(text, url, quiet = true, profile = profile)
        readText(profile, url) { got, _ -> if (got != null && profile == active) offerScript(got, url, quiet = true, profile = profile) }
    }

    /** The text at `url` as the profile's page shows it; when the page lets nothing read it, wisp asks for it itself, the way the profile goes out. */
    private fun scriptText(profile: String, url: String, done: (String?, String?) -> Unit) {
        Engine.fetchText(context, profiles.engineId(profile), lookOf(profile), url) { text, err ->
            if (err == Engine.UNREADABLE) readText(profile, url, done) else done(text, err)
        }
    }

    private fun readText(profile: String, url: String, done: (String?, String?) -> Unit) {
        try { requireNetwork(profile) } catch (e: Exception) { return done(null, e.message) }
        val look = lookOf(profile)
        val phone = android.webkit.WebSettings.getDefaultUserAgent(context)
        val agent = UserAgents.build(look.ua, phone) ?: phone
        val dns = doh
        Thread {
            val got = runCatching {
                val (bytes, type) = Downloads.read(url, { listOf("User-Agent" to agent, "Accept" to "*/*") }, { routeOf(profile) }, SCRIPT_MAX_BYTES, dns?.let { d -> d::lookup })
                if (type.contains("html", ignoreCase = true)) throw java.io.IOException("the address is a web page, not a script")
                String(bytes, Charsets.UTF_8).removePrefix("\uFEFF")
            }
            main.post { done(got.getOrNull(), got.exceptionOrNull()?.message) }
        }.apply { isDaemon = true }.start()
    }

    override fun onLoadError(profile: String, description: String) {
        if (!isProxied(profile) && !overrideOn) return
        if (!isProxied(profile) && loginAnswered) { // no proxy of the user's: wisp's helper knows what went wrong
            val (site, why) = lastFail.remove(profile) ?: return
            if (site == live[profile]?.page?.url?.let(::hostOf)) noteOnPage(profile, "$site: $why")
            return
        }
        proxyErrorAdvice(description, loginAnswered)?.let { noteOnPage(profile, "$profile: $it") }
    }

    private fun noteOnPage(profile: String, text: String) { pageNote = Triple(profile, text, SystemClock.uptimeMillis()); say(text) }

    /** The next page of `profile` starts: what was said about the last one is over. Not at once, for WebView starts an error page of its own after a failure. */
    private fun forgetNote(profile: String?) {
        val (whose, text, at) = pageNote ?: return
        if (profile != null && (whose != profile || SystemClock.uptimeMillis() - at < NOTE_MS)) return
        pageNote = null
        if (message == text) message = null
    }

    /** The saved proxy for a profile, without its password. */
    fun proxyOf(name: String): ProxySpec = (proxies[name] ?: ProxySpec()).copy(pass = "")
    /** It has a password saved that could not be read. */
    internal fun proxyUnread(name: String) = proxies[name]?.pass?.isEmpty() == true && proxyStore.hasPassword(name)
    fun proxyHasPass(name: String): Boolean = proxies[name]?.pass?.isNotEmpty() == true

    /** `spec` with the saved password filled in, when the password was left empty for the same user name. */
    fun withSavedPass(name: String, spec: ProxySpec): ProxySpec {
        val old = proxies[name]
        return if (old != null && spec.pass.isEmpty() && spec.user.isNotEmpty() && spec.user == old.user) spec.copy(pass = old.pass) else spec
    }

    /** Make a profile with this proxy and open it. */
    fun createWith(name: String, spec: ProxySpec) {
        if (!validName(name)) { message = "Names use letters, digits, - and _ only."; return publish() }
        if (!profiles.exists(name) && spec.kind != ProxyKind.None) {
            profiles.createLocked(name, PROXY_LOCK)
            val err = setProxy(name, spec)
            if (err != null) { profiles.delete(name); message = err; return publish() }
        }
        open(name)
    }

    /** A test leaves `name` as a start would at which its password could not be unsealed. */
    internal fun forgetPasswordForTest(name: String) { proxies[name]?.let { proxies[name] = it.copy(pass = "") } }

    /** Save `spec` as profile `name`'s proxy. An awake profile is put to sleep and woken again once WebView is set up. Returns why not, or null. */
    fun setProxy(name: String, spec: ProxySpec): String? {
        if (!profiles.exists(name)) return "No profile named $name."
        account.touched(name)
        val next = withSavedPass(name, spec)
        proxyProblem(next)?.let { return it }
        if (next.kind != ProxyKind.None && !ProxyNet.supported()) return "This phone's Android System WebView cannot use a proxy. Update it from the Play Store."
        // The lock goes on before the proxy is saved, and comes off only once None is: at no moment can this profile go direct
        // while it still has a proxy.
        if (next.kind != ProxyKind.None) {
            runCatching { profiles.setFlag(name, PROXY_LOCK, true) }.onFailure { return "Could not save the proxy: ${it.message}" }
            locked.add(name)
        }
        runCatching { proxyStore.save(name, next) }.onFailure { return "Could not save the proxy: ${it.message}" }
        if (next.kind == ProxyKind.None) {
            runCatching { profiles.setFlag(name, PROXY_LOCK, false) }.onFailure { return "Could not take the proxy off: ${it.message}" }
            locked.remove(name)
        }
        // A timezone that follows the proxy means nothing without one.
        if (next.kind == ProxyKind.None && lookOf(name).tz == "auto") {
            val l = lookOf(name).copy(tz = "", tzAuto = "")
            if (runCatching { profiles.setLook(name, l) }.isSuccess) looks[name] = l
        }
        val wasAwake = live.containsKey(name)
        val wasActive = active == name
        if (wasAwake) sleep(name) // its open connections must not outlive the old setting
        if (next.kind == ProxyKind.None) proxies.remove(name) else proxies[name] = next
        cutOff(name)
        health.remove(name); strikes.remove(name)
        if (next.kind != ProxyKind.None) { main.removeCallbacks(healthTick); healthTick.run() }
        applyOverride {
            if (wasActive) open(name) else if (wasAwake) { guarded("wake after proxy") { wake(name) }; publish() }
        }
        publish()
        if (next.kind != ProxyKind.None && lookOf(name).tz.let { it == "" || it == "auto" }) matchProxy(name)
        return null
    }

    private fun forgetProxy(name: String) {
        health.remove(name); strikes.remove(name); locked.remove(name) // the profile itself is gone
        if (proxies.remove(name) == null) return
        runCatching { proxyStore.forget(name) }
        applyOverride()
    }

    /**
     * Try the proxies of awake profiles (or only `only`) in the background, a second apart rather than all at once, and say once
     * when one stops answering. This only labels the profile: it never changes where its pages go. A proxy counts as down only
     * after two failed tries in a row with no page traffic through it in between, since rotating residential proxies are often
     * slow to open a first connection.
     */
    private fun checkProxies(only: String? = null) {
        var delay = 0L
        for ((n, spec) in proxies.entries.toList()) {
            if (if (only != null) n != only else n !in live) continue
            if (n in testing) continue
            testing.add(n)
            bytesAtTest[n] = traffic.session(n)
            main.postDelayed({
                Thread {
                    val (ok, why) = ProxyNet.test(spec)
                    main.post { tested(n, spec, ok, why) }
                }.apply { isDaemon = true }.start()
            }, delay)
            delay += TEST_GAP_MS
        }
    }

    private fun tested(n: String, spec: ProxySpec, ok: Boolean, why: String) {
        testing.remove(n)
        if (proxies[n] !== spec) return // changed or removed while it was being tried
        // Pages loaded through it meanwhile: it works, whatever the test said.
        val alive = ok || traffic.session(n) > (bytesAtTest[n] ?: Long.MAX_VALUE)
        val miss = if (alive) 0 else (strikes[n] ?: 0) + 1
        strikes[n] = miss
        if (miss == 1) { main.postDelayed({ if (n in live) checkProxies(n) }, RETEST_MS); return } // try once more before saying so
        val up = miss == 0
        val was = health.put(n, up)
        if (!up && was != false && n in live) message = "$n: its proxy is not answering, so this profile loads nothing until it does. $why"
        if (was != up) publish()
    }

    /**
     * Whether WebView may reach nothing but wisp's helper. Also when the last proxy is gone again: WebView goes on with the requests
     * of a destroyed page for a moment, and without the helper those would go out directly. The helper refuses a deleted profile's.
     */
    private fun strict() = needsOverride(proxies.values) || locked.isNotEmpty() || Wall.up

    private fun wantOverride() = strict() || countAll() || doh != null

    private fun countAll() = profiles.setting("count_all") == 1L

    /** Count every profile's traffic, not only proxied ones. That sends all pages through wisp's local helper. */
    fun setCountAll(on: Boolean) {
        profiles.setSetting("count_all", if (on) 1 else null)
        applyOverride()
        publish()
    }

    /** Look names up at this DNS over HTTPS address (see [dnsUrl]) for profiles without a proxy, or null for the phone's own DNS. Returns why not, or null. */
    fun setDns(url: String?): String? {
        if (url != null && !ProxyNet.supported()) return "This phone's Android System WebView cannot do that. Update it from the Play Store."
        runCatching { profiles.setDns(url) }.onFailure { return "Could not save: ${it.message}" }
        doh = url?.let { Doh(it) }
        forgetNote(null) // it may have been about the old one
        applyOverride()
        publish()
        return null
    }

    private fun baseOf(name: String) = dataBase.getOrPut(name) { runCatching { profiles.dataTotal(name) }.getOrDefault(0) }

    fun dataTotalOf(name: String) = baseOf(name) + traffic.session(name)

    /** Write the counts to disk: each profile's total in its folder, the grand total in the app's settings. */
    fun saveData() {
        val now = traffic.all()
        for ((n, s) in now) if (profiles.exists(n)) guarded("saveData") { profiles.setDataTotal(n, baseOf(n) + s) }
        guarded("saveDataAll") { profiles.setSetting("data_total", dataBaseAll + now.values.sum()) }
    }

    /** The profile's biggest sites by bytes this run. */
    fun sitesOf(name: String) = traffic.top(name)

    private fun startForwarder(): Int {
        forwarder?.takeIf { it.isUp() }?.let { return it.port }
        val f = Forwarder(
            { id -> owners[id]?.let(::routeOf) ?: Route.Refuse("unknown profile", false) },
            { id, text -> owners[id]?.let { reportProxy(it, text) } },
            count = { id, host, n -> owners[id]?.let { traffic.add(it, host, n) } },
            lookup = { host -> doh?.lookup(host) ?: InetAddress.getAllByName(host).toList() },
            failed = { id, host, text -> owners[id]?.let { lastFail[it] = host to text } },
        )
        val port = f.start()
        forwarder = f
        return port
    }

    /**
     * Point WebView at the forwarder while it is needed (see wantOverride), or take the override away.
     * No page loads (see wake) until WebView has confirmed it. `then` runs once it has.
     */
    private fun applyOverride(then: () -> Unit = {}) {
        val gen = ++proxyGen
        main.removeCallbacks(proxyTimeout)
        val need = wantOverride()
        if (!need && !overrideOn) { proxyWait = false; proxyFailed = false; then(); return }
        var port: Int? = null
        if (need) {
            if (!ProxyNet.supported()) {
                proxyWait = false; proxyFailed = true
                message = "This phone's Android System WebView cannot use a proxy, so wisp is not loading pages. Update it from the Play Store, or set the proxies to None."
                return
            }
            port = runCatching { startForwarder() }.getOrNull()
            if (port == null) {
                proxyWait = false; proxyFailed = true
                message = "wisp's local proxy helper could not start, so wisp is not loading pages. Restart wisp, or set the proxies to None."
                return
            }
        }
        proxyWait = true
        proxyFailed = false
        main.postDelayed(proxyTimeout, 5000)
        ProxyNet.install(port, strict(), ContextCompat.getMainExecutor(app)) { err ->
            if (gen == proxyGen) {
                main.removeCallbacks(proxyTimeout)
                proxyWait = false
                proxyFailed = err != null
                if (err == null) overrideOn = port != null
                if (err != null) message = "The proxy could not be applied, so wisp is not loading pages: $err" else then()
                publish()
            }
        }
    }

    fun setFloorMb(mb: Long?) { profiles.setSetting("floor_mb", mb); evict(); publish() }

    // ---- pull to refresh ----

    private fun pullOn() = profiles.setting("no_pull") != 1L
    fun setPull(on: Boolean) { profiles.setSetting("no_pull", if (on) null else 1); publish() }

    /** True while a downward drag must not start a refresh: the page is not at its top, a pinch or zoom is on, or a video is full screen. */
    fun pullBlocked(): Boolean {
        val page = active?.let { live[it]?.page } ?: return true
        return fullscreenOn || page.blocksPull()
    }

    /** The pull gesture finished: the same reload as the menu's. */
    fun pullRefresh() { reload() }

    // ---- userscripts ----

    private fun installScriptsIn(name: String, page: Page) = Engine.installScripts(page, name, scripts, profiles.fileOf(name, "scriptvalues"))

    /** Scripts changed: awake pages get the new set for their next load. */
    private fun refreshScripts() { for ((n, l) in live) guarded("userscripts") { installScriptsIn(n, l.page) } }

    private fun menuCall(page: Page, what: String) = "window['${page.bridgeName}m']?window['${page.bridgeName}m']('${page.menuKey}',$what):''"

    /** Ask the page on screen which commands its scripts have, for the menu. */
    fun readScriptMenu() {
        commands = emptyList()
        val name = active
        val page = name?.let { live[it]?.page }
        if (page?.bridgeName == null) return publish()
        page.view.evaluateJavascript(menuCall(page, "'list'")) { raw ->
            if (active != name) return@evaluateJavascript
            commands = runCatching {
                val list = org.json.JSONArray(org.json.JSONTokener(raw).nextValue() as String)
                (0 until minOf(list.length(), 50)).map { i -> list.getJSONArray(i).let { ScriptCommand(it.getInt(0), it.getString(1), it.getString(2)) } }
            }.getOrDefault(emptyList())
            publish()
        }
        publish()
    }

    fun runScriptCommand(number: Int) {
        val page = active?.let { live[it]?.page }?.takeIf { it.bridgeName != null } ?: return
        page.view.evaluateJavascript(menuCall(page, "'run',$number"), null)
    }

    fun scriptSource(id: String): String? = scripts.get(id)?.source

    fun setScriptEnabled(id: String, on: Boolean) { scripts.setEnabled(id, on); refreshScripts(); publish() }

    fun setScriptOff(id: String, profile: String, off: Boolean) { scripts.setOff(id, profile, off); refreshScripts(); publish() }

    fun deleteScript(id: String) {
        val name = scripts.get(id)?.meta?.name ?: return
        scripts.remove(id)
        refreshScripts() // writes what awake pages still held, before the files go
        for (n in profiles.names()) runCatching { File(profiles.fileOf(n, "scriptvalues"), "$id.v").delete() }
        message = "Deleted $name."
        publish()
    }

    /** The address a script is fetched from for an update, or null. */
    private fun scriptUrl(s: UserScript) = listOf(s.meta.downloadUrl, s.sourceUrl, s.meta.updateUrl).firstOrNull { it.startsWith("http://") || it.startsWith("https://") }

    /** Show the install sheet for `text` (read from a .user.js page, or pasted). `quiet`: say nothing when it is not a script. */
    fun offerScript(text: String, url: String?, quiet: Boolean = false, profile: String? = active) {
        if (scriptBusy != null) return
        val meta = parseMetadata(text)
        if (meta == null) {
            if (!quiet) { message = "That is not a userscript: it has no // ==UserScript== block."; publish() }
            return
        }
        if (text.toByteArray().size > SCRIPT_MAX_BYTES) { message = "That script is over 2 MB, so wisp will not install it."; return publish() }
        val old = scripts.list().firstOrNull { it.meta.name == meta.name && it.meta.namespace == meta.namespace }
        offer = ScriptOffer(
            meta.name, meta.version, meta.description, meta.matches + meta.includes, meta.excludes + meta.excludeMatches, meta.grants, meta.requires,
            meta.runAt, meta.noFrames, meta.includeRx().isEmpty(), old?.meta?.version?.ifEmpty { "(no version)" }, text, url.orEmpty(), profile,
        )
        publish()
    }

    fun cancelOffer() { offerGen++; offer = null; scriptBusy = null; publish() }

    private fun finishInstall(o: ScriptOffer, required: String, resources: String) {
        message = try { val s = scripts.install(o.text, required, o.sourceUrl, resources); "Installed ${s.meta.name}." }
        catch (e: Exception) { "Not installed: ${e.message}" }
        offer = null; scriptBusy = null
        refreshScripts()
        publish()
    }

    /** The user said yes. @require and @resource files are fetched first, through the profile the script came from; one that fails stops the install. */
    fun acceptOffer() {
        val o = offer ?: return
        if (scriptBusy != null) return
        val meta = parseMetadata(o.text) ?: return cancelOffer()
        if (meta.requires.isEmpty() && meta.resources.isEmpty()) return finishInstall(o, "", "")
        val profile = o.profile?.takeIf { profiles.exists(it) } ?: active
        if (profile == null) { offer = null; message = "Not installed: open a profile first, the files the script needs are fetched through it."; return publish() }
        try { requireNetwork(profile) } catch (e: Exception) { offer = null; message = "Not installed: ${e.message}"; return publish() }
        val gen = ++offerGen
        scriptBusy = "Fetching the files it needs through $profile..."
        publish()
        val parts = ArrayList<String>()
        fun fail(why: String) { offer = null; scriptBusy = null; message = "Not installed: $why"; publish() }
        fun next(i: Int) {
            if (gen != offerGen) return
            if (i >= meta.requires.size) return fetchResources(o, meta, profile, gen, parts.joinToString("\n;\n"), ::fail)
            val u = resolveUrl(o.sourceUrl, meta.requires[i])
            if (u == null) return fail("@require ${meta.requires[i]} is not a web address.")
            scriptText(profile, u) { text, err ->
                if (gen != offerGen) return@scriptText
                when {
                    text == null -> fail("@require $u failed: $err.")
                    text.toByteArray().size > SCRIPT_MAX_BYTES -> fail("@require $u is over 2 MB.")
                    else -> { parts.add(text); next(i + 1) }
                }
            }
        }
        next(0)
    }

    /** The @resource files are bytes, which a page cannot hand over: wisp fetches them itself, the way the profile goes out. */
    private fun fetchResources(o: ScriptOffer, meta: ScriptMeta, profile: String, gen: Int, required: String, fail: (String) -> Unit) {
        if (meta.resources.isEmpty()) return finishInstall(o, required, "")
        val urls = meta.resources.map { (name, ref) -> name to (resolveUrl(o.sourceUrl, ref) ?: return fail("@resource $name is not a web address.")) }
        val look = lookOf(profile)
        val phone = android.webkit.WebSettings.getDefaultUserAgent(context)
        val agent = UserAgents.build(look.ua, phone) ?: phone
        val dns = doh
        Thread {
            val got = runCatching {
                var left = 2 * SCRIPT_MAX_BYTES
                urls.map { (name, url) ->
                    val (bytes, type) = try {
                        Downloads.read(url, { listOf("User-Agent" to agent, "Accept" to "*/*") }, { routeOf(profile) }, left, dns?.let { d -> d::lookup })
                    } catch (e: Exception) { throw java.io.IOException("@resource $url failed: ${e.message}.") }
                    left -= bytes.size
                    Triple(name, type.filter { it.isLetterOrDigit() || it in "/+.-" }.ifEmpty { "application/octet-stream" }, java.util.Base64.getEncoder().encodeToString(bytes))
                }
            }
            main.post {
                if (gen != offerGen) return@post
                got.fold({ finishInstall(o, required, UserscriptJs.resources(it)) }, { fail(it.message ?: "a @resource file could not be fetched.") })
            }
        }.apply { isDaemon = true }.start()
    }

    private fun resolveUrl(base: String, ref: String): String? {
        if (ref.startsWith("https://") || ref.startsWith("http://")) return ref
        if (ref.startsWith("//") && base.startsWith("http")) return base.substringBefore("//") + ref
        if (base.startsWith("http") && !ref.contains("://")) return runCatching { java.net.URI(base).resolve(ref).toString() }.getOrNull()?.takeIf { it.startsWith("http") }
        return null
    }

    /** Fetch a script's newer text through the profile on screen and show the install sheet for it. */
    fun updateScript(id: String) {
        val s = scripts.get(id) ?: return
        val url = scriptUrl(s) ?: run { message = "${s.meta.name} has no address to update from."; return publish() }
        val profile = active ?: run { message = "Open a profile first: the update is fetched through it."; return publish() }
        try { requireNetwork(profile) } catch (e: Exception) { message = "Could not update: ${e.message}"; return publish() }
        if (scriptBusy != null) return
        scriptBusy = "Fetching ${s.meta.name} through $profile..."
        val gen = ++offerGen
        publish()
        scriptText(profile, url) { text, err ->
            if (gen != offerGen) return@scriptText
            scriptBusy = null
            val meta = text?.let { parseMetadata(it) }
            when {
                text == null -> { message = "Could not update ${s.meta.name}: $err."; publish() }
                meta == null -> { message = "Could not update ${s.meta.name}: $url is not a userscript."; publish() }
                text.substringAfter("==/UserScript==").isBlank() -> { message = "Could not update ${s.meta.name}: $url holds only the header, not the script."; publish() }
                text == s.source -> { message = "${s.meta.name} is already the newest (${s.meta.version.ifEmpty { "no version" }})."; publish() }
                else -> offerScript(text, url, quiet = false, profile = profile)
            }
        }
    }

    // ---- wisp's own updates ----

    private fun updatesOn() = profiles.setting("no_update_check") != 1L

    /** wisp's own request, not a profile's: it goes direct on purpose, and the setting turns it off. */
    fun setUpdateChecks(on: Boolean) {
        profiles.setSetting("no_update_check", if (on) null else 1)
        main.removeCallbacks(updateTick)
        if (on) { checkUpdate(); main.postDelayed(updateTick, UPDATE_MS) } else release = null
        publish()
    }

    private fun checkUpdate() {
        if (!updatesOn()) return
        Thread {
            val r = runCatching { fetchRelease() }.getOrNull()
            main.post { if (r != null && updatesOn()) { release = r.takeIf { isNewer(it.version, BuildConfig.VERSION_NAME) }; publish() } }
        }.apply { isDaemon = true }.start()
    }

    private fun fetchRelease(): Release? {
        val c = java.net.URL("$updateSite/releases.json").openConnection(java.net.Proxy.NO_PROXY) as java.net.HttpURLConnection
        try {
            c.connectTimeout = 15_000; c.readTimeout = 15_000
            if (c.responseCode != 200) return null
            val buf = ByteArray(65_536)
            var n = 0
            c.inputStream.use { s -> while (n < buf.size) { val r = s.read(buf, n, buf.size - n); if (r < 0) break; n += r } }
            return parseRelease(String(buf, 0, n, Charsets.UTF_8))
        } finally { c.disconnect() }
    }

    fun dismissUpdate() { dismissedUpdate = release?.version; publish() }

    private fun updateFile(): File? = app.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS)?.let { it.mkdirs(); File(it, "wisp-update.apk") }

    /** The user tapped Update: allow installs first, then download, check the hash, and open the installer. Never otherwise. */
    fun installUpdate() {
        val r = release ?: return
        val h = host ?: return
        if (updating) return
        if (!h.canInstallApps()) {
            message = "Allow wisp to install apps in the screen that opens, then tap Update again."
            publish(); h.askInstallPermission(); return
        }
        val file = updateFile() ?: run { message = "Could not make room for the update."; return publish() }
        file.delete()
        try {
            val req = DownloadManager.Request(Uri.parse("$updateSite/downloads/${r.file}"))
                .setDestinationUri(Uri.fromFile(file))
                .setTitle("wisp ${r.version}")
                .setMimeType("application/vnd.android.package-archive")
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            downloadId = app.getSystemService(DownloadManager::class.java).enqueue(req)
            updating = true
            message = "Downloading wisp ${r.version}..."
            main.postDelayed(downloadTick, 1_000)
        } catch (e: Exception) { message = "Could not download the update: ${e.message}" }
        publish()
    }

    /** Asks once a second. Android's broadcast about it comes from another app, so only a receiver open to every app would get it. */
    private fun watchDownload() {
        val status = runCatching {
            app.getSystemService(DownloadManager::class.java).query(DownloadManager.Query().setFilterById(downloadId))?.use { c ->
                if (c.moveToFirst()) c.getInt(c.getColumnIndexOrThrow(DownloadManager.COLUMN_STATUS)) else null
            }
        }.getOrNull()
        when (status) {
            DownloadManager.STATUS_PENDING, DownloadManager.STATUS_RUNNING, DownloadManager.STATUS_PAUSED -> main.postDelayed(downloadTick, 1_000)
            else -> finishDownload(status == DownloadManager.STATUS_SUCCESSFUL)
        }
    }

    private fun finishDownload(done: Boolean) {
        downloadId = -1L
        val r = release
        val file = updateFile()
        if (r == null || file == null || !done) { updating = false; message = "The update did not download."; return publish() }
        Thread {
            val actual = runCatching { sha256Hex(file) }.getOrNull()
            main.post {
                updating = false
                if (actual == r.sha256) {
                    // Android opens no installer while wisp is in the background, and does not say so.
                    message = "wisp ${r.version} is downloaded and checked. If the installer did not open, tap Update again."
                    host?.installApk(file)
                } else {
                    file.delete()
                    message = "The downloaded update did not match its checksum, so it was deleted and not installed."
                }
                publish()
            }
        }.apply { isDaemon = true }.start()
    }

    private fun sha256Hex(f: File): String {
        val md = java.security.MessageDigest.getInstance("SHA-256")
        f.inputStream().use { s -> val b = ByteArray(65_536); while (true) { val n = s.read(b); if (n < 0) break; md.update(b, 0, n) } }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    // ---- state for the UI ----

    fun publish() {
        val all = profiles.names()
        _state.value = HubState(
            all = all,
            live = live.keys.toSet(),
            recent = live.entries.sortedByDescending { it.value.used }.map { it.key },
            active = active,
            previous = previous,
            sites = lastUrls + live.mapValues { it.value.page.url }.filterValues { it.isNotEmpty() },
            titles = live.mapValues { it.value.title }.filterValues { it.isNotEmpty() },
            pending = pending,
            bookmarks = bookmarks.toList(),
            home = profiles.home(),
            history = active?.let { live[it]?.history?.toList() } ?: emptyList(),
            progress = active?.let { live[it]?.progress } ?: 0,
            google = google(),
            loading = live.filter { it.value.loading }.keys,
            pinned = pinned.toSet(),
            lite = lite.toSet(),
            freeMb = freeKb / 1024,
            floorMb = floorKb / 1024,
            message = message,
            snapshots = snapshots,
            supported = Engine.supported(),
            proxyHealth = health.toMap() + locked.filter { !proxies.containsKey(it) }.associateWith { false }, // lost settings: down
            dataSession = traffic.all(),
            dataTotal = all.associateWith { dataTotalOf(it) }.filterValues { it > 0 },
            dataSessionAll = traffic.sessionAll(),
            dataAll = dataBaseAll + traffic.sessionAll(),
            counting = overrideOn,
            countAll = countAll(),
            adsBlocked = active?.let { live[it]?.page }?.let { p -> hostOf(p.url)?.let { site(it) !in p.adsOn } } ?: true,
            stopped = active?.let { live[it]?.page?.stopped?.get() } ?: 0,
            dns = doh?.url,
            pullRefresh = pullOn(),
            scripts = scripts.list().map { ScriptInfo(it.id, it.meta.name, it.meta.version, it.meta.description, it.enabled, it.off, scriptUrl(it) != null) },
            offer = offer, commands = commands,
            scriptButton = buttonOn,
            scriptSites = buttonSites,
            scriptRunning = active?.let { runsButton(it) } ?: false,
            scriptBusy = scriptBusy,
            update = release?.version?.takeIf { it != dismissedUpdate && updatesOn() },
            updating = updating,
            updateChecks = updatesOn(),
            shareOut = sharing.out,
            shareIn = sharing.incoming,
            shareMany = sharing.many,
            account = account.state,
            zoom = active?.let { lookOf(it).zoom } ?: 100,
            proxies = proxies.mapNotNull { (n, sp) -> proxyLabel(sp)?.let { n to it } }.toMap() + locked.filter { !proxies.containsKey(it) }.associateWith { "settings lost" },
        )
    }
}
