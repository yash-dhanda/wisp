package app.wisp.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.automirrored.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Share
import androidx.compose.material.icons.filled.Star
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.SCRIPT_BUTTON_ABOUT
import app.wisp.dnsLabel
import app.wisp.formatBytes
import app.wisp.hostOf
import kotlinx.coroutines.launch

/** The button at the end of the bar and the sheet it opens: this page, this profile, wisp, and a second page with wisp's settings. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun Menu(hub: Hub, s: HubState, onFind: () -> Unit, onConsole: () -> Unit, onBattery: () -> Unit, onShare: () -> Unit, onElsewhere: () -> Unit, onDownloads: () -> Unit, onPrint: () -> Unit, onDefault: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    LaunchedEffect(open) { if (open) hub.readScriptMenu() }
    var settings by remember { mutableStateOf(false) }
    var proxyOpen by remember { mutableStateOf(false) }
    var lookOpen by remember { mutableStateOf(false) }
    var dataOpen by remember { mutableStateOf(false) }
    var cookiesOpen by remember { mutableStateOf(false) }
    var scriptsOpen by remember { mutableStateOf(false) }
    var pagesOpen by remember { mutableStateOf(false) }
    var dnsOpen by remember { mutableStateOf(false) }
    var accountOpen by remember { mutableStateOf(false) }
    var sitesOpen by remember { mutableStateOf(false) }
    val active = s.active
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()

    /** Close the sheet, then act: what comes next may want the keyboard, which only the window in front gets. */
    fun then(action: () -> Unit): () -> Unit = {
        scope.launch { sheet.hide() }.invokeOnCompletion { if (open) { open = false; action() } }
    }

    IconButton(onClick = { settings = false; open = true }) { Icon(Icons.Filled.MoreVert, "Menu") }
    if (open) ModalBottomSheet(onDismissRequest = { open = false }, modifier = Modifier.statusBarsPadding(), sheetState = sheet) {
        Column(Modifier.verticalScroll(rememberScrollState()).padding(horizontal = 12.dp).padding(bottom = 12.dp)) {
            if (settings) {
                BackHandler { settings = false }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    IconButton(onClick = { settings = false }) { Icon(Icons.AutoMirrored.Filled.ArrowBack, "Back to the menu") }
                    Text("Settings", style = MaterialTheme.typography.titleLarge, modifier = Modifier.semantics { heading() })
                }
                Settings(hub, s, onBattery = then(onBattery), onDefault = then(onDefault), onDns = then { dnsOpen = true }, onAccount = then { accountOpen = true }, onSites = then { sitesOpen = true })
            } else {
                val here = active?.let { s.sites[it] }?.takeIf { it.startsWith("http") }
                if (active != null) Row(Modifier.fillMaxWidth().padding(start = 12.dp, end = 12.dp, bottom = 12.dp), verticalAlignment = Alignment.CenterVertically) {
                    Avatar(active, awake = true, size = 40.dp)
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text(active, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        Text(here?.let { hostOf(it)?.removePrefix("www.") } ?: "No page open", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                val marked = s.bookmarks.any { it.url == here }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                    Quick(Icons.AutoMirrored.Filled.ArrowForward, "Forward", "Forward", active != null, onClick = then { hub.forward() })
                    Quick(Icons.Filled.Refresh, "Reload", "Reload", active != null, onClick = then { hub.reload() })
                    Quick(Icons.Filled.Star, "Bookmark", if (marked) "Remove bookmark" else "Add bookmark", here != null, lit = marked, onClick = then { hub.toggleBookmark() })
                    Quick(Icons.Filled.Search, "Find", "Find in page", active != null, onClick = then(onFind))
                    Quick(Icons.Filled.Share, "Share", "Share page", active != null, onClick = then(onShare))
                }
                if (active != null) {
                    Head("This profile")
                    Line("Proxy", s.proxies[active]?.let { it + if (s.proxyHealth[active] == false) ", not answering" else "" } ?: "None, connects directly", warn = s.proxyHealth[active] == false, onClick = then { proxyOpen = true })
                    Line("Identity", "Browser, language and device look", onClick = then { lookOpen = true })
                    Line("Data", if (s.counting || (s.dataSession[active] ?: 0) > 0) "${formatBytes(s.dataSession[active] ?: 0)} since wisp started" else "Not counting now", onClick = then { dataOpen = true })
                    Toggle("Keep awake", "Never put to sleep on its own", active in s.pinned) { hub.setPinned(active, it) }
                    Toggle("Lite mode", "No images, video or fonts", active in s.lite) { hub.setLite(active, it) }
                    Line("Text size", "${s.zoom}%, tap to change", more = false) { hub.cycleZoom() }
                    Line("Import cookies", "Sign in with cookies from another browser", onClick = then { cookiesOpen = true })
                    Line("Share this profile", "Send its logins to someone by link", onClick = then { hub.sharing.start(active) })
                    Line("Put to sleep", "Frees its memory, keeps its logins", more = false, onClick = then { hub.sleep(active) })
                    Head("This page")
                    if (here != null) Toggle("Block ads and trackers", if (!s.adsBlocked) "Off on this site" else if (s.stopped == 1) "1 stopped on this page" else "${s.stopped} stopped on this page", s.adsBlocked) { hub.setAdsBlocked(active, it) }
                    Line("Open in another profile", null, enabled = here != null, onClick = then(onElsewhere))
                    Line("Print or save as PDF", null, enabled = here != null, onClick = then(onPrint))
                    Line("Console", "What this page logs, and a line of code to run in it", more = false, onClick = then(onConsole))
                    if (here != null && here == s.home) Line("New profiles start on search", "They start on this page now", more = false, onClick = then { hub.setHome(null) })
                    else Line("New profiles start on this page", null, enabled = here != null, more = false, onClick = then { hub.setHome(here) })
                }
                Head("wisp")
                Line("Bookmarks and history", null, onClick = then { pagesOpen = true })
                Line("Downloads", null, onClick = then(onDownloads))
                // What the scripts on this page put in the menu, by GM_registerMenuCommand.
                for (c in s.commands) Line(c.text, c.script, more = false, onClick = then { hub.runScriptCommand(c.number) })
                Line("Scripts (${s.scripts.size})", "Small programs that change pages", onClick = then { scriptsOpen = true })
                if (active != null) Line("Find scripts on Greasy Fork", null, more = false, onClick = then { hub.go("https://greasyfork.org") })
                Line("Settings", "Search, DNS, memory, updates", onClick = { settings = true })
            }
        }
    }
    if (accountOpen) AccountDialog(hub, s.account) { accountOpen = false }
    if (pagesOpen) PagesScreen(hub, s) { pagesOpen = false }
    if (sitesOpen) ScriptSitesDialog(hub, s.scriptSites) { sitesOpen = false }
    if (dnsOpen) DnsDialog(hub, s.dns) { dnsOpen = false }
    if (scriptsOpen) ScriptsScreen(hub, s) { scriptsOpen = false }
    if (dataOpen && active != null) DataDialog(hub, s, active) { dataOpen = false }
    if (cookiesOpen && active != null) CookiesDialog(hub, active, s.sites[active].orEmpty()) { cookiesOpen = false }
    if (lookOpen && active != null) LookDialog(hub, active) { lookOpen = false }
    if (proxyOpen && active != null) ProxyDialog(hub, active, hub.proxyOf(active), { hub.setProxy(active, it) }) { proxyOpen = false }
}

/** What holds for all profiles. Changes show at once and the sheet stays open. */
@Composable
private fun Settings(hub: Hub, s: HubState, onBattery: () -> Unit, onDefault: () -> Unit, onDns: () -> Unit, onAccount: () -> Unit, onSites: () -> Unit) {
    if (s.account.active) Line("Account: ${s.account.user}", "Back up, password, log out", onClick = onAccount)
    Line("Make wisp the default browser", "Links from other apps then ask which profile to open them in", onClick = onDefault)
    Toggle("Search with Google", "Off: DuckDuckGo", s.google) { hub.setGoogle(it) }
    Line("DNS: ${dnsLabel(s.dns)}", "Who finds the address of a site, for profiles without a proxy", onClick = onDns)
    Toggle("Script button", SCRIPT_BUTTON_ABOUT, s.scriptButton) { hub.setScriptButton(it) }
    if (s.scriptButton) Line("Websites where it always runs", if (s.scriptSites.isEmpty()) "None" else s.scriptSites.joinToString(), onClick = onSites)
    Toggle("Pull down to refresh", "At the top of a page", s.pullRefresh) { hub.setPull(it) }
    Toggle("Count data for every profile", "Profiles with a proxy are always counted", s.countAll) { hub.setCountAll(it) }
    Toggle("Check for updates", "wisp asks browser.yashnas.xyz directly, not through a profile's proxy", s.updateChecks) { hub.setUpdateChecks(it) }
    // Steps of 400 MB up to 3600 MB, then back to the default: more free memory means fewer profiles awake.
    Line("Memory to keep free", "${s.floorMb} MB, tap to change. More means fewer profiles awake", more = false) { hub.setFloorMb(if (s.floorMb + 400 <= 3600) s.floorMb + 400 else null) }
    Line("Keep running with screen off", "Ask Android not to stop wisp", onClick = onBattery)
}

@Composable
private fun Head(text: String) {
    HorizontalDivider(Modifier.padding(start = 12.dp, end = 12.dp, top = 12.dp))
    Text(text, style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.primary, modifier = Modifier.padding(start = 12.dp, top = 14.dp, bottom = 4.dp).semantics { heading() })
}

@Composable
private fun Quick(icon: ImageVector, label: String, says: String, enabled: Boolean, lit: Boolean = false, onClick: () -> Unit) {
    Column(
        Modifier.clip(RoundedCornerShape(14.dp)).clickable(enabled = enabled, role = Role.Button, onClick = onClick).alpha(if (enabled) 1f else .38f).width(64.dp).padding(vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(icon, says, tint = if (lit) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.onSurface)
        Text(label, style = MaterialTheme.typography.labelMedium, maxLines = 1)
    }
}

@Composable
private fun Words(title: String, about: String?, warn: Boolean, modifier: Modifier) = Column(modifier) {
    Text(title, style = MaterialTheme.typography.bodyLarge)
    if (about != null) Text(about, style = MaterialTheme.typography.bodySmall, color = if (warn) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Line(title: String, about: String?, enabled: Boolean = true, warn: Boolean = false, more: Boolean = true, onClick: () -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).clickable(enabled = enabled, role = Role.Button, onClick = onClick).alpha(if (enabled) 1f else .38f).heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Words(title, about, warn, Modifier.weight(1f))
        if (more) Icon(Icons.AutoMirrored.Filled.KeyboardArrowRight, null, Modifier.size(20.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
internal fun Toggle(title: String, about: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clip(RoundedCornerShape(12.dp)).toggleable(on, role = Role.Switch, onValueChange = onChange).heightIn(min = 48.dp).padding(horizontal = 12.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Words(title, about, false, Modifier.weight(1f))
        Spacer(Modifier.width(12.dp))
        Switch(checked = on, onCheckedChange = null)
    }
}
