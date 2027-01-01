package app.wisp

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.http.SslError
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.View
import android.webkit.HttpAuthHandler
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ServiceWorkerClient
import android.webkit.SslErrorHandler
import android.webkit.ValueCallback
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.ConsoleMessage
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ScriptHandler
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.io.ByteArrayInputStream
import java.util.concurrent.atomic.AtomicInteger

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
    /** The page leads to a shared profile (see SharedProfile): wisp asks about it instead of loading it. */
    fun onShareLink(profile: String, url: String)
    fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun onPermission(profile: String, request: PermissionRequest)
    /** The page that asked is gone: nobody waits for the answer any more. */
    fun onPermissionGone(profile: String)
    fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
    /**
     * wisp's forwarder login (profile id and per-run token) for a request WebView says `host` wants a login from, or null
     * (cancel it). `pageHost` is the host of the page: a login is never given to a request that could be that page's own site.
     */
    fun proxyLogin(profile: String, host: String?, pageHost: String?): Pair<String, String>?
    /** The site at `host` asks for a name and password (HTTP 401). The answer goes to `handler`. */
    fun onSiteLogin(profile: String, handler: HttpAuthHandler, host: String?)
    /** The page's own address failed with a network error (description like net::ERR_TUNNEL_CONNECTION_FAILED). */
    fun onLoadError(profile: String, description: String)
    /** A page whose address ends in .user.js finished loading; `text` is what it shows, or null when the page lets nothing read it. The Hub offers to install it. */
    fun onScriptText(profile: String, url: String, text: String?)
    /** A line the page (or a frame of it) wrote to its console. `kind` as in [ConsoleLine]. */
    fun onConsole(profile: String, kind: String, text: String)
}

/** One profile's page. `url` and `lite` are read by the request filter on WebView's own thread. */
class Page(val view: WebView) {
    /** The page on screen, as the address bar names it: set when a page is there, not when one is asked for. */
    @Volatile var url: String = ""
    /** The address the top page was last asked for. A request that never becomes a page (a 204) changes only this. */
    @Volatile var asked = ""
    @Volatile var lite: Boolean = false
    /** Sites the user lets show their ads in this profile, and how many requests of the page on screen were stopped. */
    @Volatile var adsOn: Set<String> = emptySet()
    val stopped = AtomicInteger()
    fun blocks(rules: Rules, url: String, from: String): Boolean =
        rules.blocked(url, from) && (adsOn.isEmpty() || hostOf(from)?.let { site(it) in adsOn } != true)
    /** The userscripts' saved values and the sources that run at document start (see Engine.installScripts). */
    var bridge: ScriptBridge? = null
    var bridgeName: String? = null
    /** What wisp shows the scripts' menu commands to. */
    var menuKey = ""
    /** Where the script button's timer is kept in the page: named at random. */
    val buttonKey = "w" + java.util.UUID.randomUUID().toString().replace("-", "").take(14)
    val console = ConsoleLog()
    val scriptHandles = mutableListOf<ScriptHandler>()
    // Pull to refresh must stay out of a pinch and out of a zoomed-in page. Main thread only.
    var pinching = false
    var zoomed = false
    var scale = 0f
    var baseScale = 0f
    var lastTouch = 0L
    /** The finger went down on a scroller inside the page that is scrolled down (many sites scroll a pane, not the page). */
    @Volatile var innerScrolled = false
    /** When the last drag that scrolled the page up (finger moving down) ended, and where the current finger went down. */
    @Volatile var lastUpDrag = 0L
    var downY = 0f
    /** The page is not at its top, or the user is zooming, or the drag is in an inner scroller: a downward drag belongs to the page, not to pull to refresh. */
    fun blocksPull(): Boolean = pinching || zoomed || innerScrolled || view.canScrollVertically(-1) ||
        SystemClock.uptimeMillis() - lastUpDrag < UP_DRAG_QUIET_MS
}

/** A drag that scrolls up is probably the user getting to the top of the page: the next drag within this time is more scrolling, not a refresh. */
const val UP_DRAG_QUIET_MS = 2000L

/** 1 when the element at (x, y), in CSS pixels, sits in a scroller (not the page itself) that is scrolled down. Checked when a finger goes down. */
internal fun innerScrollProbe(x: Float, y: Float): String =
    "(function(x,y){try{var r=document.scrollingElement,e=document.elementFromPoint(x,y);while(e&&e!==document.documentElement&&e!==document.body&&e!==r){" +
    "if(e.scrollTop>0){var o=getComputedStyle(e).overflowY;if(o==='auto'||o==='scroll'||o==='overlay')return 1}" +
    "e=e.parentElement||(e.getRootNode&&e.getRootNode().host)}}catch(_){}return 0})($x,$y)"

object Engine {
    /** [fetchText]'s answer for a page in which nothing can run. */
    const val UNREADABLE = "the page could not be read"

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

    /** Reads a text page (a .user.js or an @require file) as text. "OK" and the text, or "ERR:" and why. */
    private const val READER_JS = "(function(){try{var c=document.contentType||'';if(/html/i.test(c))return 'ERR:the address is a web page, not a script';" +
        "var p=document.querySelector('pre');var t=p?p.textContent:(document.body?document.body.textContent:'');" +
        "if(t.length>4200000)return 'ERR:it is over the size limit';return 'OK'+t;}catch(e){return 'ERR:'+e;}})()"

    /** What evaluateJavascript returned (JSON text) as the page text, or null for an error. */
    private fun unwrapReader(raw: String?): String? {
        if (raw == null || raw == "null") return null
        val v = runCatching { org.json.JSONTokener(raw).nextValue() as? String }.getOrNull() ?: return null
        return if (v.startsWith("OK")) v.substring(2) else null
    }

    /**
     * (Re)install the userscripts of `profile` in the page: each script is its own document-start source, with a JavaScript
     * interface (named at random, only while the profile has scripts) for its saved values. Applies from the next page that loads.
     */
    @SuppressLint("RequiresFeature", "JavascriptInterface")
    fun installScripts(page: Page, profile: String, store: ScriptStore, valuesDir: java.io.File) {
        guarded("userscripts") {
            for (h in page.scriptHandles) runCatching { h.remove() }
            page.scriptHandles.clear()
            page.bridgeName?.let { runCatching { page.view.removeJavascriptInterface(it) } }
            page.bridgeName = null; page.bridge?.flush(); page.bridge = null
            val list = store.activeFor(profile)
            if (list.isNotEmpty() && WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
                val name = "w" + java.util.UUID.randomUUID().toString().replace("-", "").take(14)
                val bridge = ScriptBridge(store, profile, valuesDir) { u -> Handler(Looper.getMainLooper()).post { guarded("GM_openInTab") { page.view.loadUrl(u) } } }
                page.view.addJavascriptInterface(bridge, name)
                page.bridge = bridge; page.bridgeName = name
                page.menuKey = java.util.UUID.randomUUID().toString().replace("-", "")
                for (s in list) page.scriptHandles.add(
                    WebViewCompat.addDocumentStartJavaScript(page.view, UserscriptJs.script(s, store.tokenFor(s.id), name, page.menuKey), setOf("*")),
                )
            }
        }
    }

    /**
     * Load `url` in a hidden page of the profile `engineId` and hand back the text it shows, or why not. It goes through the
     * profile's own WebView, so it takes the profile's network path (its proxy, the wisp helper) and never the app's own connection.
     * Main thread only. The caller makes sure the profile may load pages at all (see Hub.requireNetwork).
     */
    @SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
    fun fetchText(context: Context, engineId: String, look: Look, url: String, done: (text: String?, error: String?) -> Unit) {
        if (!url.startsWith("https://") && !url.startsWith("http://")) return done(null, "not a web address")
        val handler = Handler(Looper.getMainLooper())
        val view = WebView(context)
        try { WebViewCompat.setProfile(view, engineId) } catch (e: Throwable) { view.destroy(); return done(null, "the profile could not be opened") }
        var finished = false
        fun end(text: String?, error: String?) {
            if (finished) return
            finished = true
            handler.removeCallbacksAndMessages(null)
            guarded("fetchText") { view.stopLoading(); view.destroy() }
            done(text, error)
        }
        // Whatever answers there is only read. It gets no WebRTC, which would go round the profile's proxy.
        guarded("reader script") { if (WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) WebViewCompat.addDocumentStartJavaScript(view, Frames.script(Persona.script(Look(), ByteArray(16), true), strict = true), setOf("*")) }
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = false
            blockNetworkImage = true
            val phoneUa = userAgentString
            UserAgents.build(look.ua, phoneUa)?.let { userAgentString = it; hints(this, look.ua, UserAgents.chromeMajor(phoneUa)) }
            if (WebViewFeature.isFeatureSupported(WebViewFeature.REQUESTED_WITH_HEADER_ALLOW_LIST)) {
                runCatching { WebSettingsCompat.setRequestedWithHeaderOriginAllowList(this, emptySet()) }
            }
        }
        view.webViewClient = object : WebViewClient() {
            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
                val scheme = request.url.scheme
                if (scheme == "http" || scheme == "https") return false
                end(null, "it redirected to something that is not a web address"); return true
            }
            override fun onPageFinished(v: WebView, u: String) {
                if (finished) return
                v.evaluateJavascript(READER_JS) { r ->
                    val raw = if (r == null || r == "null") null else runCatching { org.json.JSONTokener(r).nextValue() as? String }.getOrNull()
                    when {
                        raw == null -> end(null, UNREADABLE)
                        raw.startsWith("OK") -> end(raw.substring(2), null)
                        else -> end(null, raw.removePrefix("ERR:"))
                    }
                }
            }
            override fun onReceivedError(v: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (request.isForMainFrame) end(null, error.description?.toString().orEmpty().ifEmpty { "the page did not load" })
            }
            override fun onReceivedHttpError(v: WebView, request: WebResourceRequest, response: WebResourceResponse) {
                if (request.isForMainFrame && response.statusCode >= 400) end(null, "the server answered ${response.statusCode}")
            }
            override fun onReceivedSslError(v: WebView, handler: SslErrorHandler, error: SslError) { handler.cancel(); end(null, "its security certificate is not trusted") }
            override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean { end(null, "the page engine stopped"); return true }
        }
        view.setDownloadListener { _, _, _, _, _ -> end(null, "the server sent it as a download") }
        handler.postDelayed({ end(null, "it took longer than 30 seconds") }, 30_000)
        view.loadUrl(url)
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
        // A site's background worker makes its own requests, which the page's filter never sees: the same rules for those.
        guarded("service worker rules") {
            WebViewCompat.getProfile(view).serviceWorkerController.setServiceWorkerClient(object : ServiceWorkerClient() {
                override fun shouldInterceptRequest(request: WebResourceRequest): WebResourceResponse? =
                    if (page.blocks(rules, request.url.toString(), request.requestHeaders["Referer"].orEmpty())) blockedReply() else null
            })
        }
        // This profile's own device look (see Fingerprint). At document start in every frame where WebView can do it;
        // otherwise it runs when a page starts loading (top page only, and after the page's first scripts may have begun).
        val fpScript = Frames.script(
            Fingerprint.script(fpSeed, desktop = Persona.isDesktop(look.ua)) + Persona.script(look, fpSeed, proxied), strict = Persona.noRtc(look, proxied),
        )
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
                if (request.isForMainFrame) {
                    page.asked = request.url.toString(); page.stopped.set(0)
                    if (page.url.isEmpty()) page.url = page.asked // nothing is on screen yet that the name could be wrong about
                    return null
                }
                val url = request.url.toString()
                if (page.blocks(rules, url, page.asked)) { page.stopped.incrementAndGet(); return blockedReply() }
                if (page.lite && liteBlocks(kindOf(url, request.requestHeaders["Accept"]), url, page.asked)) return blockedReply()
                return null
            }

            override fun onPageStarted(v: WebView, url: String, favicon: Bitmap?) {
                page.url = url; page.asked = url
                page.zoomed = false; page.baseScale = 0f
                if (!atStart) guarded("fingerprint") { v.evaluateJavascript(fpScript, null) }
                guarded("onPageStarted") { events.onUrl(profile, url); events.onLoading(profile, true) }
            }

            override fun onPageFinished(v: WebView, asked: String) {
                // Also called, with its address, for a request that never became a page: the view knows which page is there.
                val url = v.url ?: return
                page.url = url
                guarded("onPageFinished") { events.onUrl(profile, url); events.onLoading(profile, false) }
                // A .user.js page: read what it shows (through this profile's own page) so the Hub can offer to install it.
                if (isUserscriptUrl(url)) guarded("userscript page") {
                    // A sandboxed page (as GitHub sends its raw files) answers "null": nothing runs in it.
                    v.evaluateJavascript(READER_JS) { r -> guarded("userscript text") {
                        if (r == null || r == "null") events.onScriptText(profile, url, null) else unwrapReader(r)?.let { events.onScriptText(profile, url, it) }
                    } }
                }
            }

            override fun onScaleChanged(v: WebView, oldScale: Float, newScale: Float) {
                page.scale = newScale
                // A pinch, or a double tap shortly after a touch. Layout changes with no touch do not count as the user zooming.
                if (page.pinching || SystemClock.uptimeMillis() - page.lastTouch < 800) {
                    if (page.baseScale == 0f) page.baseScale = oldScale
                    page.zoomed = Math.abs(newScale - page.baseScale) > page.baseScale * 0.05f
                }
            }

            override fun doUpdateVisitedHistory(v: WebView, url: String, isReload: Boolean) {
                page.url = url; page.asked = url
                guarded("doUpdateVisitedHistory") { events.onUrl(profile, url) }
            }

            override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
                val scheme = request.url.scheme ?: return false
                if (request.isForMainFrame && SharedProfile.parseLink(request.url.toString()) != null) { guarded("onShareLink") { events.onShareLink(profile, request.url.toString()) }; return true }
                if (scheme in setOf("http", "https", "about", "data", "blob", "javascript", "file")) return false
                // tel:, mailto:, intent:, app links: only from a tap in the top page, never from a script or frame
                if (request.isForMainFrame && request.hasGesture()) guarded("onExternal") { events.onExternal(profile, request.url) }
                return true
            }

            // Never load past a bad certificate. Say so when it is the page itself, not a part of it.
            override fun onReceivedSslError(v: WebView, handler: SslErrorHandler, error: SslError) {
                handler.cancel()
                val host = hostOf(error.url.orEmpty()) ?: return
                if (host == hostOf(page.asked)) guarded("onBadCertificate") { events.onBadCertificate(profile, host) }
            }

            // A proxy that wants a login (407) lands here with the proxy as `host`. wisp answers that one itself; a site's goes to the user.
            override fun onReceivedHttpAuthRequest(v: WebView, handler: HttpAuthHandler, host: String?, realm: String?) {
                val login = runCatching { events.proxyLogin(profile, host, hostOf(page.asked)) }.getOrNull()
                if (login != null) handler.proceed(login.first, login.second)
                else runCatching { events.onSiteLogin(profile, handler, host) }.onFailure { handler.cancel() }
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
            // Kept for wisp's console, and not passed on to the phone's log.
            override fun onConsoleMessage(m: ConsoleMessage): Boolean {
                val kind = when (m.messageLevel()) { ConsoleMessage.MessageLevel.ERROR -> "error"; ConsoleMessage.MessageLevel.WARNING -> "warn"; else -> "log" }
                val at = m.sourceId().orEmpty().let { if (it.isEmpty()) "" else "  (${it.substringBefore('?').substringAfterLast('/').ifEmpty { it }.take(80)}:${m.lineNumber()})" }
                guarded("onConsole") { events.onConsole(profile, kind, m.message().orEmpty() + at) }
                return true
            }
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
            override fun onPermissionRequestCanceled(request: PermissionRequest) = events.onPermissionGone(profile)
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
        view.setOnTouchListener { _, e ->
            page.lastTouch = SystemClock.uptimeMillis()
            when (e.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    page.downY = e.y
                    page.innerScrolled = false
                    val k = if (page.scale > 0f) page.scale else view.resources.displayMetrics.density // device pixels per CSS pixel
                    view.evaluateJavascript(innerScrollProbe(e.x / k, e.y / k)) { v -> page.innerScrolled = v == "1" }
                }
                MotionEvent.ACTION_POINTER_DOWN -> { if (page.baseScale == 0f) page.baseScale = page.scale; page.pinching = true }
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
                    page.pinching = false
                    if (e.y - page.downY > 48 * view.resources.displayMetrics.density) page.lastUpDrag = SystemClock.uptimeMillis()
                }
            }
            false
        }
        view.setDownloadListener { url, ua, cd, mime, _ -> guarded("download") { events.onDownload(profile, url, ua, cd, mime) } }
        return page
    }
}
