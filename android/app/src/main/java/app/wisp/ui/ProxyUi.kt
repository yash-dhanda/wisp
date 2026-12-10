package app.wisp.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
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
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.HubState
import app.wisp.ProxyKind
import app.wisp.ProxyNet
import app.wisp.proxyForm
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The proxy every profile uses. Android's WebView has one proxy setting for the whole app and no per-profile one,
 * so this is the closest honest thing to a proxy per profile, and the dialog says so.
 */
@Composable
fun ProxyDialog(hub: Hub, onClose: () -> Unit) {
    val saved = remember { hub.proxySpec() }
    val hasPass = remember { hub.proxyHasPass() }
    val supported = remember { ProxyNet.supported() }
    var kind by remember { mutableStateOf(saved.kind) }
    var host by remember { mutableStateOf(saved.host) }
    var port by remember { mutableStateOf(if (saved.port > 0) saved.port.toString() else "") }
    var user by remember { mutableStateOf(saved.user) }
    var pass by remember { mutableStateOf("") } // never pre-filled: a saved password is not put on the screen
    var result by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    var testing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun test() {
        val f = proxyForm(kind, host, port, user, pass)
        val spec = f.spec?.let { hub.withSavedPass(it) }
        if (spec == null) { result = false to f.problem.orEmpty(); return }
        if (spec.kind == ProxyKind.None) { result = false to "Choose HTTP or SOCKS5 first."; return }
        testing = true
        result = null
        scope.launch {
            result = withContext(Dispatchers.IO) { ProxyNet.test(spec) } // a background thread: the test can take ten seconds
            testing = false
        }
    }

    fun save() {
        val f = proxyForm(kind, host, port, user, pass)
        val err = if (f.spec == null) f.problem else hub.setProxy(f.spec)
        if (err == null) onClose() else result = false to err
    }

    AlertDialog(
        onDismissRequest = onClose,
        title = { Text("Proxy for all profiles") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    "Android uses one proxy for every profile: its WebView cannot give each profile its own. " +
                        "The proxy applies to pages loaded after you save; a page already open may keep its old connection until it is reloaded. " +
                        "Downloads are fetched by Android's download manager and do not go through it.",
                    style = MaterialTheme.typography.bodySmall,
                )
                if (!supported) {
                    Text(
                        "This phone's Android System WebView cannot use a proxy. Update it from the Play Store.",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error,
                    )
                }
                Row(verticalAlignment = Alignment.CenterVertically) {
                    for ((k, label) in listOf(ProxyKind.None to "None", ProxyKind.Http to "HTTP", ProxyKind.Socks5 to "SOCKS5")) {
                        Row(Modifier.clickable { kind = k; result = null }.padding(end = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                            RadioButton(selected = kind == k, onClick = { kind = k; result = null })
                            Text(label)
                        }
                    }
                }
                if (kind != ProxyKind.None) {
                    OutlinedTextField(
                        value = host, onValueChange = { host = it; result = null }, singleLine = true,
                        label = { Text("Host") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = port, onValueChange = { port = it.filter { c -> c in '0'..'9' }.take(5); result = null }, singleLine = true,
                        label = { Text("Port") },
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = user, onValueChange = { user = it; result = null }, singleLine = true,
                        label = { Text("User name (optional)") },
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = pass, onValueChange = { pass = it; result = null }, singleLine = true,
                        label = { Text("Password (optional)") },
                        supportingText = { if (hasPass && pass.isEmpty() && user.trim() == saved.user) Text("A password is saved. Leave this empty to keep it.") },
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    if (kind == ProxyKind.Socks5) {
                        Text("Android cannot send a login to a SOCKS5 proxy, so leave the user name and password empty.", style = MaterialTheme.typography.bodySmall)
                    }
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        OutlinedButton(onClick = { test() }, enabled = !testing) { Text(if (testing) "Testing…" else "Test") }
                    }
                    Text(
                        "Test makes one request to example.com through the proxy. It checks the proxy, not WebView.",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                result?.let { (ok, text) ->
                    Text(text, style = MaterialTheme.typography.bodyMedium, color = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error)
                }
            }
        },
        confirmButton = { TextButton(enabled = !testing, onClick = { save() }) { Text("Save") } },
        dismissButton = { TextButton(onClick = onClose) { Text("Cancel") } },
    )
}

/** The Network part of the new-profile screen: one proxy for every profile, what it is now, and a way to change it. */
@Composable
fun NetworkRow(hub: Hub, s: HubState) {
    var open by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("Network", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
            Text(
                "Android uses one proxy for every profile. " + (s.proxy?.let { "Now: $it." } ?: "Now: none."),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        TextButton(onClick = { open = true }) { Text("Proxy") }
    }
    if (open) ProxyDialog(hub) { open = false }
}
