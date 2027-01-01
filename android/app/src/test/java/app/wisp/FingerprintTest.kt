package app.wisp

import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test

/** Expected values below were computed by running src/fingerprint.rs (traits() and script()) on the same seeds. */
class FingerprintTest {
    private val ascending = ByteArray(16) { it.toByte() }
    private val allFf = ByteArray(16) { 0xff.toByte() }
    private val allOne = ByteArray(16) { 1 }
    private val mixed = intArrayOf(0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0x0f, 0x1e, 0x2d, 0x3c, 0x4b, 0x5a, 0x69, 0x78)
        .map { it.toByte() }.toByteArray()

    private fun head(js: String) = js.substringBefore(';')

    @Test fun wordsAreLittleEndianUnsigned() {
        assertArrayEquals(longArrayOf(50462976, 117835012, 185207048, 252579084), Fingerprint.words(ascending))
        assertArrayEquals(longArrayOf(4294967295, 4294967295, 4294967295, 4294967295), Fingerprint.words(allFf))
        assertArrayEquals(longArrayOf(2018915346, 4041129114, 1009589775, 2020170315), Fingerprint.words(mixed))
    }

    @Test fun traitsMatchRust() {
        assertEquals(Fingerprint.Traits(10, 4, 1440 to 900), Fingerprint.traits(ascending))
        assertEquals(Fingerprint.Traits(10, 4, 2560 to 1440), Fingerprint.traits(allFf))
        assertEquals(Fingerprint.Traits(10, 4, 1440 to 900), Fingerprint.traits(allOne))
        assertEquals(Fingerprint.Traits(4, 8, 1920 to 1080), Fingerprint.traits(mixed))
    }

    @Test fun scriptStartMatchesRust() {
        assertEquals(
            "(function boot(window,Navigator){const S=[50462976,117835012,185207048,252579084],HC=10,DM=4,DESK=false,SW=1440,SH=900",
            head(Fingerprint.script(ascending, false)),
        )
        assertEquals(
            "(function boot(window,Navigator){const S=[4294967295,4294967295,4294967295,4294967295],HC=10,DM=4,DESK=false,SW=2560,SH=1440",
            head(Fingerprint.script(allFf, false)),
        )
        assertEquals(
            "(function boot(window,Navigator){const S=[16843009,16843009,16843009,16843009],HC=10,DM=4,DESK=false,SW=1440,SH=900",
            head(Fingerprint.script(allOne, false)),
        )
        assertEquals(
            "(function boot(window,Navigator){const S=[2018915346,4041129114,1009589775,2020170315],HC=4,DM=8,DESK=false,SW=1920,SH=1080",
            head(Fingerprint.script(mixed, false)),
        )
        assertTrue(Fingerprint.script(mixed, false).endsWith("})(self,self.Navigator||self.WorkerNavigator);"))
        assertTrue(Fingerprint.script(mixed, true).contains("DESK=true"))
    }

    @Test fun differentSeedsGiveDifferentScripts() {
        assertNotEquals(Fingerprint.script(ascending, false), Fingerprint.script(allOne, false))
        assertNotEquals(Fingerprint.script(allFf, false), Fingerprint.script(mixed, false))
        // same traits (ascending and allOne) but still a different script: the seed words differ
        assertEquals(Fingerprint.traits(ascending), Fingerprint.traits(allOne))
    }

    @Test fun badSeedLengthIsRefused() {
        assertTrue(runCatching { Fingerprint.script(ByteArray(8), false) }.isFailure)
    }

    @Test fun bodyMatchesTheRustSource() {
        // Looks for src/fingerprint.rs above the working directory; only checks when the repo is there.
        var dir: File? = File(System.getProperty("user.dir") ?: ".").absoluteFile
        var rs: File? = null
        while (dir != null && rs == null) { rs = File(dir, "src/fingerprint.rs").takeIf { it.isFile }; dir = dir.parentFile }
        if (rs == null) return
        val text = rs.readText().replace("\r\n", "\n") // a Windows checkout
        val start = text.indexOf("const BODY: &str = r#\"") + "const BODY: &str = r#\"".length
        val body = text.substring(start, text.indexOf("\"#;", start))
        assertEquals(body, Fingerprint.BODY)
        val from = text.indexOf("const WORKERS: &str = r#\"") + "const WORKERS: &str = r#\"".length
        assertEquals(text.substring(from, text.indexOf("\"#;", from)), Fingerprint.WORKERS)
    }

    @Test fun seedIsKeptPerProfileSurvivesRenameAndGoesOnDelete() {
        val root = Files.createTempDirectory("wisp-fp").toFile()
        val p = Profiles(root)
        p.create("a"); p.create("b")
        val a = p.fpSeed("a")
        assertEquals(16, a.size)
        assertArrayEquals(a, p.fpSeed("a"))
        assertFalse("another profile gets another seed", a.contentEquals(p.fpSeed("b")))
        assertTrue(p.rename("a", "z"))
        assertArrayEquals(a, p.fpSeed("z"))
        assertArrayEquals(a, File(root, "z/fp_seed").readBytes())
        p.delete("z")
        assertFalse(File(root, "z/fp_seed").exists())
        root.deleteRecursively()
    }
}
