package app.wisp

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProfilesTest {
    private val root: File = Files.createTempDirectory("wisp-profiles").toFile()
    private val p = Profiles(root)

    @Test fun listsValidFoldersSortedAndSkipsSettings() {
        p.create("work"); p.create("art")
        File(root, ".awake").writeText("work")
        File(root, "bad name").mkdirs()
        assertEquals(listOf("art", "work"), p.names())
    }

    @Test fun invalidNamesAreRefused() {
        p.create("work")
        assertFalse(p.rename("work", "../x"))
        assertTrue(runCatching { p.create("../x") }.isFailure)
        assertFalse(File(root.parentFile, "x").exists())
    }

    @Test fun forgettingTheEngineIdMakesANewOne() {
        p.create("fresh")
        val id = p.engineId("fresh")
        p.forgetEngineId("fresh"); p.forgetEngineId("fresh")
        assertNull(p.existingEngineId("fresh"))
        assertNotEquals(id, p.engineId("fresh"))
    }

    @Test fun engineIdIsStablePerProfileAndSurvivesRename() {
        p.create("a"); p.create("b")
        val id = p.engineId("a")
        assertTrue(id, Regex("w[0-9a-f]{32}").matches(id))
        assertEquals(id, p.engineId("a"))
        assertNotEquals(id, p.engineId("b"))
        assertTrue(p.rename("a", "z"))
        assertEquals(id, p.engineId("z"))
        assertFalse("renaming onto another profile is refused", p.rename("z", "b"))
    }

    @Test fun garbageEngineIdIsReplacedWithAValidOne() {
        p.create("a")
        File(root, "a/engine_id").writeText("not an id")
        val id = p.engineId("a")
        assertTrue(id, Regex("w[0-9a-f]{32}").matches(id))
        assertEquals(id, p.engineId("a"))
        assertFalse(File(root, "a/engine_id.tmp").exists())
    }

    @Test fun flagAndSettingNamesAreRefused() {
        p.create("a")
        for (bad in listOf("../x", "a/b", ".", "")) {
            assertTrue("setFlag $bad", runCatching { p.setFlag("a", bad, true) }.isFailure)
            assertTrue("flag $bad", runCatching { p.flag("a", bad) }.isFailure)
            assertTrue("setSetting $bad", runCatching { p.setSetting(bad, 1) }.isFailure)
            assertTrue("setting $bad", runCatching { p.setting(bad) }.isFailure)
        }
        assertTrue(File(root, "a").isDirectory)
        assertFalse(File(root, "x").exists())
    }

    @Test fun lastUrlKeepsWebAddressesOnly() {
        p.create("a")
        assertNull(p.lastUrl("a"))
        p.setLastUrl("a", "https://example.com/x")
        assertEquals("https://example.com/x", p.lastUrl("a"))
        p.setLastUrl("a", "about:blank")
        assertEquals("https://example.com/x", p.lastUrl("a"))
    }

    @Test fun flagsAwakeListAndSettings() {
        p.create("a"); p.create("b")
        p.setFlag("a", Profiles.PINNED, true)
        assertTrue(p.flag("a", Profiles.PINNED))
        p.setFlag("a", Profiles.PINNED, false)
        assertFalse(p.flag("a", Profiles.PINNED))
        p.saveAwake(listOf("b", "gone", "a"))
        assertEquals(listOf("b", "a"), p.lastAwake())
        assertNull(p.setting("floor_mb"))
        p.setSetting("floor_mb", 900)
        assertEquals(900L, p.setting("floor_mb"))
        p.setSetting("floor_mb", null)
        assertNull(p.setting("floor_mb"))
    }

    @Test fun bookmarksAndStartPage() {
        assertEquals(emptyList<Bookmark>(), p.bookmarks())
        p.saveBookmarks(listOf(Bookmark("https://a.example/x", "A\tpage\nhere"), Bookmark("https://b.example", "")))
        assertEquals(listOf(Bookmark("https://a.example/x", "A page here"), Bookmark("https://b.example", "")), p.bookmarks())
        File(root, ".bookmarks").appendText("\njavascript:alert(1)\tbad\nhttps://b.example\tagain")
        assertEquals(2, p.bookmarks().size)
        p.create("a")
        p.saveHistory("a", listOf(Bookmark("https://a.example/1", "One")))
        assertEquals(listOf(Bookmark("https://a.example/1", "One")), p.history("a"))
        p.saveHistory("nobody", listOf(Bookmark("https://a.example/1", "One")))
        assertFalse(File(root, "nobody").exists())
        assertNull(p.home())
        p.setHome("https://a.example"); assertEquals("https://a.example", p.home())
        p.setHome("about:blank"); assertNull(p.home())
    }

    @Test fun deleteRemovesTheFolder() {
        p.create("a"); p.delete("a")
        assertFalse(File(root, "a").exists())
    }

    @Test fun aProfileThatNeedsAProxyIsLockedFromItsFirstMoment() {
        p.createLocked("work", "proxy_lock")
        assertTrue(p.exists("work"))
        assertTrue(p.flag("work", "proxy_lock"))
        assertEquals("nothing is left behind", listOf("work"), root.list()!!.toList())
    }
}
