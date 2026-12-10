package app.wisp

import android.annotation.SuppressLint
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import java.net.ConnectException
import java.net.HttpURLConnection
import java.net.InetSocketAddress
import java.net.Proxy
import java.net.SocketTimeoutException
import java.net.URL
import java.net.UnknownHostException
import java.util.Base64
import java.util.concurrent.Executor
import javax.net.ssl.SSLException

/** The two things wisp does with a proxy besides keeping it: hand it to WebView, and test it. */
object ProxyNet {
    private const val TEST_URL = "https://example.com/"
    private const val TEST_MS = 10_000

    /** Whether this WebView can take an app-wide proxy at all. */
    fun supported(): Boolean = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE) }.getOrDefault(false)

    /**
     * Give WebView the proxy for pages loaded from now on, or take it away for None. It is app-wide: WebView has no
     * per-profile proxy. `done` runs on `executor` with null once WebView has it, or with the reason it refused.
     * Only the proxy rule is set, never a direct fallback: a dead proxy means pages fail, not that they go out unproxied.
     */
    @SuppressLint("RequiresFeature")
    fun install(spec: ProxySpec, executor: Executor, done: (String?) -> Unit) {
        try {
            val rule = proxyRule(spec)
            val controller = ProxyController.getInstance()
            if (rule == null) {
                controller.clearProxyOverride(executor) { done(null) }
            } else {
                controller.setProxyOverride(ProxyConfig.Builder().addProxyRule(rule).build(), executor) { done(null) }
            }
        } catch (e: Throwable) {
            done("WebView refused it (${e.message})")
        }
    }

    /**
     * One request to a public https page through the proxy, made with java.net: this tests the proxy, not WebView.
     * Blocks for up to about ten seconds, so call it off the main thread. Gives ok and "Connected in N ms", or why not.
     */
    fun test(spec: ProxySpec): Pair<Boolean, String> {
        proxyProblem(spec)?.let { return false to it }
        if (spec.kind == ProxyKind.None) return false to "Choose HTTP or SOCKS5 first."
        var started: HttpURLConnection? = null
        return try {
            val proxy = Proxy(if (spec.kind == ProxyKind.Socks5) Proxy.Type.SOCKS else Proxy.Type.HTTP, InetSocketAddress(spec.host, spec.port))
            val conn = URL(TEST_URL).openConnection(proxy) as HttpURLConnection
            started = conn
            val start = System.nanoTime()
            conn.connectTimeout = TEST_MS
            conn.readTimeout = TEST_MS
            conn.instanceFollowRedirects = false
            if (spec.user.isNotEmpty()) {
                val login = Base64.getEncoder().encodeToString("${spec.user}:${spec.pass}".toByteArray(Charsets.UTF_8))
                conn.setRequestProperty("Proxy-Authorization", "Basic $login")
            }
            val code = conn.responseCode
            val ms = (System.nanoTime() - start) / 1_000_000
            if (code == HttpURLConnection.HTTP_PROXY_AUTH) false to NEEDS_LOGIN else true to "Connected in $ms ms"
        } catch (e: Exception) {
            false to why(e, spec)
        } finally {
            started?.disconnect()
        }
    }

    private const val NEEDS_LOGIN = "The proxy wants a login, or did not accept this one (407)."

    private fun why(e: Exception, spec: ProxySpec): String {
        val text = when {
            e is SocketTimeoutException -> "No answer within ${TEST_MS / 1000} seconds."
            e is UnknownHostException -> "Could not look up a host name. Check the proxy's host."
            e is ConnectException -> "The proxy refused the connection. Check the host and port."
            e is SSLException -> "Reached the proxy, but the secure connection through it failed."
            e.message.orEmpty().contains("407") -> NEEDS_LOGIN
            else -> e.message?.takeIf { it.isNotBlank() } ?: e.javaClass.simpleName
        }
        // The password must not leak into a message, whatever an exception happens to say.
        return (if (spec.pass.isEmpty()) text else text.replace(spec.pass, "***")).take(200)
    }
}
