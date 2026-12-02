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

        // Kill renderers one at a time: the app keeps running, each profile goes to sleep with a message.
        if (Build.VERSION.SDK_INT >= 29 && WebViewFeature.isFeatureSupported(WebViewFeature.GET_WEB_VIEW_RENDERER)) {
            main { WebViewCompat.getWebViewRenderProcess(hub.pageOf("b")!!)!!.terminate() }
            // Each multi-profile WebView profile has its own renderer, so killing b's sleeps only b.
            waitFor("b to sleep") { main { "b" !in hub.state.value.live } }
            assertTrue(main { hub.state.value.message } != null)
            assertEquals(setOf("a"), main { hub.state.value.live })
            main { WebViewCompat.getWebViewRenderProcess(hub.pageOf("a")!!)!!.terminate() } // a second death
            waitFor("a to sleep") { main { hub.state.value.live.isEmpty() } }
        } else {
            main { hub.sleep("a"); hub.sleep("b") }
        }

        // Waking a profile again restores its address and its own cookie; a rename keeps the login.
        main { assertTrue(hub.rename("a", "z")); hub.open("z") }
        waitFor("z to reload with a's cookie") { site.exactly("/ck?who%3D%2Fpage-a") == 1 }
        main { hub.sleepAll(); hub.sleep("z"); hub.delete("z"); hub.delete("b") }
        assertEquals(emptyList<String>(), main { hub.profiles.names() })
        assertEquals("the blocked host was never asked", 0, site.count("/hit"))
    }
}
