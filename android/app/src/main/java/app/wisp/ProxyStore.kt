package app.wisp

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.io.IOException
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** The proxy password, sealed with an AES/GCM key that is made in the Android Keystore and never leaves it. */
internal object Vault {
    private const val ALIAS = "wisp_proxy_password"
    private const val PROVIDER = "AndroidKeyStore"
    private const val CIPHER = "AES/GCM/NoPadding"

    private fun store(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    private fun key(): SecretKey {
        (store().getKey(ALIAS, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER)
        gen.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return gen.generateKey()
    }

    /** Base64 of: one byte for the IV's length, the IV (the Keystore picks it), then the encrypted password. */
    fun seal(plain: String): String {
        val c = Cipher.getInstance(CIPHER)
        c.init(Cipher.ENCRYPT_MODE, key())
        val iv = c.iv
        val body = c.doFinal(plain.toByteArray(Charsets.UTF_8))
        return Base64.getEncoder().encodeToString(byteArrayOf(iv.size.toByte()) + iv + body)
    }

    /** The password, or null when it cannot be read back (the key is gone, or the text was changed). */
    fun unseal(sealed: String): String? = runCatching {
        val raw = Base64.getDecoder().decode(sealed)
        val n = raw[0].toInt()
        val c = Cipher.getInstance(CIPHER)
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, raw, 1, n))
        String(c.doFinal(raw, 1 + n, raw.size - 1 - n), Charsets.UTF_8)
    }.getOrNull()

    /** Drop the key, so no password means no key. */
    fun forget() { runCatching { store().deleteEntry(ALIAS) } }
}

/**
 * The proxy on disk: host, port and user name in the app's private preferences (backup is off), the password only
 * as [Vault] ciphertext in the same file. Never logs a value.
 */
class ProxyStore(context: Context) {
    private val prefs = context.getSharedPreferences("proxy", Context.MODE_PRIVATE)

    /** Never throws: a password that cannot be read back comes out empty, and the proxy's login will then fail visibly. */
    fun load(): ProxySpec {
        val kind = ProxyKind.values().firstOrNull { it.label == prefs.getString("kind", null) } ?: return ProxySpec()
        if (kind == ProxyKind.None) return ProxySpec()
        val sealed = prefs.getString("pass", null).orEmpty()
        return ProxySpec(
            kind,
            prefs.getString("host", null).orEmpty(),
            prefs.getInt("port", 0),
            prefs.getString("user", null).orEmpty(),
            if (sealed.isEmpty()) "" else Vault.unseal(sealed).orEmpty(),
        )
    }

    /** Throws when the password cannot be sealed or the file cannot be written; then nothing has changed. */
    fun save(spec: ProxySpec) {
        val edit = prefs.edit().clear()
        if (spec.kind != ProxyKind.None) {
            edit.putString("kind", spec.kind.label).putString("host", spec.host).putInt("port", spec.port).putString("user", spec.user)
            if (spec.pass.isNotEmpty()) edit.putString("pass", Vault.seal(spec.pass))
        }
        if (!edit.commit()) throw IOException("could not write the proxy settings")
        if (spec.pass.isEmpty()) Vault.forget()
    }
}
