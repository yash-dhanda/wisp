package app.wisp

import android.app.Activity
import android.app.ActivityManager
import android.app.Application
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.view.ViewGroup
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.core.view.drawToBitmap
import androidx.webkit.Profile
import androidx.webkit.ProfileStore
import java.io.File
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** The activity's side of things the Hub cannot do alone. */
interface HubHost {
    fun chooseFiles(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun askPermission(profile: String, request: PermissionRequest)
    fun showFullscreen(view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun download(profile: String, engineId: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
    fun openExternal(uri: Uri)
}

data class HubState(
    val all: List<String> = emptyList(),
    val live: Set<String> = emptySet(),
    val active: String? = null,
    val previous: String? = null,
    val sites: Map<String, String> = emptyMap(),
    val loading: Set<String> = emptySet(),
    val pinned: Set<String> = emptySet(),
    val lite: Set<String> = emptySet(),
    val freeMb: Long = 0,
    val floorMb: Long = 0,
    val message: String? = null,
    val snapshots: Long = 0,
    val supported: Boolean = true,
)

/**
 * Every awake profile's page, kept for the life of the process (not of an activity), so pages keep
 * running when the app is closed. Main thread only. `keeper`: start the foreground service.
 */
class Hub(private val app: Application, val profiles: Profiles, private val rules: Rules, private val keeper: Boolean) : PageEvents {
    private class Live(val page: Page, var used: Long) { var loading = true }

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
    private val _state = MutableStateFlow(HubState())
    val state: StateFlow<HubState> = _state
    var host: HubHost? = null
    fun active(): String? = active

    init { measure(); publish() }

    /** Pages show popups (selects, alerts) through their context: point it at the activity while there is one. */
    fun attachActivity(a: Activity) { context.baseContext = a }
    fun detachActivity() { context.baseContext = app }

    fun pageOf(name: String): WebView? = live[name]?.page?.view

    // ---- opening, switching, sleeping ----

    fun open(name: String) {
        if (!Engine.supported()) {
            message = "Update Android System WebView from the Play Store: this one cannot keep profiles apart."
            return publish()
        }
        if (!validName(name)) {
            message = "Names use letters, digits, - and _ only."
            return publish()
        }
        runCatching { wake(name) }.onFailure {
            message = "Could not open $name: ${it.message}"
            return publish()
        }
        show(name)
        evict()
        publish()
    }

    private fun wake(name: String) {
        if (live.containsKey(name)) return
        profiles.create(name)
        val page = Engine.create(context, name, profiles.engineId(name), rules, name in lite, this)
        live[name] = Live(page, 0)
        try { page.view.loadUrl(profiles.lastUrl(name) ?: HOME) } catch (e: Throwable) {
            live.remove(name); runCatching { page.view.destroy() }; throw e
        }
        guarded("saveAwake") { saveAwake() }
        keeperUpdate()
    }

    private fun show(name: String) {
        if (active != name) {
            active?.let { snapshot(it) }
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
        l.page.view.url?.let { profiles.setLastUrl(name, it) }
        snapshot(name)
        drop(name)
        publish()
    }

    private fun drop(name: String) {
        val l = live.remove(name) ?: return
        guarded("removeView") { (l.page.view.parent as? ViewGroup)?.removeView(l.page.view) }
        l.page.view.destroy() // first: a dead WebView must never be left alive by a later failure
        if (active == name) { active = null; host?.showFullscreen(null, null) }
        guarded("saveAwake") { saveAwake() }
        guarded("keeperUpdate") { keeperUpdate() }
    }

    fun sleepAll() {
        live.keys.filter { it != active && it !in pinned }.forEach { sleep(it) }
    }

    /** Sleep every awake profile, pinned and active too (the notification's "Sleep all"). */
    fun sleepEverything() { live.keys.toList().forEach { sleep(it) } }

    fun delete(name: String) {
        if (!profiles.exists(name)) return
        val id = profiles.engineId(name)
        drop(name)
        if (previous == name) previous = null
        pinned.remove(name); lite.remove(name)
        profiles.delete(name)
        // WebView may still hold the profile for a moment after its last page is destroyed: retry once later.
        if (runCatching { ProfileStore.getInstance().deleteProfile(id) }.isFailure) {
            main.postDelayed({ runCatching { ProfileStore.getInstance().deleteProfile(id) } }, 2000)
        }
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
        for (set in listOf(pinned, lite)) if (set.remove(old)) set.add(new)
        if (previous == old) previous = new
        if (wasActive) open(new) else if (wasAwake) { guarded("wake after rename") { wake(new) }; publish() } else publish()
        return true
    }

    fun setPinned(name: String, on: Boolean) {
        profiles.setFlag(name, Profiles.PINNED, on)
        if (on) pinned.add(name) else pinned.remove(name)
        if (!on) evict()
        publish()
    }

    fun setLite(name: String, on: Boolean) {
        profiles.setFlag(name, Profiles.LITE, on)
        if (on) lite.add(name) else lite.remove(name)
        live[name]?.page?.let { it.lite = on; it.view.reload() } // applies from the next load
        publish()
    }

    // ---- the page on screen ----

    private fun current(): WebView? = active?.let { live[it]?.page?.view }

    fun go(input: String) { addressOf(input)?.let { current()?.loadUrl(it) } }
    fun reload() { current()?.reload() }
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
        if (restored || !Engine.supported()) return
        restored = true
        runCatching {
            val keep = profiles.names().mapNotNull { profiles.existingEngineId(it) }.toSet() + Profile.DEFAULT_PROFILE_NAME
            val store = ProfileStore.getInstance()
            store.allProfileNames.filter { it !in keep }.forEach { runCatching { store.deleteProfile(it) } }
        }
        val order = Pool.wakeOrder(profiles.lastAwake(), pinned.toList())
        fun next(rest: List<String>) {
            if (rest.isEmpty()) { evict(); return publish() }
            measure()
            if (!Pool.canWake(limits(), live.size)) { evict(); return publish() }
            val name = rest.first()
            if (profiles.exists(name)) { // deleted or renamed meanwhile: do not recreate it empty
                runCatching { wake(name) }
                live[name]?.used = ++tick
                publish()
            }
            main.postDelayed({ next(rest.drop(1)) }, 400)
        }
        next(order)
    }

    private fun saveAwake() = profiles.saveAwake(live.entries.sortedByDescending { it.value.used }.map { it.key })

    // ---- keeper ----

    fun keeperUpdate() { if (keeper) KeeperService.update(app, live.size) }

    // ---- PageEvents ----

    override fun isActive(profile: String) = profile == active
    override fun onLoading(profile: String, loading: Boolean) { live[profile]?.loading = loading; publish() }
    override fun onUrl(profile: String, url: String) {
        if (url.startsWith("http")) profiles.setLastUrl(profile, url)
        publish()
    }

    override fun onDied(profile: String, crashed: Boolean) {
        if (!live.containsKey(profile)) return
        drop(profile)
        died++
        message = (if (crashed) "A page crashed" else "Android stopped pages to free memory") +
            ": $died profile(s) went to sleep. Tap one to reload it."
        main.removeCallbacks(resetDied)
        main.postDelayed(resetDied, 3000)
        publish()
    }

    private val resetDied = Runnable { died = 0 }

    override fun onExternal(profile: String, uri: Uri) { host?.openExternal(uri) }
    override fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams) =
        host?.chooseFiles(callback, params) ?: false
    override fun onPermission(profile: String, request: PermissionRequest) {
        val h = host
        if (h == null || profile != active) request.deny() else h.askPermission(profile, request)
    }
    override fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?) {
        if (view == null) host?.showFullscreen(null, null)
        else if (profile == active) host?.showFullscreen(view, callback) ?: callback?.onCustomViewHidden()
        else callback?.onCustomViewHidden()
    }
    override fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String) {
        host?.download(profile, profiles.engineId(profile), url, userAgent, contentDisposition, mimeType)
    }

    fun dismissMessage() { message = null; publish() }

    fun setFloorMb(mb: Long?) { profiles.setSetting("floor_mb", mb); evict(); publish() }

    // ---- state for the UI ----

    fun publish() {
        val all = profiles.names()
        _state.value = HubState(
            all = all,
            live = live.keys.toSet(),
            active = active,
            previous = previous,
            sites = live.mapValues { it.value.page.url },
            loading = live.filter { it.value.loading }.keys,
            pinned = pinned.toSet(),
            lite = lite.toSet(),
            freeMb = freeKb / 1024,
            floorMb = floorKb / 1024,
            message = message,
            snapshots = snapshots,
            supported = Engine.supported(),
        )
    }
}
