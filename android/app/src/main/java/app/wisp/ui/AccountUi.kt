package app.wisp.ui

import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import app.wisp.AccountState
import app.wisp.Hub
import app.wisp.SCRIPT_BUTTON_ABOUT
import app.wisp.plural

private const val WARNING = "Anyone who logs in to this account gets all your profiles, already signed in to your sites. Do not share it."
private const val STAYS = "Downloads do not travel, and sites that keep their login in IndexedDB (WhatsApp Web, for one) ask to sign in again. Sites may also ask when a login appears on another kind of device."

/** Whether wisp may be used now, or the account screen is in front. */
fun accountGate(a: AccountState) = !a.active || a.recovery != null || a.busy != null || a.unsaved.isNotEmpty()

@Composable
private fun Title(text: String) = Text(text, style = MaterialTheme.typography.headlineSmall, modifier = Modifier.semantics { heading() })

@Composable
private fun Note(text: String) = Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)

@Composable
private fun Danger(text: String) = Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.errorContainer), modifier = Modifier.fillMaxWidth()) {
    Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onErrorContainer, modifier = Modifier.padding(12.dp))
}

@Composable
private fun Field(label: String, value: String, secret: Boolean = false, onChange: (String) -> Unit) {
    OutlinedTextField(
        value, onChange, label = { Text(label) }, singleLine = true, modifier = Modifier.fillMaxWidth(),
        visualTransformation = if (secret) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.None, autoCorrectEnabled = false, keyboardType = if (secret) KeyboardType.Password else KeyboardType.Ascii),
    )
}

/** The whole screen when nobody is logged in, and while logging in or out. */
@Composable
fun AccountScreen(hub: Hub, a: AccountState, profiles: Int, onCopy: (String) -> Unit) {
    val account = hub.account
    var page by rememberSaveable { mutableStateOf("") }
    var user by rememberSaveable { mutableStateOf(a.user.orEmpty()) }
    var password by remember { mutableStateOf("") }
    var again by remember { mutableStateOf("") }
    var code by remember { mutableStateOf("") }
    BackHandler(page.isNotEmpty() && a.busy == null) { page = "" }
    Surface(Modifier.fillMaxSize()) {
        Column(Modifier.systemBarsPadding().imePadding().verticalScroll(rememberScrollState()).padding(24.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            val recovery = a.recovery
            when {
                recovery != null -> {
                    var saved by rememberSaveable { mutableStateOf(false) }
                    Title("Your recovery code")
                    Note("It is shown only now. If you forget the password, this code is the only way back in. Keep it somewhere safe.")
                    SelectionContainer { Text(recovery.split('-').chunked(4).joinToString("\n") { it.joinToString("-") }, style = MaterialTheme.typography.titleLarge, fontFamily = FontFamily.Monospace) }
                    OutlinedButton(onClick = { onCopy(recovery) }) { Text("Copy") }
                    Row(Modifier.fillMaxWidth().toggleable(saved, role = Role.Checkbox) { saved = it }, verticalAlignment = Alignment.CenterVertically) {
                        Checkbox(saved, null)
                        Text("I saved it", Modifier.padding(start = 12.dp))
                    }
                    Button(onClick = { account.recoverySaved() }, enabled = saved && a.busy == null, modifier = Modifier.fillMaxWidth()) { Text("Continue") }
                }
                a.unsaved.isNotEmpty() -> {
                    Title("Not saved yet")
                    Danger("Changes are not saved for: ${a.unsaved.joinToString()}. Logging out removes them from this phone.")
                    Button(onClick = { account.logOut() }, modifier = Modifier.fillMaxWidth()) { Text("Try again") }
                    OutlinedButton(onClick = { account.logOut(force = true) }, modifier = Modifier.fillMaxWidth()) { Text("Log out anyway") }
                    TextButton(onClick = { account.keepProfiles() }) { Text("Cancel") }
                }
                a.busy != null -> {
                    Title(a.busy)
                    LinearProgressIndicator(Modifier.fillMaxWidth())
                }
                page == "" -> {
                    Title("wisp")
                    val moved = a.movedTo
                    if (moved != null) Text("You logged in on $moved, so your profiles moved there.")
                    else if (a.again) Text("Log in again. Your profiles are still on this phone.")
                    else if (profiles > 0) Text("Make an account to keep using wisp. Your ${plural(profiles, "profile")} ${if (profiles == 1) "moves" else "move"} into it, and you can log in with the same username and password on your other devices.")
                    else Note("Your profiles belong to your account, and are there on every device you log in on.")
                    if (a.kept.isNotEmpty()) Danger("Changed here since the last backup, so they stay on this phone: ${a.kept.joinToString()}. Log in here again to save them.")
                    Spacer(Modifier.height(4.dp))
                    if (moved != null || a.again) {
                        Button(onClick = { page = "in" }, modifier = Modifier.fillMaxWidth()) { Text("Log in") }
                    } else {
                        Button(onClick = { page = "new" }, modifier = Modifier.fillMaxWidth()) { Text("Make an account") }
                        OutlinedButton(onClick = { page = "in" }, modifier = Modifier.fillMaxWidth()) { Text("Log in") }
                    }
                }
                else -> {
                    val new = page == "new"
                    val forgot = page == "forgot"
                    Title(if (new) "Make an account" else if (forgot) "Forgot the password" else "Log in")
                    Danger(WARNING)
                    if (forgot) Note("What your other device has not backed up is not in the account.")
                    else if (!new) Note("Press Back up on your other device first.")
                    Field("Username", user) { user = it }
                    if (forgot) Field("Recovery code", code) { code = it }
                    Field(if (forgot) "New password" else "Password", password, secret = true) { password = it }
                    if (new || forgot) Field("Password again", again, secret = true) { again = it }
                    if (new) Note("3 to 32 of a-z, 0-9, . _ - for the name. 10 characters or more for the password.")
                    val differ = (new || forgot) && again.isNotEmpty() && again != password
                    if (differ) Text("The two passwords differ.", color = MaterialTheme.colorScheme.error)
                    a.error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                    if (!forgot) {
                        val state by hub.state.collectAsState()
                        Toggle("Have the script button", "wisp has a script button by the page's controls. $SCRIPT_BUTTON_ABOUT", state.scriptButton) { hub.setScriptButton(it) }
                    }
                    Button(
                        onClick = { if (new) account.signUp(user, password) else if (forgot) account.recover(user, code, password) else account.logIn(user, password) },
                        enabled = user.isNotBlank() && password.isNotEmpty() && (!(new || forgot) || again == password) && (!forgot || code.isNotBlank()),
                        modifier = Modifier.fillMaxWidth(),
                    ) { Text(if (new) "Make account" else if (forgot) "Set password and log in" else "Log in") }
                    if (page == "in") TextButton(onClick = { page = "forgot" }) { Text("Forgot the password?") }
                    TextButton(onClick = { page = "" }) { Text("Back") }
                    Note(STAYS)
                }
            }
        }
    }
}

/** Settings, Account. */
@Composable
fun AccountDialog(hub: Hub, a: AccountState, onDone: () -> Unit) {
    var page by remember { mutableStateOf("") }
    var old by remember { mutableStateOf("") }
    var new by remember { mutableStateOf("") }
    var said by remember { mutableStateOf<String?>(null) }
    var syncing by remember { mutableStateOf(false) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text("Account") },
        confirmButton = { TextButton(onClick = onDone) { Text("Done") } },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                when (page) {
                    "" -> {
                        Text(a.user.orEmpty(), style = MaterialTheme.typography.titleMedium)
                        Note("This device: ${android.os.Build.MODEL}")
                        Note(if (a.synced == 0L) "Not backed up yet" else "Last backed up ${DateUtils.getRelativeTimeSpanString(a.synced)}")
                        hub.account.notBackedUp().takeIf { it.isNotEmpty() }?.let { Note("Only on this device until backed up: ${it.joinToString()}") }
                        a.syncError?.let { Text(it, color = MaterialTheme.colorScheme.error) }
                        OutlinedButton(onClick = { syncing = true; said = null; hub.account.sync { syncing = false; said = it ?: "Backed up." } }, enabled = !syncing, modifier = Modifier.fillMaxWidth()) { Text(if (syncing) "Backing up…" else "Back up") }
                        OutlinedButton(onClick = { said = null; page = "password" }, modifier = Modifier.fillMaxWidth()) { Text("Change password") }
                        OutlinedButton(onClick = { said = null; page = "out" }, modifier = Modifier.fillMaxWidth()) { Text("Log out") }
                        TextButton(onClick = { said = null; old = ""; page = "delete" }) { Text("Delete account", color = MaterialTheme.colorScheme.error) }
                    }
                    "password" -> {
                        Field("Password now", old, secret = true) { old = it }
                        Field("New password", new, secret = true) { new = it }
                        Button(onClick = { hub.account.changePassword(old, new) { why -> said = why ?: "Password changed."; if (why == null) { old = ""; new = ""; page = "" } } }, enabled = old.isNotEmpty() && new.isNotEmpty()) { Text("Change") }
                        TextButton(onClick = { page = "" }) { Text("Back") }
                    }
                    "out" -> {
                        Note("wisp backs your profiles up to the account, then removes them from this phone.")
                        Note(STAYS)
                        Button(onClick = { onDone(); hub.account.logOut() }) { Text("Log out") }
                        TextButton(onClick = { page = "" }) { Text("Back") }
                    }
                    "delete" -> {
                        Danger("The account and everything it holds on the server is erased at once. The profiles on this phone stay.")
                        Field("Password", old, secret = true) { old = it }
                        Button(onClick = { hub.account.deleteAccount(old) { why -> if (why == null) onDone() else said = why } }, enabled = old.isNotEmpty()) { Text("Delete for good") }
                        TextButton(onClick = { page = "" }) { Text("Back") }
                    }
                }
                said?.let { Text(it) }
            }
        },
    )
}
