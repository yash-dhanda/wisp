package app.wisp.ui

import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.Close
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.SCRIPT_BUTTON_ABOUT

/** The console at the bottom of the page: what the page of `profile` logged, and a line of code to run in it. */
@Composable
fun ConsolePanel(hub: Hub, profile: String, modifier: Modifier, onDrag: (Float) -> Unit, onClose: () -> Unit) {
    val seq by hub.consoleSeq.collectAsState()
    val lines = remember(seq, profile) { hub.consoleLines(profile) }
    var code by remember { mutableStateOf("") }
    val list = rememberLazyListState()
    val density = LocalDensity.current.density
    LaunchedEffect(seq, profile) { if (lines.isNotEmpty()) list.scrollToItem(lines.size - 1) }
    fun run() { hub.runInConsole(code); code = "" }
    Surface(modifier, color = MaterialTheme.colorScheme.surface) {
        Column {
            HorizontalDivider()
            // The bar at the top is dragged up and down to size the panel.
            Row(
                Modifier.fillMaxWidth().height(40.dp)
                    .draggable(rememberDraggableState { onDrag(it / density) }, Orientation.Vertical)
                    .semantics { contentDescription = "Console. Drag up or down to resize." }
                    .padding(start = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text("Console", style = MaterialTheme.typography.titleSmall, modifier = Modifier.semantics { heading() })
                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                    Surface(Modifier.width(36.dp).height(4.dp).clip(RoundedCornerShape(2.dp)), color = MaterialTheme.colorScheme.outline) {}
                }
                TextButton(onClick = { hub.clearConsole() }) { Text("Clear") }
                IconButton(onClick = onClose) { Icon(Icons.Filled.Close, "Close console") }
            }
            // The box takes the room: SelectionContainer itself is only as high as what is in it.
            Box(Modifier.weight(1f).fillMaxWidth()) { SelectionContainer {
                LazyColumn(Modifier.fillMaxSize(), state = list) {
                    items(lines) { l ->
                        Text(
                            (when (l.kind) { "in" -> "> "; "out" -> "< "; "error" -> "✕ "; "warn" -> "! "; else -> "" }) + l.text,
                            style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace,
                            color = when (l.kind) {
                                "error" -> MaterialTheme.colorScheme.error
                                "warn" -> MaterialTheme.colorScheme.tertiary
                                "in" -> MaterialTheme.colorScheme.primary
                                else -> MaterialTheme.colorScheme.onSurface
                            },
                            modifier = Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 2.dp),
                        )
                    }
                }
            } }
            OutlinedTextField(
                value = code, onValueChange = { code = it }, maxLines = 3,
                placeholder = { Text("Run code") },
                textStyle = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace),
                keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii, imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { run() }),
                trailingIcon = { IconButton(onClick = { run() }, enabled = code.isNotBlank()) { Icon(Icons.AutoMirrored.Filled.Send, "Run", Modifier.size(20.dp)) } },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 4.dp),
            )
        }
    }
}

/** Settings: whether to have the script button, and the websites where its script always runs. */
@Composable
fun ScriptButtonDialog(hub: Hub, have: Boolean, sites: List<String>, onDone: () -> Unit) {
    var typed by remember { mutableStateOf("") }
    var problem by remember { mutableStateOf<String?>(null) }
    fun add() { problem = hub.addScriptSite(typed); if (problem == null) typed = "" }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Script button") },
        confirmButton = { TextButton(onClick = onDone) { Text("Close") } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Toggle("Have the script button", SCRIPT_BUTTON_ABOUT, have) { hub.setScriptButton(it) }
                if (!have) return@Column
                Text("Always run on these websites", style = MaterialTheme.typography.titleSmall)
                Text("In every profile. Kept on this phone.", style = MaterialTheme.typography.bodySmall)
                OutlinedTextField(
                    value = typed, onValueChange = { typed = it; problem = null }, singleLine = true, label = { Text("Paste a link") },
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri, imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { add() }),
                    modifier = Modifier.fillMaxWidth(),
                )
                TextButton(onClick = { add() }, enabled = typed.isNotBlank()) { Text("Add") }
                problem?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                for (host in sites) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Text(host, Modifier.weight(1f))
                    IconButton(onClick = { hub.removeScriptSite(host) }) { Icon(Icons.Filled.Close, "Remove $host") }
                }
            }
        },
    )
}
