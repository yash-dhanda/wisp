package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** What Android writes into a record must not erase what another platform put there. */
class AccountRecordTest {
    private val sid = WebCookie("sid", "1", "example.com", true)
    private val mine = SharedProfile("work", cookies = listOf(sid))
    private fun read(t: String) = Json.read(t) as Map<*, *>

    @Test fun aSiteTooFarDownTheListKeepsWhatItSaved() {
        val history = (1..250).map { "https://h$it.example" }
        val old = mapOf("https://kept.example" to mapOf("token" to "1"), "https://h250.example" to mapOf("token" to "2"))
        val asked = AccountRecord.origins(old.keys, listOf("https://cookie.example"), history)
        assertEquals(AccountRecord.MAX_ORIGINS, asked.size)
        // What the account already has comes first, then what has a cookie.
        assertTrue(asked.containsAll(old.keys + "https://cookie.example"))
        val some = AccountRecord.origins(emptyList(), emptyList(), history)
        assertEquals(old, AccountRecord.storage(old, emptyMap(), some - "https://h250.example", emptyList()))
    }

    @Test fun aSiteThatAnsweredWithNothingIsEmptiedAndASilentOneIsNot() {
        val old = mapOf("a" to mapOf("k" to "1"), "b" to mapOf("k" to "2"))
        assertEquals(mapOf("b" to mapOf("k" to "2")), AccountRecord.storage(old, emptyMap(), listOf("a", "b"), listOf("b")))
    }

    @Test fun keysAndFlagsAndroidDoesNotKnowAreKept() {
        val base = """{"wisp":"1","name":"old","from":"ios","ios_tabs":["a"],"flags":"shiny lite","history":[]}"""
        val m = read(AccountRecord.write(mine, emptySet(), base))
        assertEquals(listOf("a"), m["ios_tabs"])
        assertEquals("work", m["name"])
        assertEquals("shiny", m["flags"]) // lite is Android's to turn off, shiny is not
    }

    @Test fun aSettingAndroidCannotUseIsKept() {
        val base = """{"wisp":"1","name":"work","ua":"safari-desktop","zoom":"150"}"""
        val m = read(AccountRecord.write(mine, emptySet(), base))
        assertEquals("safari-desktop", m["ua"])
        assertNull(m["zoom"]) // Android knows 150 and the user set it back to 100
    }

    @Test fun aProxyThatDidNotArriveStaysInTheRecord() {
        val base = """{"wisp":"1","name":"work","flags":"lock","proxy":["Quic","h","1","u","p"]}"""
        val m = read(AccountRecord.write(mine.copy(locked = true), emptySet(), base))
        assertEquals(listOf("Quic", "h", "1", "u", "p"), m["proxy"])
        assertNull(read(AccountRecord.write(mine, emptySet(), base))["proxy"]) // the user took the proxy off
    }

    @Test fun adsOnIsWritten() {
        assertEquals("a.com\nb.com", read(AccountRecord.write(mine, setOf("b.com", "a.com"), null))["ads_on"])
        assertNull(read(AccountRecord.write(mine, emptySet(), """{"wisp":"1","ads_on":"a.com"}"""))["ads_on"])
    }

    @Test fun theSameContentHasTheSameHashInAnyOrder() {
        val other = WebCookie("b", "2", "example.org", true)
        val a = AccountRecord.write(mine.copy(cookies = listOf(sid, other)), emptySet(), null)
        val b = AccountRecord.write(mine.copy(cookies = listOf(other, sid)), emptySet(), null)
        assertEquals(AccountRecord.hash(a), AccountRecord.hash(b))
        assertNotEquals(AccountRecord.hash(a), AccountRecord.hash(AccountRecord.write(mine, emptySet(), null)))
        assertFalse(AccountRecord.hash(a).contains("example"))
    }

    @Test fun theSharedRecordKeepsWhatItDoesNotKnow() {
        val base = """{"wisp":"1","mac_thing":"x","home":"https://old.example/"}"""
        val m = read(AccountRecord.writeShared(listOf(Bookmark("https://a.example/", "A")), null, "google", base))
        assertEquals("x", m["mac_thing"])
        assertNull(m["home"])
        assertEquals("google", m["search"])
        assertEquals(listOf(listOf("https://a.example/", "A")), m["bookmarks"])
    }

    @Test fun bookmarkChangesMadeSinceTheBackupAreKeptOnTopOfTheAccounts() {
        fun m(vararg names: String) = names.map { Bookmark("https://$it.example/", it) }
        val merged = AccountRecord.mergeBookmarks(base = m("a", "b", "c"), mine = m("a", "c", "d"), theirs = m("a", "b", "c", "e"))
        assertEquals(m("a", "c", "e", "d"), merged)
    }
}
