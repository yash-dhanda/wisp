#!/usr/bin/env python3
"""Local stand-ins for the iPhone proxy leak tests: a target site, an HTTP CONNECT proxy and a SOCKS5 proxy
(both with a login), a UDP listener that plays STUN server, and a multicast DNS listener. Standard library only.

A connection to the target is "through the proxy" when its source port is one the proxy opened itself.
Anything else reached the site around the proxy. Names ending in .wisp-test exist only inside these proxies.

The site is reached by this Mac's .local name. Not by its network address: the Simulator shares that address, and iOS
never sends a connection to its own address through a proxy. Names like wisp-ios-dns-*.local are asked by the page; a
question for one on the multicast DNS group means something looked it up itself instead of leaving it to the proxy."""
import base64, json, re, select, socket, socketserver, ssl, sys, threading, time, urllib.parse

LAN = sys.argv[1]  # this Mac's address on the local network: not loopback, so nothing is exempt by itself
TARGET, HTTP_PROXY, SOCKS_PROXY, STUN, SECURE = 8931, 8932, 8933, 8934, 8935
TLS = sys.argv[2] if len(sys.argv) > 2 else None  # a folder with leaf.pem and leaf.key: also serve HTTPS (see http3.sh)
USER, PASSWORD = "wisp", "s3cret"
lock = threading.Lock()
proxy_stopped = threading.Event()


def empty():
    return {"connections": [], "requests": [], "upstream": {}, "proxy": [], "dns": [], "udp": 0, "quic": 0}


log = empty()


def note(key, value):
    with lock:
        log[key].append(value)


PAGE = r"""<!doctype html><meta name=viewport content="width=device-width"><title>probe</title><body>probe
<link rel=preconnect href="http://@LOCAL@.local:@PORT@"><link rel=preconnect href="http://pre.wisp-test:@PORT@">
<link rel=dns-prefetch href="//wisp-ios-dns-prefetch-@RUN@.local"><link rel=preconnect href="http://wisp-ios-dns-preconnect-@RUN@.local">
<link rel=dns-prefetch href="//prefetch-@RUN@.wisp-test"><link rel=prefetch href="/prefetch"><link rel=preload as=fetch href="/preload">
<a id=ping href="#here" ping="/ping">ping</a><a href="http://wisp-ios-dns-link-@RUN@.local/">link</a>
<script>
const B = location.origin, done = [];
const img = u => new Image().src = u;
img(B + '/img'); img('http://name.wisp-test:@PORT@/img-name'); img('http://wisp-ios-dns-img-@RUN@.local:@PORT@/img-dns');
img('http://@IP@:@PORT@/ownaddr');
for (const a of ['203.0.113.5', '192.0.2.9', '198.51.100.9', '[2001:db8::5]'])
  img('http://' + a + ':@PORT@/literal');
for (const [tag, u] of [['video', 'http://203.0.113.77:@PORT@/video.mp4'], ['audio', 'http://media.wisp-test:@PORT@/audio.mp3'], ['video', 'http://hls.wisp-test:@PORT@/hls.m3u8']]) {
  const m = document.createElement(tag); m.className = 'far'; m.muted = true; m.setAttribute('playsinline', ''); m.src = u; document.body.append(m); }
img('http://127.0.0.1:@PORT@/loopback');
fetch('/fetch'); fetch('/redirect'); navigator.sendBeacon('/beacon', 'x');
const x = new XMLHttpRequest(); x.open('GET', '/xhr'); x.send();
document.getElementById('ping').click();
const f = document.createElement('iframe'); f.src = '/frame'; document.body.append(f);
try { new WebSocket('ws://' + location.host + '/ws'); } catch (e) {}
try { new EventSource('/events'); } catch (e) {}
try { new Worker(URL.createObjectURL(new Blob(["fetch('" + B + "/worker')"]))); } catch (e) {}
for (const [tag, path] of [['video', '/video.mp4'], ['audio', '/audio.mp3'], ['video', '/hls.m3u8']]) {
  const m = document.createElement(tag); m.muted = true; m.autoplay = true; m.preload = 'auto';
  m.setAttribute('playsinline', ''); if (tag === 'video') m.poster = '/poster' + path.replace('/', '-');
  m.src = path; document.body.append(m); m.load(); const p = m.play(); if (p) p.catch(() => {});
}
function rtc(scope, label) {
  try {
    const c = new scope.RTCPeerConnection({iceServers: [{urls: 'stun:@IP@:@STUN@'}]});
    c.createDataChannel('x'); c.createOffer().then(o => c.setLocalDescription(o));
    done.push(label + '=made');
  } catch (e) { done.push(label + '=none'); }
}
rtc(window, 'rtc');
try { new WebTransport('https://@IP@:@STUN@/').ready.catch(() => {}); done.push('wt=made'); } catch (e) { done.push('wt=none'); }
const blank = document.createElement('iframe'); document.body.append(blank); rtc(blank.contentWindow, 'rtcblank');
const boxed = document.createElement('iframe'); boxed.sandbox = 'allow-same-origin'; document.body.append(boxed);
rtc(boxed.contentWindow, 'rtcboxed');
setTimeout(() => fetch('/report?' + done.join('&')), 3000);
</script>"""

# A page that keeps asking, and asks once more while it is being closed.
TICK = r"""<!doctype html><title>tick</title>tick<script>
setInterval(() => { fetch('/tick'); new Image().src = 'http://name.wisp-test:@PORT@/tick-name?' + Date.now(); }, 200);
addEventListener('pagehide', () => navigator.sendBeacon('/bye', 'x'));
</script>"""


# A page that keeps opening new connections, so a browser that has been told about HTTP/3 gets its chance to use it.
SECURE_PAGE = r"""<!doctype html><title>secure</title>secure<script>
setInterval(() => fetch('/secure-tick?' + Date.now()), 1000);
</script>"""


class Target(socketserver.BaseRequestHandler):
    secure = False

    def handle(self):
        ip, port = self.client_address
        conn = {"ip": ip, "port": port, "control": False, "agent": ""}
        note("connections", conn)
        f = self.request.makefile("rb")
        while True:
            line = f.readline().decode("latin-1")
            if not line:
                return
            parts = line.split()
            if len(parts) < 2:
                return
            method, path = parts[0], parts[1]
            headers = {}
            while True:
                h = f.readline().decode("latin-1").strip()
                if not h:
                    break
                k, _, v = h.partition(":")
                headers[k.lower()] = v.strip()
            f.read(int(headers.get("content-length", 0)))
            if path.startswith("http://"):  # absolute form: should only arrive at the proxy
                path = "/" + path.split("/", 3)[3]
            if path.startswith("/_"):
                return self.control(conn, path)
            conn["agent"] = headers.get("user-agent", "")
            note("requests", {"path": path, "port": port, "agent": conn["agent"]})
            if not self.answer(path):
                return

    def send(self, status, kind, body, extra=""):
        if self.secure:
            extra += 'Alt-Svc: h3=":%d"; ma=600\r\nConnection: close\r\n' % SECURE
        head = "HTTP/1.1 %s\r\nContent-Type: %s\r\nContent-Length: %d\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\n%s\r\n"
        self.request.sendall((head % (status, kind, len(body), extra)).encode() + body)

    def control(self, conn, path):
        conn["control"] = True
        if conn["ip"] == "127.0.0.1":
            if path == "/_proxy_stop":
                proxy_stopped.set()
            elif path == "/_proxy_start":
                proxy_stopped.clear()
        global log
        with lock:
            body = json.dumps(log).encode()
            if path == "/_reset":
                # The proxy's own ports stay: a kept-open connection made before the reset is still its own.
                log = dict(empty(), upstream=log["upstream"])
        self.send("200 OK", "application/json", body, "Connection: close\r\n")

    def answer(self, path):
        url = urllib.parse.urlparse(path)
        query = urllib.parse.parse_qs(url.query)
        fill = lambda page: (page.replace("@IP@", LAN).replace("@PORT@", str(TARGET)).replace("@STUN@", str(STUN))
                             .replace("@RUN@", query.get("run", ["0"])[0]).replace("@LOCAL@", socket.gethostname().split(".")[0]).encode())
        if url.path == "/secure":
            self.send("200 OK", "text/html", fill(SECURE_PAGE))
            return False
        if self.secure:
            self.send("200 OK", "text/plain", b"ok")
            return False
        if url.path == "/probe":
            self.send("200 OK", "text/html", fill(PAGE))
        elif url.path == "/tick.html":
            self.send("200 OK", "text/html", fill(TICK))
        elif url.path == "/sw.html":
            self.send("200 OK", "text/html", b"<!doctype html><title>worker</title>")
        elif url.path == "/sw.js":
            self.send("200 OK", "text/javascript", fill(
                "self.addEventListener('message', e => e.waitUntil(fetch('http://@LOCAL@.local:@PORT@/sw-fetch', {mode:'no-cors'})));"))
        elif url.path == "/redirect":
            self.send("302 Found", "text/plain", b"", "Location: /redirected\r\n")
        elif url.path == "/file":
            self.send("200 OK", "application/octet-stream", b"x" * 2048, 'Content-Disposition: attachment; filename="leak.bin"\r\n')
        elif url.path == "/slow":
            self.request.sendall(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"slow.bin\"\r\nContent-Length: 100000000\r\n\r\n")
            try:
                for _ in range(200):
                    self.request.sendall(b"y" * 4096)
                    note("requests", {"path": "/slow-more", "port": self.client_address[1], "agent": ""})
                    time.sleep(0.1)
            except OSError:
                pass
            return False
        elif url.path == "/hls.m3u8":
            self.send("200 OK", "application/vnd.apple.mpegurl", b"#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\nsegment.ts\n#EXT-X-ENDLIST\n")
        elif url.path in ("/video.mp4", "/audio.mp3"):
            self.send("200 OK", "video/mp4" if url.path.endswith("mp4") else "audio/mpeg", b"\0" * 4096, "Accept-Ranges: bytes\r\n")
        elif url.path == "/events":
            self.send("200 OK", "text/event-stream", b"data: x\n\n")
        else:
            self.send("200 OK", "text/plain", b"ok")
        return True


class SecureTarget(Target):
    secure = True

    def setup(self):
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(TLS + "/leaf.pem", TLS + "/leaf.key")
        try:
            self.request = context.wrap_socket(self.request, server_side=True)
        except (OSError, ssl.SSLError):
            self.request = None

    def handle(self):
        if self.request is None:
            return
        try:
            super().handle()
        except (OSError, ssl.SSLError):
            pass


def pipe(a, b):
    try:
        idle = time.monotonic() + 60
        while not proxy_stopped.is_set() and time.monotonic() < idle:
            ready, _, _ = select.select([a, b], [], [], 0.1)
            if ready:
                idle = time.monotonic() + 60
            for s in ready:
                data = s.recv(65536)
                if not data:
                    return
                (b if s is a else a).sendall(data)
    except OSError:
        return


def dial(kind, host, port):
    """The proxy's own connection to the site. Its source port is what marks a request as proxied."""
    asked = {"kind": kind, "host": host, "port": port}
    note("proxy", asked)
    if proxy_stopped.is_set():
        raise OSError("test proxy stopped")
    if not (host.endswith(".wisp-test") or host.endswith(".local") or host in (LAN, "127.0.0.1", "localhost")):
        raise OSError("this test proxy does not go to the internet")
    up = socket.create_connection((LAN if host != "127.0.0.1" else host, port), 10)
    with lock:
        log["upstream"][up.getsockname()[1]] = kind.split("-")[0]
    return up


class HttpProxy(socketserver.BaseRequestHandler):
    def handle(self):
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = self.request.recv(65536)
            if not chunk:
                return
            data += chunk
        head, _, rest = data.partition(b"\r\n\r\n")
        lines = head.decode("latin-1").split("\r\n")
        method, target = lines[0].split()[:2]
        want = "Basic " + base64.b64encode(("%s:%s" % (USER, PASSWORD)).encode()).decode()
        if not any(l.lower().startswith("proxy-authorization:") and l.split(":", 1)[1].strip() == want for l in lines[1:]):
            self.request.sendall(b'HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm="t"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n')
            return
        try:
            if method == "CONNECT":
                host, _, port = target.rpartition(":")
                up = dial("http-connect", host, int(port))
                self.request.sendall(b"HTTP/1.1 200 Connection established\r\n\r\n")
                up.sendall(rest)
            else:
                url = urllib.parse.urlparse(target)
                up = dial("http-get", url.hostname, url.port or 80)
                up.sendall(data)
        except OSError:
            self.request.sendall(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            return
        pipe(self.request, up)
        up.close()


class SocksProxy(socketserver.BaseRequestHandler):
    def read(self, n):
        data = b""
        while len(data) < n:
            chunk = self.request.recv(n - len(data))
            if not chunk:
                raise OSError("closed")
            data += chunk
        return data

    def handle(self):
        try:
            _, count = self.read(2)
            if 2 not in self.read(count):
                return self.request.sendall(b"\x05\xff")
            self.request.sendall(b"\x05\x02")
            _, n = self.read(2)
            user = self.read(n).decode()
            password = self.read(self.read(1)[0]).decode()
            if (user, password) != (USER, PASSWORD):
                return self.request.sendall(b"\x01\x01")
            self.request.sendall(b"\x01\x00")
            _, command, _, kind = self.read(4)
            if kind == 1:
                host = socket.inet_ntoa(self.read(4))
            elif kind == 3:
                host = self.read(self.read(1)[0]).decode()
            else:
                host = socket.inet_ntop(socket.AF_INET6, self.read(16))
            port = int.from_bytes(self.read(2), "big")
            if command != 1:
                return self.request.sendall(b"\x05\x07\x00\x01" + b"\0" * 6)
            try:
                up = dial("socks5-name" if kind == 3 else "socks5-address", host, port)
            except OSError:
                return self.request.sendall(b"\x05\x04\x00\x01" + b"\0" * 6)
            self.request.sendall(b"\x05\x00\x00\x01" + b"\0" * 6)
            pipe(self.request, up)
            up.close()
        except OSError:
            return


class Server(socketserver.ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True
    request_queue_size = 64


def count_udp(port, key):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.bind(("0.0.0.0", port))
    while True:
        s.recvfrom(4096)
        with lock:
            log[key] += 1


def mdns():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEPORT, 1)
    s.bind(("", 5353))
    for interface in (LAN, "127.0.0.1"):
        try:
            s.setsockopt(socket.IPPROTO_IP, socket.IP_ADD_MEMBERSHIP, socket.inet_aton("224.0.0.251") + socket.inet_aton(interface))
        except OSError:
            pass
    while True:
        data = s.recvfrom(9000)[0]
        for name in re.findall(rb"wisp-ios-dns-[a-z]+-[0-9]+", data):
            note("dns", name.decode())


for address, handler in ((("0.0.0.0", TARGET), Target), (("127.0.0.1", HTTP_PROXY), HttpProxy), (("127.0.0.1", SOCKS_PROXY), SocksProxy)):
    threading.Thread(target=Server(address, handler).serve_forever, daemon=True).start()
threading.Thread(target=count_udp, args=(STUN, "udp"), daemon=True).start()
if TLS:
    threading.Thread(target=Server(("0.0.0.0", SECURE), SecureTarget).serve_forever, daemon=True).start()
    threading.Thread(target=count_udp, args=(SECURE, "quic"), daemon=True).start()
threading.Thread(target=mdns, daemon=True).start()
print("ready", flush=True)
while True:
    time.sleep(3600)
