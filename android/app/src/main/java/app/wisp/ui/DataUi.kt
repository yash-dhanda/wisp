package app.wisp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.formatBytes

/** What a profile's pages have moved through wisp's helper: this run, every run, and the sites that took the most this run. */
@Composable
fun DataDialog(hub: Hub, s: HubState, name: String, onDone: () -> Unit) {
    val sites = hub.sitesOf(name)
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Data used by $name") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                Text("This run: ${formatBytes(s.dataSession[name] ?: 0)}", fontWeight = FontWeight.SemiBold)
                Text("Every run: ${formatBytes(s.dataTotal[name] ?: 0)}")
                Text("All profiles, every run: ${formatBytes(s.dataAll)}", color = MaterialTheme.colorScheme.onSurfaceVariant)
                if (!s.counting) Text(
                    "Not counting now. Counting needs pages to go through wisp's local helper: give a profile a proxy, or turn on \"Count data for every profile\" in the menu, under Settings.",
                    style = MaterialTheme.typography.bodySmall,
                )
                if (sites.isNotEmpty()) {
                    Text("Sites this run", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 6.dp))
                    for ((site, n) in sites) Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
                        Text(site, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.weight(1f))
                        Text(formatBytes(n), color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
                Text(
                    "Bytes on the wire in both directions, secure sites encrypted, as a proxy would bill them. Downloads handled by Android's download manager are not included.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.padding(top = 6.dp),
                )
            }
        },
        confirmButton = { TextButton(onClick = onDone) { Text("Close") } },
    )
}
