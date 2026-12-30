package app.wisp

import android.Manifest
import android.annotation.SuppressLint
import android.app.AlertDialog
import android.app.DownloadManager
import android.app.role.RoleManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Environment
import android.os.PersistableBundle
import android.os.PowerManager
import android.os.SystemClock
import android.print.PrintManager
import android.provider.Settings
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.WindowManager
import android.webkit.PermissionRequest
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebSettings
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.addCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import java.io.File
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.webkit.ProfileStore
import app.wisp.ui.AccountScreen
import app.wisp.ui.BrowserScreen
import app.wisp.ui.accountGate
import app.wisp.ui.ShareDialog
import app.wisp.ui.ShareManyDialog
import app.wisp.ui.SharedDialog
import app.wisp.ui.SwitcherScreen
import app.wisp.ui.WispTheme

class MainActivity : ComponentActivity(), HubHost {
    private val hub get() = (application as WispApp).hub
    private var switcher by mutableStateOf(false)
    private var fullscreen by mutableStateOf<Pair<View, WebChromeClient.CustomViewCallback?>?>(null)

    private var files: ValueCallback<Array<Uri>>? = null
    private val pickFiles = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { r ->
        files?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(r.resultCode, r.data))
        files = null
    }

    // Export and import: the system's file picker, so wisp needs no storage permission.
    private var exporting: String? = null
    private val saveFile = registerForActivityResult(ActivityResultContracts.CreateDocument("application/zip")) { uri ->
        val name = exporting; exporting = null
        if (uri != null && name != null) {
            val out = runCatching { contentResolver.openOutputStream(uri) }.getOrNull()
            if (out != null) hub.exportProfile(name, out) else Toast.makeText(this, "Could not write that file.", Toast.LENGTH_LONG).show()
        }
    }
    private val openFile = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val input = uri?.let { runCatching { contentResolver.openInputStream(it) }.getOrNull() }
        if (input != null) hub.importProfile(input) else if (uri != null) Toast.makeText(this, "Could not read that file.", Toast.LENGTH_LONG).show()
    }

    private var pending: PermissionRequest? = null
    private val askAndroid = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { _ -> grantWhatAndroidAllows() }
    private val askNotify = registerForActivityResult(ActivityResultContracts.RequestPermission()) {}
    private val askBrowser = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {}

    override fun onStart() { super.onStart(); hub.account.foreground(true); runCatching { hub.keeperUpdate() } } // retry a background start Android refused
    /** The phone turned light or dark: the clock and the battery in the bar need the other colour. The activity itself stays. */
    override fun onConfigurationChanged(newConfig: Configuration) { super.onConfigurationChanged(newConfig); enableEdgeToEdge() }

    /**
     * A phone's MENU key has nothing to open here. On Android 10 it opened an empty window that took every key after it.
     * The CALL key makes Android 12 stop the app: its own code for that key does what it no longer lets apps do.
     */
    override fun dispatchKeyEvent(event: KeyEvent): Boolean =
        event.keyCode == KeyEvent.KEYCODE_MENU || (event.keyCode == KeyEvent.KEYCODE_CALL && Build.VERSION.SDK_INT in 31..32) || super.dispatchKeyEvent(event)

    override fun onStop() { super.onStop(); hub.saveLogins(); hub.account.foreground(false) } // from here on Android may stop wisp at any time

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        hub.attachActivity(this)
        hub.host = this
        if (Build.VERSION.SDK_INT >= 33 && ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED) {
            askNotify.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        if (!hub.account.required || hub.account.state.active) hub.restore()
        if (savedInstanceState == null) handle(intent)
        onBackPressedDispatcher.addCallback(this) {
            val s = hub.state.value
            when {
                fullscreen != null -> showFullscreen(null, null)
                switcher -> if (s.active != null && hub.canGoBack()) switcher = false else moveTaskToBack(true)
                s.active != null && hub.back() -> {}
                s.active != null -> openSwitcher()
                else -> moveTaskToBack(true) // pages keep running; do not finish the activity
            }
        }
        setContent {
            WispTheme {
                val s by hub.state.collectAsState()
                val gated = hub.account.required && accountGate(s.account)
                LaunchedEffect(gated) { if (!gated) hub.restore() }
                Box(Modifier.fillMaxSize()) {
                    if (gated) AccountScreen(hub, s.account, s.all.size, onCopy = ::copySecret) else {
                    LaunchedEffect(s.live.size >= 2) { if (s.live.size >= 2) offerBatteryOnce() }
                    BrowserScreen(hub, s, onSwitcher = ::openSwitcher, onBattery = ::askBattery, onShare = { hub.currentUrl()?.let(::share) }, onElsewhere = { hub.currentUrl()?.let(::anotherProfile) }, onDownloads = ::downloads, onPrint = ::print, onDefault = ::becomeDefault, covered = switcher || s.active == null)
                    if (switcher || s.active == null) {
                        SwitcherScreen(
                            hub, s, onOpen = { hub.open(it); if (hub.state.value.active == it) switcher = false }, onClose = if (s.active != null) ({ switcher = false }) else null,
                            onExport = { exporting = it; saveFile.launch("wisp-$it.zip") }, onImport = { openFile.launch(arrayOf("application/zip", "application/octet-stream")) },
                        )
                    }
                    s.shareOut?.let { ShareDialog(hub, it, onCopy = ::copySecret, onSend = ::share) }
                    s.shareMany?.let { ShareManyDialog(hub, it, onCopy = ::copySecret) }
                    s.shareIn?.let { SharedDialog(hub, it) }
                    fullscreen?.let { (v, _) -> AndroidView({ v }, Modifier.fillMaxSize().background(Color.Black)) }
                    }
                }
            }
        }
    }

    private fun openSwitcher() { hub.snapshotActive(); switcher = true }

    override fun onNewIntent(intent: Intent) { super.onNewIntent(intent); handle(intent) }

    /** A web link from another app: the user picks the profile it opens in. */
    private fun handle(intent: Intent?) {
        val url = intent?.takeIf { it.action == Intent.ACTION_VIEW }?.dataString ?: return
        hub.setPending(url)
        if (hub.state.value.pending != null) openSwitcher()
    }

    private fun copy(text: String) {
        getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("link", if (text.startsWith("http")) stripTracking(text) else text))
        if (Build.VERSION.SDK_INT < 33) Toast.makeText(this, "Copied.", Toast.LENGTH_SHORT).show() // Android 13+ shows its own
    }

    /** A share link opens someone's accounts: Android 13 and later then hide it in the clipboard preview. */
    private fun copySecret(text: String) {
        val clip = ClipData.newPlainText("link", text)
        clip.description.extras = PersistableBundle().apply { putBoolean("android.content.extra.IS_SENSITIVE", true) }
        getSystemService(ClipboardManager::class.java).setPrimaryClip(clip)
        if (Build.VERSION.SDK_INT < 33) Toast.makeText(this, "Copied.", Toast.LENGTH_SHORT).show()
    }

    private fun anotherProfile(url: String) { hub.setPending(url); if (hub.state.value.pending != null) openSwitcher() }

    private fun downloads() {
        try { startActivity(Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)) } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, "Downloads are in the phone's Download folder.", Toast.LENGTH_LONG).show()
        }
    }

    /** Android's own print screen, which also saves as PDF. */
    private fun print() {
        val page = hub.state.value.active?.let { hub.pageOf(it) } ?: return
        val name = page.title.orEmpty().ifEmpty { "page" }.take(80)
        runCatching { getSystemService(PrintManager::class.java).print(name, page.createPrintDocumentAdapter(name), null) }
            .onFailure { Toast.makeText(this, "This phone cannot print.", Toast.LENGTH_LONG).show() }
    }

    /** Ask Android to open web links in wisp from now on. The user says yes there. */
    private fun becomeDefault() {
        val roles = if (Build.VERSION.SDK_INT >= 29) getSystemService(RoleManager::class.java) else null
        if (Build.VERSION.SDK_INT >= 29 && roles?.isRoleHeld(RoleManager.ROLE_BROWSER) == true) {
            Toast.makeText(this, "wisp is the default browser already.", Toast.LENGTH_SHORT).show()
            return
        }
        try {
            if (Build.VERSION.SDK_INT >= 29 && roles?.isRoleAvailable(RoleManager.ROLE_BROWSER) == true) askBrowser.launch(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER))
            else startActivity(Intent(Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS))
        } catch (_: ActivityNotFoundException) { Toast.makeText(this, "Choose wisp as the browser in Android's settings, under default apps.", Toast.LENGTH_LONG).show() }
    }

    private fun share(url: String) {
        runCatching { startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, stripTracking(url)), null)) }
    }

    override fun linkMenu(profile: String, link: String?, image: String?) {
        val items = buildList<Pair<String, () -> Unit>> {
            if (link != null) {
                add("Open in another profile" to { anotherProfile(link) })
                add("Copy link" to { copy(link) })
                add("Share link" to { share(link) })
            }
            if (image != null) {
                // Through the hub, never straight to download(): a profile with a proxy must not fetch the picture from the phone's own address.
                add("Save image" to { hub.onDownload(profile, image, hub.pageOf(profile)?.settings?.userAgentString ?: WebSettings.getDefaultUserAgent(this@MainActivity), "", "") })
                add("Copy image address" to { copy(image) })
            }
        }
        AlertDialog.Builder(this)
            .setTitle((link ?: image).orEmpty().take(120))
            .setItems(items.map { it.first }.toTypedArray()) { _, i -> items[i].second() }
            .show()
    }

    /** The first time two profiles are awake, offer once to lift Android's battery limits. */
    private fun offerBatteryOnce() {
        if (hub.profiles.setting("battery_offered") != null) return
        if (getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(packageName)) return
        AlertDialog.Builder(this)
            .setTitle("Keep pages running with the screen off?")
            .setMessage("Android may pause wisp's pages to save battery. Allow wisp to run without battery limits?")
            .setPositiveButton("Allow") { _, _ -> askBattery() }
            .setNegativeButton("Not now", null)
            .show()
        hub.profiles.setSetting("battery_offered", 1) // only once the question is on screen
    }

    override fun onDestroy() {
        showFullscreen(null, null)
        hub.unmount()
        if (hub.host === this) hub.host = null
        hub.detachActivity()
        super.onDestroy()
    }

    // ---- HubHost ----

    override fun chooseFiles(callback: ValueCallback<Array<Uri>>, params: WebChromeClient.FileChooserParams): Boolean {
        files?.onReceiveValue(null)
        files = callback
        return try { pickFiles.launch(params.createIntent()); true } catch (_: ActivityNotFoundException) { files = null; false }
    }

    /** The questions of pages that are on screen now: whose, since when, and the window. */
    private val questions = ArrayList<Triple<String, Long, AlertDialog>>()
    private fun AlertDialog.Builder.ask(profile: String, closed: () -> Unit) {
        val d = create()
        questions.add(Triple(profile, SystemClock.uptimeMillis(), d))
        d.setOnDismissListener { questions.removeAll { it.third === d }; closed() }
        d.show()
    }
    override fun closeQuestions(profile: String, until: Long) { for ((p, at, d) in questions.toList()) if (p == profile && at <= until) runCatching { d.dismiss() } }

    override fun askPermission(profile: String, request: PermissionRequest) {
        var answered = false
        val wants = request.resources.mapNotNull { label(it) }.distinct()
        if (wants.isEmpty()) return request.deny()
        AlertDialog.Builder(this)
            .setTitle("${request.origin.host} wants your ${wants.joinToString(" and ")}")
            .setMessage("Only in the profile $profile, while this page is open.")
            .setPositiveButton("Allow") { _, _ ->
                answered = true
                pending?.deny()
                pending = request
                val android = request.resources.mapNotNull { androidPermission(it) }.toTypedArray()
                if (android.isEmpty()) grantWhatAndroidAllows() else askAndroid.launch(android)
            }
            .setNegativeButton("Block", null)
            .ask(profile) { if (!answered) runCatching { request.deny() } } // Block, back, a tap beside it, or its page is gone
    }

    override fun askLogin(profile: String, host: String, safe: Boolean, done: (Pair<String, String>?) -> Unit) {
        val user = EditText(this).apply { hint = "Name"; inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS }
        val pass = EditText(this).apply { hint = "Password"; inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD }
        val side = (22 * resources.displayMetrics.density).toInt()
        val box = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL; setPadding(side, side / 3, side, 0); addView(user); addView(pass) }
        var answered = false
        fun answer(got: Pair<String, String>?) { if (!answered) { answered = true; runCatching { done(got) } } }
        AlertDialog.Builder(this)
            .setTitle("Sign in to $host")
            .setMessage(if (safe) "This site asks for a name and password." else "This site asks for a name and password. The connection is not secure: others on the network can read them.")
            .setView(box)
            .setPositiveButton("Sign in") { _, _ -> answer(user.text.toString() to pass.text.toString()) }
            .setNegativeButton("Cancel", null)
            .ask(profile) { answer(null) } // Cancel, back, a tap beside it, or its page is gone
    }

    private fun label(resource: String) = when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> "camera"
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> "microphone"
        PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID -> "protected video playback"
        else -> null
    }

    private fun androidPermission(resource: String) = when (resource) {
        PermissionRequest.RESOURCE_VIDEO_CAPTURE -> Manifest.permission.CAMERA
        PermissionRequest.RESOURCE_AUDIO_CAPTURE -> Manifest.permission.RECORD_AUDIO
        else -> null
    }

    private fun grantWhatAndroidAllows() {
        val request = pending ?: return
        pending = null
        val ok = request.resources.filter { r ->
            label(r) != null && androidPermission(r)?.let { ContextCompat.checkSelfPermission(this, it) == PackageManager.PERMISSION_GRANTED } ?: true
        }
        if (ok.isEmpty()) request.deny() else request.grant(ok.toTypedArray())
    }

    override fun showFullscreen(view: View?, callback: WebChromeClient.CustomViewCallback?) {
        if (view == null) { fullscreen?.second?.onCustomViewHidden(); fullscreen = null } else fullscreen = view to callback
        // Full-screen video: no system bars, screen stays on, and it turns with the phone even when rotation is locked.
        runCatching {
            val bars = WindowCompat.getInsetsController(window, window.decorView)
            if (view == null) {
                bars.show(WindowInsetsCompat.Type.systemBars())
                window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            } else {
                bars.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
                bars.hide(WindowInsetsCompat.Type.systemBars())
                window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
                requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR
            }
        }
    }

    @SuppressLint("RequiresFeature")
    override fun download(profile: String, engineId: String, url: String, userAgent: String, contentDisposition: String, mimeType: String) {
        if (!url.startsWith("http")) {
            Toast.makeText(this, "This kind of download is not supported yet.", Toast.LENGTH_LONG).show()
            return
        }
        val name = URLUtil.guessFileName(url, contentDisposition, mimeType)
        val cookies = runCatching { ProfileStore.getInstance().getProfile(engineId)?.cookieManager?.getCookie(url) }.getOrNull()
        try {
            val request = DownloadManager.Request(Uri.parse(url))
                .addRequestHeader("User-Agent", userAgent)
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
            // Android 8-9 would need the storage permission for the public folder; the app's own folder needs none.
            if (Build.VERSION.SDK_INT <= 28) request.setDestinationInExternalFilesDir(this, Environment.DIRECTORY_DOWNLOADS, name)
            else request.setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
            if (cookies != null) request.addRequestHeader("Cookie", cookies)
            if (mimeType.isNotEmpty()) request.setMimeType(mimeType)
            getSystemService(DownloadManager::class.java).enqueue(request)
            val where = if (Build.VERSION.SDK_INT <= 28) "Saved $name to Android/data/app.wisp/files/Download" else "Downloading $name"
            Toast.makeText(this, where, Toast.LENGTH_LONG).show()
        } catch (_: Exception) {
            Toast.makeText(this, "Could not download $name.", Toast.LENGTH_LONG).show()
        }
    }

    override fun canInstallApps(): Boolean = packageManager.canRequestPackageInstalls()

    override fun askInstallPermission() {
        try { startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))) }
        catch (_: ActivityNotFoundException) { Toast.makeText(this, "Open Android settings and allow wisp to install apps.", Toast.LENGTH_LONG).show() }
    }

    override fun installApk(file: File) {
        try {
            val uri = FileProvider.getUriForFile(this, "$packageName.files", file)
            startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive").addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
        } catch (e: Exception) { Toast.makeText(this, "Could not open the installer: ${e.message}", Toast.LENGTH_LONG).show() }
    }

    override fun openExternal(uri: Uri, from: String?) {
        if (from != null) {
            AlertDialog.Builder(this)
                .setTitle("Open another app?")
                .setMessage("This link leaves wisp. The other app uses the phone's own connection, not $from's proxy, and sees the whole link.")
                .setPositiveButton("Open") { _, _ -> openExternal(uri, null) }
                .setNegativeButton("Cancel", null)
                .show()
            return
        }
        try { startActivity(Intent(Intent.ACTION_VIEW, uri)) } catch (_: ActivityNotFoundException) {
            Toast.makeText(this, "No app can open this link.", Toast.LENGTH_SHORT).show()
        }
    }

    /** Ask Android to let wisp run without battery limits, so pages keep running with the screen off. */
    @SuppressLint("BatteryLife")
    private fun askBattery() {
        val pm = getSystemService(PowerManager::class.java)
        if (pm.isIgnoringBatteryOptimizations(packageName)) {
            Toast.makeText(this, "wisp already runs without battery limits.", Toast.LENGTH_SHORT).show()
            return
        }
        try { startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:$packageName"))) }
        catch (_: ActivityNotFoundException) {
            try { startActivity(Intent(Settings.ACTION_IGNORE_BATTERY_OPTIMIZATION_SETTINGS)) }
            catch (_: ActivityNotFoundException) { Toast.makeText(this, "Open Android settings and allow wisp to run without battery limits.", Toast.LENGTH_LONG).show() }
        }
    }
}
