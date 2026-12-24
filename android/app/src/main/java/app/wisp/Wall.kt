package app.wisp

import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.OsConstants.AF_INET
import android.system.OsConstants.AF_INET6
import android.system.OsConstants.EPERM
import android.system.OsConstants.SOCK_DGRAM
import java.io.IOException
import java.net.Proxy
import java.net.ProxySelector
import java.net.SocketAddress
import java.net.URI

/**
 * What stands behind [Frames] and [Persona]: even a page that gets round their scripts has nothing to send with. WebView's network
 * code runs in wisp's own process, so wisp takes away from its whole process what could go around a proxy:
 *  - UDP sockets (see cpp/wall.c). WebRTC then makes no connection at all, not over TCP either: it cannot even list the phone's
 *    networks without one. That holds for every profile, so none can make video calls.
 *  - WebView's own name lookups (see cpp/wall.c). A page can ask for one, and WebView then asks the phone's DNS, not the proxy.
 *    They are only off while WebView goes through wisp's helper on 127.0.0.1 and so needs none: see [allowLookups].
 *  - The web requests Android itself makes for an app. Its video player, which some WebViews hand an .m3u8 to, asks the default
 *    ProxySelector and not WebView's proxy setting. wisp's own requests all name their way and do not ask it.
 * It goes up before the first profile with a proxy loads anything. The UDP part cannot come down until wisp starts again.
 */
object Wall {
    private var up = false
    private var found = false

    /** Null when it stands, else why not: a profile with a proxy must then load nothing. Main thread, once WebView is loaded. */
    fun raise(): String? {
        if (!up) build()?.let { return it }
        shutLookups(true)
        return null
    }

    /** WebView is about to go out by itself again, no profile having a proxy any more: it needs to look names up. */
    fun allowLookups() { if (up) shutLookups(false) }

    /** How many of WebView's name lookups were refused in this run. */
    internal fun refused(): Int = if (up) refusedLookups() else 0

    private fun build(): String? {
        // The lookups first: if they cannot be stopped, UDP need not go either.
        val code = try {
            System.loadLibrary("wall")
            if (!found) { val n = findLookups(Os.sysconf(OsConstants._SC_PAGESIZE).toInt()); if (n <= 0) return "$SORRY (lookups, code $n)"; found = true }
            noUdp()
        } catch (e: Throwable) { return "$SORRY (${e.message})" }
        if (code != 0) return "$SORRY (code $code)"
        for (family in intArrayOf(AF_INET, AF_INET6)) if (canSend(family)) return "$SORRY (UDP still works)"
        ProxySelector.setDefault(Refuse)
        up = true
        return null
    }

    /** Whether this process can still get a UDP socket. */
    internal fun canSend(family: Int): Boolean = try { Os.close(Os.socket(family, SOCK_DGRAM, 0)); true } catch (e: ErrnoException) { e.errno != EPERM }

    @JvmStatic private external fun noUdp(): Int
    @JvmStatic private external fun findLookups(page: Int): Int
    @JvmStatic private external fun shutLookups(on: Boolean)
    @JvmStatic private external fun refusedLookups(): Int

    /** Throws for web addresses: an answer, even a dead proxy, would make Android try the direct way next. */
    internal object Refuse : ProxySelector() {
        override fun select(uri: URI?): List<Proxy> {
            if (uri?.scheme.equals("http", true) || uri?.scheme.equals("https", true)) throw IllegalArgumentException("wisp: not around a profile's proxy")
            return listOf(Proxy.NO_PROXY)
        }
        override fun connectFailed(uri: URI?, sa: SocketAddress?, e: IOException?) {}
    }

    private const val SORRY = "this phone does not let wisp block the ways around a proxy, so a profile with a proxy loads nothing"
}
