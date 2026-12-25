package app.wisp.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Search
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.hostOf

/** Every bookmark, and every page the profile on screen remembers. Bookmarks are one list for all profiles; history is not. */
@Composable
fun PagesScreen(hub: Hub, s: HubState, onDone: () -> Unit) {
    val active = s.active
    var past by remember { mutableStateOf(active != null && s.bookmarks.isEmpty()) }
    var query by remember { mutableStateOf("") }
    var clearing by remember { mutableStateOf(false) }
    val q = query.trim().lowercase()
    val shown = (if (past) s.history else s.bookmarks).filter { q.isEmpty() || it.url.lowercase().contains(q) || it.title.lowercase().contains(q) }
    Dialog(onDismissRequest = onDone, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
            Column(Modifier.navigationBarsPadding()) {
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    Text("Bookmarks and history", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.SemiBold, modifier = Modifier.weight(1f))
                    TextButton(onClick = onDone) { Text("Close") }
                }
                Row(Modifier.fillMaxWidth().padding(horizontal = 16.dp), horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
                    FilterChip(selected = !past, onClick = { past = false }, label = { Text("Bookmarks") })
                    if (active != null) FilterChip(selected = past, onClick = { past = true }, label = { Text("History of $active", maxLines = 1, overflow = TextOverflow.Ellipsis) }, modifier = Modifier.weight(1f, fill = false))
                }
                OutlinedTextField(
                    value = query, onValueChange = { query = it }, singleLine = true,
                    placeholder = { Text(if (past) "Search this history" else "Search bookmarks") },
                    leadingIcon = { Icon(Icons.Filled.Search, null) },
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false),
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                )
                if (shown.isEmpty()) Text(
                    when {
                        q.isNotEmpty() -> "Nothing matches."
                        past -> "No pages yet."
                        else -> "No bookmarks yet. Open a page and tap Bookmark in the menu."
                    },
                    style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(16.dp),
                )
                LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(bottom = 12.dp)) {
                    items(shown, key = { it.url }) { b ->
                        // With no profile on screen there is no page to open it in: the switcher then asks which.
                        Row(Modifier.fillMaxWidth().clickable { if (active != null) hub.go(b.url) else hub.setPending(b.url); onDone() }.padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f).padding(vertical = 8.dp)) {
                                Text(b.title.ifEmpty { hostOf(b.url)?.removePrefix("www.") ?: b.url }, maxLines = 1, overflow = TextOverflow.Ellipsis)
                                Text(b.url, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                            }
                            IconButton(onClick = { if (past) hub.removeHistory(b.url) else hub.removeBookmark(b.url) }) { Icon(Icons.Filled.Close, if (past) "Remove from history" else "Remove bookmark") }
                        }
                    }
                }
                if (past && s.history.isNotEmpty()) TextButton(onClick = { clearing = true }, modifier = Modifier.padding(horizontal = 8.dp)) { Text("Clear this history") }
            }
        }
    }
    if (clearing) AlertDialog(
        onDismissRequest = { clearing = false },
        title = { Text("Clear the history of $active?") },
        text = { Text("wisp forgets the pages this profile visited. It stays signed in. This cannot be undone.") },
        confirmButton = { TextButton(onClick = { clearing = false; hub.clearHistory() }) { Text("Clear") } },
        dismissButton = { TextButton(onClick = { clearing = false }) { Text("Keep") } },
    )
}
