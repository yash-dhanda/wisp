package app.wisp

import android.app.Application
import android.os.Build
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HubTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private val site = TestSite()
    private val root = File(app.cacheDir, "hubtest-" + SystemClock.uptimeMillis())
    private lateinit var hub: Hub

    private fun <T> main(block: () -> T): T { var r: T? = null; ins.runOnMainSync { r = block() }; @Suppress("UNCHECKED_CAST") return r as T }
    private fun waitFor(what: String, ok: () -> Boolean) {
        val end = SystemClock.uptimeMillis() + 20_000
        while (!ok()) {
            check(SystemClock.uptimeMillis() < end) { "timed out waiting for $what; site saw ${site.seen}" }
            SystemClock.sleep(50)
        }
    }

    @Test fun profilesAreIsolatedAdsBlockedAndAKilledRendererOnlySleepsThem() {
        assumeTrue("needs a WebView with multi-profile support", WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE))
        hub = main { Hub(app, Profiles(root), Rules("localhost\n"), keeper = false) }

        // Two profiles load the same site: the second arrives without the first one's cookie.
        main { hub.profiles.create("a"); hub.profiles.setLastUrl("a", site.page("a")); hub.open("a") }
        waitFor("a's page") { site.exactly("/ck?") == 1 }
        main { hub.profiles.create("b"); hub.profiles.setLastUrl("b", site.page("b")); hub.open("b") }
        waitFor("b's page") { site.exactly("/ck?") == 2 }
        waitFor("allowed images") { site.count("/control") == 2 }
        assertEquals("the blocked host was never asked", 0, site.count("/hit"))
        assertEquals(setOf("a", "b"), main { hub.state.value.live })
        assertEquals("b", main { hub.state.value.active })

        // Awake profiles list most recently used first; a swipe steps through them; hold goes to the one before.
        assertEquals(listOf("b", "a"), main { hub.state.value.recent })
        main { hub.cycle(1) }
        assertEquals("a", main { hub.state.value.active })
        main { hub.openPrevious() }
        assertEquals("b", main { hub.state.value.active })
        // A link from another app waits for a profile, then loads in the one picked. Other schemes are refused.
        main { hub.setPending("intent://evil") }
        assertEquals(null, main { hub.state.value.pending })
        main { hub.setPending(site.page("c")); hub.open("b") }
        waitFor("the link to open in b") { site.count("/page-c") == 1 }
        assertEquals(null, main { hub.state.value.pending })
        waitFor("b's address") { main { hub.state.value.sites["b"] } == site.page("c") }

        // The profile on screen remembers the pages it visited, newest first; other profiles' pages are not in it.
        waitFor("b's history") { main { hub.state.value.history.map { it.url } } == listOf(site.page("c"), site.page("b")) }
        main { hub.removeHistory(site.page("b")) }
        assertEquals(listOf(site.page("c")), main { hub.profiles.history("b").map { it.url } })
        // A bookmark is saved once and is one list for every profile; the start page is where a new profile opens.
        main { hub.toggleBookmark() }
        assertEquals(listOf(site.page("c")), main { hub.state.value.bookmarks.map { it.url } })
        main { hub.toggleBookmark() }
        assertEquals(0, main { hub.state.value.bookmarks.size })
        val before = site.exactly("/ck?")
        main { hub.setHome(site.page("home")); hub.open("n") }
        waitFor("the new profile's start page") { site.count("/page-home") == 1 && site.exactly("/ck?") == before + 1 }
        waitFor("it to be in the history, which waits for its title") { main { hub.state.value.history.size } == 1 }
        // Clearing an awake profile signs it out: its page comes back without its cookie.
        main { hub.go(site.page("x")) }
        waitFor("n's second page") { main { hub.state.value.history.size } == 2 }
        main { hub.clearData("n") }
        waitFor("n to reload signed out") { site.exactly("/ck?") == before + 2 }
        waitFor("clearing to forget the earlier page") { main { hub.profiles.history("n").map { it.url } } == listOf(site.page("x")) }
        // An asleep one too: it wakes without the cookie it set.
        main { hub.sleep("n"); hub.clearData("n"); hub.open("n") }
        waitFor("n to wake signed out") { site.exactly("/ck?") == before + 3 }
        main { hub.setHome(null); hub.delete("n"); hub.open("b") }

        // Kill renderers one at a time: the app keeps running, each profile goes to sleep with a message.
        assumeTrue("needs WebViewRenderProcess.terminate()", Build.VERSION.SDK_INT >= 29 && WebViewFeature.isFeatureSupported(WebViewFeature.GET_WEB_VIEW_RENDERER))
        main { WebViewCompat.getWebViewRenderProcess(hub.pageOf("b")!!)!!.terminate() }
        // Each multi-profile WebView profile has its own renderer, so killing b's sleeps only b.
        waitFor("b to sleep") { main { "b" !in hub.state.value.live } }
        assertTrue(main { hub.state.value.message } != null)
        assertEquals(setOf("a"), main { hub.state.value.live })
        assertEquals("an asleep profile keeps its address for its card", site.page("c"), main { hub.state.value.sites["b"] })
        main { WebViewCompat.getWebViewRenderProcess(hub.pageOf("a")!!)!!.terminate() } // a second death
        waitFor("a to sleep") { main { hub.state.value.live.isEmpty() } }

        // Waking a profile again restores its address and its own cookie; a rename keeps the login.
        main { assertTrue(hub.rename("a", "z")); hub.open("z") }
        waitFor("z to reload with a's cookie") { site.exactly("/ck?who%3D%2Fpage-a") == 1 }
        main { hub.sleepAll(); hub.sleep("z"); hub.delete("z"); hub.delete("b") }
        assertEquals(emptyList<String>(), main { hub.profiles.names() })
        assertEquals("the blocked host was never asked", 0, site.count("/hit"))
    }
}
