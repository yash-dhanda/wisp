package app.wisp

import java.io.IOException
import java.io.InputStream
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

/**
 * One profile as a zip file, to move it to another phone: its settings, history, device look and proxy address.
 * Not its logins: WebView keeps cookies where only it can read them, so a moved profile starts signed out.
 * The proxy password is left out too. Entry names are looked up in a fixed list, never used as paths.
 */
object ProfileBundle {
    private val FILES = listOf("fp_seed", "last_url", "history", "zoom", "ua", "lang", "tz", "tz_auto", "rtc", "geo", Profiles.PINNED, Profiles.LITE, PROXY_LOCK)
    private const val MAX_BYTES = 1 shl 20
    private const val MAX_ENTRIES = 32

    class Imported(val name: String, val proxy: ProxySpec)

    fun export(p: Profiles, name: String, proxy: ProxySpec, out: OutputStream) {
        require(p.exists(name))
        p.fpSeed(name) // made now if the profile never woke, so the copy keeps this device look
        ZipOutputStream(out).use { zip ->
            fun put(entry: String, bytes: ByteArray) { zip.putNextEntry(ZipEntry(entry)); zip.write(bytes); zip.closeEntry() }
            put("name", name.toByteArray())
            for (f in FILES) p.fileOf(name, f).takeIf { it.isFile }?.let { put(f, it.readBytes()) }
            if (proxy.kind != ProxyKind.None) put("proxy", listOf(proxy.kind.label, proxy.host, proxy.port, proxy.user).joinToString("\t").toByteArray())
        }
    }

    /** Makes a new profile from `input`; a name that is taken gets -2, -3 and so on. Throws IOException for a file that is not a bundle. */
    fun import(p: Profiles, input: InputStream): Imported {
        val got = HashMap<String, ByteArray>()
        ZipInputStream(input).use { zip ->
            while (true) {
                val e = zip.nextEntry ?: break
                if (got.size >= MAX_ENTRIES) throw IOException("This is not a wisp profile file.")
                val bytes = zip.upTo(MAX_BYTES + 1)
                if (bytes.size > MAX_BYTES) throw IOException("This is not a wisp profile file.")
                got[e.name] = bytes
            }
        }
        if ("fp_seed" !in got && "name" !in got) throw IOException("This is not a wisp profile file.")
        val name = freeName(p, got["name"]?.toString(Charsets.UTF_8)?.trim()?.takeIf { validName(it) } ?: "imported")
        p.create(name)
        try {
            fun text(f: String) = got[f]?.toString(Charsets.UTF_8)?.trim().orEmpty()
            // First: a profile that never went direct must not start to, even when its proxy cannot be set here.
            if (PROXY_LOCK in got || "proxy" in got) p.setFlag(name, PROXY_LOCK, true)
            got["fp_seed"]?.takeIf { it.size == Fingerprint.SEED_BYTES }?.let { p.fileOf(name, "fp_seed").writeBytes(it) }
            got["history"]?.let { h ->
                val f = p.fileOf(name, "history")
                f.writeBytes(h)
                p.saveHistory(name, p.history(name).take(200)) // re-written through the same parser, which drops bad lines
            }
            applySettings(p, name, got.keys, ::text)
            return Imported(name, proxyOf(text("proxy")))
        } catch (e: Throwable) {
            p.delete(name); throw e
        }
    }

    /** `want`, or the same with -2, -3 and so on when a profile has that name. */
    fun freeName(p: Profiles, want: String): String =
        generateSequence(1) { it + 1 }.map { if (it == 1) want else "${want.take(60)}-$it" }.first { !p.exists(it) }

    /** A profile's small settings files from somewhere else: each value is checked, and one that does not fit is left out. */
    fun applySettings(p: Profiles, name: String, have: Set<String>, text: (String) -> String) {
        p.setLastUrl(name, text("last_url"))
        p.setLook(name, Look(
            zoom = text("zoom").toIntOrNull()?.takeIf { it in 50..300 } ?: 100,
            ua = text("ua").takeIf { it in UserAgents.keys } ?: UserAgents.DEFAULT,
            lang = text("lang").takeIf { validLang(it) } ?: "",
            tz = text("tz").takeIf { validTz(it) } ?: "",
            tzAuto = text("tz_auto").takeIf { validZone(it) } ?: "",
            rtc = text("rtc").takeIf { it == "off" } ?: "",
            geo = text("geo").takeIf { validGeo(it) } ?: "",
        ))
        for (flag in listOf(Profiles.PINNED, Profiles.LITE)) if (flag in have) p.setFlag(name, flag, true)
    }

    private fun proxyOf(line: String): ProxySpec {
        val f = line.split('\t')
        if (f.size != 4) return ProxySpec()
        val spec = ProxySpec(ProxyKind.values().firstOrNull { it.label == f[0] } ?: return ProxySpec(), f[1], f[2].toIntOrNull() ?: return ProxySpec(), f[3], "")
        return if (spec.kind != ProxyKind.None && proxyProblem(spec) == null) spec else ProxySpec()
    }
}
