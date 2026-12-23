package app.wisp

import android.system.ErrnoException
import android.system.Os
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
 *  - The web requests Android itself makes for an app. Its video player, which some WebViews hand an .m3u8 to, asks the default
 *    ProxySelector and not WebView's proxy setting. wisp's own requests all name their way and do not ask it.
 * It goes up before the first profile with a proxy loads anything, and cannot come down until wisp starts again.
 */
object Wall {
    private var up = false

    /** Null when it stands, else why not: a profile with a proxy must then load nothing. Main thread. */
    fun raise(): String? {
        if (up) return null
        val code = try { System.loadLibrary("wall"); noUdp() } catch (e: Throwable) { return "$SORRY (${e.message})" }
        if (code != 0) return "$SORRY (code $code)"
        for (family in intArrayOf(AF_INET, AF_INET6)) if (canSend(family)) return "$SORRY (UDP still works)"
        ProxySelector.setDefault(Refuse)
        up = true
        return null
    }

    /** Whether this process can still get a UDP socket. */
    internal fun canSend(family: Int): Boolean = try { Os.close(Os.socket(family, SOCK_DGRAM, 0)); true } catch (e: ErrnoException) { e.errno != EPERM }

    @JvmStatic private external fun noUdp(): Int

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
