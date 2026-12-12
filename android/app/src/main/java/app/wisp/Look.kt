package app.wisp

/** Text sizes the menu steps through, in percent. The first is the default. */
val ZOOMS = intArrayOf(100, 120, 150, 200, 80)

/** The size after `now` in [ZOOMS], wrapping round; anything not in the list starts again at 100. */
fun nextZoom(now: Int): Int = ZOOMS[(ZOOMS.indexOf(now) + 1) % ZOOMS.size]

/** Browser language like `en`, `en-US`, `pt-BR`: what a page reads as navigator.language. */
fun validLang(s: String) = Regex("[a-z]{2,3}(-[A-Za-z]{2,4})?").matches(s)

/** A profile's own browser identity besides its device look (Fingerprint). `ua` is a [UserAgents] key. */
data class Look(
    val zoom: Int = 100,
    val ua: String = UserAgents.DEFAULT,
    val lang: String = "",
    /** "" the phone's timezone, "auto" the one of the proxy's exit address (see `tzAuto`), or a zone name like Europe/Paris. */
    val tz: String = "",
    /** The zone found for the proxy's exit address, when `tz` is "auto". */
    val tzAuto: String = "",
    /** "" WebRTC is normal without a proxy and off with one; "off" the page never gets WebRTC. */
    val rtc: String = "",
    /** "lat,lon" of the proxy's exit, found with `tzAuto`. Pages that ask for the location get it (jittered per profile). */
    val geo: String = "",
) {
    /** The zone pages should see, or null for the phone's own. */
    val zone: String? get() = (if (tz == "auto") tzAuto else tz).takeIf { validZone(it) }
}

/** A timezone name Android knows, like Asia/Kolkata. Safe to put in a script. */
fun validZone(s: String) = Regex("[A-Za-z_]+(/[A-Za-z0-9_+-]+){0,2}").matches(s) && s in java.time.ZoneId.getAvailableZoneIds()

fun validGeo(s: String): Boolean {
    val m = Regex("(-?\\d{1,2}(?:\\.\\d{1,6})?),(-?\\d{1,3}(?:\\.\\d{1,6})?)").matchEntire(s) ?: return false
    return m.groupValues[1].toDouble() in -90.0..90.0 && m.groupValues[2].toDouble() in -180.0..180.0
}

fun validTz(s: String) = s.isEmpty() || s == "auto" || validZone(s)

/** User-agent presets. `build` turns a key into the header text, or null for WebView's own. */
object UserAgents {
    const val DEFAULT = "default"
    val keys = listOf(DEFAULT, "chrome", "windows", "linux")
    fun label(key: String) = when (key) {
        "chrome" -> "Android Chrome"; "windows" -> "Windows Chrome"; "linux" -> "Linux Chrome"; else -> "Phone default"
    }

    /** The Chrome major version in WebView's own string, or 120. */
    fun chromeMajor(phoneUa: String): String = Regex("Chrome/(\\d+)").find(phoneUa)?.groupValues?.get(1) ?: "120"

    /** `phoneUa` is WebView's own string; the Chrome version in it is reused so the preset never looks out of date. */
    fun build(key: String, phoneUa: String): String? {
        val v = chromeMajor(phoneUa)
        val chrome = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/$v.0.0.0 Safari/537.36"
        return when (key) {
            // WebView's own string carries "; wv)" and "Version/4.0", which only a WebView sends: drop them to read as Chrome.
            "chrome" -> phoneUa.replace("; wv)", ")").replace(" Version/4.0", "")
            "windows" -> "Mozilla/5.0 (Windows NT 10.0; Win64; x64) $chrome"
            "linux" -> "Mozilla/5.0 (X11; Linux x86_64) $chrome"
            else -> null
        }
    }
}
