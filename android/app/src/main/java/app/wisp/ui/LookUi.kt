package app.wisp.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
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
import app.wisp.ProxyKind
import app.wisp.UserAgents
import app.wisp.validLang
import app.wisp.validTz

/** Which browser a profile says it is, and its language. Saving puts an awake profile to sleep and wakes it on the same page. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun LookDialog(hub: Hub, name: String, onDone: () -> Unit) {
    val now = remember { hub.lookOf(name) }
    var ua by remember { mutableStateOf(now.ua) }
    var lang by remember { mutableStateOf(now.lang) }
    var tz by remember { mutableStateOf(now.tz) }
    var rtc by remember { mutableStateOf(now.rtc) }
    val proxied = hub.proxyOf(name).kind != ProxyKind.None
    val ok = (lang.trim().isEmpty() || validLang(lang.trim())) && validTz(tz.trim())
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Identity of $name") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text("Browser the sites see", style = MaterialTheme.typography.labelLarge)
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    for (k in UserAgents.keys) FilterChip(selected = ua == k, onClick = { ua = k }, label = { Text(UserAgents.label(k)) })
                }
                OutlinedTextField(
                    value = lang, onValueChange = { lang = it }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), singleLine = true, isError = lang.trim().isNotEmpty() && !validLang(lang.trim()),
                    label = { Text("Language, like en-US") }, placeholder = { Text("Empty: the phone's") },
                    modifier = Modifier.padding(top = 4.dp),
                )
                Text(
                    "The language is what a page's scripts read. The language the phone sends with each request stays the phone's.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                Text("Timezone pages see", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(selected = tz == "", onClick = { tz = "" }, label = { Text("Phone's") })
                    if (proxied) FilterChip(selected = tz == "auto", onClick = { tz = "auto" }, label = { Text("Follow proxy") })
                }
                OutlinedTextField(
                    value = if (tz == "" || tz == "auto") "" else tz, onValueChange = { tz = it.trim() }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), singleLine = true, isError = !validTz(tz.trim()),
                    label = { Text("Other, like Europe/Paris") },
                )
                if (tz == "auto") Text(
                    if (now.tzAuto.isNotEmpty()) "Now ${now.tzAuto}, from where the proxy comes out." else "Found when you save, from where the proxy comes out.",
                    style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
                if (proxied) TextButton(onClick = { hub.matchProxy(name); onDone() }) { Text("Look up the proxy's timezone now") }
                Text("WebRTC", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(top = 8.dp))
                if (proxied) {
                    Text(
                        "Off while this profile has a proxy. A page could otherwise reach a relay server from the phone's own address, around the proxy. So video calls do not work here. Once this profile has been open they do not work in the other profiles either, until wisp starts again without opening a profile with a proxy.",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                } else {
                    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        FilterChip(selected = rtc == "", onClick = { rtc = "" }, label = { Text("Normal") })
                        FilterChip(selected = rtc == "off", onClick = { rtc = "off" }, label = { Text("Off") })
                    }
                    Text(
                        "WebRTC can show a page the phone's own address. Off removes it, and video calls stop working. With a proxy it is always off, and calls then stop in every profile.",
                        style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(enabled = ok, onClick = {
                val next = now.copy(ua = ua, lang = lang.trim(), tz = tz.trim(), rtc = rtc)
                if (next != now) hub.setLook(name, next)
                if (next.tz == "auto" && next.tzAuto.isEmpty()) hub.matchProxy(name)
                onDone()
            }) { Text("Save") }
        },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}
