package app.wisp

import java.net.IDN

/** The script button: the user's own script, run in the top page only. */
const val SCRIPT_BUTTON_ABOUT = "It does nothing until you click it or add a website. Where it runs, it presses the first button every 2 seconds, also Buy, Send or Delete."

/** The host a website of the list means, without "www.", or null. Takes a pasted link or a bare host. */
fun listedHost(typed: String): String? {
    val t = typed.trim()
    if (t.isEmpty() || t.any { it.isWhitespace() }) return null
    val scheme = t.substringBefore("://", "").lowercase()
    if (scheme.isNotEmpty() && scheme != "http" && scheme != "https") return null
    val host = hostOf(if (scheme.isEmpty()) "https://$t" else t)?.takeIf { it.isNotEmpty() } ?: return null
    val ascii = if (':' in host) host else runCatching { IDN.toASCII(host, IDN.ALLOW_UNASSIGNED).lowercase() }.getOrNull() ?: return null
    return bareHost(ascii).takeIf { h -> h.isNotEmpty() && h.all { it in 'a'..'z' || it in '0'..'9' || it in ".-_:" } && ('.' in h || ':' in h || h == "localhost") }
}

/** `host` as the list keeps it: with or without "www." is the same website. As on desktop, "www.com" is left whole. */
fun bareHost(host: String) = host.removePrefix("www.").takeIf { host.startsWith("www.") && '.' in it } ?: host

/**
 * What starts the script on the page if it is at `host` (see [bareHost]), and leaves any other page alone: the address is asked
 * in the page itself, so a page that replaced the one meant never gets it. `key` names where the timer is kept.
 */
fun scriptStartJs(host: String, key: String) =
    "(function(){var h=location.hostname.replace(/^\\[|\\]$/g,'').replace(/\\.$/,'').replace(/^www\\./,'');" +
        "if(h.indexOf('.')<0&&location.hostname.indexOf('www.')===0)h=location.hostname;" +
        "if(h!=='${host.filter { it != '\'' && it != '\\' }}'||window.$key)return;window.$key=" + SCRIPT_CODE + ";" +
        // A page left in the engine's memory stops too: coming back to it, wisp decides anew.
        "addEventListener('pagehide',function(){clearInterval(window.$key);window.$key=0},{once:true})})()"

fun scriptStopJs(key: String) = "(function(){if(window.$key){clearInterval(window.$key);window.$key=0}})()"

/** Exactly as Yash wrote it. */
private const val SCRIPT_CODE = """setInterval(() => {
  document.querySelector('button[disabled]')?.removeAttribute('disabled');
  document.querySelector('button')?.click();
}, 2000)"""

/** One line of a page's console. `kind`: "log", "warn", "error", or "in" for what the user ran and "out" for what it gave. */
data class ConsoleLine(val kind: String, val text: String)

/** The newest lines of one page's console, in memory only. Main thread only. */
class ConsoleLog {
    private val lines = ArrayDeque<ConsoleLine>()
    fun add(kind: String, text: String) {
        lines.addLast(ConsoleLine(kind, if (text.length > TEXT_MAX) text.take(TEXT_MAX) + "…" else text))
        while (lines.size > LINES_MAX) lines.removeFirst()
    }
    fun clear() = lines.clear()
    fun all(): List<ConsoleLine> = lines.toList()

    companion object {
        const val LINES_MAX = 500
        const val TEXT_MAX = 4_000
    }
}
