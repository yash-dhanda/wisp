package app.wisp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.ScriptInfo
import app.wisp.ScriptOffer

/** "Update available" with an Update button. The user taps it: nothing is downloaded or installed before that. */
@Composable
fun UpdateBar(hub: Hub, s: HubState) {
    val v = s.update ?: return
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Row(Modifier.padding(start = 14.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(if (s.updating) "Downloading wisp $v..." else "Update available: $v", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
            TextButton(onClick = { hub.installUpdate() }, enabled = !s.updating) { Text("Update") }
            IconButton(onClick = { hub.dismissUpdate() }) { Icon(Icons.Filled.Close, "Dismiss") }
        }
    }
}

private fun runLabel(at: String) = when (at) {
    "document-start" -> "as the page starts loading"
    "document-body" -> "when the page body appears"
    "document-idle" -> "after the page has loaded"
    else -> "when the page's HTML is ready"
}

private fun grantLabel(g: String) = when (g) {
    "GM_getValue", "GM.getValue", "GM_setValue", "GM.setValue", "GM_deleteValue", "GM.deleteValue", "GM_listValues", "GM.listValues" -> "$g (saved values, kept in this profile)"
    "GM_xmlhttpRequest", "GM.xmlHttpRequest" -> "$g (the page's own requests, with CORS limits)"
    "GM_openInTab", "GM.openInTab" -> "$g (opens in this profile)"
    "unsafeWindow" -> "unsafeWindow (the page itself)"
    else -> g
}

@Composable
private fun Section(title: String, lines: List<String>) {
    if (lines.isEmpty()) return
    Text(title, style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 4.dp))
    for (l in lines.take(12)) Text(l, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, maxLines = 2, overflow = TextOverflow.Ellipsis)
    if (lines.size > 12) Text("and ${lines.size - 12} more", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

/** The install sheet: what the script is, where it runs and what it can use. Nothing is installed before Install. */
@Composable
fun OfferDialog(hub: Hub, o: ScriptOffer, busy: String?) {
    val update = o.installedVersion != null
    AlertDialog(
        onDismissRequest = { if (busy == null) hub.cancelOffer() },
        title = { Text((if (update) "Update " else "Install ") + o.name + (if (o.version.isNotEmpty()) " ${o.version}" else "")) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                if (update) Text("Replaces version ${o.installedVersion}. It keeps its switches and saved values.", style = MaterialTheme.typography.bodySmall)
                if (o.description.isNotEmpty()) Text(o.description)
                Text("Runs ${runLabel(o.runAt)}" + if (o.noFrames) ", in the top page only." else ", in the page and its frames.", style = MaterialTheme.typography.bodySmall)
                if (o.runsNowhere) Text("It has no @match or @include, so it would run on no site.", color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                Section("Runs on", o.matches)
                Section("Not on", o.excludes)
                Section("Can use", o.grants.map(::grantLabel))
                Section("Also downloads (through the profile)", o.requires)
                if (o.usesXhr) Text(
                    "Cross-site requests (GM_xmlhttpRequest) use the page's own network, so a profile's proxy applies and the site's CORS rules do too. Unlike Violentmonkey, a request the site forbids fails.",
                    style = MaterialTheme.typography.bodySmall,
                )
                Text(
                    "A script runs inside the pages it matches and can read what you see and type there. Install only scripts you trust.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 4.dp),
                )
                busy?.let { Text(it, fontWeight = FontWeight.SemiBold) }
            }
        },
        confirmButton = { TextButton(onClick = { hub.acceptOffer() }, enabled = busy == null) { Text(if (update) "Update" else "Install") } },
        dismissButton = { TextButton(onClick = { hub.cancelOffer() }) { Text("Cancel") } },
    )
}

/** Every installed script: on or off, off in this profile, update, source, delete; paste a new one; find more. */
@Composable
fun ScriptsScreen(hub: Hub, s: HubState, onDone: () -> Unit) {
    var pasting by remember { mutableStateOf(false) }
    var viewing by remember { mutableStateOf<ScriptInfo?>(null) }
    var deleting by remember { mutableStateOf<ScriptInfo?>(null) }
    Dialog(onDismissRequest = onDone, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column {
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Scripts", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    TextButton(onClick = onDone) { Text("Close") }
                }
                Row(Modifier.padding(horizontal = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { pasting = true }) { Text("Paste a script") }
                    TextButton(onClick = { hub.go("https://greasyfork.org"); onDone() }, enabled = s.active != null) { Text("Find scripts on Greasy Fork") }
                }
                s.message?.let { Banner(it) { hub.dismissMessage() } }
                s.scriptBusy?.let { Text(it, modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp), style = MaterialTheme.typography.bodySmall) }
                if (s.scripts.isEmpty()) Text(
                    "No scripts yet. Open a page whose address ends in .user.js (Greasy Fork, GitHub, OpenUserJS) and wisp offers to install it, or paste one here. " +
                        "Scripts are shared by every profile; each profile can switch any of them off. Their saved values stay in the profile that saved them.",
                    modifier = Modifier.padding(16.dp), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                LazyColumn(Modifier.weight(1f), contentPadding = androidx.compose.foundation.layout.PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    items(s.scripts, key = { it.id }) { sc ->
                        Card(Modifier.fillMaxWidth()) {
                            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Column(Modifier.weight(1f)) {
                                        Text(sc.name + if (sc.version.isNotEmpty()) "  ${sc.version}" else "", fontWeight = FontWeight.SemiBold, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                        if (sc.description.isNotEmpty()) Text(sc.description, style = MaterialTheme.typography.bodySmall, maxLines = 2, overflow = TextOverflow.Ellipsis, color = MaterialTheme.colorScheme.onSurfaceVariant)
                                    }
                                    Switch(checked = sc.enabled, onCheckedChange = { hub.setScriptEnabled(sc.id, it) })
                                }
                                val here = s.active
                                if (here != null) Row(verticalAlignment = Alignment.CenterVertically) {
                                    Text("On in $here", style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
                                    Switch(checked = here !in sc.off, onCheckedChange = { hub.setScriptOff(sc.id, here, !it) }, enabled = sc.enabled)
                                }
                                Row {
                                    TextButton(onClick = { hub.updateScript(sc.id) }, enabled = sc.canUpdate && s.scriptBusy == null && here != null) { Text("Update") }
                                    TextButton(onClick = { viewing = sc }) { Text("Source") }
                                    TextButton(onClick = { deleting = sc }) { Text("Delete") }
                                }
                                if (sc.off.isNotEmpty()) Text("Off in: ${sc.off.sorted().joinToString()}", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                        }
                    }
                }
            }
        }
    }
    if (pasting) {
        var text by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { pasting = false },
            title = { Text("Paste a script") },
            text = {
                OutlinedTextField(
                    value = text, onValueChange = { text = it }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), minLines = 8, maxLines = 12,
                    placeholder = { Text("// ==UserScript==\n// @name ...\n// @match ...\n// ==/UserScript==") },
                    textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace),
                    modifier = Modifier.fillMaxWidth(),
                )
            },
            confirmButton = { TextButton(onClick = { pasting = false; hub.offerScript(text, null, false) }, enabled = text.isNotBlank()) { Text("Next") } },
            dismissButton = { TextButton(onClick = { pasting = false }) { Text("Cancel") } },
        )
    }
    viewing?.let { sc ->
        val source = hub.scriptSource(sc.id).orEmpty()
        AlertDialog(
            onDismissRequest = { viewing = null },
            title = { Text(sc.name) },
            text = {
                Column(Modifier.verticalScroll(rememberScrollState())) {
                    Text(source.take(60_000) + if (source.length > 60_000) "\n... (${source.length - 60_000} more characters)" else "", fontFamily = FontFamily.Monospace, fontSize = 11.sp)
                }
            },
            confirmButton = { TextButton(onClick = { viewing = null }) { Text("Close") } },
        )
    }
    deleting?.let { sc ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text("Delete ${sc.name}?") },
            text = { Text("It is removed from every profile, with the values it saved in them.") },
            confirmButton = { TextButton(onClick = { deleting = null; hub.deleteScript(sc.id) }) { Text("Delete") } },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text("Cancel") } },
        )
    }
}
