package app.wisp

import android.app.Application
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.util.Log
import androidx.webkit.ProfileStore
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.util.Base64
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicReference

/** What the screens show about the account. */
data class AccountState(
    val user: String? = null,
    /** Logged in on this phone and not replaced: wisp may be used. */
    val active: Boolean = false,
    /** The device that took over. The profiles moved there. */
    val movedTo: String? = null,
    /** What is being done, or null. */
    val busy: String? = null,
    val error: String? = null,
    /** Shown once, after making an account. */
    val recovery: String? = null,
    /** The server no longer knows this login: log in again. Nothing is removed. */
    val again: Boolean = false,
    val synced: Long = 0,
    val syncError: String? = null,
    /** Profiles that could not be saved, when logging out: a second yes removes them. */
    val unsaved: List<String> = emptyList(),
    /** After the profiles moved away: the ones changed since their last backup, which stay here. */
    val kept: List<String> = emptyList(),
)

/**
 * The account: who is logged in, and keeping the profiles the same as on the server, sealed with a key the server never gets.
 * The design, with every rule: docs/superpowers/specs/2026-12-30-accounts-design.md.
 *
 * Account requests go straight from the phone, never through a profile's proxy. Nothing about a key, a cookie or a profile's name
 * is logged. Public functions are for the main thread; the work runs one job at a time on its own thread.
 */
class Account(private val app: Application, private val context: Context, private val hub: Hub) {
    /** The tests on a device put a server of their own here. */
    internal var api = "https://browser.yashnas.xyz/api/account"
    /** Tests of the rest of wisp turn the login screen off. */
    internal var required = true

    private val main = Handler(Looper.getMainLooper())
    private val worker = Executors.newSingleThreadExecutor { r -> Thread(r, "wisp-account").apply { isDaemon = true } }
    private val prefs = app.getSharedPreferences("account", Context.MODE_PRIVATE)
    /** A new account's recovery code until the user has saved it, apart from the rest: logging in must not wipe it. */
    private val drafts = app.getSharedPreferences("account_draft", Context.MODE_PRIVATE)
    private val profiles get() = hub.profiles

    var state = AccountState(user = prefs.getString("user", null), active = prefs.contains("session"), synced = prefs.getLong("synced", 0), movedTo = prefs.getString("moved", null)); private set

    private var session: String? get() = secret("session"); set(v) = keep("session", v)
    private var data: ByteArray?
        get() = secret("data")?.let { Base64.getDecoder().decode(it) }
        set(v) = keep("data", v?.let { Base64.getEncoder().encodeToString(it) })

    private fun secret(k: String) = prefs.getString(k, null)?.let { Vault.unseal(it) }
    private fun keep(k: String, v: String?) { prefs.edit().apply { if (v == null) remove(k) else putString(k, Vault.seal(v)) }.commit() }

    private val device get() = "${Build.MANUFACTURER.replaceFirstChar { it.uppercase() }} ${Build.MODEL}".filter { it >= ' ' }.take(60)

    private class Draft(val user: String, val key: ByteArray, val code: ByteArray)

    private fun draft(): Draft? = drafts.getString("draft", null)?.let { Vault.unseal(it) }?.split('\n')?.takeIf { it.size == 3 }
        ?.let { Draft(it[0], Base64.getDecoder().decode(it[1]), Base64.getDecoder().decode(it[2])) }

    private fun keepDraft(d: Draft?) {
        drafts.edit().apply { if (d == null) remove("draft") else putString("draft", Vault.seal(listOf(d.user, Base64.getEncoder().encodeToString(d.key), Base64.getEncoder().encodeToString(d.code)).joinToString("\n"))) }.commit()
    }

    /** The draft, when it is the one of the account that is logged in. */
    private fun unseen(): Draft? = draft()?.takeIf { it.user == prefs.getString("user", null) && data?.contentEquals(it.key) == true }

    init {
        // wisp was stopped before the code was saved: it is shown again.
        if (session != null) unseen()?.let { state = state.copy(recovery = AccountCrypto.recoveryText(it.code)) }
        // wisp was stopped while logging out. Posted: the rest of wisp is still being made.
        if (prefs.contains(LEAVING)) main.post { finishLogOut() }
    }

    /** Take off the profiles of a log out that the server was told of. Main thread. */
    private fun finishLogOut() {
        val names = prefs.getStringSet(LEAVING, null) ?: return
        hub.forgetAccountProfiles(names.filter(profiles::exists))
        clearState() // the mark goes with it
        state = AccountState()
        hub.publish()
    }

    private fun show(change: (AccountState) -> AccountState) {
        val apply = { state = change(state); hub.publish() }
        if (Looper.myLooper() == Looper.getMainLooper()) apply() else main.post(apply)
    }

    // ---- what the user asks ----

    fun signUp(typedUser: String, password: String) {
        val user = AccountCrypto.user(typedUser) ?: return show { it.copy(error = "A username is 3 to 32 of a-z, 0-9, . _ -, starting with a letter or digit.") }
        if (password.length < AccountCrypto.PASSWORD_MIN) return show { it.copy(error = "A password needs ${AccountCrypto.PASSWORD_MIN} characters or more.") }
        job("Making your account...") {
            placeWaiting()
            val root = AccountCrypto.root(user, password)
            // The same ones again after a lost answer: the account that was made may be this one.
            val again = draft()?.takeIf { it.user == user }
            val d = again ?: Draft(user, AccountCrypto.random(32), AccountCrypto.random(20))
            keepDraft(d)
            val got = try {
                post(
                    "/new", "user" to user, "auth" to b64(AccountCrypto.auth(root)), "recovery_auth" to b64(AccountCrypto.recoveryAuth(d.code)),
                    "wrapped" to b64(AccountCrypto.wrapData(AccountCrypto.wrap(root), d.key)), "wrapped_recovery" to b64(AccountCrypto.wrapData(AccountCrypto.recoveryWrap(d.code), d.key)), "device" to device,
                )
            } catch (taken: Refused) {
                if (taken.status != 409) throw taken
                // Ours only if it opens with this password to the same key.
                val ours = again != null && runCatching {
                    val got = post("/login", "user" to user, "auth" to b64(AccountCrypto.auth(root)), "device" to device)
                    AccountCrypto.unwrap(AccountCrypto.wrap(root), bytes(got["wrapped"])).contentEquals(d.key).also { if (it) enter(user, got, AccountCrypto.wrap(root)) }
                }.getOrDefault(false)
                if (ours) return@job
                if (again == null) keepDraft(null)
                throw taken
            }
            signedIn(user, got["session"] as String, d.key)
            show { it.copy(recovery = AccountCrypto.recoveryText(d.code)) }
        }
    }

    /** The user has saved the recovery code: move the profiles in. */
    fun recoverySaved() { keepDraft(null); show { it.copy(recovery = null) }; sync() }

    fun logIn(typedUser: String, password: String) {
        val user = AccountCrypto.user(typedUser) ?: return show { it.copy(error = "The username or password is not right.") }
        job("Logging in...") {
            placeWaiting()
            val root = AccountCrypto.root(user, password)
            enter(user, post("/login", "user" to user, "auth" to b64(AccountCrypto.auth(root)), "device" to device), AccountCrypto.wrap(root))
        }
    }

    /** A forgotten password: the recovery code opens the data key, and `password` is the new one. */
    fun recover(typedUser: String, typedCode: String, password: String) {
        val user = AccountCrypto.user(typedUser) ?: return show { it.copy(error = "The username or recovery code is not right.") }
        val code = AccountCrypto.recoveryBytes(typedCode) ?: return show { it.copy(error = "A recovery code has 32 letters and digits.") }
        if (password.length < AccountCrypto.PASSWORD_MIN) return show { it.copy(error = "A password needs ${AccountCrypto.PASSWORD_MIN} characters or more.") }
        job("Checking the code...") {
            placeWaiting()
            val proof = b64(AccountCrypto.recoveryAuth(code))
            val opened = post("/recover/open", "user" to user, "recovery_auth" to proof)
            val key = AccountCrypto.unwrap(AccountCrypto.recoveryWrap(code), bytes(opened["wrapped_recovery"]))
            val root = AccountCrypto.root(user, password)
            val wrapped = AccountCrypto.wrapData(AccountCrypto.wrap(root), key)
            val got = post("/recover", "user" to user, "recovery_auth" to proof, "auth" to b64(AccountCrypto.auth(root)), "wrapped" to b64(wrapped), "device" to device)
            keepDraft(null) // they have the code: they just typed it
            enter(user, got, AccountCrypto.wrap(root))
        }
    }

    fun changePassword(old: String, new: String, done: (String?) -> Unit) {
        if (new.length < AccountCrypto.PASSWORD_MIN) return done("A password needs ${AccountCrypto.PASSWORD_MIN} characters or more.")
        val user = state.user ?: return
        background {
            val why = runCatching {
                val root = AccountCrypto.root(user, new)
                val auth = b64(AccountCrypto.auth(root))
                val wrapped = b64(AccountCrypto.wrapData(AccountCrypto.wrap(root), data!!))
                fun send(before: String) { post("/password", "old_auth" to before, "auth" to auth, "wrapped" to wrapped) }
                // Written down first: an answer that never comes, or wisp stopped while waiting, leaves it unknown which is in force.
                val unsure = prefs.getBoolean("password_unsure", false)
                prefs.edit().putBoolean("password_unsure", true).commit()
                try { send(b64(AccountCrypto.auth(AccountCrypto.root(user, old)))) }
                catch (e: Refused) {
                    if (e.status != 403 || !unsure) { if (e.status in 400..499 && !unsure) prefs.edit().remove("password_unsure").commit(); throw e }
                    // The change that got no answer may have been made: then this new password is the one it has now.
                    try { send(auth) } catch (again: Refused) { throw if (again.status == 403) e else again }
                }
                prefs.edit().remove("password_unsure").commit()
            }.exceptionOrNull()?.let(::words)
            main.post { done(why) }
        }
    }

    /** Everything on the server is erased. The profiles on this phone stay. */
    fun deleteAccount(password: String, done: (String?) -> Unit) {
        val user = state.user ?: return
        background {
            val why = runCatching {
                placeWaiting()
                request("DELETE", "", Json.write(mapOf("auth" to b64(AccountCrypto.auth(AccountCrypto.root(user, password))))).toString().toByteArray())
                onMain { for (n in profiles.names()) unlink(n); clearState(); keepDraft(null); state = AccountState(); hub.publish() }
            }.exceptionOrNull()?.let(::words)
            main.post { done(why) }
        }
    }

    /** Back up, then take the profiles off this phone. When that fails, `force` removes them all the same. */
    fun logOut(force: Boolean = false) = job("Saving your profiles...") {
        if (!force) {
            // When the server cannot be reached, only what changed since the last sync is in question.
            val left = runCatching { round() }.getOrElse { e ->
                val dirty = onMain { profiles.names().filter { !clean(it) || hub.isAwake(it) || text(it, "version") == null } }
                (dirty + listOfNotNull(BOOKMARKS.takeIf { sharedUnsaved() }, "deleted profiles".takeIf { gone().isNotEmpty() })).ifEmpty { if (profiles.names().isEmpty()) throw e else emptyList() }
            }
            if (left.isNotEmpty()) { show { it.copy(unsaved = left) }; return@job }
        }
        if (session == null) return@job // another device took over during that backup
        // Written down before the server is told: stopped in between, these must never join whoever logs in next.
        onMain { prefs.edit().putStringSet(LEAVING, profiles.names().toSet()).commit() }
        runCatching { request("POST", "/release") }
        releasing()
        onMain { finishLogOut() }
    }

    fun keepProfiles() = show { it.copy(unsaved = emptyList()) }

    fun sync(after: ((String?) -> Unit)? = null) {
        if (session == null) { after?.invoke("Not logged in."); return }
        background {
            val why = runCatching { round() }.fold({ if (it.isEmpty()) null else "Not saved: ${it.joinToString()}" }, ::words)
            show { it.copy(syncError = why) }
            if (after != null) main.post { after(why) }
        }
    }

    // ---- while wisp is in use ----

    private var wait = RETRY_MS
    private var shown = false

    /** One look each time wisp comes to the screen, tried again while it cannot be had. No timer backs anything up. */
    private val lookAgain: Runnable = object : Runnable {
        override fun run() {
            if (!shown || session == null) return
            background {
                val ok = runCatching { look() }
                ok.exceptionOrNull()?.let { e -> show { it.copy(syncError = words(e)) } }
                main.post {
                    if (ok.isSuccess) wait = RETRY_MS
                    else { main.removeCallbacks(this); main.postDelayed(this, wait); wait = minOf(wait * 2, MAX_WAIT_MS) }
                }
            }
        }
    }

    /** wisp came to the screen, or left it. Leaving is when it backs up, if something changed. */
    fun foreground(on: Boolean) {
        shown = on
        main.removeCallbacks(lookAgain)
        wait = RETRY_MS
        if (on) main.post(lookAgain)
        else if (session != null && state.recovery == null) background {
            if (session == null || !changed()) return@background
            val why = runCatching { round() }.fold({ if (it.isEmpty()) null else "Not saved: ${it.joinToString()}" }, ::words)
            show { it.copy(syncError = why) }
        }
    }

    private fun changed() = gone().isNotEmpty() || onMain { profiles.names().any { !clean(it) || hub.isAwake(it) || text(it, "version") == null } } || sharedUnsaved()

    /** What is only on this device, for Settings. An open profile is read again at the next backup. */
    fun notBackedUp(): List<String> = profiles.names().filter { text(it, "version") == null || file(it, "unsent").exists() || !hub.isAwake(it) && !clean(it) }

    /** Has another device taken over? A login whose profiles are not all here yet goes on getting them. */
    private fun look() {
        if (session == null) return
        if (!prefs.getBoolean("joined", false)) { round(); return }
        takenOverBy()?.let { replaced(it) }
    }

    // ---- what the rest of wisp tells the account ----

    private fun file(name: String, f: String) = profiles.fileOf(name, "account_$f")
    private fun text(name: String, f: String) = file(name, f).takeIf { it.isFile }?.readText()?.trim()
    private fun clean(name: String) = file(name, "clean").exists()

    /** The profile was used or changed: the next backup reads it again. */
    fun touched(name: String) { if (profiles.exists(name)) { file(name, "clean").delete(); file(name, "sending").delete() } }

    /** The server has what was read: the mark of a send that nothing disturbed now says the profile is backed up. */
    private fun backedUp(name: String) { file(name, "sending").renameTo(file(name, "clean")) }

    /** The user deletes a profile: the server is told at the next sync. */
    fun deleting(name: String) {
        val id = text(name, "id") ?: return
        val version = text(name, "version")
        val sent = text(name, "sent").orEmpty() // on its way, or its answer got lost: it may be on the server
        if (version == null && sent.isEmpty()) return
        prefs.edit().putStringSet("gone", gone() + ("$id:${version ?: 0}" + if (sent.isEmpty()) "" else ":$sent")).commit()
    }

    private fun gone(): Set<String> = prefs.getStringSet("gone", emptySet()).orEmpty()

    /** Its logins have arrived but are not in its browser yet. */
    fun pending(name: String) = profiles.exists(name) && file(name, "pending").exists()

    /**
     * The record this phone keeps of `name`, opened; null when there is none, or it does not open. Throws when it cannot be read
     * now: what is built without it would replace the account's with less.
     */
    private fun record(name: String): String? {
        val kept = file(name, "record")
        if (!kept.exists()) return null
        val sealed = kept.readBytes()
        val key = readKey()
        val version = text(name, "sealed")?.toLongOrNull() ?: return null
        return listOf("id", "record_id").firstNotNullOfOrNull { at ->
            val id = text(name, at) ?: return@firstNotNullOfOrNull null
            runCatching { String(AccountCrypto.openRecord(key, id, version, sealed)) }.getOrNull()
        }
    }

    private fun readKey() = data ?: throw IOException("This phone could not read the account's key just now.")

    internal fun keyForTest() = data

    internal fun forgetForTest() { clearState(); keepDraft(null); state = AccountState() }

    /** A test stops wisp here, with the server told and the profiles not yet taken off. */
    internal var releasing: () -> Unit = {}

    /** A test looks at a profile just after a newer version of it is written down. */
    internal var noted: (String) -> Unit = {}

    private val placing = HashMap<String, MutableList<() -> Unit>>()
    private val unplaced = HashSet<String>() // whose sites would not take their storage
    private val told = HashSet<String>() // and the user has read that

    /** True when `name` waits for site data that will not go in: the next time it is opened, it opens without. */
    fun tell(name: String) = (name in unplaced).also { if (it) told.add(name) }

    /** The user opens a profile again whose site data could not be written: without it, and the account keeps its copy. */
    fun openWithout(name: String): Boolean {
        if (!told.remove(name) || !unplaced.remove(name) || !pending(name)) return false
        file(name, "without").createNewFile(); file(name, "pending").delete(); touched(name)
        return true
    }

    /** Put the waiting logins of `name` into its browser, then `done`. Before any page of it loads. Main thread. */
    fun place(name: String, done: () -> Unit) {
        placing[name]?.let { it.add(done); return }
        val got = runCatching { record(name)?.let { SharedProfile.fromJson(it) } }.getOrNull()
        if (got == null) return done() // it stays waiting: nothing may be thrown away
        val waiting = mutableListOf(done).also { placing[name] = it }
        val version = text(name, "sealed")
        fun end(ok: Boolean) {
            placing.remove(name)
            // A newer copy arrived meanwhile, into a new browser: that one is placed before anyone goes on.
            if (pending(name) && text(name, "sealed") != version) return place(name) { waiting.forEach { it() } }
            if (ok && profiles.exists(name)) file(name, "pending").delete()
            waiting.forEach { it() }
        }
        try {
            val engine = profiles.engineId(name)
            ProfileData.putCookies(ProfileStore.getInstance().getOrCreateProfile(engine).cookieManager, got.cookies) {
                ProfileData.writeStorage(context, engine, got.storage) { n ->
                    if (n == got.storage.size) unplaced.remove(name) else unplaced.add(name)
                    end(n == got.storage.size)
                }
            }
        } catch (e: Throwable) { Log.w("wisp", "could not put a profile's logins in place"); end(false) }
    }

    /** The user signs a profile out: logins that were still waiting must not come back. */
    fun signedOut(name: String) { if (profiles.exists(name)) { file(name, "pending").delete(); file(name, "without").delete(); touched(name) } }

    // ---- logging in ----

    private fun signedIn(user: String, token: String, key: ByteArray) {
        onMain { finishLogOut() }
        if (data?.contentEquals(key) != true) { onMain { for (n in profiles.names()) unlink(n); clearState() } }
        data = key
        session = token
        prefs.edit().putString("user", user).remove("moved").commit()
        show { AccountState(user = user, active = true, busy = it.busy, synced = prefs.getLong("synced", 0)) }
    }

    private fun enter(user: String, got: Map<*, *>, wrap: ByteArray) {
        if (got["state"] != "active") throw IOException(NONSENSE)
        val key = AccountCrypto.unwrap(wrap, bytes(got["wrapped"]))
        signedIn(user, got["session"] as String, key)
        unseen()?.let { d -> show { it.copy(recovery = AccountCrypto.recoveryText(d.code)) } }
        show { it.copy(busy = "Getting your profiles...") }
        val why = runCatching { round() }.exceptionOrNull()
        if (why != null) {
            show { it.copy(syncError = words(why)) }
            main.post { main.removeCallbacks(lookAgain); main.postDelayed(lookAgain, RETRY_MS) }
        }
    }

    /** Put every login that is still waiting into its browser: the key that opens them is about to go. */
    private fun placeWaiting() {
        for (name in onMain { profiles.names().filter(::pending) }) {
            await<Unit> { done -> place(name) { done(Unit) } }
            if (onMain { pending(name) }) throw Refused(0, "Could not put $name's logins in place, so nothing was changed.")
        }
    }

    /**
     * The server has no such record: it is sent again as a new one, under a new id, so that no older copy of the first can be
     * served over it. A record that waits here was sealed under the old id, which is kept to open it.
     */
    private fun forgetSaved(name: String) {
        text(name, "id")?.let { old -> if (file(name, "record").isFile && !file(name, "record_id").exists()) file(name, "record_id").writeText(old) }
        file(name, "id").writeText(freshId())
        for (f in listOf("version", "hash", "sent", "clean", "sending")) file(name, f).delete()
    }

    private fun freshId() = AccountCrypto.random(16).joinToString("") { "%02x".format(it) }

    /** The profile is no longer any account's: the next one it joins takes it as new. */
    private fun unlink(name: String) {
        if (pending(name)) return // its logins exist only in the record
        for (f in listOf("id", "version", "hash", "sent", "name", "local", "record", "sealed", "record_id", "clean", "sending", "unsent", "without")) file(name, f).delete()
    }

    private fun clearState() {
        prefs.edit().clear().commit()
        for (f in listOf("record", "version", "hash", "sent", "older")) File(profiles.root, ".account_$f").delete()
    }

    // ---- the backup ----

    /** Which device took over, or null while this one is the device in use. */
    private fun takenOverBy(): String? {
        val got = request("GET", "/state")
        if (got.status != 200) throw IOException(NONSENSE)
        val s = got.json
        return when (s["state"]) {
            "active" -> null
            "replaced" -> (s["other"] as? Map<*, *>)?.get("device") as? String ?: "another device"
            else -> throw IOException(NONSENSE)
        }
    }

    /** One backup. Returns the profiles that could not be sent. Worker thread. */
    private fun round(): List<String> {
        if (session == null) return emptyList()
        repeat(3) {
            takenOverBy()?.let { replaced(it); return emptyList() }
            try {
                pull()
                val left = push()
                val now = System.currentTimeMillis()
                prefs.edit().putLong("synced", now).commit()
                show { it.copy(synced = now, syncError = null) }
                return left
            } catch (e: Refused) {
                if (e.status != 403 && e.status != 409) throw e // another device came meanwhile: look again
            }
        }
        throw IOException("The account keeps changing. Try again in a moment.")
    }

    /**
     * Another device took over, and the server said so. The server still takes profiles it never had. Every profile that is
     * in the account as it is here is taken off this phone; one changed since its last backup stays.
     */
    private fun replaced(other: String) {
        val busy = state.busy
        show { it.copy(busy = busy ?: "Your profiles moved to $other...") } // nothing is signed in to while they are compared
        val keepShared = runCatching { sharedUnsaved() }.getOrDefault(true) // read now: opening the record needs the key
        val leaving = ArrayList<String>()
        for (name in onMain { profiles.names() }) {
            val safe = runCatching {
                if (text(name, "version") == null) send(name, lastWords = true)
                else if (onMain { clean(name) && !hub.isAwake(name) && !file(name, "unsent").exists() }) true
                else content(name)?.let { it.whole && AccountRecord.hash(it.plain) == text(name, "hash") } == true
            }.getOrDefault(false)
            if (safe) leaving.add(name)
        }
        // The ones that stay need their logins before the key may go.
        for (name in onMain { profiles.names().filter { it !in leaving && pending(it) } }) {
            await<Unit> { done -> place(name) { done(Unit) } }
        }
        onMain {
            hub.forgetAccountProfiles(leaving, keepShared)
            val stay = profiles.names()
            if (stay.isEmpty() && !keepShared) clearState()
            else {
                // What stays keeps its place in the account, so logging in again saves it there.
                prefs.edit().remove("session").remove("user").remove("synced").commit()
            }
            prefs.edit().putString("moved", other).commit()
            state = AccountState(movedTo = other, kept = stay, busy = busy)
            hub.publish()
        }
    }

    private class Entry(val id: String, val version: Long, val gone: Boolean)

    private fun pull() {
        // Whole or not at all: a profile missing from it counts as one the server never had.
        val answer = request("GET", "/records")
        val rows = answer.json["records"] as? List<*>
        if (answer.status != 200 || rows == null) throw IOException(NONSENSE)
        val list = rows.map { r ->
            val m = r as? Map<*, *> ?: throw IOException(NONSENSE)
            val id = (m["id"] as? String)?.takeIf { it.matches(Regex("[0-9a-f]{32}")) } ?: throw IOException(NONSENSE)
            val version = (m["version"] as? Double)?.toLong()?.takeIf { it > 0 } ?: throw IOException(NONSENSE)
            Entry(id, version, m["gone"] == true)
        }
        val listed = list.map { it.id }.toSet()
        onMain {
            for (name in profiles.names()) if (text(name, "version") != null && text(name, "id") !in listed) forgetSaved(name)
        }
        // No wisp deletes the shared record, and a server that keeps to its rules never has less of it than it had. One that
        // does is not believed: nothing is taken, sent or forgotten, or an older copy would pass for a newer one from then on.
        val common = list.firstOrNull { it.id == AccountRecord.SHARED_ID }
        val seen = sharedVersion()
        val back = common?.gone == true || seen > 0 && (common == null || common.version < seen)
        if (back) sharedFile("older").createNewFile() else sharedFile("older").delete()
        val joining = !prefs.getBoolean("joined", false)
        val left = ArrayList<String>() // need a proxy, which this WebView cannot use
        for (e in list) {
            if (e.id == AccountRecord.SHARED_ID) { if (!back) pullShared(e, joining); continue }
            val deleted = gone().firstOrNull { it.startsWith(e.id) }
            if (deleted != null) {
                val parts = deleted.split(':')
                if (e.version <= parts[1].toLong()) continue
                // Our own send whose answer got lost is not a change from another device: it stays deleted.
                if (parts.size > 2 && !e.gone) {
                    val got = request("GET", "/records/${e.id}")
                    val plain = String(AccountCrypto.openRecord(data!!, e.id, got.version ?: throw IOException(NONSENSE), got.body))
                    if (AccountRecord.hash(plain) in parts[2].split(' ')) {
                        onMain { prefs.edit().putStringSet("gone", gone() - deleted + "${e.id}:${got.version}").commit() }
                        continue
                    }
                }
                prefs.edit().putStringSet("gone", gone() - deleted).commit() // changed elsewhere after it was deleted here
            }
            var here = onMain { profiles.names().firstOrNull { text(it, "id") == e.id } }
            if (e.version <= (here?.let { n -> text(n, "version")?.toLong() } ?: 0)) continue
            if (e.gone) {
                // Deleted elsewhere. What was signed in to here since the last backup stays, as a profile of its own.
                if (here != null) { if (signedInSince(here, null)) onMain { unlink(here!!) } else onMain { hub.forgetAccountProfiles(listOf(here!!), keepShared = true) } } // the bookmarks are not this profile's
                continue
            }
            val sealed = request("GET", "/records/${e.id}")
            val version = sealed.version ?: throw IOException(NONSENSE)
            if (version < e.version) throw IOException("The server offered an older copy of a profile. Nothing was changed.")
            val plain = String(AccountCrypto.openRecord(data!!, e.id, version, sealed.body))
            // A new one is not added at all: its lock would stop every other profile here, and without the lock it would go direct.
            if (here == null && !ProxyNet.supported()) {
                val p = SharedProfile.fromJson(plain)
                if (p.locked || p.proxy.kind != ProxyKind.None) { left.add(p.name); continue }
            }
            var lock = false
            // Signed in here since the last backup, and the account has something else: both stay.
            here?.let { mine ->
                if (AccountRecord.hash(plain) !in text(mine, "sent").orEmpty().split(' ') && onMain { !clean(mine) || hub.isAwake(mine) } && signedInSince(mine, plain)) {
                    // The one that keeps the name must not go out without the proxy that this device gave it.
                    lock = onMain { profiles.flag(mine, PROXY_LOCK) } && !SharedProfile.fromJson(plain).locked
                    onMain { unlink(mine) }
                    here = null
                }
            }
            onMain {
                // A proxy given here and not backed up yet is never taken off by a copy that knows nothing of it.
                val keepProxy = here?.let { mine -> hub.isProxied(mine) && (!clean(mine) || hub.isAwake(mine)) && SharedProfile.fromJson(plain).let { !it.locked && it.proxy.kind == ProxyKind.None } } ?: false
                take(e.id, version, sealed.body, plain, here, keepProxy)
                if (lock) profiles.names().firstOrNull { text(it, "id") == e.id }?.let { hub.lockProxy(it) }
            }
        }
        prefs.edit().putBoolean("joined", true).commit()
        if (left.isNotEmpty()) onMain { hub.say("${left.joinToString()} needs a proxy, which this phone's Android System WebView cannot use, so it was left in the account.") }
    }

    /** A newer profile from the server. Its settings go in now, its logins when it is first opened. Main thread. */
    private fun take(id: String, version: Long, sealed: ByteArray, plain: String, here: String?, keepProxy: Boolean) {
        val got = SharedProfile.fromJson(plain)
        val hash = AccountRecord.hash(plain)
        fun note(name: String) {
            file(name, "id").writeText(id); file(name, "version").writeText("$version"); file(name, "hash").writeText(hash)
            file(name, "record").writeBytes(sealed); file(name, "sealed").writeText("$version"); file(name, "name").writeText(got.name); file(name, "local").writeText(name)
            file(name, "clean").createNewFile(); file(name, "unsent").delete(); file(name, "without").delete()
        }
        // Our own upload whose answer got lost: what is here is what the server has.
        // What was changed or renamed here since is not in it: the profile stays to be backed up, under the name it has now.
        if (here != null && hash in text(here, "sent").orEmpty().split(' ')) {
            file(here, "version").writeText("$version"); file(here, "hash").writeText(hash)
            file(here, "record").writeBytes(sealed); file(here, "sealed").writeText("$version")
            file(here, "clean").delete(); file(here, "sent").delete()
            return
        }
        if (here == null && profiles.exists(got.name) && text(got.name, "id") == null) {
            hub.rename(got.name, ProfileBundle.freeName(profiles, got.name)) // the one only this phone has gets -2
        }
        var name = here ?: ProfileBundle.freeName(profiles, got.name)
        val renamed = here != null && text(here, "name").let { it != null && it != got.name }
        if (renamed) ProfileBundle.freeName(profiles, got.name).let { if (hub.rename(name, it)) name = it }
        hub.applyRecord(name, got, AccountRecord.adsOn(plain), isNew = here == null, keepProxy = keepProxy)
        // Before the version is written down: stopped in between, the profile must not look complete with an empty browser.
        file(name, "pending").createNewFile()
        note(name)
        if (keepProxy) touched(name) // the account has yet to hear of the proxy
        noted(name)
        if (got.cookies.isEmpty() && got.storage.isEmpty()) file(name, "pending").delete()
    }

    private fun sharedFile(f: String) = File(profiles.root, ".account_$f")

    private fun sharedVersion() = sharedFile("version").takeIf { it.isFile }?.readText()?.toLongOrNull() ?: 0

    /** As [record], for the bookmarks. */
    private fun sharedText(): String? {
        val kept = sharedFile("record")
        val at = sharedFile("version")
        if (!kept.exists() || !at.exists()) return null
        val sealed = kept.readBytes()
        val version = at.readText().toLongOrNull() ?: return null
        val key = readKey()
        return runCatching { String(AccountCrypto.openRecord(key, AccountRecord.SHARED_ID, version, sealed)) }.getOrNull()
    }

    private fun pullShared(e: Entry, joining: Boolean) {
        if (e.gone || e.version <= sharedVersion()) return
        val got = request("GET", "/records/${e.id}")
        val version = got.version ?: return
        if (version < e.version) throw IOException("The server offered an older copy of the bookmarks. Nothing was changed.")
        val plain = String(AccountCrypto.openRecord(data!!, e.id, version, got.body))
        val last = sharedText()
        onMain {
            val ours = sharedFile("sent").takeIf { it.isFile }?.readText() == AccountRecord.hash(plain)
            var theirs = AccountRecord.readShared(plain)
            // Bookmarks added or removed here since the last backup go on top of the account's.
            if (!joining && last != null) {
                val mine = AccountRecord.readShared(hub.sharedContent(last)).bookmarks
                theirs = AccountRecord.Shared(AccountRecord.mergeBookmarks(AccountRecord.readShared(last).bookmarks, mine, theirs.bookmarks), theirs.home, theirs.search)
            }
            if (!ours) hub.applyShared(theirs, merge = joining)
            sharedFile("version").writeText("$version"); sharedFile("record").writeBytes(got.body)
            // When joining, what this phone had is added to the account's, so it is sent again.
            sharedFile("hash").writeText(AccountRecord.hash(plain))
        }
    }

    /** Send what changed here. Returns the profiles that did not fit. */
    private fun push(): List<String> {
        val left = ArrayList<String>()
        for (g in gone()) {
            val (id, version) = g.split(':')
            try { request("DELETE", "/records/$id", version = version.toLong() + 1) } catch (e: Refused) { if (e.status != 404 && e.status != 409) throw e }
            prefs.edit().putStringSet("gone", gone() - g).commit()
        }
        for (name in onMain { profiles.names() }) {
            val ready = onMain { !hub.isAwake(name) && clean(name) && text(name, "version") != null && text(name, "local") == name }
            if (ready || !onMain { profiles.exists(name) }) continue
            if (!send(name)) left.add(name)
        }
        if (!runCatching { pushShared() }.getOrDefault(false)) left.add(BOOKMARKS)
        return left
    }

    /** `whole` is false when a site did not answer and there was nothing to keep for it. */
    private class Content(val name: String, val plain: String, val whole: Boolean)

    /** The record of `name` as it should be now, and the name it has in the account. Null when it cannot be read. */
    private fun content(name: String): Content? {
        val base = record(name)
        val old = base?.let { runCatching { SharedProfile.fromJson(it) }.getOrNull() }
        val logins = if (pending(name)) old?.let { Logins(it.cookies, it.storage) } ?: return null else logins(name, old)
        return onMain {
            if (!profiles.exists(name)) return@onMain null
            // The name in the record changes only when the user renamed the profile here, not when this phone added -2 to it.
            val called = if (old != null && text(name, "local") == name) text(name, "name") ?: name else name
            val p = hub.pack(name, called, logins.cookies, logins.storage)
            // A password that cannot be read now leaves the account its proxy. One changed here and not yet there is not backed up.
            val lost = hub.proxyUnread(name) && old?.proxy?.copy(pass = "") != hub.proxyOf(name)
            Content(called, AccountRecord.write(p, profiles.adsOn(name), base), logins.whole && !lost)
        }
    }

    /**
     * Were sites signed in to, or did they save something, since the last backup? `theirs`: what is coming, and what is signed
     * in like that already is nothing to keep. When it cannot be told, yes.
     */
    private fun signedInSince(name: String, theirs: String?): Boolean {
        fun signedIn(text: String) = SharedProfile.fromJson(text).let { p -> p.cookies.toSet() to p.storage }
        return runCatching {
            val mine = signedIn(content(name)!!.plain)
            mine != record(name)?.let(::signedIn) && (theirs == null || mine != signedIn(theirs))
        }.getOrDefault(true)
    }

    /** `lastWords`: this device was replaced, and sends what the server never had. */
    private fun send(name: String, lastWords: Boolean = false): Boolean {
        val id = text(name, "id") ?: freshId().also { fresh -> onMain { file(name, "id").writeText(fresh) } }
        val before = text(name, "version")?.toLong() ?: 0
        // Marked before it is read: a change made while it is being sent takes the mark off again. An open one never has it.
        // It counts only once the server has the profile: wisp may be stopped before that.
        onMain { touched(name); if (!hub.isAwake(name)) file(name, "sending").createNewFile() }
        try {
            val now = content(name) ?: run { onMain { unsent(name) }; return false }
            val called = now.name; val plain = now.plain
            val hash = AccountRecord.hash(plain)
            if (before > 0 && text(name, "hash") == hash) {
                onMain { file(name, "name").writeText(called); file(name, "local").writeText(name); if (now.whole) { file(name, "unsent").delete(); backedUp(name) } else unsent(name) }
                return now.whole
            }
            val bytes = plain.toByteArray()
            val sealed = if (bytes.size > AccountCrypto.UNPACKED_MAX) null else AccountCrypto.sealRecord(data!!, id, before + 1, bytes)
            if (sealed == null || sealed.size > MAX_RECORD) { onMain { unsent(name) }; return false }
            // Every content that was sent without an answer yet, for the case that one of them did arrive.
            val tried = text(name, "sent").orEmpty().split(' ').filter { it.isNotEmpty() }.toSet()
            onMain { file(name, "sent").writeText((tried + hash).joinToString(" ")) }
            try { saved(request("PUT", "/records/$id", sealed, before + 1), before + 1) }
            catch (e: IOException) {
                // A replaced device is refused an id the server has: with only this content ever sent, it is this one.
                if (!(lastWords && e is Refused && e.status == 403 && tried == setOf(hash))) {
                    if (e !is Refused) { onMain { unsent(name) }; throw e }
                    // 409: another version was saved first, which the next backup takes. Until then what is here is nowhere else.
                    if (e.status == 413 || e.status == 409) { onMain { unsent(name) }; return false }
                    throw e
                }
            }
            onMain {
                // Found by its id: it may have been renamed or deleted while it was being sent.
                val folder = profiles.names().firstOrNull { text(it, "id") == id }
                if (folder == null) {
                    prefs.edit().putStringSet("gone", gone().filterNot { it.startsWith(id) }.toSet() + "$id:${before + 1}").commit()
                    return@onMain
                }
                file(folder, "version").writeText("${before + 1}"); file(folder, "hash").writeText(hash); file(folder, "record").writeBytes(sealed); file(folder, "sealed").writeText("${before + 1}")
                file(folder, "name").writeText(called); file(folder, "local").writeText(name); file(folder, "unsent").delete(); file(folder, "sent").delete()
                if (folder != name) touched(folder) // its new name is still to be sent
                if (!now.whole) unsent(folder) else backedUp(folder)
            }
            return now.whole
        } catch (e: Throwable) { onMain { touched(name) }; throw e }
    }

    private fun saved(answer: Answer, version: Long) { if ((answer.json["version"] as? Double)?.toLong() != version) throw IOException(NONSENSE) }

    private fun unsent(name: String) { if (profiles.exists(name)) { touched(name); file(name, "unsent").createNewFile() } }

    /** Bookmarks, home page or search differ from what the server was last given. */
    private fun sharedUnsaved(): Boolean {
        if (sharedFile("older").exists()) return true // what is here may be the only good copy
        val base = sharedText()
        return AccountRecord.hash(onMain { hub.sharedContent(base) }) != sharedFile("hash").takeIf { it.isFile }?.readText()
    }

    private fun pushShared(): Boolean {
        if (sharedFile("older").exists()) return false
        val base = sharedText()
        val plain = onMain { hub.sharedContent(base) }
        val hash = AccountRecord.hash(plain)
        if (sharedFile("hash").takeIf { it.isFile }?.readText() == hash) return true
        val before = sharedVersion()
        if (plain.toByteArray().size > AccountCrypto.UNPACKED_MAX) return false // the others could not read it
        val sealed = AccountCrypto.sealRecord(data!!, AccountRecord.SHARED_ID, before + 1, plain.toByteArray())
        sharedFile("sent").writeText(hash)
        try { saved(request("PUT", "/records/${AccountRecord.SHARED_ID}", sealed, before + 1), before + 1) }
        catch (e: Refused) { if (e.status == 409) return false else throw e }
        sharedFile("version").writeText("${before + 1}"); sharedFile("record").writeBytes(sealed); sharedFile("hash").writeText(hash)
        return true
    }

    private class Logins(val cookies: List<WebCookie>, val storage: Map<String, Map<String, String>>, val whole: Boolean = true)

    /** Every cookie and what the sites saved. A site that does not answer keeps what the record had for it. */
    private fun logins(name: String, old: SharedProfile?): Logins {
        if (!ProfileData.canReadCookies()) throw IOException("This phone's Android System WebView cannot hand out cookies. Update it from the Play Store.")
        class Setup(val engine: String, val visited: List<String>, val cm: android.webkit.CookieManager, val profile: androidx.webkit.Profile)
        val s = onMain {
            val engine = profiles.engineId(name)
            val profile = ProfileStore.getInstance().getOrCreateProfile(engine)
            Setup(engine, hub.historyOf(name).map { it.url } + listOfNotNull(profiles.lastUrl(name)), profile.cookieManager, profile)
        }
        val visited = s.visited + old?.storage?.keys.orEmpty()
        val cookies = ProfileData.cookies(app, s.cm, visited + old?.cookies.orEmpty().map { cookieUrl(it) }, System.currentTimeMillis() / 1000)
        // WebView does not say which sites have saved something (getOrigins leaves localStorage out): ask those in the history and those with a cookie.
        val cookied = cookies.mapNotNull { originOf("https://${it.domain}/") }
        val origins = await<List<String>> { done -> s.profile.webStorage.getOrigins { map -> done(AccountRecord.origins(old?.storage?.keys.orEmpty(), cookied, visited.mapNotNull(::originOf) + map.orEmpty().keys.mapNotNull { originOf(it.toString()) })) } }
        var whole = true
        val storage = await<Map<String, Map<String, String>>> { done ->
            ProfileData.readStorage(context, s.engine, origins) { all, silent ->
                whole = silent.all { it in old?.storage.orEmpty() }
                // Opened without its site data: what the account has stays, until the site saves something here.
                val kept = if (file(name, "without").exists()) old?.storage.orEmpty() else emptyMap()
                done(kept + AccountRecord.storage(old?.storage.orEmpty(), all, origins, silent))
            }
        }
        return Logins(cookies, storage, whole)
    }

    // ---- the wire ----

    private class Answer(val status: Int, val body: ByteArray, val version: Long?) {
        /** Throws when the answer is not the server's: a network's own page, or one that was cut off. */
        val json get() = runCatching { Json.read(String(body, Charsets.UTF_8)) as Map<*, *> }.getOrNull() ?: throw IOException(NONSENSE)
    }
    private class Refused(val status: Int, why: String) : IOException(why)

    private fun request(method: String, path: String, body: ByteArray? = null, version: Long? = null): Answer {
        val headers = mutableListOf("User-Agent" to "wisp")
        if (body != null) headers.add("Content-Type" to if (method == "PUT") "application/octet-stream" else "application/json")
        session?.let { headers.add("Authorization" to "Bearer $it"); headers.add("X-Wisp-User" to (prefs.getString("user", null) ?: "")) }
        version?.let { headers.add("X-Wisp-Version" to "$it") }
        return Http.send(Route.Direct, method, api + path, headers, body).use { r ->
            val got = Answer(r.status, r.bytes(MAX_RECORD + 1024), r.header("X-Wisp-Version")?.toLongOrNull())
            if (r.status !in 200..299) {
                if (r.status == 401) { keep("session", null); show { it.copy(active = false, again = true) } }
                throw Refused(r.status, runCatching { got.json["error"] as? String }.getOrNull() ?: "The server answered ${r.status}.")
            }
            // Everything but a record's sealed bytes is a JSON object. Anything else means the server did not do it.
            if (method != "GET" || !path.startsWith("/records/")) got.json
            got
        }
    }

    private fun post(path: String, vararg body: Pair<String, String>) = request("POST", path, Json.write(mapOf(*body)).toString().toByteArray()).json

    private fun b64(b: ByteArray) = Base64.getUrlEncoder().withoutPadding().encodeToString(b)
    private fun bytes(v: Any?) = Base64.getUrlDecoder().decode(v as? String ?: throw IOException(NONSENSE))

    private fun words(e: Throwable): String = when (e) {
        is Refused -> e.message!!
        is GeneralSecurityException -> "What the server sent could not be opened. Nothing was changed."
        is IOException -> "Could not reach wisp's server. " + e.message.orEmpty()
        else -> "That did not work: ${e.javaClass.simpleName}"
    }

    // ---- threads ----

    private fun background(work: () -> Unit) { worker.execute { runCatching(work).onFailure { Log.w("wisp", "account: ${it.javaClass.simpleName}") } } }

    private fun job(busy: String, work: () -> Unit) {
        if (state.busy != null) return
        show { it.copy(busy = busy, error = null, unsaved = emptyList()) }
        worker.execute {
            val why = runCatching(work).exceptionOrNull()?.let(::words)
            show { it.copy(busy = null, error = why) }
        }
    }

    private fun <T> await(start: ((T) -> Unit) -> Unit): T {
        val got = AtomicReference<Result<T>>()
        val latch = CountDownLatch(1)
        main.post { runCatching { start { got.set(Result.success(it)); latch.countDown() } }.onFailure { got.set(Result.failure(it)); latch.countDown() } }
        if (!latch.await(10, TimeUnit.MINUTES)) throw IOException("This phone did not answer.")
        return got.get().getOrThrow()
    }

    private fun <T> onMain(work: () -> T): T = if (Looper.myLooper() == Looper.getMainLooper()) work() else await { done -> done(work()) }

    private companion object {
        const val LEAVING = "leaving"
        const val BOOKMARKS = "the bookmarks" // no profile can have a space in its name
        const val NONSENSE = "The server's answer made no sense."
        const val RETRY_MS = 5_000L
        const val MAX_WAIT_MS = 300_000L
        const val MAX_RECORD = 6 * 1024 * 1024
    }
}
