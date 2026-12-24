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

    @Test fun theBigListIsExactAndLeavesItsHostsAloneAtHome() {
        val rules = Rules("doubleclick.net\n").apply { more = HostSet.read("# a comment\n\nwww.googletagmanager.com\nmixpanel.example\npixel.shop.co.uk\n".byteInputStream()) }
        assertEquals(3, rules.more!!.size)
        assertTrue(rules.blocked("https://www.googletagmanager.com/gtm.js", "https://news.example/"))
        assertTrue("a background worker names no page", rules.blocked("https://mixpanel.example/x"))
        assertFalse("not its subdomains", rules.blocked("https://docs.mixpanel.example/x", "https://news.example/"))
        assertFalse("not the comment", rules.blocked("https://# a comment/", "https://news.example/"))
        assertFalse("its own site works", rules.blocked("https://mixpanel.example/app.js", "https://www.mixpanel.example/home"))
        assertTrue("two shops under co.uk are two sites", rules.blocked("https://pixel.shop.co.uk/p", "https://books.co.uk/"))
        assertFalse(rules.blocked("https://pixel.shop.co.uk/p", "https://www.shop.co.uk/"))
        assertTrue("the short list holds everywhere", rules.blocked("https://ad.doubleclick.net/", "https://doubleclick.net/"))
    }

    @Test fun theBigListInTheAppIsReadWhole() {
        val f = listOf("src/main/assets/adlist.txt", "android/app/src/main/assets/adlist.txt", System.getProperty("wisp.adlist", "")).map { java.io.File(it) }.firstOrNull { it.isFile } ?: return
        val lines = f.readLines().filter { it.isNotEmpty() && it[0] != '#' }
        val set = f.inputStream().use { HostSet.read(it) }
        assertEquals(lines.size, set.size)
        assertTrue(lines.size > 40_000)
        assertTrue(lines.all { it in set })
        for (host in listOf("www.google.com", "github.com", "browser.yashnas.xyz", "js.stripe.com", "")) assertFalse(host, host in set)
    }

    @Test fun aSiteIsItsLastTwoLabelsOrThreeUnderACountry() {
        for ((host, site) in listOf("a.b.example.com" to "example.com", "example.com" to "example.com", "www.bbc.co.uk" to "bbc.co.uk", "bbc.co.uk" to "bbc.co.uk", "co.uk" to "co.uk", "t.co" to "t.co", "a.t.co" to "t.co", "10.0.1.5" to "10.0.1.5", "localhost" to "localhost")) assertEquals(site, site(host))
    }
}
