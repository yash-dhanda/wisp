package app.wisp

import android.Manifest
import android.accessibilityservice.AccessibilityServiceInfo
import android.os.Build
import android.app.Application
import java.io.File
import android.view.accessibility.AccessibilityNodeInfo
import android.os.Bundle
import android.graphics.Bitmap
import android.content.Intent
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.webkit.ProfileStore
import java.net.InetAddress
import java.net.ServerSocket
import kotlin.concurrent.thread
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The account as two devices use it: this phone's wisp, and a second device made of the test itself. It needs the server on this
 * computer (site/worker/dev.sh, port 8799), which an emulator reaches at 10.0.2.2; without one it is skipped.
 */
@RunWith(AndroidJUnit4::class)
class AccountTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val hub get() = (app as WispApp).hub
    private val server = InstrumentationRegistry.getArguments().getString("account") ?: "http://10.0.2.2:8799/api/account"
    private val password = "correct horse battery"
    private val site = "https://example.com"

    private fun <T> main(block: () -> T): T { var r: Result<T>? = null; ins.runOnMainSync { r = runCatching(block) }; return r!!.getOrThrow() }

    private fun waitFor(what: String, seconds: Int = 60, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + seconds * 1000
        while (!ok()) {
            if (SystemClock.uptimeMillis() > end) throw AssertionError("timed out waiting for $what: ${main { hub.account.state }}")
            SystemClock.sleep(100)
        }
    }

    private fun sync() {
        var done: Result<String?>? = null
        main { hub.account.sync { done = Result.success(it) } }
        waitFor("a sync") { done != null }
        assertNull(done!!.getOrNull())
    }

    /** The other device, speaking to the server as the design says. */
    private inner class Device(val user: String) {
        var session = ""
        lateinit var key: ByteArray
        private val b64 = Base64.getUrlEncoder().withoutPadding()

        fun call(method: String, path: String, body: ByteArray? = null, version: Long? = null): Pair<ByteArray, Long?> {
            val headers = mutableListOf("X-Wisp-User" to user, "Authorization" to "Bearer $session")
            version?.let { headers.add("X-Wisp-Version" to "$it") }
            return Http.send(Route.Direct, method, server + path, headers, body).use { r ->
                val bytes = r.bytes(8_000_000)
                check(r.status in 200..299) { "$method $path: ${r.status} ${String(bytes)}" }
                bytes to r.header("X-Wisp-Version")?.toLong()
            }
        }
        fun json(method: String, path: String, body: Map<String, String>? = null) = Json.read(String(call(method, path, body?.let { Json.write(it).toString().toByteArray() }).first)) as Map<*, *>
        fun logIn(): String {
            val root = AccountCrypto.root(user, password)
            val got = json("POST", "/login", mapOf("user" to user, "auth" to b64.encodeToString(AccountCrypto.auth(root)), "device" to "Test laptop"))
            session = got["session"] as String
            key = AccountCrypto.unwrap(AccountCrypto.wrap(root), Base64.getUrlDecoder().decode(got["wrapped"] as String))
            return got["state"] as String
        }
        fun records(): Map<String, Long> = (json("GET", "/records")["records"] as List<*>).associate { r -> (r as Map<*, *>).let { it["id"] as String to (it["version"] as Double).toLong() } }
        fun read(id: String): Map<*, *> { val (bytes, v) = call("GET", "/records/$id"); return Json.read(String(AccountCrypto.openRecord(key, id, v!!, bytes))) as Map<*, *> }
        fun write(id: String, version: Long, content: Map<*, *>) { call("PUT", "/records/$id", AccountCrypto.sealRecord(key, id, version, Json.write(content).toString().toByteArray()), version) }
        fun named(name: String) = records().keys.filter { it != AccountRecord.SHARED_ID }.first { read(it)["name"] == name }
    }

    private fun cookieManager(name: String) = ProfileStore.getInstance().getOrCreateProfile(hub.profiles.engineId(name)).cookieManager

    private fun signIn(name: String, value: String) {
        var done = false
        main { cookieManager(name).setCookie("$site/", "sid=$value; Path=/; Secure; Max-Age=86400") { done = true } }
        waitFor("a cookie") { done }
        main { ProfileData.writeStorage(app, hub.profiles.engineId(name), mapOf(site to mapOf("token" to value))) { done = false } }
        waitFor("site storage") { !done }
    }

    private fun cookies(of: Map<*, *>) = (of["cookies"] as List<*>).map { (it as List<*>).let { c -> "${c[0]}=${c[1]}" } }

    private val ui get() = ins.uiAutomation
    private fun nodes(): List<AccessibilityNodeInfo> {
        ui.clearCache()
        fun inside(n: AccessibilityNodeInfo): List<AccessibilityNodeInfo> = listOf(n) + (0 until n.childCount).mapNotNull { n.getChild(it) }.flatMap(::inside)
        return ui.windows.sortedByDescending { it.layer }.mapNotNull { it.root }.flatMap(::inside)
    }
    private fun find(text: String) = nodes().firstOrNull { it.text?.toString() == text || it.contentDescription?.toString() == text }
    private fun see(text: String, seconds: Int = 30) = waitFor("\"$text\" on the screen", seconds) { find(text) != null }
    private fun tap(text: String) {
        var looks = 0
        waitFor("\"$text\" to tap", 30) {
            find(text) != null || false.also { if (++looks % 5 == 0) nodes().firstOrNull { n -> n.isScrollable }?.performAction(AccessibilityNodeInfo.ACTION_SCROLL_FORWARD) }
        }
        // A heading may say the same as the button: the one that can be pressed.
        val n = nodes().filter { it.text?.toString() == text || it.contentDescription?.toString() == text }
            .firstNotNullOfOrNull { m -> generateSequence(m) { it.parent }.firstOrNull { it.isClickable } }
        assertTrue("tapping $text", n?.performAction(AccessibilityNodeInfo.ACTION_CLICK) == true)
        ins.waitForIdleSync()
    }
    private fun type(box: Int, what: String) {
        val b = nodes().filter { it.isEditable }[box]
        assertTrue(b.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, Bundle().apply { putCharSequence(AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE, what) }))
        ins.waitForIdleSync()
    }
    private fun shot(name: String) {
        SystemClock.sleep(500)
        val pic = ui.takeScreenshot() ?: return
        File(app.filesDir, "shots").apply { mkdirs() }.let { File(it, "$name.png") }.outputStream().use { pic.compress(Bitmap.CompressFormat.PNG, 90, it) }
    }

    /** A test that failed leaves its account and profiles: the next one starts without them. */
    @Before fun startClean() {
        ProxyNet.without = false
        main { hub.account.noted = {}; hub.account.releasing = {}; hub.account.forgetForTest(); hub.profiles.names().forEach { hub.delete(it) } }
    }

    @Test fun theScreensLeadFromNothingToAnAccountAndOut() {
        assumeTrue("no local account server", runCatching { Http.send(Route.Direct, "GET", "$server/state").use { it.status } }.isSuccess)
        assumeTrue("this device's WebView cannot keep profiles apart", Engine.supported())
        assertTrue("wisp already has profiles here", hub.profiles.names().isEmpty())
        val user = "u" + SystemClock.elapsedRealtimeNanos().toString(36).takeLast(12)
        main { hub.account.required = true; hub.account.api = server; hub.profiles.create("work"); hub.profiles.setSetting("battery_offered", 1); hub.setUpdateChecks(false) }
        if (Build.VERSION.SDK_INT >= 33) ui.grantRuntimePermission(app.packageName, Manifest.permission.POST_NOTIFICATIONS)
        ui.serviceInfo = ui.serviceInfo.apply { flags = flags or AccessibilityServiceInfo.FLAG_RETRIEVE_INTERACTIVE_WINDOWS or AccessibilityServiceInfo.FLAG_INCLUDE_NOT_IMPORTANT_VIEWS }
        val activity = ins.startActivitySync(Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        try {
            see("Make an account to keep using wisp. Your 1 profile moves into it, and you can log in with the same username and password on your other devices.")
            shot("30-first-start")
            tap("Make an account")
            see("Password again")
            type(0, user); type(1, password); type(2, password)
            shot("31-make-account")
            tap("Make account")
            see("Your recovery code", 60)
            shot("32-recovery-code")
            tap("I saved it")
            tap("Continue")
            see("work", 60)
            shot("33-signed-in")
            tap("work"); see("Menu"); tap("Menu"); tap("Settings"); tap("Account: $user")
            see("Back up")
            tap("Back up")
            see("Backed up.", 60)
            shot("34-settings-account")
            tap("Log out"); see("wisp backs your profiles up to the account, then removes them from this phone."); tap("Log out")
            see("Make an account", 60)
            shot("35-logged-out")
            assertTrue(hub.profiles.names().isEmpty())
            tap("Log in")
            see("Forgot the password?")
            type(0, user); type(1, password)
            shot("36-log-in")
            tap("Log in")
            see("work", 60)
        } finally {
            var done = false
            main { if (hub.account.state.active) hub.account.deleteAccount(password) { done = true } else done = true }
            waitFor("the account to go") { done }
            main { activity.finish(); hub.profiles.names().forEach { hub.delete(it) }; hub.account.required = false }
        }
    }

    private fun asked(what: String, call: ((String?) -> Unit) -> Unit): String? {
        var done: Result<String?>? = null
        main { call { done = Result.success(it) } }
        waitFor(what) { done != null }
        return done!!.getOrNull()
    }

    private fun loggedIn(how: () -> Unit) {
        main { how() }
        waitFor("the login") { hub.account.state.busy == null && (hub.account.state.active || hub.account.state.error != null) }
    }

    private fun loggedOut() {
        main { hub.account.logOut() }
        waitFor("the log out") { !hub.account.state.active && hub.account.state.busy == null }
        assertTrue(hub.profiles.names().isEmpty())
    }

    @Test fun theRecoveryCodeAndANewPasswordLetTheUserBackIn() {
        assumeTrue("no local account server", runCatching { Http.send(Route.Direct, "GET", "$server/state").use { it.status } }.isSuccess)
        assumeTrue("this device's WebView cannot keep profiles apart", Engine.supported() && ProfileData.canReadCookies())
        assertTrue("wisp already has profiles here", hub.profiles.names().isEmpty())
        val user = "r" + SystemClock.elapsedRealtimeNanos().toString(36).takeLast(12)
        val second = "second password 22"
        val third = "third password 333"
        main { hub.account.required = false; hub.account.api = server; hub.profiles.create("work") }
        signIn("work", "kept")
        main { hub.account.signUp(user, password) }
        waitFor("the recovery code") { hub.account.state.recovery != null }
        val code = hub.account.state.recovery!!
        main { hub.account.recoverySaved() }
        waitFor("the first sync") { hub.account.state.synced > 0 }

        // A new password, refused without the old one.
        assertTrue(asked("a refusal") { done -> hub.account.changePassword("not the password", second, done) } != null)
        assertNull(asked("the new password") { done -> hub.account.changePassword(password, second, done) })
        loggedOut()
        loggedIn { hub.account.logIn(user, password) }
        assertTrue("the old password is over", !hub.account.state.active)
        loggedIn { hub.account.logIn(user, second) }
        assertNull(hub.account.state.error)
        assertEquals(listOf("work"), hub.profiles.names())
        loggedOut()

        // Forgotten: the code, typed any way, sets another one and opens the same profiles.
        loggedIn { hub.account.recover(user, "0000-0000-0000-0000-0000-0000-0000-0000", third) }
        assertTrue("a wrong code opens nothing", !hub.account.state.active)
        loggedIn { hub.account.recover(user, code.lowercase().replace("-", " "), third) }
        assertNull(hub.account.state.error)
        assertEquals(listOf("work"), hub.profiles.names())
        main { hub.account.place("work") {} }
        waitFor("its logins") { !hub.account.pending("work") }
        assertEquals("sid=kept", main { cookieManager("work").getCookie("$site/") })
        loggedOut()
        loggedIn { hub.account.logIn(user, second) }
        assertTrue("the password from before the code is over", !hub.account.state.active)
        loggedIn { hub.account.logIn(user, third) }
        assertNull(hub.account.state.error)

        assertNull(asked("the account to go") { done -> hub.account.deleteAccount(third, done) })
        main { hub.delete("work") }
    }

    /** A new account with "work" in it, open and backed up. */
    private fun openAndBackedUp(user: String) {
        main { hub.account.required = false; hub.profiles.create("work"); hub.profiles.setLastUrl("work", "http://127.0.0.1:9/") } // nothing there: no page from the internet
        signIn("work", "old")
        makeAccount(user)
        main { hub.open("work") }
        waitFor("its page") { main { hub.isAwake("work") && "work" !in hub.state.value.loading } }
        SystemClock.sleep(2_000) // what the load leaves behind is written
        sync()
    }

    private fun takenOver(user: String): Device {
        val other = Device(user)
        assertEquals("active", other.logIn()) // at once: nobody is waited for
        main { hub.account.sync() }
        waitFor("to hear of the takeover") { !hub.account.state.active && hub.account.state.busy == null }
        return other
    }

    @Test fun aReplacedPhoneTakesAwayWhatTheAccountHas() {
        ready()
        main { hub.account.api = server }
        val user = someone("u")
        openAndBackedUp(user)
        takenOver(user)
        assertEquals(emptyList<String>(), hub.profiles.names())
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun aSignInAfterTheLastBackupOutlivesSleepAndATakeover() {
        ready()
        main { hub.account.api = server }
        val user = someone("k")
        openAndBackedUp(user)
        signIn("work", "new")
        main { hub.sleep("work") } // nothing tells the account that a site signed in
        val other = takenOver(user)
        assertEquals(listOf("work"), hub.profiles.names())
        assertEquals(listOf("work"), hub.account.state.kept)
        other.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        sync()
        assertEquals("one profile, not a second copy", listOf("work"), hub.profiles.names())
        val check = Device(user)
        check.logIn()
        assertEquals(listOf("sid=new"), cookies(check.read(check.named("work"))))
        check.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun whenBothSidesChangedBothSignInsStay() {
        ready()
        main { hub.account.api = server }
        val user = someone("b")
        openAndBackedUp(user)
        signIn("work", "mine")
        main { hub.sleep("work") }
        val other = takenOver(user)
        val id = other.named("work")
        val theirs = LinkedHashMap<Any?, Any?>(other.read(id))
        theirs["cookies"] = (theirs["cookies"] as List<*>).map { c -> (c as List<*>).toMutableList().also { it[1] = "theirs" } }
        other.write(id, other.records().getValue(id) + 1, theirs)
        other.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        assertEquals(listOf("work", "work-2"), hub.profiles.names())
        main { hub.account.place("work") {} }
        waitFor("its logins") { !hub.account.pending("work") }
        assertEquals("sid=theirs", main { cookieManager("work").getCookie("$site/") })
        assertEquals("sid=mine", main { cookieManager("work-2").getCookie("$site/") })
        cleanUp()
    }

    @Test fun nothingIsBackedUpUntilAskedOrWispIsLeft() {
        ready()
        main { hub.account.api = server }
        val user = someone("n")
        openAndBackedUp(user)
        val id = text("work", "id")
        val before = text("work", "version")
        signIn("work", "new")
        main { hub.sleep("work") }
        SystemClock.sleep(3_000)
        assertEquals("sleeping backs nothing up", before, text("work", "version"))
        assertEquals(listOf("work"), main { hub.account.notBackedUp() })
        main { hub.account.foreground(true); hub.account.foreground(false) }
        waitFor("the backup on leaving") { text("work", "version") != before }
        assertEquals(id, text("work", "id"))
        cleanUp()
    }

    @Test fun aProfileBeingSentIsNotMarkedAsBackedUp() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "old")
            makeAccount(someone("f"))
            signIn("work", "new")
            main { hub.account.touched("work") }
            val latch = CountDownLatch(1)
            clash.hold = latch
            var done = false
            main { hub.account.sync { done = true } }
            waitFor("the upload to be on its way") { clash.held }
            // What a restart finds if wisp is stopped now: the profile must still count as not backed up.
            val marked = text("work", "clean") != null
            latch.countDown()
            waitFor("the sync") { done }
            assertTrue("marked before the server took it", !marked)
            assertTrue("marked once it did", text("work", "clean") != null)
            cleanUp()
        }
    }

    @Test fun aProxyNotYetBackedUpStaysWhenTheProfileChangedElsewhere() {
        ready()
        assumeTrue("this device's WebView cannot use a proxy", ProxyNet.supported())
        main { hub.account.required = false; hub.account.api = server; hub.profiles.create("work") }
        signIn("work", "kept")
        val user = someone("h")
        makeAccount(user)
        val proxy = ProxySpec(ProxyKind.Http, "127.0.0.1", 9)
        main { assertNull(hub.setProxy("work", proxy)) }
        val other = takenOver(user)
        assertEquals(listOf("work"), hub.profiles.names())
        val id = other.named("work")
        val theirs = LinkedHashMap<Any?, Any?>(other.read(id))
        theirs["history"] = listOf(listOf("$site/elsewhere", "Elsewhere"))
        other.write(id, other.records().getValue(id) + 1, theirs)
        other.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        assertEquals(listOf("work"), hub.profiles.names())
        assertEquals(proxy, main { hub.secretProxyOf("work") })
        assertTrue("locked", hub.profiles.flag("work", PROXY_LOCK))
        sync()
        val check = Device(user)
        check.logIn()
        assertTrue("the account has the proxy too", check.read(id)["proxy"] != null)
        check.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun cookiesImportedIntoAProfileNeverOpenedAreBackedUp() {
        ready()
        main { hub.account.api = server }
        val user = someone("i")
        neverOpened(user)
        assertNull(main { hub.importCookies("work", "added=1", "example.com") })
        waitFor("the imported cookie") { main { cookieManager("work").getCookie("$site/") }.orEmpty().contains("added=1") }
        sync()
        val check = Device(user)
        check.logIn()
        assertEquals(setOf("sid=kept", "added=1"), cookies(check.read(check.named("work"))).toSet())
        check.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun aLastProfileDeletedElsewhereLeavesTheBookmarks() {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("m")
            neverOpened(user)
            val page = "$site/kept"
            main { hub.applyShared(AccountRecord.Shared(listOf(Bookmark(page, "Kept")), null, "duckduckgo"), false) }
            sync()
            val shared = File(hub.profiles.root, ".account_version").readText()
            clash.list = """{"records":[{"id":"${text("work", "id")}","version":${text("work", "version")!!.toLong() + 1},"gone":true},{"id":"${AccountRecord.SHARED_ID}","version":$shared}]}"""
            sync()
            clash.list = null
            assertEquals(emptyList<String>(), hub.profiles.names())
            assertEquals(listOf(page), main { hub.state.value.bookmarks.map { it.url } })
            val check = Device(user)
            check.logIn()
            assertEquals(listOf(listOf(page, "Kept")), check.read(AccountRecord.SHARED_ID)["bookmarks"])
            check.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    @Test fun aProfileTheServerLeftOutIsSentAgainUnderANewId() {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("o")
            neverOpened(user)
            val before = text("work", "id")
            val shared = File(hub.profiles.root, ".account_version").readText()
            clash.list = """{"records":[{"id":"${AccountRecord.SHARED_ID}","version":$shared}]}"""
            sync()
            clash.list = null
            val after = text("work", "id")
            assertTrue("an old copy of the first id could be served over it", after != before)
            val check = Device(user)
            check.logIn()
            assertEquals(listOf("sid=kept"), cookies(check.read(after!!)))
            check.call("POST", "/release")
            main { hub.account.place("work") {} }
            waitFor("its logins") { !hub.account.pending("work") }
            assertEquals("sid=kept", main { cookieManager("work").getCookie("$site/") })
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    @Test fun aPasswordChangeWhoseAnswerWasLostCanBeTriedAgain() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api }
            val user = someone("p")
            val second = "second password 22"
            makeAccount(user)
            clash.lost = "/password"
            assertTrue(asked("no answer") { done -> hub.account.changePassword(password, second, done) } != null)
            clash.lost = null
            assertNull(asked("the second try") { done -> hub.account.changePassword(password, second, done) })
            assertNull(asked("the account to go") { done -> hub.account.deleteAccount(second, done) })
        }
    }

    /** Account A with "work", and wisp stopped in the middle of logging out of it. Returns account B, which is empty. */
    private fun stoppedWhileLoggingOut(): String {
        val other = someone("z")
        main { hub.account.required = false; hub.account.api = server }
        makeAccount(other)
        loggedOut()
        main { hub.profiles.create("work") }
        signIn("work", "kept")
        makeAccount(someone("g"))
        main { hub.account.releasing = { throw IllegalStateException("stopped") }; hub.account.logOut(force = true) }
        waitFor("the stop") { hub.account.state.busy == null && hub.account.state.error != null }
        main { hub.account.releasing = {} }
        return other
    }

    @Test fun profilesOfALogOutThatWasCutShortNeverJoinAnotherAccount() {
        ready()
        val other = stoppedWhileLoggingOut()
        loggedIn { hub.account.logIn(other, password) }
        sync()
        assertEquals(emptyList<String>(), hub.profiles.names())
        val check = Device(other)
        check.logIn()
        assertEquals(emptyList<String>(), check.records().keys.filter { it != AccountRecord.SHARED_ID })
        check.call("POST", "/release")
        loggedIn { hub.account.logIn(other, password) }
        cleanUp()
    }

    @Test fun aLogOutThatWasCutShortIsFinishedAtTheNextStart() {
        ready()
        stoppedWhileLoggingOut()
        assertEquals(listOf("work"), hub.profiles.names())
        val next = main { Account(app, app, hub) }
        waitFor("the profiles to go") { main { hub.profiles.names().isEmpty() } }
        assertNull(main { next.state.user })
    }

    private fun renamedOrDeletedWhileItsLoginsArePlaced(change: () -> Unit, left: List<String>) {
        ready()
        main { hub.account.api = server }
        val user = someone("y")
        val many = (1..200).map { listOf("https://s$it.example.com", listOf(listOf("k", "v"))) }
        waitingProfile(user) { it["storage"] = many }
        var done = false
        main { hub.open("work"); hub.account.place("work") { done = true }; change() }
        waitFor("the placing", 120) { done }
        assertEquals(left, hub.profiles.names())
        cleanUp()
    }

    @Test fun aProfileRenamedWhileItsLoginsArePlacedDoesNotComeBackEmpty() =
        renamedOrDeletedWhileItsLoginsArePlaced({ assertTrue(hub.rename("work", "job")) }, listOf("job"))

    @Test fun aProfileDeletedWhileItsLoginsArePlacedDoesNotComeBack() =
        renamedOrDeletedWhileItsLoginsArePlaced({ hub.delete("work") }, emptyList())

    private fun text(name: String, f: String) = hub.profiles.fileOf(name, "account_$f").takeIf { it.isFile }?.readText()

    @Test fun aRecoveryCodeNotYetSavedIsShownAgainAfterARestart() {
        ready()
        main { hub.account.required = false; hub.account.api = server }
        main { hub.account.signUp(someone("e"), password) }
        waitFor("the recovery code") { hub.account.state.recovery != null }
        val code = hub.account.state.recovery
        assertEquals(code, main { Account(app, app, hub).state.recovery })
        main { hub.account.recoverySaved() }
        assertNull(main { Account(app, app, hub).state.recovery })
        cleanUp()
    }

    @Test fun anAccountMadeButNeverAnsweredStillGivesItsRecoveryCode() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api }
            val user = someone("a")
            clash.lost = "/new"
            loggedIn { hub.account.signUp(user, password) }
            assertTrue(!hub.account.state.active && hub.account.state.recovery == null)
            clash.lost = null
            loggedIn { hub.account.signUp(user, password) }
            assertNull(hub.account.state.error)
            val code = hub.account.state.recovery!!
            main { hub.account.recoverySaved() }
            waitFor("the backup") { hub.account.state.synced > 0 }
            loggedOut()
            loggedIn { hub.account.recover(user, code, "another password 1") }
            assertNull(hub.account.state.error)
            assertNull(asked("the account to go") { done -> hub.account.deleteAccount("another password 1", done) })
        }
    }

    /** Stands between the phone and the server, and can answer every save of a record as if another had come first. */
    private inner class Clash : AutoCloseable {
        @Volatile var on = false
        /** Answered with status 200 in the server's place, to the list of records or to a save. */
        @Volatile var list: String? = null
        @Volatile var save: String? = null
        /** The answer to "who is active", as status and body; the shared record turned down; the server gone. */
        @Volatile var state: Pair<Int, String>? = null
        @Volatile var noShared = false
        @Volatile var down = false
        /** Passed to the server, but its answer never comes back. */
        @Volatile var lost: String? = null
        /** The same for a save of this record, and the connection just drops. */
        @Volatile var cut: String? = null
        /** The answer to a save waits here; `held` says it is waiting. */
        @Volatile var hold: CountDownLatch? = null
        @Volatile var held = false
        /** Answered in the server's place: one record, as version and sealed bytes. */
        @Volatile var newer: Triple<String, Long, ByteArray>? = null
        private val socket = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        val api = "http://127.0.0.1:${socket.localPort}/api/account"

        init {
            thread(isDaemon = true) {
                while (true) {
                    val c = runCatching { socket.accept() }.getOrNull() ?: break
                    thread(isDaemon = true) { runCatching { c.use(::serve) } }
                }
            }
        }

        private fun serve(c: java.net.Socket) {
            val head = parseHead(readHead(c.getInputStream()) ?: return)
            val (method, path) = head.first.split(' ')
            val body = c.getInputStream().upTo(head.header("Content-Length")?.toIntOrNull() ?: 0)
            fun answer(status: Int, version: String?, bytes: ByteArray) {
                val more = version?.let { "X-Wisp-Version: $it\r\n" }.orEmpty()
                c.getOutputStream().write("HTTP/1.1 $status x\r\nContent-Length: ${bytes.size}\r\n${more}Connection: close\r\n\r\n".toByteArray() + bytes)
                c.getOutputStream().flush()
            }
            if (down) return answer(503, null, """{"error":"Down."}""".toByteArray())
            state?.takeIf { method == "GET" && path.endsWith("/state") }?.let { return answer(it.first, null, it.second.toByteArray()) }
            if (noShared && method == "PUT" && path.endsWith(AccountRecord.SHARED_ID)) return answer(409, null, """{"error":"Another version was saved first.","version":0}""".toByteArray())
            list?.takeIf { method == "GET" && path.endsWith("/records") }?.let { return answer(200, null, it.toByteArray()) }
            save?.takeIf { method == "PUT" }?.let { return answer(200, null, it.toByteArray()) }
            newer?.takeIf { method == "GET" && path.endsWith("/records/${it.first}") }?.let { return answer(200, "${it.second}", it.third) }
            newer?.takeIf { method == "GET" && path.endsWith("/records") }?.let { return answer(200, null, """{"records":[{"id":"${it.first}","version":${it.second}}]}""".toByteArray()) }
            if (on && method == "PUT") return answer(409, null, """{"error":"Another version was saved first.","version":0}""".toByteArray())
            val pass = listOf("Authorization", "X-Wisp-User", "X-Wisp-Version", "Content-Type").mapNotNull { k -> head.header(k)?.let { k to it } }
            Http.send(Route.Direct, method, server.removeSuffix("/api/account") + path, pass, body.takeIf { it.isNotEmpty() }).use { r ->
                if (method == "PUT" && !path.endsWith(AccountRecord.SHARED_ID)) hold?.let { held = true; it.await(60, TimeUnit.SECONDS); held = false }
                if (method == "PUT" && cut?.let(path::endsWith) == true) return
                if (lost?.let(path::endsWith) == true) return answer(503, null, """{"error":"Down."}""".toByteArray())
                answer(r.status, r.header("X-Wisp-Version"), r.bytes(8_000_000))
            }
        }

        override fun close() { runCatching { socket.close() } }
    }

    private fun ready(): Boolean {
        assumeTrue("no local account server", runCatching { Http.send(Route.Direct, "GET", "$server/state").use { it.status } }.isSuccess)
        assumeTrue("this device's WebView cannot keep profiles apart", Engine.supported() && ProfileData.canReadCookies())
        assertTrue("wisp already has profiles here", hub.profiles.names().isEmpty())
        return true
    }

    private fun someone(prefix: String) = prefix + SystemClock.elapsedRealtimeNanos().toString(36).takeLast(12)

    private fun makeAccount(user: String) {
        main { hub.account.signUp(user, password) }
        waitFor("the recovery code") { hub.account.state.recovery != null }
        main { hub.account.recoverySaved() }
        waitFor("the first sync") { hub.account.state.synced > 0 }
    }

    /** A new account with "work" in it, then out and in again: "work" is here and has never been opened. */
    private fun neverOpened(user: String) {
        main { hub.account.required = false; hub.profiles.create("work") }
        signIn("work", "kept")
        makeAccount(user)
        loggedOut()
        loggedIn { hub.account.logIn(user, password) }
        assertTrue(hub.account.pending("work"))
    }

    private fun cleanUp() {
        if (hub.account.state.user != null && hub.account.state.active) asked("the account to go") { done -> hub.account.deleteAccount(password, done) }
        main { hub.profiles.names().forEach { hub.delete(it) } }
    }

    @Test fun deletingTheAccountKeepsLoginsThatWereNeverOpened() {
        ready()
        main { hub.account.api = server }
        neverOpened(someone("d"))
        assertNull(asked("the account to go") { done -> hub.account.deleteAccount(password, done) })
        assertTrue(!hub.account.pending("work"))
        assertEquals("sid=kept", main { cookieManager("work").getCookie("$site/") })
        cleanUp()
    }

    @Test fun aNewAccountUnderTheSameNameTakesEverythingAgain() {
        ready()
        main { hub.account.api = server }
        val user = someone("s")
        neverOpened(user)
        // Another device deletes the account.
        val other = Device(user)
        other.logIn()
        val auth = Base64.getUrlEncoder().withoutPadding().encodeToString(AccountCrypto.auth(AccountCrypto.root(user, password)))
        other.call("DELETE", "", Json.write(mapOf("auth" to auth)).toString().toByteArray())
        main { hub.account.sync() }
        waitFor("to be logged out") { hub.account.state.again }
        assertEquals(listOf("work"), hub.profiles.names())

        makeAccount(user)
        assertNull(hub.account.state.syncError)
        val check = Device(user)
        check.logIn()
        assertEquals(listOf("sid=kept"), cookies(check.read(check.named("work"))))
        check.call("POST", "/release")
        main { hub.account.sync() }
        waitFor("to hear of the takeover") { !hub.account.state.active }
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun aSaveThatIsTurnedDownNeverCostsTheProfile() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            val user = someone("c")
            makeAccount(user)

            clash.on = true
            signIn("work", "changed")
            main { hub.account.touched("work") }
            main { hub.account.logOut() }
            waitFor("the answer to log out") { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
            assertEquals(listOf("work"), hub.account.state.unsaved)
            assertEquals(listOf("work"), hub.profiles.names())
            main { hub.account.keepProfiles() }

            // Another device takes over while this one still cannot save.
            val other = Device(user)
            assertEquals("active", other.logIn())
            main { hub.account.touched("work") }
            main { hub.account.sync() }
            waitFor("to hear of the takeover") { !hub.account.state.active }
            assertEquals(listOf("work"), hub.profiles.names())
            assertEquals(listOf("work"), hub.account.state.kept)

            // And one that was never saved, when the takeover is already over.
            clash.on = false
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            main { hub.profiles.create("fresh") }
            other.logIn()
            clash.on = true
            main { hub.account.sync() }
            waitFor("to hear of the takeover") { !hub.account.state.active }
            assertTrue("fresh" in hub.profiles.names())
            clash.on = false
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    /** A reply that is not the server's: nothing may change here, and the change made on this phone must still get there. */
    private fun garbled(listReply: String) {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            val user = someone("g")
            makeAccount(user)

            signIn("work", "changed")
            main { hub.account.touched("work") }
            clash.list = listReply
            assertTrue("the sync says it failed", asked("a sync") { done -> hub.account.sync(done) } != null)
            assertTrue("still known as saved", hub.profiles.fileOf("work", "account_version").isFile)
            clash.list = null

            // A save that only seems to succeed is not one either.
            clash.save = listReply
            main { hub.account.logOut() }
            waitFor("the answer to log out") { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
            assertEquals(listOf("work"), hub.account.state.unsaved)
            assertEquals(listOf("work"), hub.profiles.names())
            clash.save = null
            main { hub.account.keepProfiles() }

            sync()
            loggedOut()
            val other = Device(user)
            other.logIn()
            assertEquals(listOf("sid=changed"), cookies(other.read(other.named("work"))))
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    @Test fun aWebPageInPlaceOfTheListChangesNothing() = garbled("<html><body>Log in to this network</body></html>")

    @Test fun aCutOffListChangesNothing() = garbled("{\"records\":[{\"id\":\"00")

    @Test fun onlyAPlain200SaysTheProfilesMoved() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            makeAccount(someone("p"))
            clash.state = 203 to """{"state":"replaced"}"""
            assertTrue("the sync says it failed", asked("a sync") { done -> hub.account.sync(done) } != null)
            assertTrue(hub.account.state.active)
            assertEquals(listOf("work"), hub.profiles.names())
            clash.state = null
            cleanUp()
        }
    }

    @Test fun bookmarksThatCouldNotBeSavedAreNotThrownAway() {
        ready()
        Clash().use { clash ->
            val page = "https://bookmarked.example/"
            fun marked() = main { hub.profiles.bookmarks().map { it.url } }
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            val user = someone("b")
            makeAccount(user)
            main { hub.applyShared(AccountRecord.Shared(listOf(Bookmark(page, "kept")), null, null), merge = true) }

            fun loggingOutAsks() {
                main { hub.account.logOut() }
                waitFor("the answer to log out") { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
                assertEquals(listOf("the bookmarks"), hub.account.state.unsaved)
                assertEquals(listOf(page), marked())
                main { hub.account.keepProfiles() }
            }
            clash.noShared = true
            loggingOutAsks()
            clash.noShared = false
            clash.down = true
            loggingOutAsks()
            clash.down = false

            // Another device takes over while they still cannot be saved.
            clash.noShared = true
            val other = Device(user)
            other.logIn()
            main { hub.account.sync() }
            waitFor("to hear of the takeover") { !hub.account.state.active }
            assertEquals(listOf(page), marked())

            // They join the account at the next login.
            clash.noShared = false
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            sync()
            loggedOut()
            assertTrue(marked().isEmpty())
            other.logIn()
            assertTrue(other.read(AccountRecord.SHARED_ID)["bookmarks"].toString().contains(page))
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            main { hub.removeBookmark(page) }
            cleanUp()
        }
    }

    /**
     * A server that was tampered with cannot bring an older copy of the bookmarks back, also after it first left the record out or
     * called it deleted: sent again as version 1, the phone would forget what it has seen.
     */
    @Test fun anOlderCopyOfTheBookmarksIsRefusedHoweverTheServerGoesAboutIt() {
        ready()
        Clash().use { clash ->
            val old = "https://old.example/"
            val new = "https://new.example/"
            fun marked() = main { hub.profiles.bookmarks().map { it.url } }
            fun mark(url: String) = main { hub.applyShared(AccountRecord.Shared(listOf(Bookmark(url, "kept")), null, null), merge = true) }
            fun shared(f: String) = File(hub.profiles.root, ".account_$f")
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            val user = someone("s")
            makeAccount(user)
            mark(old); sync()
            val oldVersion = shared("version").readText().toLong()
            val oldBytes = shared("record").readBytes()
            main { hub.removeBookmark(old) }
            mark(new); sync()
            val version = shared("version").readText().toLong()
            val work = """{"id":"${text("work", "id")}","version":${text("work", "version")}}"""
            fun listing(sharedEntry: String?) = """{"records":[${listOfNotNull(work, sharedEntry).joinToString()}]}"""
            fun entry(v: Long, gone: Boolean = false) = """{"id":"${AccountRecord.SHARED_ID}","version":$v,"gone":$gone}"""

            for (tampered in listOf(listing(null), listing(entry(version + 5, gone = true)), listing(entry(oldVersion)))) {
                clash.list = tampered
                syncFails()
                assertEquals(listOf(new), marked())
                assertEquals("what was seen is not forgotten", "$version", shared("version").takeIf { it.isFile }?.readText())
            }
            // Then the older copy itself.
            clash.list = listing(entry(oldVersion))
            clash.newer = Triple(AccountRecord.SHARED_ID, oldVersion, oldBytes)
            syncFails()
            assertEquals(listOf(new), marked())
            // What may be the only good copy does not go without a question.
            main { hub.account.logOut() }
            waitFor("the answer to log out") { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
            assertEquals(listOf("the bookmarks"), hub.account.state.unsaved)
            main { hub.account.keepProfiles() }
            // A server that is right again is believed again.
            clash.list = null; clash.newer = null
            sync()
            assertEquals(listOf(new), marked())
            main { hub.removeBookmark(new) }
            cleanUp()
        }
    }

    /** The list says there is something newer, and only the download is an older copy. */
    @Test fun anOlderCopyOfTheBookmarksThatComesAsTheNewestIsRefused() {
        ready()
        Clash().use { clash ->
            val old = "https://old.example/"
            val new = "https://new.example/"
            fun marked() = main { hub.profiles.bookmarks().map { it.url } }
            fun mark(url: String) = main { hub.applyShared(AccountRecord.Shared(listOf(Bookmark(url, "kept")), null, null), merge = true) }
            fun shared(f: String) = File(hub.profiles.root, ".account_$f")
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work") }
            signIn("work", "kept")
            makeAccount(someone("n"))
            mark(old); sync()
            val oldVersion = shared("version").readText().toLong()
            val oldBytes = shared("record").readBytes()
            main { hub.removeBookmark(old) }
            mark(new); sync()
            val version = shared("version").readText().toLong()
            val work = """{"id":"${text("work", "id")}","version":${text("work", "version")}}"""
            clash.list = """{"records":[$work,{"id":"${AccountRecord.SHARED_ID}","version":${version + 1},"gone":false}]}"""
            clash.newer = Triple(AccountRecord.SHARED_ID, oldVersion, oldBytes)
            syncFails()
            assertEquals(listOf(new), marked())
            assertEquals("$version", shared("version").readText())
            clash.list = null; clash.newer = null
            sync()
            main { hub.removeBookmark(new) }
            cleanUp()
        }
    }

    // ---- a file that cannot be read for a moment is not a missing one ----

    private fun unreadable(f: File, during: () -> Unit) {
        assertTrue(f.setReadable(false))
        try { during() } finally { f.setReadable(true) }
    }

    /** Built without the record it has, the next one would replace the account's with less. */
    @Test fun aRecordThatCannotBeReadIsNotReplaced() {
        ready()
        main { hub.account.required = false; hub.account.api = server; hub.profiles.create("work") }
        signIn("work", "kept")
        val user = someone("u")
        makeAccount(user)
        val before = text("work", "version")
        val sharedBefore = File(hub.profiles.root, ".account_version").readText()
        signIn("work", "changed")
        main { hub.account.touched("work") }
        unreadable(hub.profiles.fileOf("work", "account_record")) {
            syncFails()
            assertEquals(before, text("work", "version"))
        }
        main { hub.applyShared(AccountRecord.Shared(listOf(Bookmark("https://new.example/", "New")), null, null), merge = true) }
        unreadable(File(hub.profiles.root, ".account_record")) {
            syncFails()
            assertEquals(sharedBefore, File(hub.profiles.root, ".account_version").readText())
        }
        sync()
        main { hub.removeBookmark("https://new.example/") }
        cleanUp()
    }

    /** The Keystore does not give the password now. That is no reason to tell the account that there is none. */
    @Test fun aProxyPasswordThatCannotBeReadStaysInTheAccount() {
        ready()
        main { hub.account.required = false; hub.account.api = server; hub.profiles.create("work") }
        main { assertNull(hub.setProxy("work", ProxySpec(ProxyKind.Http, "127.0.0.1", 9, "me", "secret"))) }
        val user = someone("y")
        makeAccount(user)
        // As after a start at which the password could not be unsealed.
        main { hub.forgetPasswordForTest("work"); hub.account.touched("work") }
        sync()
        val got = serverRecordOfWork(user)
        assertEquals("secret", (got["proxy"] as List<*>)[4])
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    private fun serverRecordOfWork(user: String): Map<*, *> = Device(user).let { d -> d.logIn(); d.read(d.named("work")).also { d.call("POST", "/release") } }

    /** The link works once: what was taken must outlive a moment in which its key cannot be read. */
    @Test fun aSharedProfileIsNotThrownAwayWhenItsKeyCannotBeRead() {
        val bytes = File(app.filesDir, "share_taken")
        val key = File(app.filesDir, "share_taken_key")
        bytes.writeBytes(byteArrayOf(1, 2, 3))
        key.writeText("sealed")
        try {
            unreadable(key) { main { Sharing(app, app, hub) } }
            assertTrue(bytes.isFile && key.isFile)
        } finally { bytes.delete(); key.delete() }
    }

    // ---- the second review's findings (docs/android-accounts-findings.md) ----

    private fun serverRecord(user: String, id: String): Map<*, *> = Device(user).let { d -> d.logIn(); d.read(id).also { d.call("POST", "/release") } }

    private fun syncFails() = assertTrue("the sync says it failed", asked("a sync") { done -> hub.account.sync(done) } != null)

    /** A6: a save that arrived, though its answer did not, must not count as a backup of what changed after it. */
    private fun afterALostAnswer(change: () -> Unit, check: (Map<*, *>) -> Unit) {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("l")
            openAndBackedUp(user)
            main { hub.sleep("work") }
            val id = text("work", "id")!!
            signIn("work", "sent")
            main { hub.account.touched("work") }
            clash.cut = id
            syncFails()
            clash.cut = null
            change()
            sync()
            check(serverRecord(user, id))
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    @Test fun aSignInAfterALostAnswerIsStillBackedUp() = afterALostAnswer({ signIn("work", "later"); main { hub.account.touched("work") } }) {
        assertEquals(listOf("sid=later"), cookies(it))
    }

    @Test fun aRenameAfterALostAnswerIsStillBackedUp() = afterALostAnswer({ main { assertTrue(hub.rename("work", "job")) } }) {
        assertEquals("job", it["name"])
        assertEquals(listOf("job"), hub.profiles.names())
    }

    /** A7: `name` is backed up, the server's answer waits, and `meanwhile` happens. */
    private fun whileBeingSent(name: String, clash: Clash, meanwhile: () -> Unit) {
        val latch = CountDownLatch(1)
        clash.hold = latch
        main { hub.account.sync() }
        waitFor("the save to reach the server") { clash.held }
        main { meanwhile() }
        clash.hold = null
        latch.countDown()
        sync()
        sync()
    }

    private fun duringASend(fresh: Boolean, meanwhile: (String) -> Unit, check: (Device, String) -> Unit) {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("m")
            openAndBackedUp(user)
            val name = if (fresh) "fresh" else "work"
            if (fresh) main { hub.profiles.create(name); hub.profiles.setLastUrl(name, "http://127.0.0.1:9/") } else { main { hub.sleep(name) } }
            signIn(name, "new")
            main { hub.account.touched(name) }
            var id: String? = null
            whileBeingSent(name, clash) { id = text(name, "id"); meanwhile(name) }
            assertNull(hub.account.state.syncError)
            val other = Device(user)
            other.logIn()
            check(other, id!!)
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    private fun gone(d: Device, id: String) = assertTrue("it stays deleted on the server", runCatching { d.call("GET", "/records/$id") }.isFailure)

    @Test fun aNewProfileDeletedWhileBeingSentStaysDeleted() = duringASend(true, { hub.delete(it) }) { d, id ->
        assertEquals(listOf("work"), hub.profiles.names())
        gone(d, id)
    }

    @Test fun aSavedProfileDeletedWhileBeingSentStaysDeleted() = duringASend(false, { hub.delete(it) }) { d, id ->
        assertEquals(emptyList<String>(), hub.profiles.names())
        gone(d, id)
    }

    @Test fun aProfileRenamedWhileBeingSentIsSavedUnderItsNewName() = duringASend(false, { assertTrue(hub.rename(it, "job")) }) { d, id ->
        assertEquals(listOf("job"), hub.profiles.names())
        assertEquals("job", d.read(id)["name"])
    }

    @Test fun aProfileDeletedAfterALostFirstAnswerStaysDeleted() {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("f")
            openAndBackedUp(user)
            main { hub.profiles.create("fresh"); hub.profiles.setLastUrl("fresh", "http://127.0.0.1:9/"); hub.account.touched("fresh") }
            signIn("fresh", "new")
            val latch = CountDownLatch(1)
            clash.hold = latch
            var first: Result<String?>? = null
            main { hub.account.sync { first = Result.success(it) } }
            waitFor("the save to reach the server") { clash.held }
            val id = text("fresh", "id")!!
            clash.cut = id
            latch.countDown()
            clash.hold = null
            waitFor("that sync to end") { first != null }
            assertTrue("its answer never came", first!!.getOrNull() != null)
            clash.cut = null
            main { hub.delete("fresh") }
            sync()
            sync()
            assertEquals(listOf("work"), hub.profiles.names())
            val other = Device(user)
            other.logIn()
            gone(other, id)
            other.call("POST", "/release")
            loggedIn { hub.account.logIn(user, password) }
            cleanUp()
        }
    }

    /** A profile the account has, not opened here yet, whose record says `change`. */
    private fun waitingProfile(user: String, change: (MutableMap<Any?, Any?>) -> Unit): String {
        main { hub.account.required = false; hub.profiles.create("work"); hub.profiles.setLastUrl("work", "http://127.0.0.1:9/") }
        signIn("work", "kept")
        makeAccount(user)
        loggedOut()
        val d = Device(user)
        d.logIn()
        val id = d.named("work")
        d.write(id, d.records().getValue(id) + 1, LinkedHashMap<Any?, Any?>(d.read(id)).also(change))
        d.call("POST", "/release")
        loggedIn { hub.account.logIn(user, password) }
        assertTrue(hub.account.pending("work"))
        return id
    }

    private fun placeWork() {
        var done = false
        main { hub.account.place("work") { done = true } }
        waitFor("the placing to end", 120) { done }
    }

    @Test fun siteStorageThatCouldNotBeWrittenStaysInTheAccount() {
        ready()
        main { hub.account.api = server }
        val user = someone("q")
        val big = "x".repeat(11_000_000) // more than a site may keep
        val id = waitingProfile(user) { it["storage"] = listOf(listOf(site, listOf(listOf("big", big)))) }
        placeWork()
        assertTrue("it is not counted as put in place", hub.account.pending("work"))

        // Opening says so; opening again opens it without, and the account keeps its copy.
        main { hub.open("work") }
        waitFor("to be told") { main { !hub.isAwake("work") && "site data" in hub.state.value.message.orEmpty() } }
        main { hub.open("work") }
        waitFor("it to open") { main { hub.isAwake("work") && "work" !in hub.state.value.loading } }
        main { hub.sleep("work") }
        sync()
        assertTrue(serverRecord(user, id)["storage"].toString().contains(big.take(100)))
        loggedIn { hub.account.logIn(user, password) }
        cleanUp()
    }

    @Test fun aNewerCopyThatArrivesWhileLoginsArePlacedIsPlacedToo() {
        ready()
        Clash().use { clash ->
            main { hub.account.api = clash.api }
            val user = someone("w")
            val many = (1..200).map { listOf("https://s$it.example.com", listOf(listOf("k", "v"))) }
            val id = waitingProfile(user) { it["storage"] = many }
            val d = Device(user) // the key, without taking the phone's place: read from what the phone already has
            val root = AccountCrypto.root(user, password)
            d.key = main { hub.account.keyForTest()!! }
            val version = text("work", "version")!!.toLong()
            val had = Json.read(String(AccountCrypto.openRecord(d.key, id, version, hub.profiles.fileOf("work", "account_record").readBytes()))) as Map<*, *>
            val next = LinkedHashMap<Any?, Any?>(had)
            next["cookies"] = (next["cookies"] as List<*>).map { c -> (c as List<*>).toMutableList().also { it[1] = "newer" } }
            next["storage"] = emptyList<Any>()
            var done = false
            main { hub.account.place("work") { done = true } }
            clash.newer = Triple(id, version + 1, AccountCrypto.sealRecord(d.key, id, version + 1, Json.write(next).toString().toByteArray()))
            main { hub.account.sync() }
            waitFor("the newer copy") { text("work", "version") == "${version + 1}" }
            assertTrue("the first placing is still going", !done)
            waitFor("both placings", 120) { done }
            assertTrue(!hub.account.pending("work"))
            assertEquals("sid=newer", main { cookieManager("work").getCookie("$site/") })
            clash.newer = null
            cleanUp()
        }
    }

    @Test fun loggingOutWithoutTheServerAsksAboutDeletions() {
        ready()
        Clash().use { clash ->
            main { hub.account.required = false; hub.account.api = clash.api; hub.profiles.create("work"); hub.profiles.create("other") }
            makeAccount(someone("o"))
            clash.down = true
            main { hub.delete("other"); hub.account.logOut() }
            waitFor("the answer to log out") { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
            assertEquals(listOf("deleted profiles"), hub.account.state.unsaved)
            clash.down = false
            main { hub.account.keepProfiles() }
            cleanUp()
        }
    }

    @Test fun aProxiedProfileIsLeftInTheAccountByAWebViewThatCannotUseProxies() {
        ready()
        main { hub.account.api = server }
        val user = someone("y")
        main { hub.account.required = false; hub.profiles.create("work") }
        makeAccount(user)
        val d = Device(user)
        d.logIn()
        d.write("cd".repeat(16), 1, mapOf("wisp" to "1", "name" to "far", "flags" to "lock", "proxy" to listOf("socks5", "127.0.0.1", "9", "", ""), "history" to emptyList<Any>(), "cookies" to emptyList<Any>(), "storage" to emptyList<Any>()))
        d.call("POST", "/release")
        try {
            ProxyNet.without = true
            loggedIn { hub.account.logIn(user, password) }
            assertEquals(listOf("work"), hub.profiles.names())
            assertTrue(main { hub.state.value.message.orEmpty() }, "far" in main { hub.state.value.message.orEmpty() })
            main { hub.open("work") }
            waitFor("the plain profile to open") { main { hub.isAwake("work") } }
        } finally { ProxyNet.without = false }
        sync()
        assertEquals("it comes once it can", listOf("far", "work"), hub.profiles.names())
        cleanUp()
    }

    @Test fun aNewerProfileIsMarkedAsWaitingBeforeItsVersionIsWrittenDown() {
        ready()
        main { hub.account.api = server }
        val user = someone("z")
        var seen: Boolean? = null
        main { hub.account.noted = { seen = hub.account.pending(it) } }
        try {
            waitingProfile(user) { }
            assertEquals(true, seen)
        } finally { main { hub.account.noted = {} } }
        cleanUp()
    }

    @Test fun aSiteThatNeverAnswersIsNotCountedAsBackedUp() {
        ready()
        main { hub.account.api = server }
        val user = someone("v")
        // Written this way WebView loads it under another address, so its page never counts as the site's.
        main { hub.account.required = false; hub.profiles.create("work"); hub.profiles.setLastUrl("work", "http://127.1:9/") }
        signIn("work", "kept")
        makeAccount(user)
        assertEquals(listOf("work"), main { hub.account.notBackedUp() })
        main { hub.account.logOut() }
        waitFor("the answer to log out", 120) { hub.account.state.busy == null && (hub.account.state.unsaved.isNotEmpty() || !hub.account.state.active) }
        assertEquals(listOf("work"), hub.account.state.unsaved)
        main { hub.account.keepProfiles() }
        cleanUp()
    }

    @Test fun profilesFollowTheAccountBetweenTwoDevices() {
        assumeTrue("no local account server", runCatching { Http.send(Route.Direct, "GET", "$server/state").use { it.status } }.isSuccess)
        assumeTrue("this device's WebView cannot keep profiles apart", Engine.supported() && ProfileData.canReadCookies())
        assertTrue("wisp already has profiles here", hub.profiles.names().isEmpty())
        val user = "t" + SystemClock.elapsedRealtimeNanos().toString(36).takeLast(12)
        main { hub.account.required = false; hub.account.api = server; hub.profiles.create("work") }
        signIn("work", "first")
        main { hub.profiles.setLook("work", Look(zoom = 150)); hub.setPinned("work", true) }

        // Making an account moves the profile that was already here into it.
        main { hub.account.signUp(user, password) }
        waitFor("the recovery code") { hub.account.state.recovery != null }
        main { hub.account.recoverySaved() }
        waitFor("the first sync") { hub.account.state.synced > 0 }
        assertNull(hub.account.state.syncError)

        // What changed is backed up, another device logs in, and this one is told and lets the profiles go.
        signIn("work", "changed")
        main { hub.account.touched("work") }
        sync()
        val laptop = Device(user)
        assertEquals("active", laptop.logIn())
        sync()
        assertEquals("Test laptop", hub.account.state.movedTo)
        assertTrue(hub.profiles.names().isEmpty())
        assertEquals("active", laptop.json("GET", "/state")["state"])
        val id = laptop.named("work")
        val record = laptop.read(id)
        assertEquals(listOf("sid=changed"), cookies(record))
        assertTrue(record["storage"].toString().contains("changed"))
        assertEquals("150", record["zoom"])

        // That device changes the profile, adds what only it knows, and makes another one.
        laptop.write(id, laptop.records().getValue(id) + 1, record.toMutableMap<Any?, Any?>().apply {
            put("laptop_only", "keep me"); put("cookies", listOf(listOf("sid", "from-laptop", "example.com", "/", "${System.currentTimeMillis() / 1000 + 86_400}", "so")))
        })
        laptop.write("ab".repeat(16), 1, mapOf("wisp" to "1", "name" to "extra", "flags" to "", "history" to emptyList<Any>(), "cookies" to emptyList<Any>(), "storage" to emptyList<Any>()))

        // Back on the phone.
        main { hub.account.logIn(user, password) }
        waitFor("the login") { hub.account.state.busy == null && hub.account.state.synced > 0 }
        assertNull(hub.account.state.error)
        assertEquals(listOf("extra", "work"), hub.profiles.names())
        assertTrue(hub.account.pending("work"))
        assertEquals(150, hub.profiles.look("work").zoom)
        main { hub.account.place("work") {} }
        waitFor("its logins") { !hub.account.pending("work") }
        assertEquals("sid=from-laptop", main { cookieManager("work").getCookie("$site/") })

        // A sync right after sends nothing Android would have made up, and what the laptop added is still there.
        main { hub.account.touched("work") }
        sync()
        main { hub.delete("extra") }
        sync()

        // Logging out removes the profiles here; logging in brings them back.
        main { hub.account.logOut() }
        waitFor("the log out") { !hub.account.state.active && hub.account.state.busy == null }
        assertTrue(hub.account.state.unsaved.isEmpty())
        assertTrue(hub.profiles.names().isEmpty())
        assertEquals("active", laptop.logIn())
        val after = laptop.read(id)
        assertEquals("keep me", after["laptop_only"])
        assertEquals(listOf("sid=from-laptop"), cookies(after))
        assertTrue(after["storage"].toString().contains("changed"))
        assertTrue("a deleted profile stays deleted", runCatching { laptop.call("GET", "/records/${"ab".repeat(16)}") }.isFailure)
        laptop.call("POST", "/release")

        main { hub.account.logIn(user, password) }
        waitFor("the last login") { hub.account.state.busy == null && hub.account.state.active }
        assertEquals(listOf("work"), hub.profiles.names())

        // Leaving nothing behind.
        var why: String? = "not yet"
        main { hub.account.deleteAccount(password) { why = it } }
        waitFor("the account to go") { why != "not yet" }
        assertNull(why)
        main { hub.delete("work") }
    }
}
