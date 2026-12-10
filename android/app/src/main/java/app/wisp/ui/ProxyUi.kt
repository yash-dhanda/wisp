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
import app.wisp.ProxySpec
import app.wisp.proxyLabel
import app.wisp.proxyForm
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * One profile's proxy. `name` is the profile, or null while it is being created (then `initial` is the draft and `onSave`
 * keeps it). Traffic goes through wisp's local forwarder, which dials this proxy for this profile only.
 */
@Composable
fun ProxyDialog(hub: Hub, name: String?, initial: ProxySpec, onSave: (ProxySpec) -> String?, onClose: () -> Unit) {
    val saved = initial
    val hasPass = remember { name != null && hub.proxyHasPass(name) }
    val supported = remember { ProxyNet.supported() }
    var kind by remember { mutableStateOf(saved.kind) }
    var host by remember { mutableStateOf(saved.host) }
    var port by remember { mutableStateOf(if (saved.port > 0) saved.port.toString() else "") }
    var user by remember { mutableStateOf(saved.user) }
    var pass by remember { mutableStateOf(initial.pass) } // a saved password is never put on the screen; only a draft keeps what was typed
    var result by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    var testing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    fun test() {
        val f = proxyForm(kind, host, port, user, pass)
        val spec = f.spec?.let { sp -> if (name != null) hub.withSavedPass(name, sp) else sp }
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
        val err = if (f.spec == null) f.problem else onSave(f.spec)
        if (err == null) onClose() else result = false to err
    }

    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(if (name != null) "Proxy for $name" else "Proxy for this profile") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(
                    "Only this profile uses this proxy. wisp routes its pages through a small helper inside the app that dials the proxy. " +
                        "Saving puts an awake profile to sleep and wakes it again. " +
                        "Downloads are fetched by Android's download manager and do not go through it. " +
                        "Secure sites need WebView to answer the helper's login; if pages fail with a proxy error, this WebView may not do that.",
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

/**
 * The Network part of a profile: what its proxy is now and a way to change it. For a profile being created (`name` null)
 * the choice is the draft `spec`; for an existing one it is saved at once.
 */
@Composable
fun NetworkRow(hub: Hub, s: HubState, name: String?, spec: ProxySpec, onDraft: (ProxySpec) -> Unit) {
    var open by remember { mutableStateOf(false) }
    val now = if (name != null) s.proxies[name] else proxyLabel(spec)
    Row(Modifier.fillMaxWidth().padding(start = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f)) {
            Text("Network", style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
            Text(
                "Proxy for this profile: " + (now ?: "none"),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        TextButton(onClick = { open = true }) { Text("Proxy") }
    }
    if (open) {
        ProxyDialog(hub, name, if (name != null) hub.proxyOf(name) else spec, { new -> if (name != null) hub.setProxy(name, new) else { onDraft(new); null } }) { open = false }
    }
}
