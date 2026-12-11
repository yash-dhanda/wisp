package app.wisp

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.http.SslError
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.webkit.HttpAuthHandler
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream

/** Runs a WebView callback's work so a failure is logged instead of crashing the app. */
internal inline fun guarded(what: String, block: () -> Unit) {
    runCatching(block).onFailure { android.util.Log.w("wisp", what, it) }
}

/** What a profile's page tells the Hub. All on the main thread. */
interface PageEvents {
    fun isActive(profile: String): Boolean
    fun onLoading(profile: String, loading: Boolean)
    fun onProgress(profile: String, percent: Int)
    fun onUrl(profile: String, url: String)
    fun onTitle(profile: String, title: String)
    /** A long press on a link (`link`), an image (`image`), or an image that is a link (both). */
    fun onLongPress(profile: String, link: String?, image: String?)
    /** The page's own address was refused because its certificate is not trusted. */
    fun onBadCertificate(profile: String, host: String)
    fun onDied(profile: String, crashed: Boolean)
    fun onExternal(profile: String, uri: Uri)
    fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun onPermission(profile: String, request: PermissionRequest)
    fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
    /**
     * wisp's forwarder login (profile id and per-run token) for a request WebView says `host` wants a login from, or null
     * (cancel it). `pageHost` is the host of the page: a login is never given to a request that could be that page's own site.
     */
    fun proxyLogin(profile: String, host: String?, pageHost: String?): Pair<String, String>?
    /** The page's own address failed with a network error (description like net::ERR_TUNNEL_CONNECTION_FAILED). */
    fun onLoadError(profile: String, description: String)
}

/** One profile's page. `url` and `lite` are read by the request filter on WebView's own thread. */
class Page(val view: WebView) {
    @Volatile var url: String = ""
    @Volatile var lite: Boolean = false
}

object Engine {
    fun supported(): Boolean = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) }.getOrDefault(false)

    /** The Sec-CH-UA headers and navigator.userAgentData must say what the user-agent string says, or the page sees both. */
    @SuppressLint("RequiresFeature")
    private fun hints(settings: WebSettings, ua: String, major: String) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)) return
        runCatching {
            val full = "$major.0.0.0"
            fun brand(b: String) = UserAgentMetadata.BrandVersion.Builder().setBrand(b).setMajorVersion(major).setFullVersion(full).build()
            val b = UserAgentMetadata.Builder()
                .setBrandVersionList(listOf(brand("Chromium"), brand("Google Chrome")))
                .setFullVersion(full)
            val meta = when (ua) {
                "windows" -> b.setPlatform("Windows").setPlatformVersion("10.0.0").setArchitecture("x86").setBitness(64).setModel("").setMobile(false).setWow64(false)
                "linux" -> b.setPlatform("Linux").setPlatformVersion("6.5.0").setArchitecture("x86").setBitness(64).setModel("").setMobile(false).setWow64(false)
                // The phone as Chrome would report it, instead of "Android WebView".
                else -> b.setPlatform("Android").setPlatformVersion(android.os.Build.VERSION.RELEASE + ".0.0").setArchitecture("").setBitness(0).setModel(android.os.Build.MODEL).setMobile(true).setWow64(false)
            }
            WebSettingsCompat.setUserAgentMetadata(settings, meta.build())
        }.onFailure { android.util.Log.w("wisp", "user-agent hints", it) }
    }

    private fun blockedReply() =
        WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

    /**
     * A WebView whose cookies, storage and cache belong to the androidx.webkit profile `engineId`
     * alone. `context` should be a MutableContextWrapper (see Hub), so the view outlives activities.
     */
    @SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
    fun create(context: Context, profile: String, engineId: String, fpSeed: ByteArray, rules: Rules, lite: Boolean, look: Look, proxied: Boolean, events: PageEvents): Page {
        val view = WebView(context)
        // Before anything else uses the view. If the profile cannot be set, the view must not live on.
        try { WebViewCompat.setProfile(view, engineId) } catch (e: Throwable) { view.destroy(); throw e }
        val page = Page(view).also { it.lite = lite }
        // This profile's own device look (see Fingerprint). At document start in every frame where WebView can do it;
        // otherwise it runs when a page starts loading (top page only, and after the page's first scripts may have begun).
        val fpScript = Fingerprint.script(fpSeed, desktop = Persona.isDesktop(look.ua)) +
            Persona.script(look, fpSeed, proxied)
        val atStart = runCatching {
            WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) &&
                WebViewCompat.addDocumentStartJavaScript(view, fpScript, setOf("*")).let { true }
        }.getOrDefault(false)
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            mediaPlaybackRequiresUserGesture = true
            setSupportMultipleWindows(false) // window.open and target=_blank load in this page, as on desktop
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = true
            displayZoomControls = false
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            textZoom = look.zoom
            val phoneUa = userAgentString
            UserAgents.build(look.ua, phoneUa)?.let { userAgentString = it; hints(this, look.ua, UserAgents.chromeMajor(phoneUa)) }
            // WebView adds X-Requested-With: <this app's id> to every request, which tells each site which app this is.
            if (WebViewFeature.isFeatureSupported(WebViewFeature.REQUESTED_WITH_HEADER_ALLOW_LIST)) {
                runCatching { WebSettingsCompat.setRequestedWithHeaderOriginAllowList(this, emptySet()) }
            }
        }
        // Keep the renderer's priority up when the page is not on screen, so it keeps running.
        view.setRendererPriorityPolicy(WebView.RENDERER_PRIORITY_IMPORTANT, false)
        view.webViewClient = object : WebViewClient() {
            override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse? {
                if (request.isForMainFrame) { page.url = request.url.toString(); return null }
                val url = request.url.toString()
                if (rules.blocked(url)) return blockedReply()
                if (page.lite && liteBlocks(kindOf(url, request.requestHeaders["Accept"]), url, page.url)) return blockedReply()
                return null
            }

            override fun onPageStarted(v: WebView, url: String, favicon: Bitmap?) {
                page.url = url
                if (!atStart) guarded("fingerprint") { v.evaluateJavascript(fpScript, null) }
                guarded("onPageStarted") { events.onUrl(profile, url); events.onLoading(profile, true) }
            }

            override fun onPageFinished(v: WebView, url: String) {
                page.url = url
                guarded("onPageFinished") { events.onUrl(profile, url); events.onLoading(profile, false) }
            }

            override fun doUpdateVisitedHistory(v: WebView, url: String, isReload: Boolean) {
                page.url = url
                guarded("doUpdateVisitedHistory") { events.onUrl(profile, url) }
            }

            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
                val scheme = request.url.scheme ?: return false
                if (scheme in setOf("http", "https", "about", "data", "blob", "javascript", "file")) return false
                // tel:, mailto:, intent:, app links: only from a tap in the top page, never from a script or frame
                if (request.isForMainFrame && request.hasGesture()) guarded("onExternal") { events.onExternal(profile, request.url) }
                return true
            }

            // Never load past a bad certificate. Say so when it is the page itself, not a part of it.
            override fun onReceivedSslError(v: WebView, handler: SslErrorHandler, error: SslError) {
                handler.cancel()
                val host = hostOf(error.url.orEmpty()) ?: return
                if (host == hostOf(page.url)) guarded("onBadCertificate") { events.onBadCertificate(profile, host) }
            }

            // A proxy that wants a login (407) lands here with the proxy as `host`. Only that is answered, never a site's;
            // anything else is cancelled, which is WebView's default.
            override fun onReceivedHttpAuthRequest(v: WebView, handler: HttpAuthHandler, host: String?, realm: String?) {
                val login = runCatching { events.proxyLogin(profile, host, hostOf(page.url)) }.getOrNull()
                if (login == null) handler.cancel() else handler.proceed(login.first, login.second)
            }

            override fun onReceivedError(v: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) guarded("onLoadError") { events.onLoadError(profile, error.description?.toString().orEmpty()) }
            }

            // The page's engine died (crash or Android freeing memory): never let it take the app down.
            override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
                guarded("onRenderProcessGone") { events.onDied(profile, detail.didCrash()) }
                return true
            }
        }
        view.webChromeClient = object : WebChromeClient() {
            override fun onShowFileChooser(v: WebView, cb: ValueCallback<Array<Uri>>, params: FileChooserParams) =
                events.onFileChooser(profile, cb, params)

            // A background profile must not pop a dialog over the one in front.
            private fun hidden(r: JsResult): Boolean { if (events.isActive(profile)) return false; r.cancel(); return true }
            override fun onJsAlert(v: WebView, u: String?, m: String?, r: JsResult) = hidden(r)
            override fun onJsConfirm(v: WebView, u: String?, m: String?, r: JsResult) = hidden(r)
            override fun onJsPrompt(v: WebView, u: String?, m: String?, d: String?, r: JsPromptResult) = hidden(r)
            override fun onJsBeforeUnload(v: WebView, u: String?, m: String?, r: JsResult) = hidden(r)
            override fun onProgressChanged(v: WebView, percent: Int) = guarded("onProgress") { events.onProgress(profile, percent) }
            override fun onReceivedTitle(v: WebView, title: String?) = guarded("onTitle") { events.onTitle(profile, title.orEmpty()) }
            override fun onPermissionRequest(request: PermissionRequest) = events.onPermission(profile, request)
            override fun onShowCustomView(v: View, cb: CustomViewCallback) = events.onFullscreen(profile, v, cb)
            override fun onHideCustomView() = events.onFullscreen(profile, null, null)
        }
        view.setOnLongClickListener {
            val hit = view.hitTestResult
            val extra = hit.extra ?: return@setOnLongClickListener false
            when (hit.type) {
                WebView.HitTestResult.SRC_ANCHOR_TYPE -> guarded("longPress") { events.onLongPress(profile, extra, null) }
                WebView.HitTestResult.IMAGE_TYPE -> guarded("longPress") { events.onLongPress(profile, null, extra) }
                // An image inside a link: `extra` is the image; the link comes back in a message.
                WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> view.requestFocusNodeHref(
                    Handler(Looper.getMainLooper()) { m -> guarded("longPress") { events.onLongPress(profile, m.data.getString("url"), extra) }; true }.obtainMessage(),
                )
                else -> return@setOnLongClickListener false
            }
            true
        }
        view.setDownloadListener { url, ua, cd, mime, _ -> guarded("download") { events.onDownload(profile, url, ua, cd, mime) } }
        return page
    }
}
