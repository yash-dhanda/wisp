package app.wisp

import java.io.IOException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ShareTest {
    private val cookie = WebCookie("SID", "a=b\"c\\", "example.com", false, "/", 2_000_000_000, true, true, "none")
    private val full = SharedProfile(
        "work", listOf(cookie, WebCookie("x", "", "app.example.com", true)), mapOf("https://example.com" to mapOf("tok\u2028en" to "</script>😀\n")),
        listOf(Bookmark("https://example.com/a", "Ä \"A\"")), mapOf("zoom" to "120", "ua" to "windows", Profiles.PINNED to ""), ByteArray(16) { it.toByte() },
        ProxySpec(ProxyKind.Socks5, "10.0.0.1", 1080, "me", "secret"), true,
    )

    @Test fun sealedProfileComesBackWhole() {
        val key = SharedProfile.newKey()
        val sealed = SharedProfile.seal(full, key)
        assertFalse(String(sealed, Charsets.ISO_8859_1).contains("secret"))
        val got = SharedProfile.open(sealed, key)
        assertEquals(full.cookies, got.cookies); assertEquals(full.storage, got.storage); assertEquals(full.history, got.history)
        assertEquals(full.files, got.files); assertArrayEquals(full.seed, got.seed); assertEquals(full.proxy, got.proxy); assertTrue(got.locked)
        assertEquals("android", got.from)
        assertFalse(SharedProfile.seal(full, key).contentEquals(sealed)) // a new IV every time
    }

    @Test fun wrongKeyOrChangedBytesOpenNothing() {
        val key = SharedProfile.newKey()
        val sealed = SharedProfile.seal(full, key)
        for (bad in listOf(sealed.copyOf().also { it[20] = (it[20] + 1).toByte() }, sealed.copyOf(sealed.size - 1), ByteArray(0), "<html>".toByteArray()))
            assertTrue(runCatching { SharedProfile.open(bad, key) }.exceptionOrNull() is IOException)
        assertTrue(runCatching { SharedProfile.open(sealed, SharedProfile.newKey()) }.exceptionOrNull() is IOException)
    }

    @Test fun linksRoundTripAndOddOnesAreRefused() {
        val key = SharedProfile.newKey()
        val id = "A".repeat(20) + "-_"
        val link = SharedProfile.link(id, key)
        val got = SharedProfile.parseLink("have this: $link thanks")!!
        assertEquals(id, got.first); assertArrayEquals(key, got.second)
        assertEquals(link, stripTracking(link))
        for (bad in listOf("", link.dropLast(1), link + "A", link.replace("yashnas", "evil"), link.replace("https", "http"))) assertNull(bad, SharedProfile.parseLink(bad))
    }

    @Test fun aPasteCanHoldSeveralLinks() {
        val key = SharedProfile.newKey()
        fun link(c: Char) = SharedProfile.link(c.toString().repeat(22), key)
        val pasted = "work: ${link('A')}\nhome: ${link('B')} again: ${link('A')}\n${link('C').dropLast(1)}"
        assertEquals(listOf("A".repeat(22), "B".repeat(22)), SharedProfile.parseLinks(pasted).map { it.first })
        assertEquals("A".repeat(22), SharedProfile.parseLink(pasted)!!.first)
        assertEquals(emptyList<String>(), SharedProfile.parseLinks("no links here").map { it.first })
    }

    @Test fun aHostileBundleIsTrimmedToWhatFits() {
        val got = SharedProfile.fromJson(
            """{"wisp":"1","name":"../../x","fp_seed":"zz","seed":"12","ua":"windows","evil":"1","flags":"lock pinned ../a","proxy":["socks5","a b","1","",""],
            "history":[["javascript:1","x"],["https://ok.example/","ok"]],"cookies":[["a;b","1","ok.example","/","0","s"],["a","1; Domain=x","ok.example","/","0",""],["a","1","../","/","0",""],["a","1","ok.example","/","0","sl"]],
            "storage":[["javascript:x",[["a","b"]]],["https://ok.example",[["a","b"],["c"]]]]}""",
        )
        assertEquals("shared", got.name); assertNull(got.seed); assertEquals(ProxyKind.None, got.proxy.kind)
        assertTrue("a locked profile stays locked without its proxy", got.locked)
        assertEquals(setOf("ua", "pinned"), got.files.keys)
        assertEquals(listOf("https://ok.example/"), got.history.map { it.url })
        assertEquals(listOf(WebCookie("a", "1", "ok.example", false, "/", 0, true, false, "lax")), got.cookies)
        assertEquals(mapOf("https://ok.example" to mapOf("a" to "b")), got.storage)
        for (bad in listOf("", "[]", "{}", """{"wisp":"2"}""", "{\"wisp\":\"1\"", "[".repeat(100))) assertTrue(bad, runCatching { SharedProfile.fromJson(bad) }.exceptionOrNull() is IllegalArgumentException)
    }

    @Test fun setCookieLinesRoundTrip() {
        val c = parseSetCookie("SID=a=b; Domain=.Example.com; path=/x; expires=Wed, 18 May 2033 03:33:20 GMT; Secure; HttpOnly; samesite=None", "www.example.com")!!
        assertEquals(WebCookie("SID", "a=b", "example.com", false, "/x", 2_000_000_000, true, true, "none"), c)
        assertEquals("https://example.com/x", cookieUrl(c))
        assertEquals(c, parseSetCookie(cookieLine(c), "other.example"))
        assertTrue(cookieLine(c).contains("; Expires=Wed, 18 May 2033 03:33:20 GMT;"))
        assertTrue(cookieLine(c.copy(expires = 1_798_848_009)).contains("; Expires=Sat, 2 Jan 2027 00:00:09 GMT;"))
        assertEquals(1_798_848_009, parseSetCookie("a=1; expires=Sat, 02 Jan 2027 00:00:09 GMT", "x.example")!!.expires)
        val host = parseSetCookie("a=1", "www.example.com")!!
        assertTrue(host.hostOnly); assertFalse(cookieLine(host).contains("Domain")); assertEquals("www.example.com", host.domain)
        assertFalse(c.toString().contains("a=b"))
    }

    @Test fun pastedCookiesInEveryForm() {
        val now = 1_800_000_000L
        val json = """[{"domain":".x.com","expirationDate":1900000000.5,"hostOnly":false,"httpOnly":true,"name":"auth","path":"/","sameSite":"no_restriction","secure":true,"session":false,"value":"v1"},
            {"domain":"x.com","name":"s","value":"2","session":true},{"domain":".x.com","name":"old","value":"1","expirationDate":5},{"name":"no domain"}]"""
        val want = listOf(WebCookie("auth", "v1", "x.com", false, "/", 1_900_000_000, true, true, "none"), WebCookie("s", "2", "x.com", true))
        assertEquals(want, parseCookieText(json, null, now))
        assertEquals(want, parseCookieText("""{"cookies":$json,"origins":[]}""", null, now))
        assertEquals(
            listOf(WebCookie("auth", "v1", "x.com", false, "/", 1_900_000_000, true, true), WebCookie("t", "3", "y.com", true, "/a")),
            parseCookieText("# Netscape HTTP Cookie File\n#HttpOnly_.x.com\tTRUE\t/\tTRUE\t1900000000\tauth\tv1\r\ny.com\tFALSE\t/a\tFALSE\t0\tt\t3\n", null, now),
        )
        assertEquals(listOf("a" to "1", "b" to "x=y"), parseCookieText("Cookie: a=1; b=x=y", "https://z.com", now).map { it.name to it.value })
        // Pasted for www.z.com, a login must reach z.com and www.z.com; a __Host- cookie belongs to the one host; http stays http.
        assertEquals(
            listOf(WebCookie("a", "1", "z.com", false, secure = true), WebCookie("__Host-b", "2", "www.z.com", true, secure = true)),
            parseCookieText("a=1; __Host-b=2", "https://www.Z.com/x", now),
        )
        assertEquals(listOf(WebCookie("a", "1", "10.0.0.7", true)), parseCookieText("a=1", "http://10.0.0.7:8080/", now))
        assertEquals("www.com", parseCookieText("a=1", "https://www.com", now).single().domain)
        for (none in listOf("", "hello", "{}", "[1,2", "a=1")) assertEquals(none, emptyList<WebCookie>(), parseCookieText(none, null, now))
    }

    @Test fun queriesCoverPageHostAndParents() {
        assertEquals(
            listOf("https://mail.example.com/u/0/", "https://mail.example.com/", "https://example.com/"),
            cookieQueries(listOf("https://mail.example.com/u/0/?a=1#b")),
        )
        assertEquals(listOf("http://10.0.0.1/"), cookieQueries(listOf("http://10.0.0.1/", "about:blank")))
    }

    @Test fun aProfileWhoseProxyCannotBeUsedHereIsLocked() {
        fun got(proxy: String) = SharedProfile.fromJson("""{"wisp":"1","name":"work","proxy":$proxy}""")
        for (cannot in listOf("""["socks5","a b","1","",""]""", """["wireguard","host","1","",""]""", """["socks5","host"]""")) assertTrue(cannot, got(cannot).locked)
        assertFalse(got("""["none","","0","",""]""").locked)
        assertFalse(SharedProfile.fromJson("""{"wisp":"1","name":"work"}""").locked)
    }
}
