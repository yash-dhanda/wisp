package app.wisp

import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.file.Files
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LookBundleTest {
    private val root: File = Files.createTempDirectory("wisp-look").toFile()
    private val p = Profiles(root)

    @Test fun zoomStepsAndWraps() {
        assertEquals(120, nextZoom(100))
        assertEquals(80, nextZoom(200))
        assertEquals(100, nextZoom(80))
        assertEquals(100, nextZoom(137)) // not in the list: start again at the default
    }

    @Test fun languageNames() {
        for (ok in listOf("en", "en-US", "pt-BR", "zh-Hans")) assertTrue(ok, validLang(ok))
        for (bad in listOf("", "EN", "english", "en_US", "en-", "e", "en-US;q=0.9", "'x")) assertFalse(bad, validLang(bad))
        assertTrue(Persona.language("en-US").contains("['en-US','en']"))
        assertTrue(runCatching { Persona.language("x'];alert(1)//") }.isFailure)
    }

    @Test fun userAgentKeepsWebViewsChromeVersion() {
        val phone = "Mozilla/5.0 (Linux; Android 14; Pixel) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.39 Mobile Safari/537.36"
        assertNull(UserAgents.build(UserAgents.DEFAULT, phone))
        assertTrue(UserAgents.build("windows", phone)!!.contains("Windows NT 10.0") && UserAgents.build("windows", phone)!!.contains("Chrome/131.0.0.0"))
        assertTrue(UserAgents.build("linux", phone)!!.contains("X11; Linux"))
        assertEquals("131", UserAgents.chromeMajor(phone))
    }

    @Test fun lookSurvivesRestartAndDefaultsLeaveNoFiles() {
        p.create("a")
        assertEquals(Look(), p.look("a"))
        p.setLook("a", Look(150, "linux", "de"))
        assertEquals(Look(150, "linux", "de"), Profiles(root).look("a"))
        p.setLook("a", Look())
        assertEquals(emptyList<String>(), listOf("zoom", "ua", "lang").filter { File(root, "a/$it").exists() })
        assertTrue(runCatching { p.setLook("a", Look(zoom = 5)) }.isFailure)
        assertTrue(runCatching { p.setLook("a", Look(ua = "../x")) }.isFailure)
    }

    @Test fun bundleCarriesSettingsButNotThePassword() {
        p.create("work")
        p.setLook("work", Look(120, "windows", "fr"))
        p.setFlag("work", Profiles.PINNED, true)
        p.setLastUrl("work", "https://example.com/a")
        p.saveHistory("work", listOf(Bookmark("https://example.com/a", "A")))
        val seed = p.fpSeed("work")
        val out = ByteArrayOutputStream()
        ProfileBundle.export(p, "work", ProxySpec(ProxyKind.Socks5, "10.0.0.1", 1080, "me", "secret"), out)
        assertFalse(String(out.toByteArray(), Charsets.ISO_8859_1).contains("secret"))

        val other = Profiles(Files.createTempDirectory("wisp-other").toFile())
        val got = ProfileBundle.import(other, ByteArrayInputStream(out.toByteArray()))
        assertEquals("work", got.name)
        assertEquals(ProxySpec(ProxyKind.Socks5, "10.0.0.1", 1080, "me", ""), got.proxy)
        assertEquals(Look(120, "windows", "fr"), other.look("work"))
        assertTrue(other.flag("work", Profiles.PINNED))
        assertEquals("https://example.com/a", other.lastUrl("work"))
        assertEquals(listOf(Bookmark("https://example.com/a", "A")), other.history("work"))
        assertArrayEquals(seed, other.fpSeed("work"))
        // Importing again does not overwrite: the name gets a number.
        assertEquals("work-2", ProfileBundle.import(other, ByteArrayInputStream(out.toByteArray())).name)
    }

    private fun zip(vararg entries: Pair<String, ByteArray>): ByteArrayInputStream {
        val out = ByteArrayOutputStream()
        ZipOutputStream(out).use { z -> for ((n, b) in entries) { z.putNextEntry(ZipEntry(n)); z.write(b); z.closeEntry() } }
        return ByteArrayInputStream(out.toByteArray())
    }

    @Test fun aProfileThatNeverWentDirectIsStillLockedAfterAMove() {
        p.create("work"); p.setFlag("work", PROXY_LOCK, true)
        val out = ByteArrayOutputStream().also { ProfileBundle.export(p, "work", ProxySpec(), it) } // its proxy settings were lost
        val other = Profiles(Files.createTempDirectory("wisp-other").toFile())
        ProfileBundle.import(other, ByteArrayInputStream(out.toByteArray()))
        assertTrue(other.flag("work", PROXY_LOCK))
        // A proxy that cannot be read, and a file from before the lock existed: both stay off the open network.
        for (line in listOf("socks5\tbad host\t1\t", "http\t10.0.0.1\t8080\t")) assertTrue(line, p.flag(ProfileBundle.import(p, zip("name" to "n".toByteArray(), "proxy" to line.toByteArray())).name, PROXY_LOCK))
        assertFalse(p.flag(ProfileBundle.import(p, zip("name" to "free".toByteArray())).name, PROXY_LOCK))
    }

    @Test fun importIgnoresHostileEntriesAndRefusesNonBundles() {
        val sneaky = File(root.parentFile, "wisp-evil.txt").also { it.delete() }
        val got = ProfileBundle.import(p, zip(
            "name" to "../../evil".toByteArray(),
            "../../wisp-evil.txt" to "x".toByteArray(),
            "zoom" to "9999".toByteArray(), "ua" to "../x".toByteArray(), "lang" to "x'y".toByteArray(),
            "fp_seed" to ByteArray(3),
        ))
        assertEquals("imported", got.name) // an unusable name falls back
        assertFalse(sneaky.exists())
        assertEquals(Look(), p.look("imported"))
        assertTrue(runCatching { ProfileBundle.import(p, zip("readme.txt" to "hi".toByteArray())) }.isFailure)
        assertTrue(runCatching { ProfileBundle.import(p, ByteArrayInputStream(ByteArray(10))) }.isFailure)
        assertEquals(listOf("imported"), p.names()) // the failures left nothing behind
    }

    @Test fun badProxyLineIsDropped() {
        val got = ProfileBundle.import(p, zip("name" to "x".toByteArray(), "proxy" to "socks5\t\t0\tu".toByteArray()))
        assertEquals(ProxyKind.None, got.proxy.kind)
    }
}
