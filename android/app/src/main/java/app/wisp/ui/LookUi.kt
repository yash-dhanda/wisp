package app.wisp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.UserAgents
import app.wisp.validLang

/** Which browser a profile says it is, and its language. Saving puts an awake profile to sleep and wakes it on the same page. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LookDialog(hub: Hub, name: String, onDone: () -> Unit) {
    val now = remember { hub.lookOf(name) }
    var ua by remember { mutableStateOf(now.ua) }
    var lang by remember { mutableStateOf(now.lang) }
    val ok = lang.trim().isEmpty() || validLang(lang.trim())
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Identity of $name") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Browser the sites see", style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (k in UserAgents.keys) FilterChip(selected = ua == k, onClick = { ua = k }, label = { Text(UserAgents.label(k)) })
                }
                OutlinedTextField(
                    value = lang, onValueChange = { lang = it }, singleLine = true, isError = !ok,
                    label = { Text("Language, like en-US (empty: phone's)") },
                    modifier = Modifier.padding(top = 4.dp),
                )
                Text(
                    "The language is what a page's scripts read. The language the phone sends with each request stays the phone's.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        },
        confirmButton = {
            TextButton(enabled = ok, onClick = {
                val next = now.copy(ua = ua, lang = lang.trim())
                if (next != now) hub.setLook(name, next)
                onDone()
            }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}
