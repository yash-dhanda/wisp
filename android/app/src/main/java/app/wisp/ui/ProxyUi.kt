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
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilterChip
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
import app.wisp.Upstream
import app.wisp.parsePastedProxy
import app.wisp.proxyForm
import app.wisp.proxyHost
import app.wisp.proxyLabel
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

private enum class Pick(val label: String, val kind: ProxyKind?) {
    Auto("Auto", null), Http("HTTP", ProxyKind.Http), Socks5("SOCKS5", ProxyKind.Socks5), None("None", ProxyKind.None),
}

/**
 * One profile's proxy. `name` is the profile, or null while it is being created (then `initial` is the draft and `onSave`
 * keeps it). Traffic goes through wisp's local forwarder, which dials this proxy for this profile only.
 */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ProxyDialog(hub: Hub, name: String?, initial: ProxySpec, onSave: (ProxySpec) -> String?, onClose: () -> Unit) {
    val saved = initial
    val hasPass = remember { name != null && hub.proxyHasPass(name) }
    val supported = remember { ProxyNet.supported() }
    var pick by remember { mutableStateOf(when (saved.kind) { ProxyKind.Http -> Pick.Http; ProxyKind.Socks5 -> Pick.Socks5; ProxyKind.None -> Pick.Auto }) }
    var host by remember { mutableStateOf(saved.host) }
    var port by remember { mutableStateOf(if (saved.port > 0) saved.port.toString() else "") }
    var user by remember { mutableStateOf(saved.user) }
    var pass by remember { mutableStateOf(initial.pass) } // a saved password is never put on the screen; only a draft keeps what was typed
    var result by remember { mutableStateOf<Pair<Boolean, String>?>(null) }
    var testing by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()

    /** A pasted line like socks5://user:pass@1.2.3.4:1080 or 1.2.3.4:8080:user:pass fills every field. False if `text` is not one. */
    fun fillFromPasted(text: String): Boolean {
        val pasted = (if (proxyHost(text) == null) parsePastedProxy(text) else null) ?: return false
        host = pasted.host; port = pasted.port
        if (pasted.user.isNotEmpty()) { user = pasted.user; pass = pasted.pass }
        when (pasted.kind) { ProxyKind.Http -> pick = Pick.Http; ProxyKind.Socks5 -> pick = Pick.Socks5; else -> {} }
        return true
    }

    /** Only a paste (more than one character at once) is split into fields; typing "1.2.3.4:" must not jump around. Test and Save split what was typed. */
    fun hostTyped(text: String) {
        result = null
        if (text.length - host.length > 1 && fillFromPasted(text)) return
        host = text
    }

    /**
     * Test (`save` false) or save (`save` true). With Auto the proxy is asked what it speaks first. Nothing typed under Auto
     * means no proxy.
     */
    fun go(save: Boolean) {
        fillFromPasted(host)
        if (pick == Pick.None || (pick == Pick.Auto && host.isBlank() && port.isBlank())) {
            if (!save) { result = false to "Type the proxy's host and port first."; return }
            val err = onSave(ProxySpec())
            if (err == null) onClose() else result = false to err
            return
        }
        val f = proxyForm(pick.kind ?: ProxyKind.Http, host, port, user, pass)
        val typed = f.spec ?: run { result = false to f.problem.orEmpty(); return }
        if (save && pick.kind != null) {
            val err = onSave(typed)
            if (err == null) onClose() else result = false to err
            return
        }
        val full = if (name != null) hub.withSavedPass(name, typed) else typed // what is tested includes a saved password
        testing = true
        result = null
        scope.launch {
            // A background thread: detecting and testing can take many seconds.
            val found: ProxyKind? = pick.kind ?: try {
                withContext(Dispatchers.IO) { Upstream.detect(full.host, full.port, full.user, full.pass) }
            } catch (e: Exception) {
                result = false to ProxyNet.explain(e, full); testing = false; return@launch
            }
            if (found == null) {
                result = false to "Nothing on ${full.host}:${full.port} answers as an HTTP or SOCKS5 proxy."
                testing = false
                return@launch
            }
            val kindName = if (found == ProxyKind.Socks5) "SOCKS5" else "HTTP"
            if (save) {
                val err = onSave(typed.copy(kind = found))
                if (err == null) onClose() else result = false to err
            } else {
                val (ok, text) = withContext(Dispatchers.IO) { ProxyNet.test(full.copy(kind = found)) }
                result = ok to (if (pick.kind == null) "Found a $kindName proxy. $text" else text)
            }
            testing = false
        }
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
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (p in Pick.values()) FilterChip(selected = pick == p, onClick = { pick = p; result = null }, label = { Text(p.label) })
                }
                if (pick != Pick.None) {
                    OutlinedTextField(
                        value = host, onValueChange = { hostTyped(it) }, singleLine = true,
                        label = { Text("Host (or paste the whole proxy)") },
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
                        OutlinedButton(onClick = { go(false) }, enabled = !testing) { Text(if (testing) "Testing…" else "Test") }
                    }
                    result?.let { (ok, text) ->
                        Text(text, style = MaterialTheme.typography.bodyMedium, color = if (ok) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.error)
                    }
                    Text(
                        "Auto asks the proxy whether it speaks SOCKS5 or HTTP. Test makes one request to example.com through it. It checks the proxy, not WebView.",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        confirmButton = { TextButton(enabled = !testing, onClick = { go(true) }) { Text("Save") } },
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
