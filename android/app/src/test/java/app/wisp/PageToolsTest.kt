package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class PageToolsTest {
    @Test fun aPastedLinkBecomesItsHost() {
        assertEquals("shop.example", listedHost("https://www.Shop.example/cart?x=1#y"))
        assertEquals("shop.example", listedHost(" shop.example. "))
        assertEquals("a.shop.example", listedHost("http://me:pw@a.shop.example:8080/"))
        assertEquals("xn--bcher-kva.example", listedHost("https://bücher.example/"))
        assertEquals("::1", listedHost("http://[::1]:80/"))
        assertEquals("www.com", listedHost("https://www.com/"))
        assertNull(listedHost("shop"))
    }

    @Test fun whatIsNoWebsiteIsRefused() {
        for (t in listOf("", "   ", "two words", "file:///sdcard/x", "javascript://alert(1)", "https://", "a'b.example")) assertNull(t, listedHost(t))
    }

    @Test fun theConsoleKeepsTheNewestLinesOnly() {
        val log = ConsoleLog()
        repeat(ConsoleLog.LINES_MAX + 7) { log.add("log", "line $it") }
        assertEquals(ConsoleLog.LINES_MAX, log.all().size)
        assertEquals("line 7", log.all().first().text)
        log.add("log", "x".repeat(ConsoleLog.TEXT_MAX + 100))
        assertTrue(log.all().last().text.length <= ConsoleLog.TEXT_MAX + 1)
    }
}
