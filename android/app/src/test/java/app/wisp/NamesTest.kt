package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NamesTest {
    @Test fun namesCannotEscapeTheProfileFolder() {
        for (ok in listOf("work", "a-b_2", "X", "x".repeat(64))) assertTrue(ok, validName(ok))
        for (bad in listOf("", "..", "a/b", "a\\b", "a b", "a:b", "é", ".awake", "x".repeat(65))) assertFalse(bad, validName(bad))
    }

    @Test fun initialsMatchTheDesktopSidebar() {
        assertEquals("W", initials("work"))
        assertEquals("SP", initials("side-project"))
        assertEquals("S1", initials("shop-01"))
        assertEquals("S12", initials("shop_012"))
        assertEquals("A0", initials("a-00"))
        assertEquals("Y", initials("y-"))
    }

    @Test fun avatarColoursMatchTheDesktopSidebar() {
        assertEquals(0xFF9A5700, avatarColour("work"))
        assertEquals(0xFFA43B8F, avatarColour("main"))
        assertEquals(0xFF00749E, avatarColour("music"))
        assertEquals(0xFF0B7A58, avatarColour("shop-01"))
        assertEquals(0xFF0F6CBD, avatarColour("a"))
    }

    @Test fun addressesBecomeUrlsOrSearches() {
        assertNull(addressOf("   "))
        assertEquals("https://example.com", addressOf("example.com"))
        assertEquals("http://localhost:3000", addressOf("localhost:3000"))
        assertEquals("https://example.com/x", addressOf("https://example.com/x"))
        assertEquals("about:blank", addressOf("about:blank"))
        assertEquals("https://duckduckgo.com/?q=rust%20lang", addressOf("rust lang"))
        assertEquals("https://duckduckgo.com/?q=hello", addressOf("hello"))
    }

    @Test fun searchGoesToTheChosenEngine() {
        assertEquals("https://duckduckgo.com/?q=two%20words", addressOf("two words"))
        assertEquals("https://www.google.com/search?q=two%20words", addressOf("two words", google = true))
        assertEquals("https://example.com", addressOf("example.com", google = true))
    }
}
