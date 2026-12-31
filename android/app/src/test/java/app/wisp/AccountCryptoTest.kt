package app.wisp

import java.io.File
import java.security.GeneralSecurityException
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.assertThrows
import org.junit.Test

/** Every key step against site/worker/account-vectors.json, which all platforms read. */
class AccountCryptoTest {
    private val v = Json.read(generateSequence(File("").absoluteFile) { it.parentFile }.map { File(it, "site/worker/account-vectors.json") }.first { it.isFile }.readText()) as Map<*, *>
    private fun s(k: String) = v[k] as String
    private fun hex(t: String) = t.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
    private fun b(k: String) = hex(s(k))

    @Test fun passwordKeysMatchTheVectors() {
        val root = AccountCrypto.root(s("user"), s("password"))
        assertArrayEquals(b("root"), root)
        assertArrayEquals(b("root"), AccountCrypto.root(" Demo.User-1 ", s("password_decomposed")))
        assertArrayEquals(b("auth"), AccountCrypto.auth(root))
        assertArrayEquals(b("wrap"), AccountCrypto.wrap(root))
    }

    @Test fun theDataKeyOpensFromBothWrappings() {
        assertArrayEquals(b("data"), AccountCrypto.unwrap(b("wrap"), b("wrapped")))
        assertArrayEquals(b("recovery_auth"), AccountCrypto.recoveryAuth(b("recovery")))
        assertArrayEquals(b("recovery_wrap"), AccountCrypto.recoveryWrap(b("recovery")))
        assertArrayEquals(b("data"), AccountCrypto.unwrap(b("recovery_wrap"), b("wrapped_recovery")))
        assertArrayEquals(b("data"), AccountCrypto.unwrap(b("wrap"), AccountCrypto.wrapData(b("wrap"), b("data"))))
    }

    @Test fun theRecoveryCodeReadsBackAsTyped() {
        assertEquals(s("recovery_text"), AccountCrypto.recoveryText(b("recovery")))
        assertArrayEquals(b("recovery"), AccountCrypto.recoveryBytes(s("recovery_text")))
        assertArrayEquals(b("recovery"), AccountCrypto.recoveryBytes(s("recovery_typed")))
        assertNull(AccountCrypto.recoveryBytes("not a code"))
    }

    @Test fun aRecordOpensOnlyAsItself() {
        val r = v["record"] as Map<*, *>
        val id = r["id"] as String
        val version = (r["version"] as? Double)?.toLong() ?: (r["version"] as String).toLong()
        val sealed = hex(r["sealed"] as String)
        assertArrayEquals(hex(r["key"] as String), AccountCrypto.recordKey(b("data"), id))
        assertEquals(r["text"], String(AccountCrypto.openRecord(b("data"), id, version, sealed)))
        assertThrows(GeneralSecurityException::class.java) { AccountCrypto.openRecord(b("data"), id, version + 1, sealed) }
        assertThrows(GeneralSecurityException::class.java) { AccountCrypto.openRecord(b("data"), id.reversed(), version, sealed) }
        val mine = AccountCrypto.sealRecord(b("data"), id, 8, "x".toByteArray())
        assertEquals("x", String(AccountCrypto.openRecord(b("data"), id, 8, mine)))
    }

    @Test fun usernamesAreCheckedAsTheServerDoes() {
        assertEquals("yash.d", AccountCrypto.user("  Yash.D "))
        for (bad in listOf("ab", "-abc", "a b c", "x".repeat(33))) assertNull(AccountCrypto.user(bad))
    }

    @Test fun recordsPackedByOtherPlatformsOpen() {
        val id = (v["record"] as Map<*, *>)["id"] as String
        for (m in v["made"] as List<*>) {
            m as Map<*, *>
            val opened = AccountCrypto.openRecord(b("data"), id, (m["version"] as Double).toLong(), hex(m["sealed"] as String))
            assertEquals(m["by"] as String, m["text"], String(opened))
        }
    }

    @Test fun aRecordIsPackedBeforeItIsLocked() {
        val id = "0".repeat(32)
        val sealed = AccountCrypto.sealRecord(b("data"), id, 1, "a".repeat(100_000).toByteArray())
        assertTrue("it is not packed: ${sealed.size} bytes", sealed.size < 1_000)
    }

    @Test fun aRecordThatIsCutOffOrNotPackedIsNotOpened() {
        val r = v["record"] as Map<*, *>
        val id = r["id"] as String
        val packed = hex(r["packed"] as String)
        fun locked(inside: ByteArray) = AccountCrypto.seal(AccountCrypto.recordKey(b("data"), id), inside, "record $id 1")
        assertEquals(r["text"], String(AccountCrypto.openRecord(b("data"), id, 1, locked(packed))))
        for (bad in listOf(packed.copyOf(packed.size - 3), (r["text"] as String).toByteArray()))
            assertThrows(GeneralSecurityException::class.java) { AccountCrypto.openRecord(b("data"), id, 1, locked(bad)) }
    }

    @Test fun aRecordThatUnpacksPastTheLimitIsNotOpened() {
        val id = "0".repeat(32)
        fun lock(n: Int) = AccountCrypto.sealRecord(b("data"), id, 1, ByteArray(n))
        assertEquals(AccountCrypto.UNPACKED_MAX, AccountCrypto.openRecord(b("data"), id, 1, lock(AccountCrypto.UNPACKED_MAX)).size)
        assertThrows(GeneralSecurityException::class.java) { AccountCrypto.openRecord(b("data"), id, 1, lock(AccountCrypto.UNPACKED_MAX + 1)) }
    }
}
