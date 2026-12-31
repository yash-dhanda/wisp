package app.wisp.ui

import android.text.format.DateUtils
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.FilterChip
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import app.wisp.Hub
import app.wisp.ProxyKind
import app.wisp.ShareChoice
import app.wisp.ShareIn
import app.wisp.ShareMany
import app.wisp.ShareOut
import app.wisp.hostOf
import app.wisp.plural

@Composable
private fun Warning(text: String) {
    Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer), modifier = Modifier.fillMaxWidth()) {
        Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.padding(12.dp))
    }
}

@Composable
private fun Toggle(title: String, detail: String, on: Boolean, enabled: Boolean, onChange: (Boolean) -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(enabled = enabled) { onChange(!on) }, verticalAlignment = Alignment.CenterVertically) {
        Column(Modifier.weight(1f).padding(end = 12.dp)) {
            Text(title, fontWeight = FontWeight.Medium)
            Text(detail, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        Switch(checked = on, onCheckedChange = onChange, enabled = enabled)
    }
}

@Composable
private fun Small(text: String) = Text(text, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun Working(text: String) {
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) { Text(text); LinearProgressIndicator(Modifier.fillMaxWidth()) }
}

/** Share a whole profile: what goes along, the warning, then the link. Nothing leaves the phone before "Make link". */
@Composable
fun ShareDialog(hub: Hub, o: ShareOut, onCopy: (String) -> Unit, onSend: (String) -> Unit) {
    var choice by remember { mutableStateOf(ShareChoice()) }
    var trusted by remember { mutableStateOf(false) }
    val busy = o.busy != null
    val link = o.link
    val ctx = LocalContext.current
    AlertDialog(
        onDismissRequest = { if (!busy && link == null) hub.sharing.close() }, // a link is not lost to a stray tap
        title = { Text(when { o.cancelled -> "Link cancelled"; link != null -> "The link to ${o.profile} is ready"; else -> "Share ${o.profile}" }) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (o.cancelled) Text("Nobody can open it any more, and the profile is gone from the server.")
                else if (link != null) {
                    SelectionContainer { Text(link, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace) }
                    Text("It opens once, until ${DateUtils.formatDateTime(ctx, o.expires, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_ALL)}. Anyone who has the link can be the one to open it, so send it privately.")
                    if (o.summary.isNotEmpty()) Small("In it: ${o.summary}.")
                    Small("You can cancel it while this window is open. After someone has opened it, only the sites themselves can end their access: sign out of all devices there, or change the password.")
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedButton(onClick = { onSend(link) }, enabled = !busy) { Text("Send") }
                        OutlinedButton(onClick = { onCopy(link) }, enabled = !busy) { Text("Copy") }
                    }
                } else {
                    if (choice.logins) Warning("Whoever opens this link is signed in to your accounts as you, without needing your password. They can read, post and change things there.")
                    Toggle("Logins", "Cookies and what sites saved in this profile", choice.logins, !busy) { choice = choice.copy(logins = it) }
                    Toggle("History", "The last pages this profile visited", choice.history, !busy) { choice = choice.copy(history = it) }
                    if (o.hasProxy) Toggle("Proxy", if (choice.proxy) "Its address, user name and password" else "Without it, their copy loads nothing until they set a proxy", choice.proxy, !busy) { choice = choice.copy(proxy = it) }
                    Text("The link works for", fontWeight = FontWeight.Medium)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        for ((h, t) in listOf(1 to "1 hour", 24 to "1 day", 168 to "7 days")) FilterChip(selected = choice.hours == h, onClick = { choice = choice.copy(hours = h) }, enabled = !busy, label = { Text(t) })
                    }
                    Small(
                        "The profile is encrypted on this phone. The server never gets the key, hands the profile out once, and deletes it then or when time is up. " +
                            "Your scripts and bookmarks are not included. A few sites, like WhatsApp Web, will still ask them to sign in.",
                    )
                    Row(Modifier.clickable(enabled = !busy) { trusted = !trusted }, verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = trusted, onCheckedChange = { trusted = it }, enabled = !busy)
                        Text("I trust the person who gets this link")
                    }
                }
                o.busy?.let { Working(it) }
                o.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            if (o.cancelled || link != null) TextButton(onClick = { hub.sharing.close() }, enabled = !busy) { Text("Done") }
            else TextButton(onClick = { hub.sharing.create(choice) }, enabled = trusted && !busy) { Text("Make link") }
        },
        dismissButton = {
            if (link != null) TextButton(onClick = { hub.sharing.cancelLink() }, enabled = !busy) { Text("Cancel link", color = MaterialTheme.colorScheme.error) }
            else if (!o.cancelled) TextButton(onClick = { hub.sharing.close() }) { Text("Cancel") }
        },
    )
}

/** Share several profiles: what goes along, one warning, then a link for each as they are made. */
@Composable
fun ShareManyDialog(hub: Hub, m: ShareMany, onCopy: (String) -> Unit) {
    var choice by remember { mutableStateOf(ShareChoice()) }
    var trusted by remember { mutableStateOf(false) }
    val busy = m.busy != null
    val left = m.allLinks()
    val ctx = LocalContext.current
    AlertDialog(
        onDismissRequest = { if (!m.started) hub.sharing.close() }, // links are not lost to a stray tap
        title = { Text(if (!m.started) "Share ${m.names.size} profiles" else if (busy) "Making links" else "Your links") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (!m.started) {
                    Warning(
                        (if (choice.logins) "Whoever opens these links is signed in to your accounts as you, without needing your password, in " else "You are about to share ") +
                            "these ${m.names.size} profiles: ${m.names.joinToString()}.",
                    )
                    Toggle("Logins", "Cookies and what sites saved in each profile", choice.logins, true) { choice = choice.copy(logins = it) }
                    Toggle("History", "The last pages each profile visited", choice.history, true) { choice = choice.copy(history = it) }
                    if (m.hasProxy) Toggle("Proxy", if (choice.proxy) "Each proxy's address, user name and password" else "Without it, a proxied copy loads nothing until they set a proxy", choice.proxy, true) { choice = choice.copy(proxy = it) }
                    Text("The links work for", fontWeight = FontWeight.Medium)
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        for ((h, t) in listOf(1 to "1 hour", 24 to "1 day", 168 to "7 days")) FilterChip(selected = choice.hours == h, onClick = { choice = choice.copy(hours = h) }, label = { Text(t) })
                    }
                    Small("Each profile gets a link of its own. The server takes 5 new links a minute, so more than five takes a while.")
                    Row(Modifier.clickable { trusted = !trusted }, verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(checked = trusted, onCheckedChange = { trusted = it })
                        Text("I trust the person who gets these links")
                    }
                } else {
                    for (r in m.rows) Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                        Text(r.name, fontWeight = FontWeight.SemiBold)
                        if (r.cancelled) Small("Link cancelled. Nobody can open it any more.")
                        else r.link?.let { link ->
                            SelectionContainer { Text(link, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace) }
                            Small("Opens once, until ${DateUtils.formatDateTime(ctx, r.expires, DateUtils.FORMAT_SHOW_DATE or DateUtils.FORMAT_SHOW_TIME or DateUtils.FORMAT_ABBREV_ALL)}." + if (r.summary.isNotEmpty()) " In it: ${r.summary}." else "")
                        }
                        r.error?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
                    }
                    if (!busy && left.isNotEmpty()) Small("Send them privately. You can cancel them while this window is open.")
                }
                m.busy?.let { Working(it) }
                m.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = {
            if (!m.started) TextButton(onClick = { hub.sharing.createMany(choice) }, enabled = trusted) { Text("Make links") }
            else if (busy) TextButton(onClick = { hub.sharing.stopMany() }) { Text("Stop") }
            else {
                if (left.isNotEmpty()) TextButton(onClick = { onCopy(left) }) { Text("Copy all") }
                TextButton(onClick = { hub.sharing.close() }) { Text("Done") }
            }
        },
        dismissButton = {
            if (!m.started) TextButton(onClick = { hub.sharing.close() }) { Text("Cancel") }
            else if (!busy && left.isNotEmpty()) TextButton(onClick = { hub.sharing.cancelMany() }) { Text("Cancel links", color = MaterialTheme.colorScheme.error) }
        },
    )
}

/** A share link was opened: ask, fetch, show what is inside, and only then add it. */
@Composable
fun SharedDialog(hub: Hub, i: ShareIn) {
    val got = i.got
    val busy = i.busy != null
    AlertDialog(
        onDismissRequest = { if (!busy && got == null && !i.taken && i.of == 1) hub.sharing.dismiss() }, // with more to come, a stray tap skips none
        title = { Text((if (got != null) "Add the profile ${got.name}?" else if (i.error != null) "Could not open the link" else "Open a shared profile?") + if (i.of > 1) " (${i.at} of ${i.of})" else "") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                if (got != null) {
                    val sites = got.sites()
                    if (sites.isNotEmpty()) {
                        Warning("You will be signed in as the person who sent this. They can see what you do in these accounts, so do not enter your own passwords or cards there.")
                        Text("${plural(got.cookies.size, "cookie")} for ${plural(sites.size, "site")}: " + sites.take(8).joinToString() + if (sites.size > 8) " and ${sites.size - 8} more" else "")
                    } else Text("It has no logins in it.")
                    if (got.history.isNotEmpty()) Text("${plural(got.history.size, "page")} of history")
                    if (got.proxy.kind != ProxyKind.None) Text("Its pages go through the sender's proxy, ${got.proxy.host}. Whoever runs it sees which sites you open.")
                    else if (got.locked) Text("It used a proxy that is not included. It loads nothing until you set one, or choose None, in its Network settings.")
                    Small("It becomes a profile of its own and cannot reach your other profiles.")
                } else if (i.error == null) {
                    Text("Someone sent you a wisp profile. You see what is in it before anything is added.")
                    Small("The link works once, and opening it uses it up. wisp gets it straight from browser.yashnas.xyz, not through a profile's proxy.")
                }
                i.busy?.let { Working(it) }
                i.error?.let { Text(it, color = if (got != null) MaterialTheme.colorScheme.error else MaterialTheme.colorScheme.onSurface) }
            }
        },
        confirmButton = {
            if (got != null) TextButton(onClick = { hub.sharing.accept() }, enabled = !busy) { Text("Add profile") }
            else if (i.error != null) { if (!i.taken) TextButton(onClick = { hub.sharing.fetch() }, enabled = !busy) { Text("Try again") } }
            else TextButton(onClick = { hub.sharing.fetch() }, enabled = !busy) { Text("Open") }
        },
        dismissButton = { TextButton(onClick = { hub.sharing.dismiss() }, enabled = !busy || got == null) { Text(if (got != null || i.taken) "Throw away" else "Not now") } },
    )
}

/** Put cookies from somewhere else into a profile. */
@Composable
fun CookiesDialog(hub: Hub, name: String, here: String, onDone: () -> Unit) {
    var text by remember { mutableStateOf("") }
    var site by remember { mutableStateOf(hostOf(here)?.let { if (here.startsWith("http://")) "http://$it" else it }.orEmpty()) }
    var error by remember { mutableStateOf<String?>(null) }
    val plain = text.trim().let { it.isNotEmpty() && it[0] != '[' && it[0] != '{' && '\t' !in it }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Import cookies into $name") },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("Paste cookies from an extension like Cookie-Editor (JSON), a cookies.txt file, or a plain name=value; list.")
                OutlinedTextField(
                    value = text, onValueChange = { text = it; error = null }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), minLines = 5, maxLines = 9,
                    textStyle = MaterialTheme.typography.bodySmall.copy(fontFamily = FontFamily.Monospace), modifier = Modifier.fillMaxWidth(),
                )
                if (plain) OutlinedTextField(value = site, onValueChange = { site = it; error = null }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), singleLine = true, label = { Text("Site these belong to") }, modifier = Modifier.fillMaxWidth())
                Small("Cookies sign this profile in as whoever they came from. Cookies it already has with the same names are replaced.")
                error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
            }
        },
        confirmButton = { TextButton(onClick = { error = hub.importCookies(name, text, site); if (error == null) onDone() }, enabled = text.isNotBlank()) { Text("Import") } },
        dismissButton = { TextButton(onClick = onDone) { Text("Cancel") } },
    )
}

/** Bring a profile in: from a share link, or from a file. */
@Composable
fun ImportDialog(hub: Hub, onFile: () -> Unit, onDone: () -> Unit) {
    var text by remember { mutableStateOf("") }
    var bad by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Import a profile") },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(value = text, onValueChange = { text = it; bad = false }, keyboardOptions = KeyboardOptions(autoCorrectEnabled = false), label = { Text("Share link") }, maxLines = 3, isError = bad, modifier = Modifier.fillMaxWidth())
                if (bad) Text("That is not a whole wisp share link. Copy all of it, the part after # too.", color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                Small("Or choose a file saved with Export to a file. Files hold settings and history, not logins.")
            }
        },
        confirmButton = { TextButton(onClick = { if (hub.sharing.offer(text)) onDone() else bad = true }, enabled = text.isNotBlank()) { Text("Open link") } },
        dismissButton = { TextButton(onClick = { onDone(); onFile() }) { Text("Choose a file") } },
    )
}
