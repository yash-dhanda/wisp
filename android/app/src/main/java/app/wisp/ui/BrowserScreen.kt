package app.wisp.ui

import android.view.ViewGroup
import android.widget.FrameLayout
import androidx.compose.ui.platform.LocalContext
import androidx.swiperefreshlayout.widget.SwipeRefreshLayout
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextField
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import android.view.View
import androidx.compose.material.icons.filled.Star
import androidx.compose.ui.semantics.clearAndSetSemantics
import app.wisp.Bookmark
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.formatBytes
import app.wisp.hostOf
import kotlin.math.abs

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun BrowserScreen(hub: Hub, s: HubState, onSwitcher: () -> Unit, onBattery: () -> Unit, onShare: () -> Unit, onElsewhere: () -> Unit, onDownloads: () -> Unit, covered: Boolean) {
    var editing by remember(s.active) { mutableStateOf(false) } // a switch of profile closes the address box
    var typed by remember { mutableStateOf("") } // what the address box holds once the user changes it
    var finding by remember { mutableStateOf(false) }
    val active = s.active
    // Back closes the address box or the find bar before it goes back a page.
    BackHandler(editing || finding) { if (editing) editing = false else { finding = false; hub.findClear() } }
    val ctx = LocalContext.current
    val frame = remember { FrameLayout(ctx) } // the page goes in here; the pull-to-refresh layout wraps it
    val pullSeen = remember { booleanArrayOf(false) } // the reload a pull started has been seen loading
    s.offer?.let { OfferDialog(hub, it, s.scriptBusy) }
    // Under the profile grid the page and the bar are not on screen: a screen reader must not read them.
    Column(Modifier.fillMaxSize().statusBarsPadding().navigationBarsPadding().imePadding().then(if (covered) Modifier.clearAndSetSemantics {} else Modifier)) {
        UpdateBar(hub, s)
        if (finding) FindBar(hub) { finding = false; hub.findClear() }
        Box(Modifier.weight(1f).fillMaxWidth()) {
            AndroidView(factory = { c ->
                SwipeRefreshLayout(c).apply {
                    (frame.parent as? ViewGroup)?.removeView(frame)
                    addView(frame, ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
                    // Only at the top of the page, never in a pinch or zoom, never over a full-screen video: Hub.pullBlocked says so.
                    setOnChildScrollUpCallback { _, _ -> hub.pullBlocked() }
                    setDistanceToTriggerSync((110 * c.resources.displayMetrics.density).toInt()) // a deliberate long pull, not a scroll that overshoots
                    setOnRefreshListener {
                        pullSeen[0] = false
                        hub.pullRefresh()
                        postDelayed({ isRefreshing = false }, 20_000) // never a spinner that stays
                    }
                }
            }, update = { srl ->
                hub.mount(frame); s.active // read so this block re-runs when the active profile changes
                srl.isEnabled = s.pullRefresh && s.active != null
                // The spinner stops when the reload the pull started has finished (or failed: WebView finishes after an error too).
                if (srl.isRefreshing) {
                    if (active != null && active in s.loading) pullSeen[0] = true
                    else if (pullSeen[0]) { srl.isRefreshing = false; pullSeen[0] = false }
                }
                srl.importantForAccessibility = if (covered) View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS else View.IMPORTANT_FOR_ACCESSIBILITY_AUTO
            }, modifier = Modifier.fillMaxSize())
        }
        s.message?.let { Banner(it) { hub.dismissMessage() } }
        if (editing && active != null) {
            val q = typed.trim().lowercase()
            fun hit(b: Bookmark) = q.isEmpty() || b.url.lowercase().contains(q) || b.title.lowercase().contains(q)
            val marks = s.bookmarks.filter(::hit).take(3)
            val saved = marks.map { it.url }.toSet()
            // Bookmarks first, then this profile's own history. The page on screen is in the box already.
            val past = s.history.filter { hit(it) && it.url !in saved && it.url != s.sites[active] }.take(6 - marks.size)
            if (marks.isNotEmpty() || past.isNotEmpty()) Suggestions(marks, past, onOpen = { hub.go(it); editing = false }, onRemoveMark = { hub.removeBookmark(it) }, onRemovePast = { hub.removeHistory(it) })
        }
        if (active != null && active in s.loading) LinearProgressIndicator(progress = { s.progress.coerceIn(5, 100) / 100f }, modifier = Modifier.fillMaxWidth().height(2.dp))
        Row(
            // Swipe along the bar to step through the awake profiles, like tabs.
            Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp).pointerInput(Unit) {
                var dx = 0f
                detectHorizontalDragGestures(
                    onDragStart = { dx = 0f },
                    onDragEnd = { if (abs(dx) > 48.dp.toPx()) hub.cycle(if (dx < 0) 1 else -1) },
                ) { _, d -> dx += d }
            },
            verticalAlignment = Alignment.CenterVertically,
        ) {
            IconButton(onClick = { hub.back() }, enabled = active != null) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back") }
            if (editing && active != null) {
                Address(s.sites[active].orEmpty(), onType = { typed = it }, onGo = { hub.go(it); editing = false }, onCancel = { editing = false }, modifier = Modifier.weight(1f))
            } else {
                Surface(
                    onClick = { if (active != null) { typed = ""; editing = true } else onSwitcher() },
                    shape = RoundedCornerShape(20.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    modifier = Modifier.weight(1f).height(40.dp),
                ) {
                    Row(Modifier.padding(horizontal = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                        if (active != null) Avatar(active, awake = true, size = 24.dp)
                        Spacer(Modifier.width(8.dp))
                        Text(
                            active?.let { hostOf(s.sites[it].orEmpty())?.removePrefix("www.") ?: it } ?: "Choose a profile",
                            maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }
            }
            // The switcher button shows how many profiles are awake, like a browser's tab count.
            // Tap: the switcher. Hold: straight back to the profile used before this one.
            Box(
                Modifier.size(46.dp).combinedClickable(
                    onClick = onSwitcher, onClickLabel = "Profiles",
                    onLongClick = { hub.openPrevious() }, onLongClickLabel = "Previous profile",
                ),
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(26.dp).border(2.dp, MaterialTheme.colorScheme.onSurface, RoundedCornerShape(6.dp)), contentAlignment = Alignment.Center) {
                    Text(if (s.live.size > 99) ":D" else s.live.size.toString(), fontWeight = FontWeight.Bold, style = MaterialTheme.typography.labelMedium)
                }
            }
            Menu(hub, s, onFind = { finding = true }, onBattery = onBattery, onShare = onShare, onElsewhere = onElsewhere, onDownloads = onDownloads)
        }
    }
}

@Composable
private fun Address(start: String, onType: (String) -> Unit, onGo: (String) -> Unit, onCancel: () -> Unit, modifier: Modifier) {
    // The whole address starts selected, so typing replaces it.
    var text by remember { mutableStateOf(TextFieldValue(start, TextRange(0, start.length))) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    TextField(
        value = text, onValueChange = { if (it.text != text.text) onType(it.text); text = it }, singleLine = true,
        placeholder = { Text("Search or type address") },
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go),
        keyboardActions = KeyboardActions(onGo = { onGo(text.text) }),
        trailingIcon = { IconButton(onClick = onCancel) { Icon(Icons.Filled.Close, "Cancel") } },
        shape = RoundedCornerShape(20.dp),
        colors = TextFieldDefaults.colors(focusedIndicatorColor = Color.Transparent, unfocusedIndicatorColor = Color.Transparent),
        modifier = modifier.focusRequester(focus),
    )
}

@Composable
private fun Suggestions(marks: List<Bookmark>, past: List<Bookmark>, onOpen: (String) -> Unit, onRemoveMark: (String) -> Unit, onRemovePast: (String) -> Unit) {
    Surface(color = MaterialTheme.colorScheme.surfaceVariant, shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp)) {
        Column {
            for ((i, b) in (marks + past).withIndex()) Row(Modifier.fillMaxWidth().clickable { onOpen(b.url) }.padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
                val mark = i < marks.size
                if (mark) { Icon(Icons.Filled.Star, "Bookmark", Modifier.size(16.dp)); Spacer(Modifier.width(8.dp)) }
                Column(Modifier.weight(1f)) {
                    Text(b.title.ifEmpty { hostOf(b.url)?.removePrefix("www.") ?: b.url }, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
                    Text(b.url, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                IconButton(onClick = { if (mark) onRemoveMark(b.url) else onRemovePast(b.url) }) { Icon(Icons.Filled.Close, if (mark) "Remove bookmark" else "Remove from history") }
            }
        }
    }
}

@Composable
private fun Menu(hub: Hub, s: HubState, onFind: () -> Unit, onBattery: () -> Unit, onShare: () -> Unit, onElsewhere: () -> Unit, onDownloads: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    var proxyOpen by remember { mutableStateOf(false) }
    var lookOpen by remember { mutableStateOf(false) }
    var dataOpen by remember { mutableStateOf(false) }
    var cookiesOpen by remember { mutableStateOf(false) }
    var scriptsOpen by remember { mutableStateOf(false) }
    val active = s.active
    Box {
        IconButton(onClick = { open = true }) { Icon(Icons.Filled.MoreVert, "Menu") }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            fun item(label: String, enabled: Boolean = active != null, action: () -> Unit) =
                @Composable { DropdownMenuItem(text = { Text(label) }, enabled = enabled, onClick = { open = false; action() }) }
            item("Forward") { hub.forward() }()
            item("Reload") { hub.reload() }()
            item("Share page") { onShare() }()
            item("Find in page") { onFind() }()
            if (active != null) {
                val here = s.sites[active]?.takeIf { it.startsWith("http") }
                item(if (s.bookmarks.any { it.url == here }) "Remove bookmark" else "Add bookmark", enabled = here != null) { hub.toggleBookmark() }()
                item("Open in another profile", enabled = here != null) { onElsewhere() }()
                if (here != null && here == s.home) item("New profiles start on search") { hub.setHome(null) }()
                else item("New profiles start on this page", enabled = here != null) { hub.setHome(here) }()
                item(if (active in s.pinned) "Unpin (may sleep when RAM is low)" else "Pin (never sleeps on its own)") { hub.setPinned(active, active !in s.pinned) }()
                item(if (active in s.lite) "Lite mode: off" else "Lite mode: on (no images, video, fonts)") { hub.setLite(active, active !in s.lite) }()
                item("Text size: ${s.zoom}% (tap to change)") { hub.cycleZoom() }()
                item("Identity (browser, language)") { lookOpen = true }()
                item("Data: ${formatBytes(s.dataSession[active] ?: 0)} this run (tap for sites)") { dataOpen = true }()
                item("Share this profile") { hub.sharing.start(active) }()
                item("Import cookies") { cookiesOpen = true }()
                item("Put to sleep") { hub.sleep(active) }()
            }
            item("Downloads", enabled = true) { onDownloads() }()
            item(if (s.google) "Search with DuckDuckGo" else "Search with Google", enabled = true) { hub.setGoogle(!s.google) }()
            item(if (s.countAll) "Count data for every profile: on" else "Count data for every profile: off", enabled = true) { hub.setCountAll(!s.countAll) }()
            item("Scripts (${s.scripts.size})", enabled = true) { scriptsOpen = true }()
            item("Find scripts on Greasy Fork") { hub.go("https://greasyfork.org") }()
            item(if (s.pullRefresh) "Pull down to refresh: on" else "Pull down to refresh: off", enabled = true) { hub.setPull(!s.pullRefresh) }()
            item(if (s.updateChecks) "Check for updates: on (wisp itself, direct, no profile proxy)" else "Check for updates: off", enabled = true) { hub.setUpdateChecks(!s.updateChecks) }()
            item("Keep running with screen off", enabled = true) { onBattery() }()
            if (active != null) item(s.proxies[active]?.let { "Proxy: $it" + if (s.proxyHealth[active] == false) " (not answering)" else "" } ?: "Proxy for this profile") { proxyOpen = true }()
            item("Keep ${s.floorMb} MB free (tap for more)", enabled = true) {
                // Steps 400 MB up to 3600 MB, then back to the default: more free RAM means fewer profiles awake.
                hub.setFloorMb(if (s.floorMb + 400 <= 3600) s.floorMb + 400 else null)
            }()
        }
        if (scriptsOpen) ScriptsScreen(hub, s) { scriptsOpen = false }
        if (dataOpen && active != null) DataDialog(hub, s, active) { dataOpen = false }
        if (cookiesOpen && active != null) CookiesDialog(hub, active, s.sites[active].orEmpty()) { cookiesOpen = false }
        if (lookOpen && active != null) LookDialog(hub, active) { lookOpen = false }
        if (proxyOpen && active != null) ProxyDialog(hub, active, hub.proxyOf(active), { hub.setProxy(active, it) }) { proxyOpen = false }
    }
}

@Composable
private fun FindBar(hub: Hub, onClose: () -> Unit) {
    var text by remember { mutableStateOf("") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    Row(Modifier.fillMaxWidth().padding(8.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
        TextField(
            value = text, onValueChange = { text = it; hub.find(it, true) }, singleLine = true,
            placeholder = { Text("Find in page") },
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = { hub.findNext(true) }),
            modifier = Modifier.weight(1f).focusRequester(focus),
        )
        IconButton(onClick = { hub.findNext(false) }) { Icon(Icons.Filled.KeyboardArrowUp, "Previous match") }
        IconButton(onClick = { hub.findNext(true) }) { Icon(Icons.Filled.KeyboardArrowDown, "Next match") }
        IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Close find") }
    }
}
