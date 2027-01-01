package app.wisp

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import android.webkit.URLUtil
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.URI

/**
 * Downloads wisp does itself. Android's own downloader always uses the phone's address, so a profile with a proxy must not use
 * it: here every connection, each redirect too, takes the profile's route or fails.
 */
object Downloads {
    private const val HOPS = 10

    /** Fetch `url` the way `route` says and save it. Returns the file's name. Blocks; throws with words for the user. */
    fun fetch(context: Context, url: String, headers: (String) -> List<Pair<String, String>>, disposition: String, mime: String, route: () -> Route, lookup: ((String) -> List<InetAddress>)? = null, count: (String, Long) -> Unit): String {
        return follow(url, headers, route, lookup) { r, at ->
            val type = r.header("Content-Type")?.substringBefore(';')?.trim().orEmpty().ifEmpty { mime }
            val name = URLUtil.guessFileName(at, r.header("Content-Disposition") ?: disposition, type.ifEmpty { null })
            val host = hostOf(at).orEmpty()
            save(context, name, type, r.body) { n -> count(host, n) }
        }
    }

    /** The file at `url` and what it says it is, up to `max` bytes, the same way as a download. Blocks; throws with words. */
    fun read(url: String, headers: (String) -> List<Pair<String, String>>, route: () -> Route, max: Int, lookup: ((String) -> List<InetAddress>)? = null): Pair<ByteArray, String> =
        follow(url, headers, route, lookup) { r, _ -> r.bytes(max) to r.header("Content-Type")?.substringBefore(';')?.trim().orEmpty() }

    /** `got` the answer at the end of the redirects, each of which takes the route and its own headers. */
    private fun <T> follow(url: String, headers: (String) -> List<Pair<String, String>>, route: () -> Route, lookup: ((String) -> List<InetAddress>)? = null, got: (Http.Reply, String) -> T): T {
        var at = url
        repeat(HOPS) {
            Http.send(route(), "GET", at, headers(at), lookup = lookup).use { r ->
                val next = r.header("Location")
                if (r.status in listOf(301, 302, 303, 307, 308) && next != null) {
                    val to = URI(at).resolve(next.replace(" ", "%20")).toString()
                    if (at.startsWith("https:", true) && !to.startsWith("https:", true)) throw IOException("the site sent the download to an address that is not secure")
                    at = to
                    return@use
                }
                if (r.status != 200) throw IOException("the server answered ${r.status}")
                return got(r, at)
            }
        }
        throw IOException("too many redirects")
    }

    /** A `data:` address holds the file itself (many small images are like that): nothing is fetched. */
    fun saveData(context: Context, url: String): String {
        val head = url.substringBefore(',', "").removePrefix("data:")
        if (',' !in url) throw IOException("the address is broken")
        val text = url.substringAfter(',')
        val bytes = if (head.endsWith(";base64", true)) java.util.Base64.getMimeDecoder().decode(Uri.decode(text)) else Uri.decode(text).toByteArray()
        val type = head.substringBefore(';').ifEmpty { "text/plain" }
        return save(context, URLUtil.guessFileName("https://wisp/image", null, type), type, bytes.inputStream()) {}
    }

    /** Into the phone's Download folder. On Android 8 and 9 that needs a permission, so there it is the app's own folder. */
    private fun save(context: Context, name: String, mime: String, from: InputStream, count: (Long) -> Unit): String {
        fun copy(out: java.io.OutputStream) = out.use { o ->
            val buf = ByteArray(65_536)
            while (true) { val n = from.read(buf); if (n < 0) break; o.write(buf, 0, n); count(n.toLong()) }
        }
        if (Build.VERSION.SDK_INT < 29) {
            val dir = context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: throw IOException("the phone's storage is not available")
            val dot = name.lastIndexOf('.').let { if (it <= 0) name.length else it }
            val file = generateSequence(1) { it + 1 }.map { File(dir, if (it == 1) name else name.substring(0, dot) + "-$it" + name.substring(dot)) }.first { !it.exists() }
            try { copy(file.outputStream()) } catch (e: Throwable) { file.delete(); throw e }
            return "Android/data/${context.packageName}/files/Download/${file.name}"
        }
        val cr = context.contentResolver
        val row = ContentValues().apply {
            put(MediaStore.Downloads.DISPLAY_NAME, name)
            if (mime.isNotEmpty()) put(MediaStore.Downloads.MIME_TYPE, mime)
            put(MediaStore.Downloads.IS_PENDING, 1) // hidden from other apps until it is whole
        }
        val uri = cr.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, row) ?: throw IOException("the phone's Download folder is not available")
        try {
            copy(cr.openOutputStream(uri) ?: throw IOException("the phone's Download folder is not available"))
            cr.update(uri, ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }, null, null)
        } catch (e: Throwable) { runCatching { cr.delete(uri, null, null) }; throw e }
        return name
    }
}
