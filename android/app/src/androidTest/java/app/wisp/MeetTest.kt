package app.wisp

import android.app.Application
import android.content.Intent
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/**
 * The phone's part of an account that wisp on a computer made: `wisp --apptest iphone` there, this here, at the same time, both
 * on one local server, with the computer's test site and proxy reached through `adb reverse`. The computer's part, and what its
 * site sees of the pages opened here, is `with_an_iphone` in src/apptest.rs. Skipped unless a `meet` username is given.
 */
@RunWith(AndroidJUnit4::class)
class MeetTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val hub get() = (app as WispApp).hub
    private val args = InstrumentationRegistry.getArguments()

    private fun <T> main(block: () -> T): T { var r: Result<T>? = null; ins.runOnMainSync { r = runCatching(block) }; return r!!.getOrThrow() }

    private fun waitFor(what: String, seconds: Int = 60, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + seconds * 1000
        while (!ok()) {
            if (SystemClock.uptimeMillis() > end) throw AssertionError("timed out waiting for $what: ${main { hub.account.state to hub.state.value.sites }}")
            SystemClock.sleep(300)
        }
    }

    private fun sync() { var done = false; main { hub.account.sync { done = true } }; waitFor("a sync") { done } }

    private fun loaded(name: String, query: String) {
        waitFor("$name at $query") { main { hub.state.value.let { s -> s.active == name && name in s.live && name !in s.loading && s.sites[name].orEmpty().endsWith("?$query") } } }
        SystemClock.sleep(2_000) // what the page's own script does after that
        var body: String? = null
        main { hub.pageOf(name)!!.evaluateJavascript("document.body.innerText") { body = it } }
        waitFor("an answer from $name's page") { body != null }
        assertEquals("$name at $query shows the site's own page", "\"in\"", body!!.replace("\\n", ""))
    }

    @Test fun profilesOfTheComputerOpenHereAndGoBack() {
        val user = args.getString("meet")
        assumeTrue("run with the desktop's apptest", user != null)
        val activity = ins.startActivitySync(Intent(app, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        try {
            main { hub.account.required = false; hub.account.api = args.getString("account")!!; hub.account.logIn(user!!, "correct horse") }
            waitFor("the login", 90) { hub.account.state.busy == null && (hub.account.state.synced > 0 || hub.account.state.error != null) }
            assertEquals(null, hub.account.state.error)
            assertEquals(listOf("far", "work"), hub.profiles.names())
            assertEquals(listOf("A"), main { hub.state.value.bookmarks.map { it.title } })
            assertTrue(main { hub.state.value.proxies["far"] }.orEmpty().startsWith("socks5"))

            val last = hub.profiles.lastUrl("work")!!
            assertTrue(last, last.endsWith("/in?last"))
            val base = last.removeSuffix("/in?last")
            // The computer's site is on 127.0.0.1. wisp's helper never gets its password from such a page (a server on the phone itself
            // could be posing as the helper), and each profile remembers its own. So work answers the helper on a site by name first,
            // as it would in real use.
            main { hub.open("work") }
            SystemClock.sleep(1_000)
            main { hub.go("https://example.com/") }
            waitFor("example.com") { main { hub.state.value.let { s -> "work" !in s.loading && s.sites["work"].orEmpty().startsWith("https://example.com") } } }
            SystemClock.sleep(2_000)
            main { hub.go(last) }
            loaded("work", "last")
            main { hub.go("$base/in?moved") }
            loaded("work", "moved")
            main { hub.open("far") }
            loaded("far", "far")
            main { hub.open("from-phone") }
            waitFor("the new profile") { main { "from-phone" in hub.state.value.live } }
            SystemClock.sleep(1_000)
            main { hub.go("$base/in?phone") }
            loaded("from-phone", "phone")

            // The computer takes them back.
            val end = SystemClock.uptimeMillis() + 150_000
            while (hub.account.state.active && SystemClock.uptimeMillis() < end) { sync(); SystemClock.sleep(1_000) }
            assertTrue("the computer did not come", !hub.account.state.active)
            waitFor("the profiles to leave") { main { hub.profiles.names().isEmpty() } }
        } finally { main { activity.finish() } }
    }
}
