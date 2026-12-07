package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class ProxyRulesTest {
    private fun http(user: String = "", pass: String = "") = ProxySpec(ProxyKind.Http, "proxy.example.com", 8080, user, pass)

    @Test fun hostsAreNamesOrAddressesOnly() {
        assertEquals("proxy.example.com", proxyHost("  proxy.example.com "))
        assertEquals("10.0.0.2", proxyHost("10.0.0.2"))
        assertEquals("my_proxy-1.lan", proxyHost("my_proxy-1.lan"))
        assertEquals("::1", proxyHost("[::1]"))
        assertEquals("2001:db8::1", proxyHost("2001:db8::1"))
        assertEquals("x".repeat(253), proxyHost("x".repeat(253)))
        for (bad in listOf(
            "", "   ", "a b", "a\tb", "a\nb", "a\u0000b", "a\u007fb", "http://x", "x/y", "x\\y", "x:8080", "a@b", "a?b", "a#b",
            ".x", "a..b", "x".repeat(254), "é.com", "[::1", "[]", "a,b", "a;b", "g:h:i", "1.2.3.4:80",
        )) assertNull(bad, proxyHost(bad))
    }

    @Test fun portsAreOneTo65535() {
        assertEquals(1, proxyPort("1"))
        assertEquals(8080, proxyPort(" 8080 "))
        assertEquals(65535, proxyPort("65535"))
        for (bad in listOf("", "0", "65536", "-1", "+80", "80a", "1e3", "123456", "٣", "8 0")) assertNull(bad, proxyPort(bad))
    }

    @Test fun noneForgetsEverythingElse() {
        val f = proxyForm(ProxyKind.None, "junk host", "x", "u", "p")
        assertNull(f.problem)
        assertEquals(ProxySpec(), f.spec)
    }

    @Test fun anHttpProxyWithALoginIsCleaned() {
        val f = proxyForm(ProxyKind.Http, " proxy.example.com ", "8080", " me ", "s3 cret")
        assertNull(f.problem)
        assertEquals(ProxySpec(ProxyKind.Http, "proxy.example.com", 8080, "me", "s3 cret"), f.spec)
        assertNull(proxyForm(ProxyKind.Http, "h.example", "80", "", "").problem)
        assertNull(proxyForm(ProxyKind.Http, "h.example", "80", "u".repeat(255), "p".repeat(255)).problem)
    }

    @Test fun socks5RefusesALoginAndSaysWhy() {
        assertNull(proxyForm(ProxyKind.Socks5, "h.example", "1080", "", "").problem)
        assertEquals(ProxySpec(ProxyKind.Socks5, "h.example", 1080), proxyForm(ProxyKind.Socks5, "h.example", "1080", "", "").spec)
        val withUser = proxyForm(ProxyKind.Socks5, "h.example", "1080", "me", "")
        assertNull(withUser.spec)
        assertTrue(withUser.problem, withUser.problem!!.contains("SOCKS5"))
        assertNotNull(proxyForm(ProxyKind.Socks5, "h.example", "1080", "me", "pw").problem)
        assertNotNull(proxyForm(ProxyKind.Socks5, "h.example", "1080", "", "pw").problem)
    }

    @Test fun otherFieldsAreChecked() {
        assertNotNull(proxyForm(ProxyKind.Http, "", "8080", "", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "bad host", "8080", "", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "", "", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "70000", "", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "80", "a:b", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "80", "a\nb", "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "80", "u".repeat(256), "").problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "80", "u", "p".repeat(256)).problem)
        assertNotNull(proxyForm(ProxyKind.Http, "h.example", "80", "u", "p\u0007").problem)
        assertEquals("A password needs a user name.", proxyForm(ProxyKind.Http, "h.example", "80", "", "pw").problem)
    }

    @Test fun aSavedSpecIsCheckedToo() {
        assertNull(proxyProblem(ProxySpec()))
        assertNull(proxyProblem(http("me", "pw")))
        assertNotNull(proxyProblem(ProxySpec(ProxyKind.Http, "", 8080)))
        assertNotNull(proxyProblem(ProxySpec(ProxyKind.Http, "h.example", 0)))
        assertNotNull(proxyProblem(ProxySpec(ProxyKind.Socks5, "h.example", 1080, "me", "")))
    }

    @Test fun ruleStringsForAddProxyRule() {
        assertNull(proxyRule(ProxySpec()))
        assertEquals("http://proxy.example.com:8080", proxyRule(http()))
        assertEquals("http://proxy.example.com:8080", proxyRule(http("me", "pw"))) // the login is never in the rule
        assertEquals("socks5://10.0.0.2:1080", proxyRule(ProxySpec(ProxyKind.Socks5, "10.0.0.2", 1080)))
        assertEquals("socks5://[::1]:1080", proxyRule(ProxySpec(ProxyKind.Socks5, "::1", 1080)))
    }

    @Test fun labelsForTheScreen() {
        assertNull(proxyLabel(ProxySpec()))
        assertEquals("http proxy.example.com:8080", proxyLabel(http("me", "pw")))
        assertEquals("socks5 [::1]:1080", proxyLabel(ProxySpec(ProxyKind.Socks5, "::1", 1080)))
    }

    @Test fun onlyTheHttpProxysOwnHostGetsTheLogin() {
        val p = http("me", "pw")
        for (yes in listOf("proxy.example.com", "PROXY.Example.com", " proxy.example.com ", "proxy.example.com:8080", "proxy.example.com.")) {
            assertTrue(yes, sameProxyHost(yes, p))
        }
        for (no in listOf("example.com", "evil.proxy.example.com", "proxy.example.com:9999", "proxy.example.com.evil.net", "xproxy.example.com", "", "proxy")) {
            assertFalse(no, sameProxyHost(no, p))
        }
        assertFalse(sameProxyHost(null, p))
        assertFalse("SOCKS5 has no login", sameProxyHost("proxy.example.com", ProxySpec(ProxyKind.Socks5, "proxy.example.com", 1080)))
        assertFalse("no proxy", sameProxyHost("proxy.example.com", ProxySpec()))
        val v6 = ProxySpec(ProxyKind.Http, "::1", 3128, "u", "p")
        assertTrue(sameProxyHost("[::1]:3128", v6))
        assertTrue(sameProxyHost("[::1]", v6))
        assertTrue(sameProxyHost("::1", v6))
        assertFalse(sameProxyHost("[::1]:80", v6))
        assertFalse(sameProxyHost("[::2]:3128", v6))
        assertFalse(sameProxyHost("[::1", v6))
    }

    @Test fun thePasswordIsNotInThePrintedSpec() {
        val text = ProxySpec(ProxyKind.Http, "proxy.example.com", 8080, "me", "s3cret").toString()
        assertFalse(text, text.contains("s3cret"))
    }
}
