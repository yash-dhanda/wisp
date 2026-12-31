package app.wisp

import android.annotation.SuppressLint
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import java.net.ConnectException
import java.net.SocketTimeoutException
import java.net.UnknownHostException
import java.util.concurrent.Executor
import javax.net.ssl.SSLException
import javax.net.ssl.SSLSocket
import javax.net.ssl.SSLSocketFactory

/** What wisp does with proxies besides keeping them: point WebView at the forwarder, and test one. */
object ProxyNet {
    // Two plain sites; the test passes when either answers. Rotating residential proxies can take many seconds to connect.
    private val TEST_HOSTS = listOf("example.com", "www.gstatic.com")
    private const val TEST_MS = 20_000

    /** Whether this WebView can take an app-wide proxy at all. */
    /** A test says this WebView cannot. */
    @Volatile internal var without = false

    fun supported(): Boolean = !without && runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE) }.getOrDefault(false)

    /**
     * Point WebView's app-wide proxy at wisp's own forwarder on 127.0.0.1:`port`, or take the override away for null.
     * `done` runs on `executor` with null once WebView has it, or with the reason it refused.
     * Only the forwarder rule is set, never a direct fallback: a dead forwarder means pages fail, not that they go out unproxied.
     * `strict` (some profile has a proxy) also takes away WebView's own exceptions: it would reach this phone and its
     * link-local neighbours (169.254.x.x, fe80::) directly.
     */
    @SuppressLint("RequiresFeature")
    fun install(port: Int?, strict: Boolean, executor: Executor, done: (String?) -> Unit) {
        try {
            val controller = ProxyController.getInstance()
            if (port == null) {
                controller.clearProxyOverride(executor) { done(null) }
            } else {
                controller.setProxyOverride(ProxyConfig.Builder().addProxyRule(forwarderRule(port)).apply { if (strict) removeImplicitRules() }.build(), executor) { done(null) }
            }
        } catch (e: Throwable) {
            done("WebView refused it (${e.message})")
        }
    }

    /**
     * Opens the same tunnel the forwarder would (HTTP CONNECT or SOCKS5, with the login) to a public https site, does a TLS
     * handshake and reads the status line. Blocks for up to about 30 seconds: call it off the main thread.
     */
    fun test(spec: ProxySpec): Pair<Boolean, String> {
        proxyProblem(spec)?.let { return false to it }
        if (spec.kind == ProxyKind.None) return false to "Choose HTTP or SOCKS5 first."
        var last = ""
        for (host in TEST_HOSTS) {
            val (ok, why) = testOnce(spec, host)
            if (ok) return true to why
            last = why
            if (why == NEEDS_LOGIN) break // the login is wrong: another site will not change that
        }
        return false to last
    }

    private fun testOnce(spec: ProxySpec, host: String): Pair<Boolean, String> {
        var sock: java.net.Socket? = null
        return try {
            val start = System.nanoTime()
            val tunnel = Upstream.open(spec, host, 443, TEST_MS)
            sock = tunnel
            tunnel.soTimeout = TEST_MS
            val ssl = (SSLSocketFactory.getDefault() as SSLSocketFactory).createSocket(tunnel, host, 443, true) as SSLSocket
            sock = ssl
            ssl.sslParameters = ssl.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
            ssl.startHandshake()
            ssl.getOutputStream().apply { write("HEAD / HTTP/1.1\r\nHost: $host\r\nConnection: close\r\n\r\n".toByteArray()); flush() }
            val line = ssl.getInputStream().bufferedReader(Charsets.ISO_8859_1).readLine().orEmpty()
            val ms = (System.nanoTime() - start) / 1_000_000
            if (line.startsWith("HTTP/")) true to "Connected in $ms ms" else false to "Reached the proxy, but the site's answer made no sense."
        } catch (e: Exception) {
            false to explain(e, spec)
        } finally {
            runCatching { sock?.close() }
        }
    }

    /** Where a proxy comes out on the internet: its address, country and the timezone there. */
    class Exit(val ip: String, val country: String, val zone: String, val lat: Double? = null, val lon: Double? = null)

    private const val EXIT_HOST = "ipwho.is"

    /**
     * Asks a public address service (see EXIT_HOST) through the proxy where it comes out. The service sees the proxy's address,
     * never the phone's. Blocks up to about 30 seconds: call it off the main thread. Returns the Exit, or why not.
     */
    fun exitInfo(spec: ProxySpec): Pair<Exit?, String> {
        proxyProblem(spec)?.let { return null to it }
        if (spec.kind == ProxyKind.None) return null to "No proxy."
        var sock: java.net.Socket? = null
        return try {
            val tunnel = Upstream.open(spec, EXIT_HOST, 443, TEST_MS)
            sock = tunnel
            tunnel.soTimeout = TEST_MS
            val ssl = (SSLSocketFactory.getDefault() as SSLSocketFactory).createSocket(tunnel, EXIT_HOST, 443, true) as SSLSocket
            sock = ssl
            ssl.sslParameters = ssl.sslParameters.apply { endpointIdentificationAlgorithm = "HTTPS" }
            ssl.startHandshake()
            // HTTP/1.0 so the answer is not chunked.
            ssl.getOutputStream().apply { write("GET / HTTP/1.0\r\nHost: $EXIT_HOST\r\nAccept: application/json\r\nUser-Agent: wisp\r\n\r\n".toByteArray()); flush() }
            val body = ssl.getInputStream().upTo(16_384).toString(Charsets.UTF_8)
            parseExit(body)?.let { it to "" } ?: (null to "The address service gave no timezone for this proxy.")
        } catch (e: Exception) {
            null to explain(e, spec)
        } finally {
            runCatching { sock?.close() }
        }
    }

    const val NEEDS_LOGIN = "The proxy wants a login, or did not accept this one (407)."

    /** A fixed-wording reason for a failed connection to `spec`'s proxy; the password never appears in it. */
    fun explain(e: Exception, spec: ProxySpec): String {
        val text = when {
            e is UpstreamFailure -> e.message.orEmpty()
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
