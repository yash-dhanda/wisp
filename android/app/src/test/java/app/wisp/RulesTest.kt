package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RulesTest {
    private val rules = Rules("# ads\ndoubleclick.net\n\n  localhost  \n")

    @Test fun commentsAndBlanksAreNotHosts() = assertEquals(listOf("doubleclick.net", "localhost"), rules.hosts)

    @Test fun blocksTheHostAndItsSubdomainsOnly() {
        for (hit in listOf(
            "https://doubleclick.net/x", "https://ad.doubleclick.net/x?y=1", "http://a.b.doubleclick.net:8080/",
            "https://AD.DoubleClick.NET./x", "https://user:pw@doubleclick.net/", "http://localhost:9/hit",
        )) assertTrue(hit, rules.blocked(hit))
        for (miss in listOf(
            "https://notdoubleclick.net/", "https://doubleclick.net.example.com/", "https://example.com/doubleclick.net",
            "https://example.com/?u=https://doubleclick.net/", "https://example.com#doubleclick.net", "about:blank",
            "data:text/html,doubleclick.net", "http://[::1]:9/x",
        )) assertFalse(miss, rules.blocked(miss))
    }

    @Test fun kindsComeFromAcceptHeaderOrExtension() {
        assertEquals(Kind.Heavy, kindOf("https://a.com/x", "image/avif,image/webp,*/*"))
        assertEquals(Kind.Heavy, kindOf("https://a.com/p.JPG?w=1", null))
        assertEquals(Kind.Heavy, kindOf("https://a.com/f.woff2", "*/*"))
        assertEquals(Kind.Heavy, kindOf("https://a.com/v.mp4#t", null))
        assertEquals(Kind.Script, kindOf("https://a.com/app.js?v=2", "*/*"))
        assertEquals(Kind.Other, kindOf("https://a.com/api/data", "application/json"))
        assertEquals(Kind.Other, kindOf("https://a.com/", "text/html"))
    }

    @Test fun liteBlocksHeavyAndOtherSitesScriptsOnly() {
        val page = "https://www.youtube.com/watch?v=1"
        assertTrue(liteBlocks(Kind.Heavy, "https://i.ytimg.com/a.jpg", page))
        assertTrue(liteBlocks(Kind.Heavy, "https://www.youtube.com/a.woff2", page))
        assertFalse(liteBlocks(Kind.Script, "https://www.youtube.com/s/player.js", page))
        assertFalse(liteBlocks(Kind.Script, "https://m.youtube.com/s/x.js", page))
        assertTrue(liteBlocks(Kind.Script, "https://www.googletagmanager.com/gtm.js", page))
        assertFalse(liteBlocks(Kind.Other, "https://anything.example/x", page))
        assertFalse(liteBlocks(Kind.Script, "https://a.example/x.js", "about:blank"))
    }
}
