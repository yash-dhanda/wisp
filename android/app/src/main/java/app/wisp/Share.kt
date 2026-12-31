package app.wisp

import java.io.IOException
import java.security.GeneralSecurityException
import java.security.SecureRandom
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * A whole profile in one sealed file, to hand to someone else: cookies, site storage, history, device look and proxy.
 * Whoever opens it is signed in as the sender, so it only ever leaves the phone encrypted, and only when the user asks.
 *
 * Sealed: "WSP1", 12 random bytes (the IV), then AES-256-GCM of the JSON with "WSP1" as extra data. The key is new for every share
 * and exists only in the link after `#`, a part no browser sends to a server. Same format on Windows (src/share.rs).
 */
data class SharedProfile(
    val name: String,
    val cookies: List<WebCookie> = emptyList(),
    /** Site storage (localStorage) by origin, like "https://example.com". */
    val storage: Map<String, Map<String, String>> = emptyMap(),
    val history: List<Bookmark> = emptyList(),
    /** The profile's small settings files by name; only [SharedProfile.FILES] are read back. */
    val files: Map<String, String> = emptyMap(),
    val seed: ByteArray? = null,
    val proxy: ProxySpec = ProxySpec(),
    /** The sender's profile never goes direct, so the copy must not either, even if its proxy did not come along. */
    val locked: Boolean = false,
    val from: String = "",
) {
    companion object {
        val FILES = listOf("last_url", "zoom", "ua", "lang", "tz", "tz_auto", "rtc", "geo", Profiles.PINNED, Profiles.LITE)
        const val LINK = "https://browser.yashnas.xyz/p/#"
        const val MAX_BYTES = 6 * 1024 * 1024
        const val LINKS_MAX = 50 // share links taken from one paste
        private const val MAGIC = "WSP1"
        private val LINK_RX = Regex("https://browser\\.yashnas\\.xyz/p/?#([A-Za-z0-9_-]{22})\\.([A-Za-z0-9_-]{43})(?![A-Za-z0-9_-])")
        private val ORIGIN = Regex("https?://[a-z0-9._-]{1,253}(:[0-9]{1,5})?")

        fun newKey(): ByteArray = ByteArray(32).also { SecureRandom().nextBytes(it) }
        fun link(id: String, key: ByteArray) = LINK + id + "." + Base64.getUrlEncoder().withoutPadding().encodeToString(key)

        /** The id and key of the first share link in `text`, or null. */
        fun parseLink(text: String): Pair<String, ByteArray>? = parseLinks(text).firstOrNull()

        /** Every share link in `text`, in order, each once. */
        fun parseLinks(text: String): List<Pair<String, ByteArray>> = LINK_RX.findAll(text).mapNotNull { m ->
            val key = runCatching { Base64.getUrlDecoder().decode(m.groupValues[2]) }.getOrNull()?.takeIf { it.size == 32 }
            key?.let { m.groupValues[1] to it }
        }.distinctBy { it.first }.take(LINKS_MAX).toList()

        fun seal(p: SharedProfile, key: ByteArray): ByteArray {
            val iv = ByteArray(12).also { SecureRandom().nextBytes(it) }
            val magic = MAGIC.toByteArray()
            return magic + iv + cipher(Cipher.ENCRYPT_MODE, key, iv, magic).doFinal(p.toJson().toByteArray())
        }

        /** Throws IOException, with words for the user, when the bytes are not a profile sealed with this key. */
        fun open(sealed: ByteArray, key: ByteArray): SharedProfile {
            val magic = MAGIC.toByteArray()
            if (sealed.size < 32 || !sealed.copyOf(4).contentEquals(magic)) throw IOException("That is not a shared wisp profile.")
            val text = try {
                String(cipher(Cipher.DECRYPT_MODE, key, sealed.copyOfRange(4, 16), magic).doFinal(sealed, 16, sealed.size - 16), Charsets.UTF_8)
            } catch (_: GeneralSecurityException) { throw IOException("The link is incomplete or was changed, so the profile cannot be opened. Ask for a new link.") }
            return try { fromJson(text) } catch (_: IllegalArgumentException) { throw IOException("This profile was made by a wisp this version cannot read. Update wisp.") }
        }

        private fun cipher(mode: Int, key: ByteArray, iv: ByteArray, magic: ByteArray) =
            Cipher.getInstance("AES/GCM/NoPadding").apply { init(mode, SecretKeySpec(key, "AES"), GCMParameterSpec(128, iv)); updateAAD(magic) }

        /** Everything in it came from someone else: each part is checked, and what does not fit is dropped. */
        internal fun fromJson(text: String): SharedProfile {
            val m = Json.read(text) as? Map<*, *> ?: throw IllegalArgumentException("not an object")
            require(m["wisp"] == "1") { "unknown version" }
            fun rows(k: String) = (m[k] as? List<*>).orEmpty().mapNotNull { r -> (r as? List<*>)?.map { it as? String ?: "" } }
            val given = m["proxy"]
            val proxy = (given as? List<*>)?.map { it as? String ?: "" }?.takeIf { it.size == 5 }?.let { f ->
                ProxyKind.values().firstOrNull { it.label == f[0] }?.let { ProxySpec(it, f[1], f[2].toIntOrNull() ?: 0, f[3], f[4]) }
            }?.takeIf { it.kind != ProxyKind.None && proxyProblem(it) == null }
            val flags = (m["flags"] as? String).orEmpty().split(' ')
            val storage = LinkedHashMap<String, Map<String, String>>()
            for (site in (m["storage"] as? List<*>).orEmpty()) {
                val s = site as? List<*> ?: continue
                val origin = (s.getOrNull(0) as? String)?.takeIf { ORIGIN.matches(it) } ?: continue
                storage[origin] = (s.getOrNull(1) as? List<*>).orEmpty().mapNotNull { e -> (e as? List<*>)?.takeIf { it.size == 2 }?.let { (it[0] as? String ?: "") to (it[1] as? String ?: "") } }.toMap()
            }
            return SharedProfile(
                name = (m["name"] as? String)?.takeIf { validName(it) } ?: "shared",
                cookies = rows("cookies").filter { it.size == 6 }.map { (n, v, d, p, x, f) ->
                    WebCookie(n, v, d, 'o' in f, p, x.toLongOrNull()?.coerceAtLeast(0) ?: 0, 's' in f, 'h' in f, when { 'l' in f -> "lax"; 't' in f -> "strict"; 'n' in f -> "none"; else -> "" })
                }.filter { validCookie(it) }.take(COOKIES_MAX),
                storage = storage,
                history = rows("history").filter { it.size == 2 && it[0].startsWith("http") }.map { Bookmark(it[0], it[1]) }.take(200),
                files = FILES.mapNotNull { f -> (if (f in listOf(Profiles.PINNED, Profiles.LITE)) "".takeIf { f in flags } else (m[f] as? String)?.takeIf { it.isNotEmpty() })?.let { f to it } }.toMap(),
                seed = (m["seed"] as? String)?.takeIf { Regex("[0-9a-f]{${Fingerprint.SEED_BYTES * 2}}").matches(it) }?.chunked(2)?.map { it.toInt(16).toByte() }?.toByteArray(),
                proxy = proxy ?: ProxySpec(),
                // A proxy was meant and cannot be used here: locked, never direct.
                locked = "lock" in flags || (given != null && (given as? List<*>)?.firstOrNull() != ProxyKind.None.label),
                from = (m["from"] as? String).orEmpty().take(20),
            )
        }

        private operator fun List<String>.component6() = this[5]
    }

    internal fun toJson(): String = Json.write(buildMap {
        put("wisp", "1"); put("name", name); put("from", "android")
        for ((k, v) in files) if (k in FILES && k != Profiles.PINNED && k != Profiles.LITE) put(k, v)
        put("flags", listOfNotNull(Profiles.PINNED.takeIf { it in files }, Profiles.LITE.takeIf { it in files }, "lock".takeIf { locked }).joinToString(" "))
        seed?.let { s -> put("seed", s.joinToString("") { "%02x".format(it) }) }
        if (proxy.kind != ProxyKind.None) put("proxy", listOf(proxy.kind.label, proxy.host, proxy.port, proxy.user, proxy.pass))
        put("history", history.map { listOf(it.url, it.title) })
        put("cookies", cookies.map { c ->
            listOf(c.name, c.value, c.domain, c.path, c.expires, (if (c.secure) "s" else "") + (if (c.httpOnly) "h" else "") + (if (c.hostOnly) "o" else "") +
                when (c.sameSite) { "lax" -> "l"; "strict" -> "t"; "none" -> "n"; else -> "" })
        })
        put("storage", storage.map { (o, kv) -> listOf(o, kv.map { listOf(it.key, it.value) }) })
    }).toString()

    /** The sites it signs you in to, for the receiver to read before saying yes: domains with a cookie, most cookies first. */
    fun sites(): List<String> = cookies.groupingBy { it.domain.removePrefix("www.") }.eachCount().entries.sortedByDescending { it.value }.map { it.key }

    override fun toString() = "SharedProfile($name, ${cookies.size} cookies)" // never what is in it
}
