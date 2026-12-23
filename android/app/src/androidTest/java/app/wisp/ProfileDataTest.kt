package app.wisp

import android.app.Application
import android.os.SystemClock
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewFeature
import java.util.UUID
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith

/** On a phone or emulator: logins really move from one WebView profile to another, and only those of the one that was asked. */
@RunWith(AndroidJUnit4::class)
class ProfileDataTest {
    private val ins = InstrumentationRegistry.getInstrumentation()
    private val app = ins.targetContext.applicationContext as Application
    private fun <T> main(block: () -> T): T { var r: T? = null; ins.runOnMainSync { r = block() }; @Suppress("UNCHECKED_CAST") return r as T }
    private fun <T : Any> wait(what: String, start: ((T) -> Unit) -> Unit): T {
        var got: T? = null
        main { start { got = it } }
        val end = SystemClock.uptimeMillis() + 20_000
        while (got == null) { check(SystemClock.uptimeMillis() < end) { "timed out: $what" }; SystemClock.sleep(30) }
        return got!!
    }
    private fun engine() = "w" + UUID.randomUUID().toString().replace("-", "")
    private fun cookies(id: String) = main { ProfileStore.getInstance().getOrCreateProfile(id).cookieManager }

    @Test fun loginsMoveWholeAndStayApart() {
        assumeTrue(WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) && ProfileData.canReadCookies())
        val now = System.currentTimeMillis() / 1000
        val later = now + 86_400
        val want = setOf(
            WebCookie("sid", "a=b", "example.com", false, "/", later, true, true, "none"),
            WebCookie("host", "1", "app.example.com", true, "/", later, true, false, "lax"),
            WebCookie("deep", "2", "example.org", false, "/only/here", later, true, false, "strict"),
            WebCookie("__Host-x", "3", "example.net", true, "/", later, true, true, "lax"),
            WebCookie("session", "4", "example.com", false, "/", 0, true, false, "lax"),
        )
        val (a, b, other) = Triple(engine(), engine(), engine())
        val storage = mapOf("https://example.com" to mapOf("token" to "x\"</script>\u2028😀", "n" to ""), "https://app.example.com:8443" to mapOf("k" to "v"))
        assertEquals(want.size, wait<Int>("cookies in") { ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(a).cookieManager, want.toList(), it) })
        assertEquals(2, wait<Int>("storage in") { ProfileData.writeStorage(app, a, storage, it) })
        wait<Int>("the other profile's cookie") { ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(other).cookieManager, listOf(WebCookie("secret", "z", "example.com", false, "/", later, true)), it) }

        // Nothing was ever "visited": the sites come from WebView's own list, the values only from profile a.
        val read = ProfileData.cookies(app, cookies(a), emptyList(), now)
        assertEquals(want.map { it.copy(expires = 0) }.toSet(), read.map { it.copy(expires = 0) }.toSet())
        read.first { it.name == "sid" }.expires.let { assertTrue("the cookie ends at $it, not $later", it in later - 2..later + 2) }
        assertEquals(0L, read.first { it.name == "session" }.expires)
        val kept = wait<Map<String, Map<String, String>>>("storage out") { got -> ProfileData.readStorage(app, a, storage.keys.toList() + "https://nothing.example") { all, missed -> assertEquals(emptyList<String>(), missed); got(all) } }
        assertEquals(storage, kept)

        // Into b through the sealed form, as a share does it.
        val key = SharedProfile.newKey()
        val got = SharedProfile.open(SharedProfile.seal(SharedProfile("t", read, kept), key), key)
        assertEquals(want.size, wait<Int>("cookies in b") { ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(b).cookieManager, got.cookies, it) })
        assertEquals(2, wait<Int>("storage in b") { ProfileData.writeStorage(app, b, got.storage, it) })
        assertEquals(read.toSet(), ProfileData.cookies(app, cookies(b), emptyList(), now).toSet())
        assertEquals(storage, wait<Map<String, Map<String, String>>>("storage out of b") { got -> ProfileData.readStorage(app, b, storage.keys.toList()) { all, _ -> got(all) } })
        assertEquals(listOf("secret"), ProfileData.cookies(app, cookies(other), emptyList(), now).map { it.name })
        main { for (id in listOf(a, b, other)) runCatching { ProfileStore.getInstance().deleteProfile(id) } }
    }
}
