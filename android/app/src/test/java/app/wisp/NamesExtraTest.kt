package app.wisp

import org.junit.Assert.assertEquals
import org.junit.Test

class NamesExtraTest {
    @Test fun bangsSearchTheSite() {
        assertEquals("https://www.youtube.com/results?search_query=cute%20cats", addressOf("!yt cute cats"))
        assertEquals("https://github.com/search?q=wisp", addressOf("!GH wisp"))
        assertEquals("https://duckduckgo.com/?q=%21nope%20x", addressOf("!nope x")) // unknown: an ordinary search
        assertEquals("https://duckduckgo.com/?q=%21yt", addressOf("!yt")) // nothing to search for
    }

    @Test fun trackingPartsGoAndTheRestStays() {
        assertEquals("https://a.com/p?id=7", stripTracking("https://a.com/p?utm_source=x&id=7&fbclid=abc"))
        assertEquals("https://a.com/p#top", stripTracking("https://a.com/p?gclid=1#top"))
        assertEquals("https://a.com/p?ref=home&q=a%20b#x", stripTracking("https://a.com/p?ref=home&q=a%20b#x"))
        assertEquals("https://a.com/p", stripTracking("https://a.com/p"))
        assertEquals("https://a.com/#frag?utm_x=1", stripTracking("https://a.com/#frag?utm_x=1")) // a ? after # is not a query
    }
}
