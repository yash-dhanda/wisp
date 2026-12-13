package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class UpdateTest {
    private val sha = "a".repeat(64)

    @Test fun versionsCompareByNumber() {
        assertTrue(isNewer("0.1.11", "0.1.10"))
        assertTrue(isNewer("0.1.10", "0.1.9")) // not as text
        assertTrue(isNewer("0.2.0", "0.1.99"))
        assertTrue(isNewer("1.0", "0.9.9"))
        assertTrue(isNewer("0.1.10.1", "0.1.10"))
        assertFalse(isNewer("0.1.10", "0.1.10"))
        assertFalse(isNewer("0.1.10.0", "0.1.10")) // a missing part is a zero
        assertFalse(isNewer("0.1.9", "0.1.10"))
        assertTrue(isNewer("v0.2.0", "0.1.10"))
        assertFalse(isNewer("", "0.1.10"))
        assertFalse(isNewer("latest", "0.1.10"))
        assertFalse(isNewer("0.2.0", "debug"))
        assertFalse(isNewer("0.2.0-beta", "0.1.10"))
        assertEquals(listOf(0, 1, 10), versionParts("0.1.10"))
        assertNull(versionParts("1..2"))
    }

    @Test fun releasesAreParsed() {
        val json = """{"windows":{"version":"0.5.0","file":"wisp.exe","sha256":"${"b".repeat(64)}"},
            "android":{"version":"0.1.11","file":"wisp-android.apk","sha256":"${sha.uppercase()}"}}"""
        val r = parseRelease(json)!!
        assertEquals("0.1.11", r.version)
        assertEquals("wisp-android.apk", r.file)
        assertEquals(sha, r.sha256) // lower case
        assertEquals(Release("0.1.11", "wisp-android.apk", sha), parseRelease("""{ "android" : { "sha256":"$sha", "file":"wisp-android.apk", "version":"0.1.11" } }"""))
    }

    @Test fun oddReleasesAreRefused() {
        assertNull(parseRelease(""))
        assertNull(parseRelease("not json"))
        assertNull(parseRelease("""{"windows":{"version":"0.5.0"}}"""))
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"wisp-android.apk"}}""")) // no hash
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"wisp-android.apk","sha256":"abc"}}""")) // short hash
        assertNull(parseRelease("""{"android":{"version":"soon","file":"wisp-android.apk","sha256":"$sha"}}"""))
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"../evil.apk","sha256":"$sha"}}""")) // the file becomes part of an address
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"a/b.apk","sha256":"$sha"}}"""))
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"wisp.exe","sha256":"$sha"}}"""))
        assertNull(parseRelease("""{"android":{"version":"0.1.11","file":"x.apk?y=1","sha256":"$sha"}}"""))
        assertNotNull(parseRelease("""{"android":{"version":"0.1.11","file":"wisp-android.apk","sha256":"$sha"}}"""))
    }
}
