package app.wisp

/** Text sizes the menu steps through, in percent. The first is the default. */
val ZOOMS = intArrayOf(100, 120, 150, 200, 80)

/** The size after `now` in [ZOOMS], wrapping round; anything not in the list starts again at 100. */
fun nextZoom(now: Int): Int = ZOOMS[(ZOOMS.indexOf(now) + 1) % ZOOMS.size]

/** Browser language like `en`, `en-US`, `pt-BR`: what a page reads as navigator.language. */
fun validLang(s: String) = Regex("[a-z]{2,3}(-[A-Za-z]{2,4})?").matches(s)

/** A profile's own browser identity besides its device look (Fingerprint). `ua` is a [UserAgents] key. */
data class Look(val zoom: Int = 100, val ua: String = UserAgents.DEFAULT, val lang: String = "")

/** User-agent presets. `build` turns a key into the header text, or null for WebView's own. */
object UserAgents {
    const val DEFAULT = "default"
    val keys = listOf(DEFAULT, "windows", "linux")
    fun label(key: String) = when (key) {
        "windows" -> "Windows Chrome"; "linux" -> "Linux Chrome"; else -> "Phone default"
    }

    /** The Chrome major version in WebView's own string, or 120. */
    fun chromeMajor(phoneUa: String): String = Regex("Chrome/(\\d+)").find(phoneUa)?.groupValues?.get(1) ?: "120"

    /** `phoneUa` is WebView's own string; the Chrome version in it is reused so the preset never looks out of date. */
    fun build(key: String, phoneUa: String): String? {
        val v = chromeMajor(phoneUa)
        val chrome = "AppleWebKit/537.36 (KHTML, like Gecko) Chrome/$v.0.0.0 Safari/537.36"
        return when (key) {
            "windows" -> "Mozilla/5.0 (Windows NT 10.0; Win64; x64) $chrome"
            "linux" -> "Mozilla/5.0 (X11; Linux x86_64) $chrome"
            else -> null
        }
    }
}

/**
 * Script that makes navigator.language(s) say `lang`, run before a page's own scripts. shortcut: only what scripts read; the
 * Accept-Language header keeps the phone's language, because WebView cannot set it per page. Upgrade if sites must see both.
 */
fun langScript(lang: String): String {
    require(validLang(lang))
    val short = lang.substringBefore('-')
    val list = if (short == lang) "['$lang']" else "['$lang','$short']"
    return "(()=>{const L='$lang',A=Object.freeze($list);for(const [k,v] of [['language',L],['languages',A]])" +
        "try{Object.defineProperty(Navigator.prototype,k,{get:()=>v,configurable:true,enumerable:true})}catch(e){}})();"
}
