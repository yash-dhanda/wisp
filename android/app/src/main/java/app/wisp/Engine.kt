package app.wisp

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.view.View
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.ValueCallback
import android.webkit.JsPromptResult
import android.webkit.JsResult
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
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
    fun onUrl(profile: String, url: String)
    fun onDied(profile: String, crashed: Boolean)
    fun onExternal(profile: String, uri: Uri)
    fun onFileChooser(profile: String, callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean
    fun onPermission(profile: String, request: PermissionRequest)
    fun onFullscreen(profile: String, view: View?, callback: WebChromeClient.CustomViewCallback?)
    fun onDownload(profile: String, url: String, userAgent: String, contentDisposition: String, mimeType: String)
}

/** One profile's page. `url` and `lite` are read by the request filter on WebView's own thread. */
class Page(val view: WebView) {
    @Volatile var url: String = ""
    @Volatile var lite: Boolean = false
}

object Engine {
    fun supported(): Boolean = runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) }.getOrDefault(false)

    private fun blockedReply() =
        WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

    /**
     * A WebView whose cookies, storage and cache belong to the androidx.webkit profile `engineId`
     * alone. `context` should be a MutableContextWrapper (see Hub), so the view outlives activities.
     */
    @SuppressLint("SetJavaScriptEnabled", "RequiresFeature")
    fun create(context: Context, profile: String, engineId: String, rules: Rules, lite: Boolean, events: PageEvents): Page {
        val view = WebView(context)
        WebViewCompat.setProfile(view, engineId) // before anything else uses the view
        val page = Page(view).also { it.lite = lite }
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
            override fun onPermissionRequest(request: PermissionRequest) = events.onPermission(profile, request)
            override fun onShowCustomView(v: View, cb: CustomViewCallback) = events.onFullscreen(profile, v, cb)
            override fun onHideCustomView() = events.onFullscreen(profile, null, null)
        }
        view.setDownloadListener { url, ua, cd, mime, _ -> guarded("download") { events.onDownload(profile, url, ua, cd, mime) } }
        return page
    }
}
