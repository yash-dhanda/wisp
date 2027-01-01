package app.wisp

import java.io.InputStream
import java.io.OutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.NetworkInterface
import java.net.ServerSocket
import java.net.Socket
import java.security.SecureRandom
import java.util.Base64
import java.util.Collections
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/**
 * Everything the app talks to in [AppTest], inside the test itself: a site, a server for share links, and an HTTP and a SOCKS5
 * proxy that want a login. Every request is written down with the way it came: "direct", "http" or "socks5".
 */
class Stage {
    class Ask(val via: String, val host: String, val method: String, val path: String, val cookie: String) {
        override fun toString() = "$via $method $host$path"
    }

    companion object {
        /** Hears UDP on this phone's own address. Made once, before the first proxy: from then on this process gets no more UDP sockets. */
        val ear: DatagramSocket? by lazy { runCatching { DatagramSocket(0, InetAddress.getByName(own)) }.getOrNull()?.also { s -> thread(isDaemon = true) { val p = DatagramPacket(ByteArray(2048), 2048); while (true) { s.receive(p); heard.incrementAndGet() } } } }
        val heard = AtomicInteger()
        /** Read once, for the same reason: without UDP sockets Android cannot list the phone's networks any more. */
        val own: String by lazy { ownAddress() }
        private fun ownAddress(): String = NetworkInterface.getNetworkInterfaces().toList().flatMap { it.inetAddresses.toList() }
            .firstOrNull { it is Inet4Address && !it.isLoopbackAddress && !it.isLinkLocalAddress }?.hostAddress ?: error("this device is on no network")

        /** Every way a page has to send UDP to `at`: a STUN server, a TURN server and another caller, by WebRTC in the page and in an empty frame. */
        private fun udpPage(at: String) = """<!doctype html><title>UDP</title><script>(async()=>{
const at='$at',[ip,port]=at.split(':'),f=document.createElement('iframe');document.documentElement.append(f);
const tries=[window,f.contentWindow].map(async w=>{
  const ice={iceServers:[{urls:'stun:'+at},{urls:'turn:'+at+'?transport=udp',username:'u',credential:'p'}]};
  const a=new w.RTCPeerConnection(ice),b=new w.RTCPeerConnection();a.createDataChannel('x');
  await a.setLocalDescription(await a.createOffer());await b.setRemoteDescription(a.localDescription);
  await b.setLocalDescription(await b.createAnswer());await a.setRemoteDescription(b.localDescription);
  await a.addIceCandidate({candidate:'candidate:1 1 udp 2122260223 '+ip+' '+port+' typ host',sdpMid:'0',sdpMLineIndex:0});
});
const said=(await Promise.all(tries.map(t=>t.then(()=>'sent',e=>String(e))))).join('+');
new Image().src='/tried?'+encodeURIComponent(said);
})()</script>"""

        /** No name server knows it: a page there can only load if the proxy, not the phone, looks it up. */
        const val FAR = "wisp-app-test.invalid"
        /** One host of the short list and one of the big one. */
        val ADS = listOf("ad.doubleclick.net", "www.googletagmanager.com")
        const val USER = "alice"
        const val PASS = "s3cret"
        /** The one real site the proxies pass on to, to see a secure page through them. */
        const val REAL = "example.com"
    }

    val asks: MutableList<Ask> = Collections.synchronizedList(ArrayList())
    /** Every "host:port" a proxy was asked for with the right login, and how often a login was wrong or missing. */
    val tunnels: MutableList<String> = Collections.synchronizedList(ArrayList())
    val strangers: MutableList<String> = Collections.synchronizedList(ArrayList())
    val shares = ConcurrentHashMap<String, ByteArray>()
    /** This many requests for a new link are turned away first, as the real server does after 5 a minute. */
    val tooMany = AtomicInteger()
    /** The app update on offer: what releases.json says of it, and the file. */
    var update: Pair<String, ByteArray>? = null
    private val tokens = ConcurrentHashMap<String, String>()

    /** The phone's own address on its network. Not 127.0.0.1: WebView and wisp treat that one differently. */
    val address: String = own
    init { ear }
    private val site = listen { serve(it, "direct", null) }
    private val http = listen(::httpProxy)
    private val socks = listen(::socksProxy)
    val port get() = site.localPort

    fun near(path: String) = "http://$address:$port$path"
    fun far(path: String) = "http://$FAR$path"
    fun proxy(kind: ProxyKind, pass: String = PASS) = ProxySpec(kind, address, (if (kind == ProxyKind.Http) http else socks).localPort, USER, pass)
    fun saw(path: String, via: String? = null) = synchronized(asks) { asks.filter { it.path.startsWith(path) && (via == null || it.via == via) } }
    fun close() { for (s in listOf(site, http, socks)) runCatching { s.close() } }

    private fun listen(serve: (Socket) -> Unit) = ServerSocket(0, 100).also { s ->
        thread(isDaemon = true) {
            while (true) {
                val c = runCatching { s.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { runCatching { c.soTimeout = 20_000; c.use(serve) } }
            }
        }
    }

    private fun reply(out: OutputStream, status: String, type: String, body: ByteArray, more: String = "") {
        out.write("HTTP/1.1 $status\r\nContent-Type: $type\r\nContent-Length: ${body.size}\r\nCache-Control: no-store\r\n${more}Connection: close\r\n\r\n".toByteArray() + body)
        out.flush()
    }

    private fun page(title: String, more: String = "") = ("<!doctype html><meta name=viewport content='width=device-width'><title>$title</title>" +
        "<body style='font:18px sans-serif;margin:24px;background:#f3efe6'><h1>$title</h1><p>A page made by the test.</p>$more" +
        "<script>new Image().src='/saw?ck='+encodeURIComponent(document.cookie)+'&ls='+encodeURIComponent(localStorage.getItem('token'))</script>").toByteArray()

    private fun serve(c: Socket, via: String, early: Head?) {
        val head = early ?: parseHead(readHead(c.getInputStream()) ?: return)
        val (method, target) = head.first.split(' ')
        val path = if (target.startsWith("http://")) "/" + target.substring(7).substringAfter('/', "") else target
        val host = head.header("Host").orEmpty()
        val body = c.getInputStream().upTo(head.header("Content-Length")?.toIntOrNull() ?: 0)
        asks.add(Ask(via, host, method, path, head.header("Cookie").orEmpty()))
        val out = c.getOutputStream()
        fun json(status: String, text: String) = reply(out, status, "application/json", text.toByteArray())
        when {
            path.startsWith("/in") -> reply(
                out, "200 OK", "text/html", page("Signed in", "<script>localStorage.setItem('token','t0k3n')</script>"),
                "Set-Cookie: sid=secret1; Path=/; HttpOnly; Max-Age=86400\r\nSet-Cookie: tmp=2; Path=/\r\n",
            )
            path.startsWith("/button") -> reply(out, "200 OK", "text/html", page("Button", "<p><button disabled style='font-size:24px' onclick=\"document.title='pressed '+(++window.n||(window.n=1))\">Press</button><script>console.log('the page says hello');console.error('and an error')</script>"))
            path.startsWith("/page") -> reply(out, "200 OK", "text/html", page("Page ${path.removePrefix("/page")}"))
            path.startsWith("/long") -> reply(out, "200 OK", "text/html", page("Long", (1..120).joinToString("") { "<p>Line $it of a long page</p>" }))
            path.startsWith("/probe") -> reply(out, "200 OK", "text/html", Probe.page(if (path.startsWith("/probe-rtc")) Probe.RTC else Probe.LOOK, "/never", "new Image().src='/said?'+encodeURIComponent(t)+'&'+location.pathname").toByteArray())
            // Asks for name lookups in both ways a page has: a tag, and a header.
            path.startsWith("/hints") -> reply(
                out, "200 OK", "text/html", page("Hints", (1..5).joinToString("") { "<link rel=dns-prefetch href='//tag$it-${path.hashCode()}.$FAR'>" }),
                "Link: <http://head-${path.hashCode()}.$FAR>; rel=dns-prefetch\r\nX-DNS-Prefetch-Control: on\r\n",
            )
            path.startsWith("/many") -> reply(out, "200 OK", "text/html", page("Many", (1..40).joinToString("") { "<img src='http://$address:$port/pic-$it-of$path'>" }))
            path.startsWith("/mic") -> reply(out, "200 OK", "text/html", page("Mic", "<script>navigator.mediaDevices.getUserMedia({audio:true}).catch(e=>new Image().src='/mic-said?'+e.name)</script>"))
            path.startsWith("/ads") -> reply(out, "200 OK", "text/html", page("Ads", ADS.joinToString("") { "<img src='http://$it/x.gif'>" }))
            path.startsWith("/members") ->
                if (parseBasic(head.header("Authorization")) == USER to PASS) reply(out, "200 OK", "text/html", page("Members"))
                else reply(out, "401 Unauthorized", "text/html", page("Not signed in"), "WWW-Authenticate: Basic realm=\"members\"\r\n")
            path.startsWith("/udp") -> reply(out, "200 OK", "text/html", udpPage("$address:${ear?.localPort ?: 9}").toByteArray())
            path.startsWith("/leak.m3u8") -> reply(out, "200 OK", "application/x-mpegURL", "#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nleak-part.ts\n#EXT-X-ENDLIST\n".toByteArray())
            path.startsWith("/never") -> Thread.sleep(3_000)
            path.startsWith("/local") -> reply(out, "200 OK", "text/html", page("Local", "<video muted autoplay preload=auto src='http://$address:$port/leak.m3u8'></video><script>for(const h of ['127.0.0.1','localhost'])new Image().src='http://'+h+':$port/leak?'+h</script>"))
            path.startsWith("/file") -> reply(out, "200 OK", "application/octet-stream", "the file".toByteArray(), "Content-Disposition: attachment; filename=\"wisp-test.bin\"\r\n")
            path.startsWith("/t.user.js") -> reply(
                out, "200 OK", "text/plain",
                ("// ==UserScript==\n// @name Wisp test script\n// @version 1.0\n// @description Tells the test that it ran\n// @match *://*/page*\n// @run-at document-start\n// @grant GM_setValue\n// @grant GM_getValue\n// ==/UserScript==\n" +
                    "GM_setValue('n',(GM_getValue('n')||0)+1);new Image().src='/script?n='+GM_getValue('n');").toByteArray(),
            )
            path == "/releases.json" -> json("200 OK", update?.first ?: "{}")
            path == "/downloads/wisp-android.apk" -> reply(out, "200 OK", "application/vnd.android.package-archive", update?.second ?: ByteArray(0))
            path == "/api/share" && method == "POST" && tooMany.getAndUpdate { maxOf(it - 1, 0) } > 0 ->
                json("429 Too Many Requests", "{\"error\":\"Too many links at once. Wait a minute.\"}")
            path == "/api/share" && method == "POST" -> {
                fun id(n: Int) = Base64.getUrlEncoder().withoutPadding().encodeToString(ByteArray(n).also { SecureRandom().nextBytes(it) })
                val (key, token) = id(16) to id(16)
                shares[key] = body; tokens[key] = token
                json("201 Created", "{\"id\":\"$key\",\"revoke\":\"$token\",\"expires\":${System.currentTimeMillis() + 3_600_000}}")
            }
            path.startsWith("/api/share/") -> {
                val key = path.removePrefix("/api/share/").removeSuffix("/take")
                if (method == "DELETE" && head.header("X-Wisp-Revoke") == tokens[key]) { shares.remove(key); json("200 OK", "{}") }
                else shares.remove(key)?.takeIf { method == "POST" }?.let { reply(out, "200 OK", "application/octet-stream", it) }
                    ?: json("404 Not Found", "{\"error\":\"This link was already opened, was cancelled, or has run out.\"}")
            }
            else -> reply(out, if (path.startsWith("/favicon")) "404 Not Found" else "200 OK", "text/plain", ByteArray(0))
        }
    }

    /** The far host, or this phone's own address, is the test's site; the one real site is passed on; anything else is refused. */
    private fun mine(host: String) = host == FAR || host == address || host == "127.0.0.1" || host == "localhost"

    private fun pass(c: Socket, host: String, port: Int) {
        Socket(host, port).use { up ->
            val t = thread(isDaemon = true) { runCatching { c.getInputStream().copyTo(up.getOutputStream()); up.shutdownOutput() } }
            runCatching { up.getInputStream().copyTo(c.getOutputStream()); c.shutdownOutput() }
            t.join(2_000)
        }
    }

    private fun httpProxy(c: Socket) {
        val head = parseHead(readHead(c.getInputStream()) ?: return)
        val out = c.getOutputStream()
        if (parseBasic(head.header("Proxy-Authorization")) != USER to PASS) {
            strangers.add(head.first)
            out.write("HTTP/1.1 407 No\r\nProxy-Authenticate: Basic realm=\"stage\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray())
            return
        }
        when (val r = classify(head)) {
            is Request.Tunnel -> {
                tunnels.add("${r.host}:${r.port}")
                if (!mine(r.host) && r.host != REAL) { out.write("HTTP/1.1 502 No\r\nContent-Length: 0\r\n\r\n".toByteArray()); return }
                if (mine(r.host)) { out.write("HTTP/1.1 200 OK\r\n\r\n".toByteArray()); serve(c, "http", null) }
                else { out.write("HTTP/1.1 200 OK\r\n\r\n".toByteArray()); pass(c, r.host, r.port) }
            }
            is Request.Plain -> { tunnels.add("${r.host}:${r.port}"); if (mine(r.host)) serve(c, "http", head) }
            is Request.Bad -> {}
        }
    }

    private fun InputStream.exactly(n: Int) = upTo(n).also { check(it.size == n) }

    private fun socksProxy(c: Socket) {
        val i = c.getInputStream(); val o = c.getOutputStream()
        val offers = i.exactly(2)[1].toInt().let { i.exactly(it) }
        if (2.toByte() !in offers) { strangers.add("socks5 without a login"); o.write(byteArrayOf(5, -1)); return }
        o.write(byteArrayOf(5, 2))
        val user = String(i.exactly(i.exactly(2)[1].toInt())); val pass = String(i.exactly(i.exactly(1)[0].toInt()))
        if (user != USER || pass != PASS) { strangers.add("socks5 with a wrong login"); o.write(byteArrayOf(1, 1)); return }
        o.write(byteArrayOf(1, 0))
        val host = when (i.exactly(4)[3].toInt()) {
            1 -> i.exactly(4).joinToString(".") { (it.toInt() and 255).toString() }
            3 -> String(i.exactly(i.exactly(1)[0].toInt() and 255))
            else -> { i.exactly(16); "an IPv6 address" }
        }
        val port = i.exactly(2).let { (it[0].toInt() and 255 shl 8) or (it[1].toInt() and 255) }
        tunnels.add("$host:$port")
        if (!mine(host) && host != REAL) { o.write(byteArrayOf(5, 5, 0, 1, 0, 0, 0, 0, 0, 0)); return }
        o.write(byteArrayOf(5, 0, 0, 1, 0, 0, 0, 0, 0, 0))
        if (mine(host)) serve(c, "socks5", null) else pass(c, host, port)
    }
}
