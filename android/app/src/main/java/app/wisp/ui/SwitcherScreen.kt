package app.wisp.ui

import android.graphics.BitmapFactory
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.SwipeToDismissBox
import androidx.compose.material3.SwipeToDismissBoxValue
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberSwipeToDismissBoxState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.ProxyKind
import app.wisp.ProxySpec
import app.wisp.avatarColour
import app.wisp.formatBytes
import app.wisp.hostOf
import app.wisp.initials
import app.wisp.validName
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext

@Composable
fun SwitcherScreen(hub: Hub, s: HubState, onOpen: (String) -> Unit, onClose: (() -> Unit)?, onExport: (String) -> Unit, onImport: () -> Unit) {
    var query by remember { mutableStateOf("") }
    var importing by remember { mutableStateOf(false) }
    if (importing) ImportDialog(hub, onFile = onImport) { importing = false }
    var picked by remember { mutableStateOf<Set<String>?>(null) } // not null: the user is choosing profiles to share
    val chosen = picked?.let { p -> s.all.filter { it in p } }
    fun toggle(n: String) { picked = picked?.let { if (n in it) it - n else it + n } }
    BackHandler(picked != null) { picked = null }
    val q = query.trim().lowercase()
    fun site(n: String) = hostOf(s.sites[n].orEmpty())?.removePrefix("www.").orEmpty()
    val hits = s.all.filter { it.lowercase().contains(q) || (q.isNotEmpty() && (site(it).contains(q) || s.titles[it]?.lowercase()?.contains(q) == true)) }
    val hitSet = hits.toSet()
    val awake = s.recent.filter { it in hitSet } // most recently used first, like a tab switcher
    val asleep = hits.filter { it !in s.live }
    val raw = query.trim()
    val creating = raw.isNotEmpty() && raw !in s.all && validName(raw)
    var draft by remember { mutableStateOf(ProxySpec()) } // the proxy chosen for a profile that is about to be created
    fun create(name: String) { val d = draft; draft = ProxySpec(); query = ""; if (d.kind == ProxyKind.None) onOpen(name) else hub.createWith(name, d) }
    fun submit() {
        // Go opens a profile whose name matches; a new name makes a profile even when some page's site or title matches it.
        val byName = (awake + asleep).firstOrNull { it.lowercase().contains(q) }
        val target = when {
            raw in s.all -> raw
            byName != null -> byName
            validName(raw) -> raw
            else -> (awake + asleep).firstOrNull() ?: return
        }
        if (target == raw && raw !in s.all) create(target) else { query = ""; onOpen(target) }
    }

    Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.background).statusBarsPadding().navigationBarsPadding().imePadding()) {
        Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(if (s.all.isEmpty()) "Welcome to wisp" else "Profiles", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold)
                Text(
                    "${s.live.size} awake" + (if (s.freeMb > 0) " · ${mb(s.freeMb)} free" else "") +
                        (if (s.counting || s.dataAll > 0) " · data ${formatBytes(s.dataSessionAll)} now, ${formatBytes(s.dataAll)} total" else ""),
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            TextButton(onClick = { importing = true }) { Text("Import") }
            if (s.live.size > 1) TextButton(onClick = { hub.sleepAll() }) { Text("Sleep all") }
            if (onClose != null) IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Back to the page") }
        }
        if (!s.supported) Banner("This phone's Android System WebView cannot keep profiles apart. Update it from the Play Store, then reopen wisp.", null)
        UpdateBar(hub, s)
        s.message?.let { Banner(it) { hub.dismissMessage() } }
        s.pending?.let { Banner("Tap a profile to open ${hostOf(it)?.removePrefix("www.") ?: "the link"} in it.") { hub.setPending(null) } }
        OutlinedTextField(
            value = query, onValueChange = { query = it }, singleLine = true,
            placeholder = { Text("Find or create profile") },
            leadingIcon = { Icon(Icons.Filled.Search, null) },
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, imeAction = ImeAction.Go),
            keyboardActions = KeyboardActions(onGo = { submit() }),
            shape = RoundedCornerShape(12.dp),
            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
        )
        LazyVerticalGrid(
            columns = GridCells.Adaptive(150.dp),
            contentPadding = PaddingValues(12.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            modifier = Modifier.weight(1f),
        ) {
            if (raw.isNotEmpty() && raw !in s.all) {
                item(span = { GridItemSpan(maxLineSpan) }) {
                    if (validName(raw)) {
                        Column {
                            Card(onClick = { create(raw) }, modifier = Modifier.fillMaxWidth()) {
                                Row(Modifier.padding(14.dp), verticalAlignment = Alignment.CenterVertically) {
                                    Icon(Icons.Filled.Add, null)
                                    Spacer(Modifier.width(10.dp))
                                    Text("Create “$raw”", fontWeight = FontWeight.SemiBold)
                                }
                            }
                            NetworkRow(hub, s, null, draft) { draft = it }
                        }
                    } else {
                        Text("Names use letters, digits, - and _ only, up to 64 characters.", style = MaterialTheme.typography.bodySmall)
                    }
                }
            }
            if (awake.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { Heading("Awake", awake.size) }
            items(awake, key = { "a-$it" }) { n -> ProfileCard(hub, s, n, s.titles[n] ?: site(n), onOpen, onExport, chosen?.contains(n), { toggle(n) }) { picked = setOf(n) } }
            if (asleep.isNotEmpty()) item(span = { GridItemSpan(maxLineSpan) }) { Heading("Asleep", asleep.size) }
            items(asleep, key = { "s-$it" }) { n -> ProfileCard(hub, s, n, site(n), onOpen, onExport, chosen?.contains(n), { toggle(n) }) { picked = setOf(n) } }
            if (s.all.isEmpty() && raw.isEmpty()) item(span = { GridItemSpan(maxLineSpan) }) {
                Text(
                    "A profile is a browser of its own: its own logins, cookies and history. Type a name above, like work or personal, and press Go.",
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(4.dp),
                )
            }
        }
        if (chosen != null) Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text("${chosen.size} chosen", Modifier.weight(1f))
            TextButton(onClick = { picked = null }) { Text("Cancel") }
            TextButton(onClick = { picked = null; hub.sharing.startMany(chosen) }, enabled = chosen.isNotEmpty()) { Text("Share ${chosen.size}") }
        }
    }
}

private fun mb(n: Long) = if (n < 1000) "$n MB" else "%.1f GB".format(n / 1024.0)

@Composable
private fun Heading(title: String, count: Int) {
    Row(Modifier.padding(top = 6.dp, start = 2.dp)) {
        Text(title, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
        Text(" $count", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
internal fun Banner(text: String, onDismiss: (() -> Unit)?) {
    Card(
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
    ) {
        Row(Modifier.padding(start = 14.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, style = MaterialTheme.typography.bodySmall, modifier = Modifier.weight(1f))
            if (onDismiss != null) IconButton(onClick = onDismiss) { Icon(Icons.Filled.Close, "Dismiss") }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
private fun ProfileCard(
    hub: Hub, s: HubState, n: String, site: String, onOpen: (String) -> Unit, onExport: (String) -> Unit,
    picked: Boolean?, onPick: () -> Unit, onSelect: () -> Unit, // picked is null except while choosing profiles to share
) {
    val awake = n in s.live
    var menu by remember { mutableStateOf(false) }
    var renaming by remember { mutableStateOf(false) }
    var network by remember { mutableStateOf(false) }
    var identity by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf(false) }
    var clearing by remember { mutableStateOf(false) }
    var cookies by remember { mutableStateOf(false) }
    val swipe = rememberSwipeToDismissBoxState(confirmValueChange = { v ->
        if (v != SwipeToDismissBoxValue.Settled && awake) hub.sleep(n)
        false // the card stays; it moves to Asleep
    })
    val snap by produceState<ImageBitmap?>(null, n, s.snapshots) {
        value = withContext(Dispatchers.IO) {
            hub.profiles.snapshot(n).takeIf { it.isFile }?.let { BitmapFactory.decodeFile(it.path)?.asImageBitmap() }
        }
    }
    val swipes = awake && picked == null
    SwipeToDismissBox(state = swipe, backgroundContent = {}, enableDismissFromStartToEnd = swipes, enableDismissFromEndToStart = swipes) {
        Card(
            border = if (picked == true) BorderStroke(4.dp, MaterialTheme.colorScheme.primary) else if (picked == null && n == s.active) BorderStroke(2.dp, MaterialTheme.colorScheme.primary) else null,
            modifier = Modifier.fillMaxWidth().combinedClickable(onClick = { if (picked == null) onOpen(n) else onPick() }, onLongClick = { if (picked == null) menu = true else onPick() }),
        ) {
            Box(Modifier.fillMaxWidth().aspectRatio(0.8f)) {
                val img = snap
                if (img != null) {
                    Image(img, null, contentScale = ContentScale.Crop, alignment = Alignment.TopCenter, modifier = Modifier.fillMaxSize())
                } else {
                    val c = Color(avatarColour(n))
                    Box(
                        Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(c.copy(alpha = .55f), c.copy(alpha = .2f)))),
                        contentAlignment = Alignment.Center,
                    ) { Text(initials(n), fontSize = 34.sp, fontWeight = FontWeight.Bold, color = Color.White) }
                }
                if (n in s.pinned || n in s.lite || n in s.proxies) {
                    Text(
                        listOfNotNull("PIN".takeIf { n in s.pinned }, "LITE".takeIf { n in s.lite }, (if (s.proxyHealth[n] == false) "PROXY DOWN" else "PROXY").takeIf { n in s.proxies }).joinToString(" · "),
                        style = MaterialTheme.typography.labelSmall, color = Color.White,
                        modifier = Modifier.align(Alignment.TopEnd).padding(6.dp).background(Color(0x99000000), RoundedCornerShape(4.dp)).padding(horizontal = 5.dp, vertical = 1.dp),
                    )
                }
            }
            Row(Modifier.padding(10.dp), verticalAlignment = Alignment.CenterVertically) {
                Avatar(n, awake, 26.dp)
                Spacer(Modifier.width(8.dp))
                Column(Modifier.weight(1f)) {
                    Text(n, maxLines = 1, overflow = TextOverflow.Ellipsis, fontWeight = if (n == s.active) FontWeight.Bold else FontWeight.Medium)
                    if (site.isNotEmpty()) Text(site, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    s.dataTotal[n]?.let { Text("${formatBytes(s.dataSession[n] ?: 0)} now · ${formatBytes(it)} total", maxLines = 1, style = MaterialTheme.typography.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                }
                if (picked != null) Checkbox(checked = picked, onCheckedChange = { onPick() })
                else if (awake) Box(Modifier.size(8.dp).background(if (n in s.loading) MaterialTheme.colorScheme.tertiary else Color(0xFF2EB872), CircleShape))
            }
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                DropdownMenuItem(text = { Text(if (n in s.pinned) "Unpin" else "Pin") }, onClick = { menu = false; hub.setPinned(n, n !in s.pinned) })
                DropdownMenuItem(text = { Text(if (n in s.lite) "Lite mode off" else "Lite mode on") }, onClick = { menu = false; hub.setLite(n, n !in s.lite) })
                if (awake) DropdownMenuItem(text = { Text("Put to sleep") }, onClick = { menu = false; hub.sleep(n) })
                DropdownMenuItem(text = { Text("Network") }, onClick = { menu = false; network = true })
                DropdownMenuItem(text = { Text("Identity") }, onClick = { menu = false; identity = true })
                DropdownMenuItem(text = { Text("Share profile") }, onClick = { menu = false; hub.sharing.start(n) })
                if (s.all.size > 1) DropdownMenuItem(text = { Text("Share several") }, onClick = { menu = false; onSelect() })
                DropdownMenuItem(text = { Text("Import cookies") }, onClick = { menu = false; cookies = true })
                DropdownMenuItem(text = { Text("Export to a file") }, onClick = { menu = false; onExport(n) })
                DropdownMenuItem(text = { Text("Rename") }, onClick = { menu = false; renaming = true })
                DropdownMenuItem(text = { Text("Clear data") }, onClick = { menu = false; clearing = true })
                DropdownMenuItem(text = { Text("Delete", color = MaterialTheme.colorScheme.error) }, onClick = { menu = false; deleting = true })
            }
        }
    }
    if (cookies) CookiesDialog(hub, n, s.sites[n].orEmpty()) { cookies = false }
    if (identity) LookDialog(hub, n) { identity = false }
    if (network) ProxyDialog(hub, n, hub.proxyOf(n), { hub.setProxy(n, it) }) { network = false }
    if (renaming) {
        var name by remember { mutableStateOf(n) }
        AlertDialog(
            onDismissRequest = { renaming = false },
            title = { Text("Rename $n") },
            text = { OutlinedTextField(value = name, onValueChange = { name = it }, singleLine = true, isError = !validName(name.trim())) },
            confirmButton = { TextButton(enabled = validName(name.trim()), onClick = { renaming = false; if (name.trim() != n) hub.rename(n, name.trim()) }) { Text("Rename") } },
            dismissButton = { TextButton(onClick = { renaming = false }) { Text("Cancel") } },
        )
    }
    if (clearing) {
        AlertDialog(
            onDismissRequest = { clearing = false },
            title = { Text("Clear $n's data?") },
            text = { Text("It is signed out of every site: cookies, site data and cache go. The profile stays. This cannot be undone.") },
            confirmButton = { TextButton(onClick = { clearing = false; hub.clearData(n) }) { Text("Clear", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton(onClick = { clearing = false }) { Text("Keep") } },
        )
    }
    if (deleting) {
        AlertDialog(
            onDismissRequest = { deleting = false },
            title = { Text("Delete $n?") },
            text = { Text("Its logins, cookies and saved data go with it. This cannot be undone.") },
            confirmButton = { TextButton(onClick = { deleting = false; hub.delete(n) }) { Text("Delete", color = MaterialTheme.colorScheme.error) } },
            dismissButton = { TextButton(onClick = { deleting = false }) { Text("Keep") } },
        )
    }
}
