package app.wisp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import app.wisp.DNS_SERVICES
import app.wisp.Doh
import app.wisp.Hub
import app.wisp.dnsUrl
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private const val OWN = "own"

/** Who looks up names for profiles without a proxy. A service is tried before it is saved, so a wrong one cannot cut every page off. */
@Composable
fun DnsDialog(hub: Hub, now: String?, onDone: () -> Unit) {
    val listed = DNS_SERVICES.any { it.third == now }
    var pick by remember { mutableStateOf(if (now == null) null else if (listed) now else OWN) }
    var own by remember { mutableStateOf(if (now == null || listed) "" else now) }
    var problem by remember { mutableStateOf<String?>(null) }
    var trying by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun save() {
        val url = if (pick == OWN) dnsUrl(own) ?: run { problem = "Type an address like dns.example.com or https://dns.example.com/dns-query."; return } else pick
        if (url == null) { problem = hub.setDns(null); if (problem == null) onDone(); return }
        trying = true; problem = null
        scope.launch {
            val why = withContext(Dispatchers.IO) { Doh(url).check() }
            trying = false
            problem = why ?: hub.setDns(url)
            if (problem == null) onDone()
        }
    }

    @Composable
    fun Choice(title: String, about: String, value: String?) = Row(
        Modifier.fillMaxWidth().selectable(pick == value, enabled = !trying, role = Role.RadioButton) { pick = value; problem = null }.heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        RadioButton(selected = pick == value, onClick = null, modifier = Modifier.padding(horizontal = 8.dp))
        Column {
            Text(title)
            Text(about, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }

    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("DNS") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    "DNS finds the address of a site. With a service from this list it does so encrypted, so your network does not see the names of the sites you open this way.",
                    style = MaterialTheme.typography.bodySmall, modifier = Modifier.padding(bottom = 4.dp),
                )
                Choice("The phone's own", "As set in Android", null)
                for ((name, about, url) in DNS_SERVICES) Choice(name, about, url)
                Choice("Your own", "Any DNS over HTTPS service", OWN)
                if (pick == OWN) OutlinedTextField(
                    value = own, onValueChange = { own = it; problem = null }, singleLine = true, enabled = !trying,
                    label = { Text("Address") }, placeholder = { Text("https://dns.example.com/dns-query") },
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri),
                    modifier = Modifier.fillMaxWidth(),
                )
                problem?.let { Text(it, color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodyMedium) }
                Text(
                    "A profile with a proxy does not use this: its proxy finds the sites. Video calls, downloads and hints in a page still use the phone's own DNS. If the service stops answering, pages stop loading until you change this.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(top = 4.dp),
                )
            }
        },
        confirmButton = { TextButton(onClick = ::save, enabled = !trying) { Text(if (trying) "Trying it…" else "Save") } },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}
