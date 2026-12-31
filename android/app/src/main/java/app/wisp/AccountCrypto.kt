package app.wisp

import java.io.ByteArrayOutputStream
import java.security.GeneralSecurityException
import java.security.SecureRandom
import java.text.Normalizer
import java.util.zip.DataFormatException
import java.util.zip.Deflater
import java.util.zip.Inflater
import javax.crypto.Cipher
import javax.crypto.Mac
import javax.crypto.SecretKeyFactory
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.PBEKeySpec
import javax.crypto.spec.SecretKeySpec

/**
 * The keys of an account, as docs/superpowers/specs/2026-12-30-accounts-design.md says; every step has an example in
 * site/worker/account-vectors.json. The password and the data key never leave the phone.
 */
object AccountCrypto {
    private const val MAGIC = "WSA1"
    private const val LETTERS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ"
    private val USER = Regex("[a-z0-9][a-z0-9._-]{2,31}")
    const val PASSWORD_MIN = 10
    /** The most a record may hold once unpacked. */
    const val UNPACKED_MAX = 32 * 1024 * 1024

    fun random(n: Int) = ByteArray(n).also { SecureRandom().nextBytes(it) }

    /** The username as it is used, or null when it cannot be one. */
    fun user(typed: String) = typed.trim().lowercase().takeIf { USER.matches(it) }

    fun root(user: String, password: String): ByteArray {
        val spec = PBEKeySpec(Normalizer.normalize(password, Normalizer.Form.NFC).toCharArray(), "wisp account 1:${user.trim().lowercase()}".toByteArray(), 600_000, 256)
        return SecretKeyFactory.getInstance("PBKDF2WithHmacSHA256").generateSecret(spec).encoded
    }

    /** HKDF-SHA256 with an empty salt and 32 bytes out: one block. */
    fun hkdf(key: ByteArray, info: String): ByteArray {
        fun mac(k: ByteArray, data: ByteArray) = Mac.getInstance("HmacSHA256").run { init(SecretKeySpec(k, "HmacSHA256")); doFinal(data) }
        return mac(mac(ByteArray(32), key), info.toByteArray() + 1)
    }

    fun auth(root: ByteArray) = hkdf(root, "wisp auth")
    fun wrap(root: ByteArray) = hkdf(root, "wisp wrap")
    fun recoveryAuth(code: ByteArray) = hkdf(code, "wisp recovery auth")
    fun recoveryWrap(code: ByteArray) = hkdf(code, "wisp recovery wrap")
    fun recordKey(data: ByteArray, id: String) = hkdf(data, "wisp record $id")

    private fun cipher(mode: Int, key: ByteArray, nonce: ByteArray, extra: String) =
        Cipher.getInstance("AES/GCM/NoPadding").apply { init(mode, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce)); updateAAD((MAGIC + extra).toByteArray()) }

    fun seal(key: ByteArray, plain: ByteArray, extra: String): ByteArray {
        val nonce = random(12)
        return MAGIC.toByteArray() + nonce + cipher(Cipher.ENCRYPT_MODE, key, nonce, extra).doFinal(plain)
    }

    fun open(key: ByteArray, sealed: ByteArray, extra: String): ByteArray {
        if (sealed.size < 32 || String(sealed, 0, 4) != MAGIC) throw GeneralSecurityException("not sealed by wisp")
        return cipher(Cipher.DECRYPT_MODE, key, sealed.copyOfRange(4, 16), extra).doFinal(sealed, 16, sealed.size - 16)
    }

    fun wrapData(wrap: ByteArray, data: ByteArray) = seal(wrap, data, "wisp data key")
    fun unwrap(wrap: ByteArray, wrapped: ByteArray) = open(wrap, wrapped, "wisp data key")
    /** A record as the server holds it: packed (raw DEFLATE), then locked. */
    fun sealRecord(data: ByteArray, id: String, version: Long, plain: ByteArray) = seal(recordKey(data, id), pack(plain), "record $id $version")
    fun openRecord(data: ByteArray, id: String, version: Long, sealed: ByteArray) = unpack(open(recordKey(data, id), sealed, "record $id $version"))

    private fun pack(plain: ByteArray): ByteArray {
        val deflater = Deflater(6, true)
        try {
            deflater.setInput(plain)
            deflater.finish()
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(65536)
            while (!deflater.finished()) out.write(buffer, 0, deflater.deflate(buffer))
            return out.toByteArray()
        } finally { deflater.end() }
    }

    /** No more than UNPACKED_MAX: a few kilobytes must not fill the phone's memory. */
    private fun unpack(packed: ByteArray): ByteArray {
        val inflater = Inflater(true)
        try {
            inflater.setInput(packed.copyOf(packed.size + 1)) // without a zlib header Java wants one byte more
            val out = ByteArrayOutputStream()
            val buffer = ByteArray(65536)
            while (!inflater.finished()) {
                val n = inflater.inflate(buffer)
                if (n == 0 && !inflater.finished()) throw GeneralSecurityException("not a whole record")
                if (out.size() + n > UNPACKED_MAX) throw GeneralSecurityException("too big once unpacked")
                out.write(buffer, 0, n)
            }
            // A whole record ends without the extra byte: one that used it up was cut off.
            if (inflater.remaining == 0) throw GeneralSecurityException("not a whole record")
            return out.toByteArray()
        } catch (_: DataFormatException) { throw GeneralSecurityException("not a record") } finally { inflater.end() }
    }

    /** 20 bytes as 8 groups of 4 letters (Crockford base32). */
    fun recoveryText(code: ByteArray): String {
        val bits = code.joinToString("") { (it.toInt() and 255).toString(2).padStart(8, '0') }
        return bits.chunked(5).map { LETTERS[it.toInt(2)] }.joinToString("").chunked(4).joinToString("-")
    }

    fun recoveryBytes(typed: String): ByteArray? {
        val t = typed.uppercase().filter { !it.isWhitespace() && it != '-' }.map { when (it) { 'I', 'L' -> '1'; 'O' -> '0'; else -> it } }
        if (t.size != 32 || t.any { it !in LETTERS }) return null
        val bits = t.joinToString("") { LETTERS.indexOf(it).toString(2).padStart(5, '0') }
        return bits.chunked(8).map { it.toInt(2).toByte() }.toByteArray()
    }
}
