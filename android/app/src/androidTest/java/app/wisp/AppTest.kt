package app.wisp

import android.Manifest
import android.accessibilityservice.AccessibilityServiceInfo
import android.app.Activity
import android.app.Application
import android.content.ContentUris
import android.content.Intent
import android.content.pm.ActivityInfo
import android.graphics.Bitmap
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.ParcelFileDescriptor
import android.os.Process
import android.os.SystemClock
import android.provider.MediaStore
import android.system.OsConstants
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.accessibility.AccessibilityNodeInfo
import android.view.accessibility.AccessibilityWindowInfo
import android.webkit.PermissionRequest
import androidx.core.view.WindowCompat
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.net.InetAddress
import java.security.MessageDigest
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.FixMethodOrder
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.MethodSorters

/**
 * The whole app on an emulator, driven through its own screens: what is tapped here is what a user taps. A picture of each
 * screen lands in files/shots (scripts/test-android.sh fetches them). It refuses to run where wisp already has profiles.
 */
@RunWith(AndroidJUnit4::class)
@FixMethodOrder(MethodSorters.NAME_ASCENDING)
class AppTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val hub get() = (app as WispApp).hub
    private val ui = ins.uiAutomation
    private lateinit var stage: Stage
    private lateinit var activity: Activity

    // ---- helpers ----

    private fun <T> main(block: () -> T): T { var r: Result<T>? = null; ins.runOnMainSync { r = runCatching(block) }; return r!!.getOrThrow() }
    private val state get() = hub.state.value

    private fun waitFor(what: String, seconds: Int = 20, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + seconds * 1000
        var looks = 0
        while (!ok()) {
            if (++looks % 10 == 0) letOthersWait()
            if (SystemClock.uptimeMillis() > end) {
                shot("failed-" + what.filter { it.isLetterOrDigit() || it == ' ' }.replace(' ', '-').take(50))
                throw AssertionError("timed out waiting for $what\n  message: ${state.message}\n  awake: ${state.live}, on screen: ${state.active}\n  site: ${synchronized(stage.asks) { stage.asks.takeLast(12) }}\n  proxies: ${synchronized(stage.tunnels) { stage.tunnels.takeLast(8) }} strangers: ${stage.strangers.size}\n  screen: ${labels().take(80)}")
            }
            SystemClock.sleep(60)
        }
    }

    private fun shot(name: String) {
        SystemClock.sleep(350) // let a sheet finish opening
        val pic = ui.takeScreenshot() ?: return
        File(app.filesDir, "shots").apply { mkdirs() }.let { File(it, "$name.png") }.outputStream().use { pic.compress(Bitmap.CompressFormat.PNG, 90, it) }
    }

    /** What is on the screen, the top window first. UiAutomation answers from a copy that misses changes, so that is thrown away first. */
    private fun nodes(topOnly: Boolean = false, web: Boolean = true): List<AccessibilityNodeInfo> {
        if (Build.VERSION.SDK_INT >= 34) ui.clearCache() else ui.serviceInfo = ui.serviceInfo
        // Android 12 goes on listing its print window, empty, after that has closed.
        val windows = ui.windows.filter { it.type == AccessibilityWindowInfo.TYPE_APPLICATION }.sortedByDescending { it.layer }.mapNotNull { it.root }
        return (if (topOnly) windows.take(1) else windows).flatMap { inside(it, web) }
    }
    /** wisp's own text boxes in the window on top. A page may have some too. */
    private fun boxes() = nodes(true, web = false).filter { it.isEditable }
    private fun inside(root: AccessibilityNodeInfo?, web: Boolean = true): List<AccessibilityNodeInfo> {
        val out = ArrayList<AccessibilityNodeInfo>()
        fun walk(n: AccessibilityNodeInfo?) { n ?: return; out.add(n); if (web || n.className != "android.webkit.WebView") for (i in 0 until n.childCount) walk(n.getChild(i)) }
        walk(root)
        return out
    }

    /** "System UI isn't responding", as a busy emulator says of its own programs, covers wisp. Let that program wait. The same said of wisp is a failure. */
    private fun letOthersWait() {
        for (w in ui.windows.filter { it.type == AccessibilityWindowInfo.TYPE_SYSTEM }) {
            val all = inside(w.root)
            val title = all.map { it.label() }.firstOrNull { it.endsWith("isn't responding") || it.endsWith("isn’t responding") } ?: continue
            if (title.startsWith("wisp")) { shot("failed-wisp-hangs"); throw AssertionError(title) }
            android.util.Log.w("wisp", "the test lets another program wait: $title")
            var at = all.firstOrNull { it.label() == "Wait" }
            while (at != null && !at.isClickable) at = at.parent
            at?.performAction(AccessibilityNodeInfo.ACTION_CLICK)
        }
    }
    private fun AccessibilityNodeInfo.label() = text?.toString()?.ifEmpty { null } ?: contentDescription?.toString().orEmpty()
    private fun labels() = nodes(true).map { it.label() }.filter { it.isNotEmpty() }.distinct()
    private fun shows(text: String) = nodes().any { it.label().contains(text) }

    private fun act(label: String, starts: Boolean, action: Int, fits: (AccessibilityNodeInfo) -> Boolean) {
        var tries = 0; var forward = true
        waitFor("\"$label\" to tap") {
            val n = nodes(true).firstOrNull { val l = it.label(); if (starts) l.startsWith(label) else l == label }
            var at = n
            while (at != null && !fits(at)) at = at.parent
            if (at != null) at.isEnabled && at.performAction(action)
            else {
                // Not on the screen yet: a long menu or sheet is scrolled to its end and back.
                if (++tries > 4) nodes(true).lastOrNull { it.isScrollable && it.className != "android.webkit.WebView" }?.let {
                    if (!it.performAction(if (forward) AccessibilityNodeInfo.ACTION_SCROLL_FORWARD else AccessibilityNodeInfo.ACTION_SCROLL_BACKWARD)) forward = !forward
                }
                SystemClock.sleep(80)
                false
            }
        }
        SystemClock.sleep(120)
    }
    private fun tap(label: String, starts: Boolean = false) = act(label, starts, AccessibilityNodeInfo.ACTION_CLICK) { it.isClickable }
    private fun hold(label: String) = act(label, false, AccessibilityNodeInfo.ACTION_LONG_CLICK) { it.isLongClickable }
    private fun menu(item: String) { tap("Menu"); tap(item) }

    /** Put `text` in the `index`th text box of the window on top. */
    private fun type(index: Int, text: String) {
        waitFor("text box $index") {
            boxes().getOrNull(index)?.performAction(
                AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, text) },
            ) == true
        }
        SystemClock.sleep(150)
    }

    /** Type an address into the bar and press Go, as a user does. */
    private fun visit(url: String) {
        val active = state.active ?: error("no profile is on screen")
        tap(hostOf(state.sites[active].orEmpty())?.removePrefix("www.") ?: active)
        waitFor("the address box") { boxes().any { it.isFocused } }
        // A keyboard that is still starting believes the old address is in the box, and takes that many letters off the new one.
        val end = SystemClock.uptimeMillis() + 5_000
        while (ui.windows.none { it.type == AccessibilityWindowInfo.TYPE_INPUT_METHOD } && SystemClock.uptimeMillis() < end) SystemClock.sleep(50)
        SystemClock.sleep(700)
        type(0, url)
        waitFor("$url in the address box") { boxes().firstOrNull()?.text?.toString() == url }
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_ENTER)
        waitFor("Enter to close the address box") { boxes().isEmpty() }
    }

    /** Show the probe page in the profile on screen: the ways in which it found what it should not (see Probe). */
    private fun probe(kind: String, at: (String) -> String): List<String> {
        val path = "/probe-$kind-${stage.asks.size}"
        main { hub.go(at(path)) }
        waitFor("the probe page to answer", 30) { stage.saw("/said?").any { it.path.endsWith("&$path") } }
        return Uri.decode(stage.saw("/said?").first { it.path.endsWith("&$path") }.path.removePrefix("/said?").removeSuffix("&$path")).split(" | ").filter { it.isNotEmpty() }
    }

    /** Show the page that sends UDP every way it can in the profile on screen: how many packets came. */
    private fun udp(): Int {
        val (tried, heard) = stage.saw("/tried?").size to Stage.heard.get()
        main { hub.go(stage.near("/udp")) }
        waitFor("the page to have tried UDP", 30) { stage.saw("/tried?").size > tried }
        assertEquals("both tries were made", "/tried?sent%2Bsent", stage.saw("/tried?").last().path)
        SystemClock.sleep(5_000)
        return Stage.heard.get() - heard
    }

    private fun js(name: String, code: String): String {
        var got: String? = null
        main { hub.pageOf(name)!!.evaluateJavascript(code) { got = it } }
        waitFor("an answer from $name's page") { got != null }
        return got!!
    }

    /** How many names this app asked Android for since then, by Android's own log. */
    private fun askedAndroid(since: Long): Int =
        ParcelFileDescriptor.AutoCloseInputStream(ui.executeShellCommand("logcat -d -s resolv -T ${since / 1000}.${"%03d".format(since % 1000)}")).bufferedReader()
            .useLines { lines -> lines.count { "Handler::run: " in it && " ${Process.myUid()} " in it } }

    private fun drag(from: Float, to: Float) {
        val page = main { hub.pageOf(state.active!!)!!.let { v -> IntArray(2).also(v::getLocationOnScreen).let { (x, y) -> Rect(x, y, x + v.width, y + v.height) } } }
        val x = page.exactCenterX(); val down = SystemClock.uptimeMillis(); val steps = 30
        fun send(action: Int, y: Float) = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, page.top + y * page.height(), 0).let { it.source = InputDevice.SOURCE_TOUCHSCREEN; ui.injectInputEvent(it, true); it.recycle() }
        send(MotionEvent.ACTION_DOWN, from)
        for (i in 1..steps) { SystemClock.sleep(14); send(MotionEvent.ACTION_MOVE, from + (to - from) * i / steps) }
        SystemClock.sleep(60)
        send(MotionEvent.ACTION_UP, to)
    }

    /** Drag what is labelled `label` by `dp` up (negative) or down. */
    private fun dragFrom(label: String, dp: Int) {
        var box = Rect()
        waitFor("$label on the screen") { nodes(true, web = false).firstOrNull { it.label() == label }?.let { box = Rect().also(it::getBoundsInScreen) } != null }
        val down = SystemClock.uptimeMillis(); val x = box.left + 40f; val from = box.exactCenterY(); val by = dp * activity.resources.displayMetrics.density
        fun send(action: Int, y: Float) = MotionEvent.obtain(down, SystemClock.uptimeMillis(), action, x, y, 0).let { it.source = InputDevice.SOURCE_TOUCHSCREEN; ui.injectInputEvent(it, true); it.recycle() }
        send(MotionEvent.ACTION_DOWN, from)
        for (i in 1..20) { SystemClock.sleep(14); send(MotionEvent.ACTION_MOVE, from + by * i / 20) }
        send(MotionEvent.ACTION_UP, from + by)
        SystemClock.sleep(300)
    }

    private fun fresh(name: String, path: String = "/page-$name", spec: ProxySpec? = null) {
        main { hub.profiles.create(name); hub.profiles.setLastUrl(name, if (path.startsWith("http")) path else stage.near(path)); spec?.let { assertNull(hub.setProxy(name, it)) }; hub.open(name) }
        waitFor("$name to open") { state.active == name }
        main { hub.dismissMessage() }
    }

    @Before fun start() {
        assertTrue("this device's WebView cannot keep profiles apart", main { Engine.supported() })
        assertEquals("wisp has profiles on this device. Run the tests on an emulator.", emptyList<String>(), main { hub.profiles.names() })
        if (Build.VERSION.SDK_INT >= 33) ui.grantRuntimePermission(app.packageName, Manifest.permission.POST_NOTIFICATIONS)
        ui.serviceInfo = ui.serviceInfo.apply { flags = flags or AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS or AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS }
        stage = Stage()
        main { hub.account.required = false }
        main { hub.sharing.api = "http://${stage.address}:${stage.port}/api/share"; hub.profiles.setSetting("battery_offered", 1); hub.setUpdateChecks(false); hub.dismissMessage() }
        activity = ins.startActivitySync(Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        waitFor("the first screen") { shows("Welcome to wisp") }
    }

    @After fun end() {
        main { hub.setDns(null); hub.sharing.close(); hub.sharing.dismiss(); hub.cancelOffer(); hub.scripts.list().forEach { hub.deleteScript(it.id) }; hub.state.value.bookmarks.forEach { hub.removeBookmark(it.url) }; hub.profiles.names().forEach { hub.delete(it) }; activity.finish() }
        SystemClock.sleep(2_300) // WebView lets go of the deleted profiles' data
        stage.close()
    }

    // ---- the tests ----

    @Test fun a_aProfileIsMadeAndBrowses() {
        shot("01-welcome")
        type(0, "work")
        shot("02-create")
        tap("Create “work”")
        waitFor("work to open") { state.active == "work" }
        main { hub.pageOf("work")!!.stopLoading() }
        visit(stage.near("/in"))
        waitFor("the site to sign it in") { stage.saw("/saw?ck=tmp%3D2&ls=t0k3n").isNotEmpty() }
        shot("03-page")
        tap("Menu"); shot("04-menu"); tap("Settings"); shot("04-settings")
        val google = state.google
        tap("Search with Google"); waitFor("the switch to change it") { state.google != google }
        tap("Search with Google"); waitFor("the switch to change it back") { state.google == google }
        tap("Back to the menu"); tap("Add bookmark"); waitFor("the bookmark") { state.bookmarks.isNotEmpty() }
        assertEquals(listOf(stage.near("/in")), state.bookmarks.map { it.url })

        // A second profile sees nothing of the first; each keeps its login through sleep and a closed activity.
        fresh("home")
        waitFor("home's page") { stage.saw("/page-home").isNotEmpty() && stage.saw("/saw?ck=&ls=null").isNotEmpty() }
        assertEquals("", stage.saw("/page-home").single().cookie)
        tap("Profiles"); shot("05-profiles"); tap("Back to the page")
        main { hub.sleep("work") }
        main { hub.open("work") }
        waitFor("work to come back signed in") { stage.saw("/in").size == 2 }
        assertEquals("the login and the session cookie are still there after sleep", setOf("sid=secret1", "tmp=2"), stage.saw("/in").last().cookie.split("; ").toSet())
        val before = js("work", "window.mark=7")
        main { activity.recreate() }
        SystemClock.sleep(1_500)
        assertEquals("a new activity shows the same live page", before, js("work", "window.mark"))

        // The same device look every time, another one in another profile.
        val look = "(function(){var c=document.createElement('canvas');c.width=200;c.height=50;var g=c.getContext('2d');g.font='20px serif';g.fillText('wisp \\u263a',5,25);return c.toDataURL().slice(-400)+navigator.hardwareConcurrency+navigator.deviceMemory})()"
        val one = js("work", look)
        assertEquals(one, js("work", look))
        assertNotEquals(one, js("home", look))
        main { hub.sleep("work"); hub.open("work") }
        waitFor("work again") { stage.saw("/in").size == 3 && "work" !in state.loading }
        assertEquals("the look stays after sleep", one, js("work", look))
        // Without a proxy, a frame that still loads is the known limit (see Frames): "frame 3 later" is one of those, reached by its number.
        assertEquals("a frame looks like the same device", emptyList<String>(), probe("look", stage::near).filter { "loading" !in it && !it.startsWith("frame ") && it !in setOf("frames of a frame", "javascript:", "shadow javascript:") })

        // Before any profile had a proxy, UDP goes out and is heard. Test d relies on this ear.
        assertTrue("a page without a proxy is heard sending UDP", udp() > 0)

        // "Phone default" is WebView's own name, which says "wv". A profile that is to pass for Chrome says nothing of the kind.
        main { hub.setLook("work", Look(ua = "chrome")) }
        waitFor("work as Chrome") { state.active == "work" && "work" !in state.loading }
        assertFalse("a page is not told it is in an app", js("work", "navigator.userAgent+navigator.userAgentData?.brands.map(b=>b.brand)").let { "wv" in it || "WebView" in it || "Version/" in it })
    }

    /** 127.0.0.1 counts as a secure page, which a page must be to ask for the microphone. */
    @Test fun a_questionGoesWithThePageThatAskedIt() {
        assertFalse("this runs before any test with a proxy: from then on a page on 127.0.0.1 gets no way through wisp's helper", Wall.up)
        fresh("asker", "http://127.0.0.1:${stage.port}/mic")
        val asks = "127.0.0.1 wants your microphone"
        waitFor("the question") { shows(asks) }
        shot("98-permission")
        main { hub.go(stage.near("/page-next")) }
        waitFor("it to go with its page") { stage.saw("/page-next").isNotEmpty() && !shows(asks) }
        main { hub.go("http://127.0.0.1:${stage.port}/mic?2") }
        waitFor("the question again") { shows(asks) }
        fresh("other")
        waitFor("it not to lie over another profile") { !shows(asks) }
        // Closed with the back key, the page is told no.
        main { hub.open("asker"); hub.go("http://127.0.0.1:${stage.port}/mic?3") }
        waitFor("the question once more") { shows(asks) }
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        waitFor("the page to be told no") { stage.saw("/mic-said?NotAllowedError").isNotEmpty() }
        // WebView may tell late that a page has started, after that page has asked: its question stays. An old one goes.
        var told = 0
        val quick = object : PermissionRequest() {
            override fun getOrigin(): Uri = Uri.parse("https://quick.invalid")
            override fun getResources() = arrayOf(RESOURCE_AUDIO_CAPTURE)
            override fun grant(resources: Array<out String>?) {}
            override fun deny() { told++ }
        }
        main { hub.onPermission("asker", quick); hub.onLoading("asker", true) }
        waitFor("the quick question to stay") { shows("quick.invalid wants your microphone") }
        SystemClock.sleep(1_600)
        assertEquals("nobody has answered it", 0, told)
        main { hub.onLoading("asker", true); hub.onLoading("asker", false) }
        waitFor("the old question to go") { told == 1 && !shows("quick.invalid") }
        // The MENU key opens nothing.
        tap("Profiles"); tap("Find or create profile")
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_MENU); SystemClock.sleep(500)
        assertEquals("one window of wisp", 1, ui.windows.count { it.type == AccessibilityWindowInfo.TYPE_APPLICATION })
        // The CALL key stopped the app on Android 12. Elsewhere it opens the dialler.
        if (Build.VERSION.SDK_INT in 31..32) { ins.sendKeyDownUpSync(KeyEvent.KEYCODE_CALL); SystemClock.sleep(500) }
    }

    /** A share link for a new profile `name`, made and then put out of sight. */
    private fun linkOf(name: String, proxy: ProxySpec? = null): String {
        main { if (!hub.profiles.exists(name)) hub.profiles.create(name); if (proxy != null) assertNull(hub.setProxy(name, proxy)); hub.sharing.start(name); hub.sharing.create(ShareChoice()) }
        waitFor("a link for $name", 40) { state.shareOut?.link != null || state.shareOut?.error != null }
        assertNull(state.shareOut?.error)
        return state.shareOut!!.link!!.also { main { hub.sharing.close() } }
    }

    @Test fun b_aPageCannotReplaceTheShareThatIsWaiting() {
        val first = linkOf("alpha"); val pages = linkOf("beta"); val third = linkOf("gamma")
        main { hub.open("alpha") }
        main { assertTrue(hub.sharing.offer(first)); hub.sharing.fetch() }
        waitFor("what is in it") { state.shareIn?.got != null }
        main { hub.onShareLink("alpha", pages) }
        assertEquals("alpha", main { hub.sharing.incoming?.got?.name })
        main { hub.sharing.dismiss() }

        main { assertTrue(hub.sharing.offer(third)); hub.onShareLink("alpha", pages); hub.sharing.fetch() }
        waitFor("what is in it") { state.shareIn?.got != null }
        assertEquals("gamma", state.shareIn?.got?.name)
        // A link the user opens waits its turn.
        main { assertTrue(hub.sharing.offer(pages)) }
        assertEquals("gamma", main { hub.sharing.incoming?.got?.name })
        assertEquals(2, main { hub.sharing.incoming?.of })
        main { hub.sharing.dismiss(); hub.sharing.dismiss() }
    }

    /** The server deletes it as it hands it over: a "Not now" while it is on its way must not throw away the only copy. */
    @Test fun b_notNowWhileALinkIsBeingOpenedLosesNothing() {
        val link = linkOf("alpha")
        main { assertTrue(hub.sharing.offer(link)); hub.sharing.fetch(); hub.sharing.dismiss() }
        waitFor("what is in it") { state.shareIn?.got != null }
        main { hub.sharing.dismiss() }
    }

    @Test fun b_aShareThatCouldNotBeAddedIsStillThereAfterARestart() {
        val link = linkOf("alpha", stage.proxy(ProxyKind.Http))
        try {
            ProxyNet.without = true
            main { assertTrue(hub.sharing.offer(link)); hub.sharing.fetch() }
            waitFor("what is in it") { state.shareIn?.got != null }
            main { hub.sharing.accept() }
            assertTrue(state.shareIn?.error.orEmpty(), main { hub.sharing.incoming?.error } != null)
            assertEquals("alpha", main { Sharing(app, app, hub).incoming?.got?.name })
        } finally { ProxyNet.without = false }
        main { Sharing(app, app, hub).dismiss() }
        assertNull("thrown away is gone", main { Sharing(app, app, hub).incoming })
        main { hub.sharing.dismiss() }
    }

    @Test fun b_aWholeProfileIsSharedOnceAndOnlyOnce() {
        fresh("giver", "/in"); waitFor("giver to sign in") { stage.saw("/saw?ck=tmp%3D2&ls=t0k3n").isNotEmpty() }
        fresh("other", "/page-other")
        main { assertNull(hub.importCookies("other", "private=zzz", stage.near(""))) }
        waitFor("other's cookie") { stage.saw("/page-other").any { it.cookie == "private=zzz" } }
        main { hub.open("giver"); hub.dismissMessage() }

        menu("Share this profile")
        waitFor("the warning") { shows("Whoever opens this link is signed in to your accounts as you") }
        shot("10-share")
        fun make(): String {
            waitFor("the Make link button") { nodes(true).any { it.label() == "Make link" } }
            assertEquals("no link before the box is ticked", false, nodes(true).first { it.label() == "Make link" }.let { n -> var a: AccessibilityNodeInfo? = n; while (a != null && a.className != "android.widget.Button" && !a.isClickable) a = a.parent; (a ?: n).isEnabled })
            tap("I trust the person who gets this link"); tap("Make link")
            waitFor("the link", 40) { state.shareOut?.link != null || state.shareOut?.error != null }
            assertNull(state.shareOut?.error)
            return state.shareOut!!.link!!
        }
        val link = make()
        shot("11-share-link")
        assertTrue(state.shareOut!!.summary, state.shareOut!!.summary.startsWith("2 cookies from 1 site, 1 page of history"))
        val sealed = String(stage.shares.values.single(), Charsets.ISO_8859_1)
        for (secret in listOf("secret1", "t0k3n", "giver", stage.address)) assertFalse("the server can read $secret", sealed.contains(secret))
        val key = link.substringAfterLast('.')
        assertTrue("the key never leaves the phone", synchronized(stage.asks) { stage.asks.none { key in it.path } })
        tap("Done")

        // What "Open in wisp" on the site does (site/static/p.js): Android must read the same link out of it.
        val button = Intent.parseUri("intent://" + link.removePrefix("https://") + "#Intent;scheme=https;package=app.wisp;end", Intent.URI_INTENT_SCHEME)
        assertEquals(link, button.dataString)
        assertEquals("app.wisp.MainActivity", button.resolveActivity(app.packageManager)?.className)

        // The link comes in as a tap in another app does.
        fun follow() = app.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)).setPackage(app.packageName).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        follow()
        waitFor("the question") { shows("Open a shared profile?") }
        assertEquals("nothing is fetched before the yes", 1, stage.shares.size)
        shot("12-open-shared")
        tap("Open")
        waitFor("what is in it") { state.shareIn?.got != null || state.shareIn?.error != null }
        assertNull(state.shareIn?.error)
        waitFor("the second warning") { shows("You will be signed in as the person who sent this") }
        shot("13-add-shared")
        val asked = stage.asks.size
        tap("Add profile")
        waitFor("the shared profile", 40) { state.shareIn == null && state.active !in setOf(null, "giver", "other") }
        val copy = state.active!!
        waitFor("its page") { synchronized(stage.asks) { stage.asks.drop(asked).any { it.path == "/in" } } }
        val first = synchronized(stage.asks) { stage.asks.drop(asked).first { it.path == "/in" } }
        assertEquals("the very first request is signed in, with giver's cookies only", setOf("sid=secret1", "tmp=2"), first.cookie.split("; ").toSet())
        assertEquals("\"t0k3n\"", js(copy, "localStorage.getItem('token')"))
        shot("14-shared-profile")

        follow()
        waitFor("the question again") { shows("Open a shared profile?") }
        tap("Open")
        waitFor("the refusal") { state.shareIn?.error?.contains("already opened") == true }
        shot("15-link-used-up")
        tap("Not now")

        main { hub.open("giver") }
        menu("Share this profile")
        val second = make()
        assertNotEquals(link, second)
        tap("Cancel link")
        waitFor("the cancelled link") { state.shareOut?.cancelled == true && stage.shares.isEmpty() }
        shot("16-link-cancelled")
        tap("Done")
        assertEquals("giver keeps its login", true, js("giver", "document.cookie").contains("tmp=2"))
    }

    @Test fun b_severalProfilesAreSharedAndTakenInOneByOne() {
        fresh("alpha"); fresh("beta")
        stage.tooMany.set(1) // the server has had enough once: the app waits and tries again
        main { hub.sharing.startMany(listOf("alpha", "beta")) }
        waitFor("the warning") { shows("these 2 profiles: alpha, beta") }
        assertTrue("no link before the yes", stage.shares.isEmpty())
        shot("17-share-several")
        tap("I trust the person who gets these links"); tap("Make links")
        waitFor("both links", 90) { state.shareMany?.let { it.busy == null && it.rows.size == 2 } == true }
        val rows = state.shareMany!!.rows
        assertEquals(listOf("alpha", "beta"), rows.map { it.name })
        assertEquals(listOf<String?>(null, null), rows.map { it.error })
        assertEquals(2, stage.shares.size)
        shot("18-links")
        val all = state.shareMany!!.allLinks()
        assertEquals(2, all.lines().size)
        tap("Done")

        main { assertTrue(hub.sharing.offer(all)) }
        waitFor("the first question") { shows("Open a shared profile? (1 of 2)") }
        assertEquals("nothing is fetched before the yes", 2, stage.shares.size)
        tap("Not now")
        waitFor("the second question") { shows("Open a shared profile? (2 of 2)") }
        tap("Open")
        waitFor("what is in it") { state.shareIn?.got != null || state.shareIn?.error != null }
        assertNull(state.shareIn?.error)
        assertEquals("beta", state.shareIn?.got?.name)
        assertEquals("the skipped link was not used up", 1, stage.shares.size)
        tap("Add profile")
        waitFor("it to be added", 40) { state.shareIn == null }
    }

    @Test fun c_cookiesAreImportedAwakeAndAsleep() {
        fresh("cook")
        waitFor("cook's page") { stage.saw("/page-cook").isNotEmpty() }
        menu("Import cookies")
        type(0, "sid=typed; theme=dark")
        waitFor("the site is filled in") { nodes(true).any { it.isEditable && it.label() == "http://${stage.address}" } }
        shot("20-import-cookies")
        tap("Import")
        waitFor("the page to come back with them") { stage.saw("/page-cook").any { it.cookie.split("; ").toSet() == setOf("sid=typed", "theme=dark") } }
        // From an extension, into a profile that sleeps: one for the site only, one for later, one that ran out.
        val later = System.currentTimeMillis() / 1000 + 86_400
        main {
            hub.sleep("cook")
            assertNull(hub.importCookies("cook", "[{\"name\":\"sid\",\"value\":\"json\",\"domain\":\"${stage.address}\",\"hostOnly\":true,\"httpOnly\":true,\"expirationDate\":$later},{\"name\":\"old\",\"value\":\"x\",\"domain\":\"${stage.address}\",\"expirationDate\":1000}]", ""))
        }
        waitFor("them to be stored") { state.message?.startsWith("Added 1 cookie to cook") == true }
        val n = stage.saw("/page-cook").size
        main { hub.open("cook") }
        waitFor("cook to wake") { stage.saw("/page-cook").size > n }
        assertEquals("new one in, old one out, session cookies kept", setOf("sid=json", "theme=dark"), stage.saw("/page-cook").last().cookie.split("; ").toSet())
        assertTrue(main { hub.importCookies("cook", "not cookies at all", "") }!!.contains("no cookies"))
    }

    @Test fun d_aProxiedProfileNeverGoesDirect() {
        val dead = stage.proxy(ProxyKind.Socks5).copy(port = 9)
        // Typed in by hand, the whole line pasted into the host box.
        type(0, "sox")
        tap("Proxy"); waitFor("the proxy window") { boxes().size >= 2 }
        type(0, "socks5://${Stage.USER}:${Stage.PASS}@${stage.address}:${stage.proxy(ProxyKind.Socks5).port}")
        shot("30-proxy")
        tap("Save")
        tap("Create “sox”")
        waitFor("sox to open", 30) { state.active == "sox" }
        main { hub.go(stage.far("/page-sox")) }
        waitFor("sox's page through its proxy", 30) { stage.saw("/page-sox", "socks5").isNotEmpty() }
        shot("31-proxied-page")

        fresh("web", stage.far("/page-web"), stage.proxy(ProxyKind.Http))
        waitFor("web's page through its proxy", 30) { stage.saw("/page-web", "http").isNotEmpty() }
        assertEquals("no page can ask for the phone's own address by WebRTC, in any frame", emptyList<String>(), probe("rtc", stage::far))
        // Its frames would go on asking for minutes, into the last check below.
        main { hub.go(stage.far("/page-web")) }
        waitFor("web's page again") { stage.saw("/page-web", "http").size == 2 }

        // A page that asks for name lookups gets none: they would ask the phone's DNS, not the proxy.
        // Now and then WebView gives a page view no lookups at all, for as long as that lives. So there are three tries, each with a
        // new profile. But a try with only some of them refused is a leak, and so is one where Android was asked for a name after all.
        for (n in 1..3) {
            fresh("hints$n", stage.far("/page-hints$n"), stage.proxy(ProxyKind.Http))
            waitFor("wisp's own test of its proxy, for which this process looks a name up", 60) { state.proxyHealth["hints$n"] != null }
            val refused = Wall.refused(); val since = System.currentTimeMillis()
            main { hub.go(stage.far("/hints?$n")) }
            waitFor("the page with hints") { stage.saw("/hints", "http").size == n }
            val all = runCatching { waitFor("its lookups to be refused") { Wall.refused() >= refused + 6 } }.isSuccess
            if (all) break
            assertEquals("lookups refused of 6, or none at all, in try $n", 0, Wall.refused() - refused)
            runCatching { InetAddress.getByName("control-$since.${Stage.FAR}") } // shows that Android's log has them
            waitFor("Android's log to have the control") { askedAndroid(since) > 0 }
            assertEquals("names asked of Android in try $n, the control among them", 1, askedAndroid(since))
            assertTrue("in three tries the page asked for no name", n < 3)
        }

        // A profile without a proxy still goes out by itself meanwhile.
        fresh("plain")
        waitFor("plain's page, direct", 30) { stage.saw("/page-plain", "direct").isNotEmpty() }
        probe("rtc", stage::near).let { assertTrue("the probe finds WebRTC where it is: $it", "top" in it && "contentWindow" in it) }
        // The wall behind the scripts: with a profile with a proxy open, not even a page that has WebRTC gets a packet out.
        assertFalse("no UDP socket for anyone in this process", Wall.canSend(OsConstants.AF_INET) || Wall.canSend(OsConstants.AF_INET6))
        assertEquals("no UDP packet leaves", 0, udp())
        main { hub.go(stage.near("/page-plain")) }
        waitFor("plain's page again") { stage.saw("/page-plain", "direct").size == 2 }
        var asked = -1
        waitFor("plain's page to be done asking") { val before = asked; asked = stage.asks.size; SystemClock.sleep(1_500); asked == before && "plain" !in state.loading }

        // Given a proxy while awake, with connections open: from then on only through it.
        val at = stage.asks.size
        main { assertNull(hub.setProxy("plain", stage.proxy(ProxyKind.Socks5))) }
        waitFor("plain to come back through the proxy", 30) { stage.saw("/page-plain", "socks5").isNotEmpty() }
        SystemClock.sleep(1_500)
        assertEquals("nothing goes direct once it has a proxy", emptyList<Stage.Ask>(), synchronized(stage.asks) { stage.asks.drop(at).filter { it.via == "direct" } })

        // This phone's own addresses are no way out either.
        main { hub.go(stage.far("/local")) }
        waitFor("the page that tries") { stage.saw("/local").isNotEmpty() }
        SystemClock.sleep(4_000)
        assertEquals("nothing slips past the proxy to 127.0.0.1, nor a video to Android's own player", emptyList<Stage.Ask>(), stage.saw("/leak", "direct"))

        // Renamed, it keeps its proxy; a new profile that takes the old name has nothing to do with it.
        main { assertTrue(hub.rename("plain", "moved")) }
        waitFor("moved to open", 30) { state.active == "moved" }
        fresh("plain", "/page-new")
        waitFor("the new plain, direct", 30) { stage.saw("/page-new", "direct").isNotEmpty() }
        main { hub.open("moved"); hub.go(stage.near("/page-moved")) }
        waitFor("moved's page", 30) { stage.saw("/page-moved").isNotEmpty() }
        assertEquals(emptyList<Stage.Ask>(), stage.saw("/page-moved", "direct"))

        // A dead proxy, a wrong password, lost settings: nothing loads, whatever is tried, though the site is in reach.
        for ((name, spec) in listOf("dead" to dead, "wrong" to stage.proxy(ProxyKind.Http, "no"), "wrongsox" to stage.proxy(ProxyKind.Socks5, "no"))) {
            fresh(name, "/page-$name", spec)
            waitFor("$name to fail", 40) { state.message?.startsWith("$name:") == true }
            main { hub.reload(); hub.go(stage.near("/page-$name-again")) }
            // What the page and the proxy's own test have to say can replace the download's message at once, so it is tried again.
            var next = 0L
            waitFor("$name's download to fail", 40) {
                if (SystemClock.uptimeMillis() > next) { next = SystemClock.uptimeMillis() + 5_000; main { hub.onDownload(name, stage.near("/file-$name"), "x", "", "") } }
                state.message?.contains("download failed") == true
            }
            main { hub.sleep(name); hub.open(name) }
        }
        shot("32-proxy-down")
        SystemClock.sleep(2_500)
        for (path in listOf("/page-dead", "/page-wrong", "/file-")) assertEquals("nothing came through", emptyList<Stage.Ask>(), stage.saw(path))
        main { hub.sleep("wrong"); hub.sleep("wrongsox") } // or their next failed test speaks over the messages below
        // Only the user's own None lets it go direct again.
        main { assertNull(hub.setProxy("dead", ProxySpec())) }
        waitFor("dead, now without a proxy", 30) { stage.saw("/page-dead", "direct").isNotEmpty() }

        // A download goes the profile's way, and lands in the phone's Download folder.
        main { hub.open("sox"); hub.go(stage.far("/file")) }
        var said = ""
        waitFor("the download", 40) { said = state.message.orEmpty(); "saved wisp-test" in said || "download failed" in said }
        assertTrue(said, "saved wisp-test" in said)
        assertEquals(emptyList<Stage.Ask>(), stage.saw("/file", "direct"))
        if (Build.VERSION.SDK_INT >= 29) app.contentResolver.query(MediaStore.Downloads.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.Downloads._ID), "${MediaStore.Downloads.DISPLAY_NAME} LIKE 'wisp-test%'", null, null)!!.use { c ->
            assertTrue("the file is there", c.moveToFirst())
            val file = ContentUris.withAppendedId(MediaStore.Downloads.EXTERNAL_CONTENT_URI, c.getLong(0))
            assertEquals("the file", app.contentResolver.openInputStream(file)!!.use { String(it.readBytes()) })
            app.contentResolver.delete(file, null, null)
        }

        // A shared profile whose proxy stayed behind opens nothing.
        main { hub.sharing.start("sox"); hub.sharing.create(ShareChoice(proxy = false)) }
        waitFor("sox's link", 40) { state.shareOut?.link != null || state.shareOut?.error != null }
        assertNull(state.shareOut?.error)
        val link = state.shareOut!!.link!!
        main { hub.sharing.close(); assertTrue(hub.sharing.offer(link)); hub.sharing.fetch() }
        waitFor("the shared sox") { state.shareIn?.got != null }
        val n = stage.asks.size
        main { hub.sharing.accept() }
        waitFor("it to be added", 40) { state.shareIn == null }
        SystemClock.sleep(2_000)
        assertEquals("it loads nothing", emptyList<Stage.Ask>(), synchronized(stage.asks) { stage.asks.drop(n) })
        shot("33-shared-without-proxy")
    }

    /** A secure page needs WebView to log in to wisp's helper on a CONNECT. Only a real site has a certificate WebView trusts. */
    @Test fun e_aSecurePageLoadsThroughBothProxies() {
        val online = runCatching { Http.send(Route.Direct, "GET", "https://${Stage.REAL}/").use { it.status } }.getOrNull() == 200
        org.junit.Assume.assumeTrue("this device cannot reach ${Stage.REAL}", online)
        for (kind in listOf(ProxyKind.Socks5, ProxyKind.Http)) {
            stage.tunnels.clear()
            fresh("s-${kind.label}", "https://${Stage.REAL}/", stage.proxy(kind))
            waitFor("the secure page through ${kind.label}", 40) { state.titles["s-${kind.label}"] == "Example Domain" }
            assertTrue("${Stage.REAL}:443" in stage.tunnels)
            waitFor("the proxy to pass its test", 60) { state.proxyHealth["s-${kind.label}"] == true }
        }
        shot("40-secure-page")
        // With the last proxy gone pages still go through wisp's helper, until wisp starts again: see r.
        main { hub.delete("s-socks5"); hub.delete("s-http") }
        fresh("bare", "https://${Stage.REAL}/")
        waitFor("a secure page without any proxy", 40) { state.titles["bare"] == "Example Domain" }
        assertTrue("wisp says that it counts", state.counting)
        assertTrue("and does", main { hub.sitesOf("bare") }.any { it.first == Stage.REAL })
    }

    @Test fun f_aUserscriptIsInstalledAndRuns() {
        fresh("scr", "/t.user.js")
        waitFor("the install sheet") { state.offer != null && shows("Install Wisp test script 1.0") }
        shot("50-script")
        tap("Install")
        waitFor("it to be installed") { state.scripts.size == 1 }
        main { hub.go(stage.near("/page-scr")) }
        waitFor("it to run") { stage.saw("/script?n=1").isNotEmpty() }
        main { hub.reload() }
        waitFor("it to remember") { stage.saw("/script?n=2").isNotEmpty() }
        menu("Scripts (1)"); shot("51-scripts"); tap("Close")
        val id = state.scripts.single().id
        main { hub.setScriptOff(id, "scr", true); hub.go(stage.near("/page-off")) }
        waitFor("the page without it") { stage.saw("/page-off").isNotEmpty() }
        SystemClock.sleep(1_000)
        assertEquals(2, stage.saw("/script").size)
    }

    @Test fun h_theConsoleAndTheScriptButtonOnScreen() {
        fresh("tool", "/button")
        waitFor("the page") { stage.saw("/button").isNotEmpty() && "tool" !in state.loading }
        main { hub.scripts.install("// ==UserScript==\n// @name Menu test\n// @match *://*/*\n// @grant GM_registerMenuCommand\n// ==/UserScript==\nGM_registerMenuCommand('Say so from the menu',function(){document.title='said'});", "", "") }
        main { hub.sleep("tool"); hub.open("tool") }
        SystemClock.sleep(1_500)
        tap("Menu"); waitFor("the menu, scrolled to the script's line") { shows("Say so from the menu") || nodes(true).lastOrNull { it.isScrollable && it.className != "android.webkit.WebView" }?.performAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD).let { false } }
        shot("60-menu-script")
        tap("Say so from the menu")
        waitFor("the command to run") { main { hub.pageOf("tool")!!.title } == "said" }
        fun pageHeight() = main { hub.pageOf("tool")!!.height }
        val full = pageHeight()
        menu("Console")
        waitFor("the page to make room") { pageHeight() in 1 until full }
        val shared = pageHeight()
        // The bar of the console is dragged up: the panel grows and the page, still there, gets smaller.
        dragFrom("Console. Drag up or down to resize.", -200)
        waitFor("the panel to grow") { pageHeight() in 1 until shared }
        dragFrom("Console. Drag up or down to resize.", 200)
        waitFor("the panel to shrink") { pageHeight() > shared - 40 }
        waitFor("the console") { shows("the page says hello") && shows("and an error") }
        type(0, "document.title+' and typed'")
        tap("Run")
        waitFor("the result") { shows("said and typed") }
        shot("61-console")
        tap("Script button")
        assertTrue(state.scriptRunning)
        waitFor("the button to be pressed", 30) { main { hub.pageOf("tool")!!.title }.orEmpty().startsWith("pressed") }
        shot("62-running")
        tap("Script button")
        assertFalse(state.scriptRunning)
        tap("Close console")
        waitFor("the console to close") { !shows("the page says hello") && pageHeight() == full }
        menu("Settings"); tap("Script button…"); waitFor("the switch") { shows("Have the script button") }
        shot("63-script-button")
        type(0, stage.near("/anything")); tap("Add")
        waitFor("the website in the list") { state.scriptSites == listOf(stage.address) }
        shot("64-websites")
        tap("Remove ${stage.address}"); waitFor("it to go") { state.scriptSites.isEmpty() }
        tap("Have the script button", starts = true); waitFor("the button to be gone") { !state.scriptButton }
        tap("Have the script button", starts = true); waitFor("the button to be back") { state.scriptButton }
        tap("Close")
        // The switch on the screen where an account is made: on, and it takes the button away when off.
        main { hub.account.required = true; hub.publish() }
        try {
            tap("Make an account"); waitFor("the switch") { shows("Have the script button") }
            shot("65-signup")
            tap("Have the script button", starts = true); waitFor("it to be off") { !state.scriptButton }
            tap("Have the script button", starts = true); waitFor("it to be on") { state.scriptButton }
        } finally { main { hub.account.required = false; hub.publish() } }
    }

    @Test fun g_pullingDownReloadsOnlyAtTheTop() {
        fresh("pull", "/long")
        waitFor("the long page") { stage.saw("/long").size == 1 && "pull" !in state.loading }
        SystemClock.sleep(800)
        drag(.25f, .80f)
        waitFor("the pull to reload it") { stage.saw("/long").size == 2 }
        waitFor("the load to end") { "pull" !in state.loading }
        SystemClock.sleep(1_000)
        drag(.80f, .30f); SystemClock.sleep(2_500) // down the page
        assertTrue("it scrolled", js("pull", "scrollY").toDouble() > 100)
        drag(.30f, .55f); SystemClock.sleep(1_500)
        assertEquals("a drag further down the page is only scrolling", 2, stage.saw("/long").size)
        main { hub.setPull(false); hub.pageOf("pull")!!.scrollTo(0, 0) }
        SystemClock.sleep(2_500)
        drag(.25f, .80f); SystemClock.sleep(1_500)
        assertEquals("switched off, it does nothing", 2, stage.saw("/long").size)
        main { hub.setPull(true) }
    }

    /** A site asks "light or dark?": the answer is the phone's own setting, also when it changes while a page is open. */
    @Test fun i_pagesAreToldThePhonesLightOrDark() {
        org.junit.Assume.assumeTrue("Android 10 lets only root switch the phone to dark", Build.VERSION.SDK_INT > 29)
        fun phone(dark: Boolean) = ui.executeShellCommand("cmd uimode night " + if (dark) "yes" else "no").close()
        fun told(name: String) = js(name, "matchMedia('(prefers-color-scheme: dark)').matches")
        fun darkClock() = main { WindowCompat.getInsetsController(activity.window, activity.window.decorView).isAppearanceLightStatusBars }
        try {
            phone(false); SystemClock.sleep(1_500)
            fresh("lamp"); waitFor("lamp's page") { stage.saw("/page-lamp").isNotEmpty() && "lamp" !in state.loading }
            assertEquals("light phone", "false", told("lamp"))
            assertTrue("a dark clock on a light bar", darkClock())
            phone(true)
            waitFor("the open page to turn dark") { told("lamp") == "true" }
            waitFor("the clock in the bar to turn light") { !darkClock() }
            SystemClock.sleep(800); tap("Menu"); shot("71-dark-menu"); ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
            main { hub.sleep("lamp"); hub.open("lamp") }
            waitFor("lamp again") { stage.saw("/page-lamp").size == 2 && "lamp" !in state.loading }
            assertEquals("dark phone, new page", "true", told("lamp"))
        } finally { phone(false); SystemClock.sleep(1_000) }
    }

    /** The app's own file stands in for a newer one: Android's installer opens for it as for a real update. */
    @Test fun j_theUpdateButtonOpensTheInstaller() {
        val apk = File(app.packageCodePath).readBytes()
        fun offer(sha: String) {
            stage.update = """{"android":{"version":"99.0","file":"wisp-android.apk","sha256":"$sha"}}""" to apk
            main { hub.updateSite = "http://${stage.address}:${stage.port}"; hub.setUpdateChecks(false); hub.setUpdateChecks(true) }
            waitFor("the offer") { shows("Update available: 99.0") }
        }
        ui.executeShellCommand("appops set ${app.packageName} REQUEST_INSTALL_PACKAGES allow").close()
        waitFor("wisp to be allowed to install apps") { app.packageManager.canRequestPackageInstalls() }
        try {
            offer("0".repeat(64)); tap("Update")
            waitFor("a file with the wrong checksum to be refused", 60) { state.message?.contains("did not match its checksum") == true }
            offer(MessageDigest.getInstance("SHA-256").digest(apk).joinToString("") { "%02x".format(it) }); tap("Update")
            waitFor("Android's installer", 60) { nodes(true).any { it.packageName?.contains("packageinstaller") == true && it.label() == "Cancel" } }
            shot("80-installer")
            assertFalse("wisp is done downloading", state.updating)
            tap("Cancel")
        } finally { main { hub.setUpdateChecks(false); hub.updateSite = UPDATE_SITE } }
    }

    /** WebView by itself writes cookies down up to 30 seconds late. The file is read here, for that is all that is left of a stopped app. */
    @Test fun k_aLoginIsOnTheDiskSoonAfterIt() {
        fun written(what: String) = app.dataDir.walkTopDown().filter { it.isFile && it.name == "Cookies" }.any { String(it.readBytes(), Charsets.ISO_8859_1).contains(what) }
        fresh("keep", "/in")
        waitFor("the site to sign it in") { stage.saw("/saw?ck=tmp%3D2&ls=t0k3n").isNotEmpty() }
        waitFor("the login on the disk", 8) { written("secret1") }
        // A cookie that a page sets without loading anything is there once wisp leaves the screen.
        js("keep", "document.cookie='late=afterwards;max-age=9999'")
        main { activity.moveTaskToBack(true) }
        waitFor("the late cookie on the disk", 8) { written("afterwards") }
        app.startActivity(Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        waitFor("wisp to be back") { nodes(true).any { it.label() == "Menu" } }
    }

    /** What reaches the proxy is what was not stopped: nothing here goes to a real ad server. */
    @Test fun l_adsAreStoppedUnlessTheUserLetsASiteHaveThem() {
        waitFor("the big list") { (app as WispApp).rules.more != null }
        fun ads() = synchronized(stage.tunnels) { stage.tunnels.map { it.substringBefore(':') }.filter { it in Stage.ADS }.toSet() }
        fresh("ads", stage.far("/ads"), stage.proxy(ProxyKind.Http))
        waitFor("the page with ads", 30) { stage.saw("/ads").isNotEmpty() && "ads" !in state.loading && state.stopped == 2 }
        assertEquals("nothing was fetched", emptySet<String>(), ads())
        tap("Menu"); waitFor("the count") { shows("2 stopped on this page") }; shot("90-ads-menu")
        tap("Block ads and trackers")
        waitFor("the ads to be asked for") { ads() == Stage.ADS.toSet() }
        waitFor("the menu to say so") { shows("Off on this site") }
        assertEquals(setOf(Stage.FAR), main { hub.profiles.adsOn("ads") })
        main { hub.sleep("ads"); hub.open("ads") }
        waitFor("the choice to be remembered") { "ads" !in state.loading && !state.adsBlocked }
        val n = stage.saw("/ads").size
        main { hub.setAdsBlocked("ads", true) }
        waitFor("the page without them again") { stage.saw("/ads").size > n && state.stopped == 2 }
        ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
    }

    @Test fun m_namesAreLookedUpAtTheChosenService() {
        val online = runCatching { Http.send(Route.Direct, "GET", "https://${Stage.REAL}/").use { it.status } }.getOrNull() == 200 && DNS_SERVICES.first().third.let { Doh(it).check() } == null
        org.junit.Assume.assumeTrue("this device cannot reach ${Stage.REAL} and the DNS service", online)
        fresh("names")
        waitFor("its page") { stage.saw("/page-names").isNotEmpty() }
        menu("Settings"); tap("DNS: The phone's own")
        waitFor("the choices") { shows("Cloudflare") }
        tap("Your own"); type(0, "dns.wisp-app-test.invalid"); tap("Save")
        waitFor("a service that does not work to be refused", 30) { shows("did not answer") }
        assertNull(state.dns)
        shot("91-dns")
        tap("Cloudflare"); tap("Save")
        waitFor("it to be saved", 30) { state.dns == DNS_SERVICES.first().third && state.counting }
        main { hub.go("https://${Stage.REAL}/") }
        waitFor("a page found that way", 40) { state.titles["names"] == "Example Domain" }
        assertTrue("it went through wisp's helper", main { hub.sitesOf("names") }.any { it.first == Stage.REAL })
        // Of a secure site wisp says it; for one without https the helper's answer is the page.
        main { hub.go("https://nobody.${Stage.FAR}/") }
        waitFor("a site that does not exist to be named", 30) { state.message == "nobody.${Stage.FAR}: Could not look up the site." }
        SystemClock.sleep(2_000)
        assertEquals("it stays until the next page", "nobody.${Stage.FAR}: Could not look up the site.", state.message)
        main { hub.go("http://nobody.${Stage.FAR}/") }
        waitFor("the same as a page", 30) { "wisp: Could not look up the site." in js("names", "document.body.innerText") }
        waitFor("the message about the page before it to go") { state.message == null }
        // The phone's own network is still in reach, by number.
        main { hub.go(stage.near("/page-near")) }
        waitFor("a page on the own network") { stage.saw("/page-near", "direct").isNotEmpty() }
        main { assertNull(hub.setDns(null)) }
        waitFor("the helper to be gone, unless a profile with a proxy was awake in this run") { state.counting == Wall.up }
        main { hub.go("https://${Stage.REAL}/?again") }
        waitFor("a page found by the phone", 40) { state.titles["names"] == "Example Domain" && state.sites["names"]?.endsWith("?again") == true }
    }

    @Test fun n_aSiteMayAskForANameAndPassword() {
        fresh("member", "/members")
        waitFor("the question") { shows("Sign in to ${stage.address}") && shows("not secure") }
        type(0, Stage.USER); type(1, "wrong"); shot("92-site-login")
        tap(labels().first { it.equals("Sign in", true) })
        waitFor("it to ask again") { stage.saw("/members").size == 2 && boxes().size == 2 && boxes().none { it.text?.toString() == Stage.USER } }
        type(0, Stage.USER); type(1, Stage.PASS)
        tap(labels().first { it.equals("Sign in", true) })
        waitFor("the page behind it") { state.titles["member"] == "Members" }
        // A picture from another site must not be able to ask in this site's name.
        fresh("other", "/page-other")
        waitFor("its page") { stage.saw("/page-other").isNotEmpty() && "other" !in state.loading }
        val n = stage.saw("/members").size
        js("other", "new Image().src='http://127.0.0.1:${stage.port}/members-pic';1")
        SystemClock.sleep(2_000)
        assertTrue("nothing asks", boxes().isEmpty() && !shows("Sign in to"))
        assertTrue(stage.saw("/members").size <= n + 1)
    }

    /** WebView goes on asking for a page's pictures for a moment after the page is gone, also when its profile was the last one with a proxy. */
    @Test fun r_aDeletedProfilesPageNeverGoesDirect() {
        for (n in 1..12) {
            fresh("gone$n", stage.far("/many-$n"), stage.proxy(if (n % 2 == 0) ProxyKind.Http else ProxyKind.Socks5))
            waitFor("page $n", 30) { stage.saw("/many-$n").isNotEmpty() }
            SystemClock.sleep(n * 6L)
            main { hub.delete("gone$n") }
            SystemClock.sleep(500)
        }
        assertTrue("some pictures came through the proxies", stage.saw("/pic").any { it.via != "direct" })
        assertEquals("requests around the proxies", emptyList<Any>(), stage.saw("/", "direct"))
    }

    @Test fun o_bookmarksAndHistoryHaveAScreen() {
        fresh("lib", "/page-one")
        waitFor("page one") { state.history.size == 1 && "lib" !in state.loading }
        main { hub.toggleBookmark(); hub.go(stage.near("/page-two")) }
        waitFor("page two") { state.history.size == 2 && "lib" !in state.loading }
        menu("Bookmarks and history")
        waitFor("the bookmark") { shows("Page -one") && !shows("Page -two") }
        shot("93-bookmarks")
        tap("History of lib")
        waitFor("both pages") { nodes(true).map { it.label() }.let { "Page -one" in it && "Page -two" in it } }
        type(0, "two"); waitFor("the search") { nodes(true).none { it.label() == "Page -one" } }
        type(0, ""); shot("94-history")
        tap("Page -one")
        waitFor("page one again") { stage.saw("/page-one").size == 2 }
        menu("Bookmarks and history"); tap("History of lib"); tap("Clear this history"); tap("Clear")
        waitFor("it to be empty") { state.history.isEmpty() && shows("No pages yet.") }
        tap("Bookmarks"); tap("Remove bookmark")
        waitFor("no bookmark") { state.bookmarks.isEmpty() }
        tap("Close")
    }

    /** These two hand over to Android: its own screen has to come up. */
    @Test fun p_printingAndTheDefaultBrowserAreAndroidsOwnScreens() {
        fun wait(what: String, pkg: String) = waitFor(what, 40) { ui.windows.any { it.root?.packageName?.contains(pkg) == true } }
        fresh("paper"); waitFor("its page") { stage.saw("/page-paper").isNotEmpty() && "paper" !in state.loading }
        menu("Print or save as PDF"); wait("the print screen", "printspooler"); SystemClock.sleep(1_500); shot("95-print")
        ui.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        waitFor("wisp to be back") { nodes(true).any { it.label() == "Menu" } }
        menu("Settings"); shot("96-settings"); tap("Make wisp the default browser")
        if (Build.VERSION.SDK_INT >= 29) { wait("Android's question", "permissioncontroller"); shot("97-default-browser"); tap("Cancel") } // Android's question does not close on Back
        else ui.performGlobalAction(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK)
        waitFor("wisp to be back again") { nodes(true).any { it.label() == "Menu" } }
    }

    /** Pictures of the remaining screens, to look at. */
    @Test fun h_theOtherScreens() {
        for (n in listOf("shop", "mail", "client-a", "client-b", "a-profile-with-a-rather-long-name")) { fresh(n); waitFor("$n's page") { stage.saw("/page-$n").isNotEmpty() && n !in state.loading } }
        main { hub.setPinned("mail", true); hub.setLite("shop", true); hub.sleep("client-a") }
        tap("Profiles"); SystemClock.sleep(600); shot("60-profiles")
        hold("mail"); shot("61-card-menu"); tap("Network"); shot("62-network"); tap("Cancel")
        hold("mail"); tap("Identity"); shot("63-identity"); ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        hold("mail"); tap("Clear data"); shot("64-clear"); tap("Keep")
        hold("mail"); tap("Rename"); shot("65-rename"); tap("Cancel")
        tap("Import"); waitFor("the import window") { labels().contains("Import a profile") } // or the text lands in the search box behind it
        type(0, "https://browser.yashnas.xyz/p/#broken"); tap("Open link")
        waitFor("a broken link to be refused") { shows("not a whole wisp share link") }
        shot("66-import"); ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        tap("Back to the page")
        menu("Data"); shot("67-data"); ins.sendKeyDownUpSync(KeyEvent.KEYCODE_BACK)
        menu("Find in page"); type(0, "page"); shot("68-find"); tap("Close find")
        main { activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_LANDSCAPE }
        SystemClock.sleep(1_800); shot("69-landscape")
        tap("Profiles"); shot("70-landscape-profiles")
        main { activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED }
        SystemClock.sleep(1_200)
    }
}
