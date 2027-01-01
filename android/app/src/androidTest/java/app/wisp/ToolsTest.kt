package app.wisp

import android.app.Application
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.net.ServerSocket
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith

/** The script button and the console. */
@RunWith(AndroidJUnit4::class)
class ToolsTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val server = ServerSocket(0, 50)
    private val base = "http://${Stage.own}:${server.localPort}"
    private val other = "http://localhost:${server.localPort}"
    private lateinit var hub: Hub
    private lateinit var folder: File

    private fun <T> main(block: () -> T): T { var r: Result<T>? = null; ins.runOnMainSync { r = runCatching(block) }; return r!!.getOrThrow() }
    private fun waitFor(what: String, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + 20_000
        while (!ok()) { check(SystemClock.uptimeMillis() < end) { "timed out waiting for $what: ${main { "${hub.state.value.message} / ${title("a")} / ${hub.consoleLines("a")}" }}" }; SystemClock.sleep(50) }
    }

    /** A page with a disabled button that counts its presses in the title, and the same inside a frame. */
    private val page = "<!doctype html><title>0 0</title><button disabled onclick=\"n++;say()\">Buy</button><iframe srcdoc=\"<button onclick=&quot;parent.f++;parent.say()&quot;>in a frame</button>\"></iframe>" +
        "<script>var n=0,f=0;function say(){document.title=n+' '+f}</script>"

    @Before fun start() {
        assumeTrue(Engine.supported())
        thread(isDaemon = true) {
            while (true) {
                val c = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    runCatching {
                        c.use {
                            val path = parseHead(readHead(c.getInputStream()) ?: return@use).first.split(' ')[1]
                            val body = (if (path == "/logs") "<!doctype html><title>logs</title><script>console.log('hello',42);console.warn('careful');console.error('broken');nothingHere()</script>" else page).toByteArray()
                            c.getOutputStream().apply { write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray() + body); flush() }
                        }
                    }
                }
            }
        }
        folder = File(app.cacheDir, "toolstest-" + SystemClock.uptimeMillis())
        hub = main { Hub(app, Profiles(folder), Rules(""), keeper = false) }
        main { hub.profiles.create("a"); hub.profiles.create("b") }
    }

    @After fun end() {
        runCatching { server.close() }
        main { hub.delete("a"); hub.delete("b") }
    }

    private fun title(p: String) = hub.pageOf(p)?.title.orEmpty()
    private fun presses(p: String) = main { title(p) }.substringBefore(' ').toIntOrNull() ?: -1
    private fun open(p: String, url: String) { main { hub.profiles.setLastUrl(p, url); hub.open(p) }; loaded(p) }
    private fun loaded(p: String) = waitFor("the page of $p") { main { p !in hub.state.value.loading && title(p).isNotEmpty() && hub.state.value.sites[p]?.startsWith("http") == true } }
    private fun quiet(p: String, what: String) { SystemClock.sleep(500); val before = main { title(p) }; SystemClock.sleep(4_500); assertEquals(what, before, main { title(p) }) }

    @Test fun nothingRunsUntilTheButtonIsClickedAndOnlyThere() {
        needsThisPhone()
        open("b", "$base/x")
        open("a", "$base/x")
        quiet("a", "without a click")
        assertEquals(0, presses("a"))
        main { hub.toggleScriptButton() }
        assertTrue(main { hub.state.value.scriptRunning })
        waitFor("two presses") { presses("a") >= 2 }
        assertTrue("the frame is left alone: ${main { title("a") }}", main { title("a") }.endsWith(" 0"))
        assertEquals("another profile on the same website", 0, presses("b"))
        // A reload of the same website: it still runs.
        main { hub.reload() }; SystemClock.sleep(500); loaded("a")
        waitFor("presses after a reload") { presses("a") >= 1 }
        // Another website: stopped, and it stays stopped when the profile comes back.
        main { hub.go("$other/y") }
        waitFor("the other website") { main { hub.state.value.sites["a"].orEmpty() }.startsWith(other) }
        loaded("a"); quiet("a", "on another website")
        assertEquals(false, main { hub.state.value.scriptRunning })
        main { hub.go("$base/z") }
        waitFor("the first website again") { main { hub.state.value.sites["a"].orEmpty() }.startsWith(base) }
        loaded("a"); quiet("a", "back on the first website")
        // A second click stops it.
        main { hub.toggleScriptButton() }
        waitFor("a press") { presses("a") >= 1 }
        main { hub.toggleScriptButton() }
        quiet("a", "after the second click")
    }

    @Test fun aListedWebsiteRunsItInEveryProfileUntilRemovedOrSwitchedOff() {
        needsThisPhone()
        val here = Stage.own
        open("a", "$base/x")
        open("b", "$other/x")
        assertEquals(null, main { hub.addScriptSite("$base/some/page") })
        waitFor("presses on the listed website") { presses("a") >= 1 }
        assertEquals(listOf(here), main { hub.profiles.scriptSites() })
        assertEquals("a website that is not listed", 0, presses("b"))
        main { hub.open("b"); hub.go("$base/y") }
        waitFor("presses in the second profile") { presses("b") >= 1 }
        main { hub.setScriptButton(false) }
        quiet("a", "switched off"); quiet("b", "switched off")
        // Off and on is remembered by the next start, and so is the list.
        assertEquals(false, main { Hub(app, Profiles(folder), Rules(""), keeper = false).state.value.scriptButton })
        main { hub.setScriptButton(true) }
        waitFor("presses again") { presses("a") >= 1 && presses("b") >= 1 }
        main { hub.removeScriptSite(here) }
        quiet("a", "removed from the list")
    }

    /** A second website here is a page on this phone itself: once a test has had a proxy, those no longer load. Run this class on its own too. */
    private fun needsThisPhone() = assumeTrue("a proxy was used in this run", !Wall.up)

    @Test fun aListedWebsiteIsTheSameWithWww() {
        needsThisPhone()
        assertEquals(null, main { hub.addScriptSite("https://a.localhost/some/page") })
        open("a", "http://www.a.localhost:${server.localPort}/x")
        waitFor("presses with www") { presses("a") >= 1 }
    }

    @Test fun theConsoleShowsWhatThePageSaysAndRunsALine() {
        open("a", "$base/logs")
        fun lines() = main { hub.consoleLines("a") }
        waitFor("the page's lines") { lines().size >= 4 }
        assertEquals(listOf("log", "warn", "error", "error"), lines().take(4).map { it.kind })
        assertTrue(lines()[0].text, lines()[0].text.startsWith("hello 42"))
        assertTrue(lines()[3].text, "nothingHere" in lines()[3].text)
        main { hub.runInConsole("document.title+'!'") }
        waitFor("the result") { lines().any { it.kind == "out" && it.text == "\"logs!\"" } }
        main { hub.runInConsole("alsoNothing()") }
        waitFor("the error of the line") { lines().any { it.kind == "error" && "alsoNothing" in it.text } }
        main { hub.clearConsole() }
        assertEquals(emptyList<ConsoleLine>(), lines())
    }
}
