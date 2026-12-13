package app.wisp

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test

class PersonaTest {
    private val seed = ByteArray(16) { (it * 7 + 3).toByte() }

    @Test fun zoneNamesAreChecked() {
        for (ok in listOf("Asia/Kolkata", "Europe/Paris", "America/Argentina/Buenos_Aires", "UTC")) assertTrue(ok, validZone(ok))
        for (bad in listOf("", "Mars/Base", "'];alert(1)//", "asia/kolkata", "Europe/Paris\n", "auto")) assertFalse(bad, validZone(bad))
        assertTrue(validTz("") && validTz("auto") && validTz("Asia/Tokyo") && !validTz("x y"))
    }

    @Test fun lookPicksTheZone() {
        assertNull(Look().zone)
        assertEquals("Asia/Tokyo", Look(tz = "Asia/Tokyo").zone)
        assertNull(Look(tz = "auto").zone) // not found yet
        assertEquals("Europe/Paris", Look(tz = "auto", tzAuto = "Europe/Paris").zone)
        assertNull(Look(tz = "Mars/Base").zone)
    }

    @Test fun nothingChangesForThePhoneDefault() {
        assertEquals("", Persona.script(Look(), seed, proxied = false))
        val proxied = Persona.script(Look(), seed, proxied = true)
        assertTrue(proxied.contains("delete window")) // a proxy alone takes WebRTC away: a relay would still see the phone
        assertFalse(proxied.contains("iceTransportPolicy"))
        assertTrue(Persona.script(Look(rtc = ""), seed, proxied = true).contains("delete window"))
        assertTrue(Persona.script(Look(rtc = "off"), seed, proxied = false).contains("delete window"))
        assertTrue(Persona.script(Look(ua = "windows"), seed, false).contains("Win32"))
        assertTrue(Persona.script(Look(ua = "linux"), seed, false).contains("Linux x86_64"))
        assertFalse(Persona.script(Look(ua = "chrome"), seed, false).contains("Win32"))
    }

    @Test fun androidChromeDropsTheWebViewMarks() {
        val phone = "Mozilla/5.0 (Linux; Android 14; Pixel 7 Build/AP2A; wv) AppleWebKit/537.36 (KHTML, like Gecko) Version/4.0 Chrome/133.0.6943.49 Mobile Safari/537.36"
        assertEquals("Mozilla/5.0 (Linux; Android 14; Pixel 7 Build/AP2A) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/133.0.6943.49 Mobile Safari/537.36", UserAgents.build("chrome", phone))
    }

    @Test fun exitAnswerIsParsed() {
        val body = "HTTP/1.0 200 OK\r\n\r\n{\"ip\":\"203.0.113.9\",\"success\":true,\"country_code\":\"IN\",\"timezone\":{\"id\":\"Asia/Kolkata\",\"abbr\":\"IST\",\"utc\":\"+05:30\"}}"
        val e = parseExit(body)!!
        assertEquals("203.0.113.9", e.ip); assertEquals("IN", e.country); assertEquals("Asia/Kolkata", e.zone)
        assertNull(parseExit("{\"ip\":\"1.2.3.4\",\"timezone\":{\"id\":\"Nowhere/Land\"}}"))
        assertNull(parseExit("<html>blocked</html>"))
        assertNotNull(parseExit("{\"ip\":\"2001:db8::1\",\"timezone\":{\"id\":\"UTC\"}}"))
    }

    @Test fun lookFilesRoundTrip() {
        val p = Profiles(Files.createTempDirectory("wisp-persona").toFile()); p.create("a")
        val l = Look(120, "chrome", "fr", "auto", "Europe/Paris", "off")
        p.setLook("a", l)
        assertEquals(l, p.look("a"))
        assertTrue(runCatching { p.setLook("a", Look(tz = "Mars/Base")) }.isFailure)
        assertTrue(runCatching { p.setLook("a", Look(rtc = "maybe")) }.isFailure)
    }

    private fun node(): String? = listOf(System.getProperty("user.home") + "/.local/node/bin/node", "/usr/bin/node", "/usr/local/bin/node").firstOrNull { File(it).canExecute() }

    /** Runs the timezone piece in Node, which has real Intl, against a stub of the few browser names the script touches. */
    @Test fun timezoneScriptSaysTheRightTimeInNode() {
        val node = node(); assumeTrue("node not installed", node != null)
        val script = Persona.script(Look(tz = "Asia/Kolkata"), seed, false)
        val js = """
globalThis.window=globalThis;globalThis.Navigator=function(){};
Object.defineProperty(Navigator.prototype,'language',{get(){return 'en-US'},configurable:true});
const real=new Date(Date.UTC(2026,11,12,0,30,0));            // 2026-12-12 00:30 UTC
const before=real.getHours();
$script
const out={
  tz:Intl.DateTimeFormat().resolvedOptions().timeZone,
  off:real.getTimezoneOffset(), h:real.getHours(), m:real.getMinutes(), d:real.getDate(), day:real.getDay(),
  str:real.toString(), time:real.toTimeString(), date:real.toDateString(),
  loc:real.toLocaleString('en-US'), explicit:real.toLocaleString('en-US',{timeZone:'UTC'}),
  fmt:new Intl.DateTimeFormat('en-US',{hour:'numeric',minute:'numeric'}).format(real),
  summer:new Date(Date.UTC(2026,6,1)).getTimezoneOffset(),
  ts:Date.prototype.getHours.toString(), nm:Date.prototype.getHours.name, bad:new Date(NaN).getHours(),
  badStr:String(new Date(NaN)), inst:new Intl.DateTimeFormat() instanceof Intl.DateTimeFormat,
  ts2:Intl.DateTimeFormat.toString(),
};
console.log(JSON.stringify(out));
"""
        val f = File.createTempFile("wisp-tz", ".js").also { it.writeText(js); it.deleteOnExit() }
        val p = ProcessBuilder(node, f.path).redirectErrorStream(true).start()
        val text = p.inputStream.bufferedReader().readText().trim(); p.waitFor()
        val o = text.lines().last()
        fun field(k: String) = Regex("\"$k\":(\"((?:[^\"\\\\]|\\\\.)*)\"|[-0-9.]+|true|false|null)").find(o)?.let { it.groupValues[2].ifEmpty { it.groupValues[1] } } ?: error("no $k in: $text")
        assertTrue(field("tz") in setOf("Asia/Kolkata", "Asia/Calcutta")) // the engine may use the older name, as Chrome does
        assertEquals("-330", field("off"))
        assertEquals("6", field("h")); assertEquals("0", field("m")); assertEquals("12", field("d")); assertEquals("6", field("day")) // Saturday 06:00 IST
        assertEquals("Sat Dec 12 2026 06:00:00 GMT+0530 (India Standard Time)", field("str"))
        assertEquals("06:00:00 GMT+0530 (India Standard Time)", field("time"))
        assertEquals("Sat Dec 12 2026", field("date"))
        assertEquals("12/12/2026, 6:00:00 AM", field("loc"))
        assertEquals("12/12/2026, 12:30:00 AM", field("explicit"))
        assertEquals("6:00 AM", field("fmt"))
        assertEquals("-330", field("summer")) // India has no daylight saving
        assertEquals("function getHours() { [native code] }", field("ts"))
        assertEquals("getHours", field("nm"))
        assertEquals("null", field("bad")) // NaN
        assertEquals("Invalid Date", field("badStr"))
        assertEquals("true", field("inst"))
        assertTrue(field("ts2").contains("[native code]"))
    }

    /** Every variant must at least parse: a syntax error would silently drop the whole persona in a page. */
    @Test fun everyVariantParsesInNode() {
        val node = node(); assumeTrue("node not installed", node != null)
        val looks = listOf(
            Look(ua = "windows", tz = "auto", tzAuto = "Asia/Kolkata", geo = "30.7333,76.7794", rtc = "off"),
            Look(ua = "linux", tz = "Europe/Paris"), Look(ua = "chrome"), Look(rtc = "off"), Look(tz = "America/New_York"),
        )
        for (l in looks.map { it.copy(lang = "fr-FR") } + looks) for (proxied in listOf(true, false)) {
            val src = Persona.script(l, seed, proxied)
            val f = File.createTempFile("wisp-parse", ".js").also { it.writeText("new Function(require('fs').readFileSync(process.argv[2],'utf8'));console.log('ok')"); it.deleteOnExit() }
            val s = File.createTempFile("wisp-src", ".js").also { it.writeText(src); it.deleteOnExit() }
            val p = ProcessBuilder(node, f.path, s.path).redirectErrorStream(true).start()
            val out = p.inputStream.bufferedReader().readText().trim(); p.waitFor()
            assertEquals("$l proxied=$proxied: $out", "ok", out.lines().last())
        }
    }

    @Test fun geolocationAndGeoValues() {
        assertTrue(validGeo("30.7333,76.7794") && validGeo("-33.8688,151.2093") && validGeo("0,0"))
        assertFalse(validGeo("91,0") || validGeo("0,181") || validGeo("a,b") || validGeo("1,2;alert(1)") || validGeo(""))
        val a = Persona.script(Look(tz = "auto", tzAuto = "Asia/Kolkata", geo = "30.7333,76.7794"), seed, false)
        assertTrue(a.contains("getCurrentPosition") && a.contains("const LA=30."))
        assertFalse(Persona.script(Look(tz = "Asia/Kolkata", geo = "30.7333,76.7794"), seed, false).contains("getCurrentPosition")) // a fixed zone says nothing of place
        val b = Persona.script(Look(tz = "auto", tzAuto = "Asia/Kolkata", geo = "30.7333,76.7794"), ByteArray(16) { 9 }, false)
        assertTrue(a != b) // another profile sits a little elsewhere
    }

    @Test fun timezoneScriptFollowsDaylightSaving() {
        val node = node(); assumeTrue("node not installed", node != null)
        val script = Persona.script(Look(tz = "America/New_York"), seed, false)
        val js = """
globalThis.window=globalThis;globalThis.Navigator=function(){};
Object.defineProperty(Navigator.prototype,'language',{get(){return 'en-US'},configurable:true});
$script
console.log(new Date(Date.UTC(2026,0,15,12)).getTimezoneOffset()+','+new Date(Date.UTC(2026,6,15,12)).getTimezoneOffset());
"""
        val f = File.createTempFile("wisp-tz2", ".js").also { it.writeText(js); it.deleteOnExit() }
        val p = ProcessBuilder(node, f.path).redirectErrorStream(true).start()
        val text = p.inputStream.bufferedReader().readText().trim(); p.waitFor()
        assertEquals("300,240", text.lines().last())
    }

    /** The inner-scroller probe, run in Node against a stub DOM: a scrolled pane blocks the pull, the page itself and an unscrolled pane do not. */
    @Test fun innerScrollProbeFindsOnlyScrolledInnerScrollers() {
        val node = node(); assumeTrue("node not installed", node != null)
        val js = """
const root={scrollTop:500,parentElement:null}, body={scrollTop:500,parentElement:root};
const mk=(top,ov,par)=>({scrollTop:top,parentElement:par,_ov:ov});
const pane=mk(300,'auto',body), leaf=mk(0,'visible',pane), top=mk(0,'auto',body), hidden=mk(80,'hidden',body), leaf2=mk(0,'visible',top), hid2=mk(0,'visible',hidden);
globalThis.document={documentElement:root,body,scrollingElement:root,elementFromPoint:(x,y)=>({1:leaf,2:body,3:leaf2,4:hid2,5:null})[x]};
globalThis.getComputedStyle=e=>({overflowY:e._ov});
"""
        // x picks which element the stub finds: 1 leaf inside a scrolled pane, 2 body, 3 leaf in an unscrolled pane, 4 leaf in overflow:hidden, 5 nothing
        val calls = (1..5).joinToString(",") { innerScrollProbe(it.toFloat(), 0f) }
        val f = File.createTempFile("wisp-probe", ".js").also { it.writeText(js + "console.log(JSON.stringify([$calls]));"); it.deleteOnExit() }
        val p = ProcessBuilder(node, f.path).redirectErrorStream(true).start()
        val text = p.inputStream.bufferedReader().readText().trim(); p.waitFor()
        assertEquals("[1,0,0,0,0]", text.lines().last())
    }
}
