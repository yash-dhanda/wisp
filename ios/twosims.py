#!/usr/bin/env python3
"""Two Simulators as two devices: an account made on one, logged in on the other (WispScreens/TwoDeviceScreens.swift).

Starts the account Worker on this Mac (port 8802, nothing goes to Cloudflare), a test site that signs people in, and an
HTTP proxy that notes what goes through it; puts 300 profiles on the first Simulator; runs both sides at once; stops the
Worker half way, for the part without a server; and says what the site and the proxy saw.

Usage: ios/twosims.py <first simulator id> <second simulator id> [folder for logs and pictures]"""
import base64, os, random, shutil, signal, socket, socketserver, string, subprocess, sys, tempfile, threading, time, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
FIRST, SECOND = sys.argv[1], sys.argv[2]
OUT = os.path.abspath(sys.argv[3] if len(sys.argv) > 3 else os.path.join(HERE, "build", "twosims"))
SEEDED = 300
HOST = subprocess.check_output(["scutil", "--get", "LocalHostName"], text=True).strip() + ".local"
flags, requests, tunnels, lock = set(), [], [], threading.Lock()


class Threads(socketserver.ThreadingTCPServer):
    daemon_threads = True
    allow_reuse_address = True


class Site(socketserver.BaseRequestHandler):
    def handle(self):
        head = b""
        while b"\r\n\r\n" not in head:
            got = self.request.recv(4096)
            if not got:
                return
            head += got
        lines = head.decode("latin1").split("\r\n")
        path = lines[0].split(" ")[1]
        if path.startswith("/set/") or path.startswith("/has/"):
            name = path[5:]
            with lock:
                if path[1] == "s":
                    flags.add(name)
                body = "1" if name in flags else "0"
            return self.send(body, "text/plain")
        signed = any(line.lower().startswith("cookie:") and "sid=signed-in" in line for line in lines)
        with lock:
            requests.append((path, signed, self.client_address[1], time.time()))
        more = ""
        if path.startswith("/login"):
            # No end date: WebKit keeps such a cookie in memory alone, so this is the login that is easy to lose.
            signed, more = True, "Set-Cookie: sid=signed-in; Path=/\r\n"
        keep = "localStorage.setItem('token', 'kept');" if path.startswith("/login") else ""
        page = ("<!doctype html><meta name=viewport content='width=device-width'><title>test</title><h1>%s</h1><p id=t></p>"
                "<script>%sdocument.getElementById('t').textContent = 'token ' + localStorage.getItem('token')</script>"
                % ("Signed in" if signed else "Signed out", keep))
        self.send(page, "text/html", more)

    def send(self, body, kind, more=""):
        data = body.encode()
        self.request.sendall(("HTTP/1.1 200 OK\r\nContent-Type: %s\r\nCache-Control: no-store\r\nConnection: close\r\n%sContent-Length: %d\r\n\r\n"
                              % (kind, more, len(data))).encode() + data)


class Proxy(socketserver.BaseRequestHandler):
    """CONNECT with the login wisp:s3cret. Notes the port it reaches each site from."""
    def handle(self):
        while True:
            head = b""
            while b"\r\n\r\n" not in head:
                got = self.request.recv(4096)
                if not got:
                    return
                head += got
            lines = head.decode("latin1").split("\r\n")
            wanted = "Proxy-Authorization: Basic " + base64.b64encode(b"wisp:s3cret").decode()
            if wanted.lower() not in [line.lower() for line in lines]:
                self.request.sendall(b'HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm="t"\r\nContent-Length: 0\r\n\r\n')
                continue
            method, target = lines[0].split(" ")[:2]
            if method != "CONNECT":
                return
            host, _, port = target.rpartition(":")
            far = socket.create_connection((host, int(port)), timeout=20)
            with lock:
                tunnels.append((target, far.getsockname()[1]))
            self.request.sendall(b"HTTP/1.1 200 OK\r\n\r\n")
            return self.pipe(far)

    def pipe(self, far):
        def copy(a, b):
            try:
                while True:
                    got = a.recv(65536)
                    if not got:
                        break
                    b.sendall(got)
            except OSError:
                pass
            for s in (a, b):
                try:
                    s.shutdown(socket.SHUT_RDWR)
                except OSError:
                    pass
        back = threading.Thread(target=copy, args=(far, self.request), daemon=True)
        back.start()
        copy(self.request, far)
        back.join()


def serve(handler, address):
    server = Threads((address, 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server.server_address[1]


class Worker:
    def __init__(self, data):
        self.data, self.process, self.log = data, None, os.path.join(OUT, "worker.log")

    def start(self):
        self.process = subprocess.Popen([os.path.join(HERE, "..", "site", "worker", "dev.sh"), "8802", self.data],
                                        stdout=open(self.log, "a"), stderr=subprocess.STDOUT, start_new_session=True)
        for _ in range(90):
            try:
                urllib.request.urlopen("http://127.0.0.1:8802/api/account/state", timeout=2)
            except urllib.error.HTTPError as e:
                if e.code == 401:
                    return
            except OSError:
                pass
            time.sleep(1)
        sys.exit("the Worker did not start: " + self.log)

    def stop(self):
        if self.process:
            os.killpg(self.process.pid, signal.SIGTERM)
            self.process.wait()
            self.process = None

    def puts(self):
        return sum(1 for line in open(self.log) if "PUT /api/account/records/" in line and " 200 " in line)


def has(flag):
    with lock:
        return flag in flags


def seed(sim):
    """SEEDED profiles on the first Simulator, as folders, as they were before there were accounts."""
    data = subprocess.check_output(["xcrun", "simctl", "get_app_container", sim, "xyz.yashnas.wisp", "data"], text=True).strip()
    support = os.path.join(data, "Library", "Application Support")
    for home in ("profiles-twoa", "profiles-twob"):
        shutil.rmtree(os.path.join(support, home), ignore_errors=True)
    for n in range(SEEDED):
        folder = os.path.join(support, "profiles-twoa", "p-%d" % n)
        os.makedirs(folder)
        open(os.path.join(folder, "last_url"), "w").write("http://%s/seeded/%d" % (HOST, n))


def main():
    if subprocess.run(["lsof", "-nP", "-iTCP:8802", "-sTCP:LISTEN"], capture_output=True).returncode == 0:
        sys.exit("something is using port 8802 already")
    shutil.rmtree(OUT, ignore_errors=True)
    os.makedirs(OUT)
    site_port = serve(Site, "0.0.0.0")
    proxy_port = serve(Proxy, "127.0.0.1")
    worker = Worker(tempfile.mkdtemp())
    sides = []
    try:
        worker.start()
        env = dict(os.environ)
        for key, value in {"SITE": "http://%s:%d" % (HOST, site_port), "FLAGS": "http://127.0.0.1:%d" % site_port, "PROXY": str(proxy_port),
                           "USER": "two-" + "".join(random.choices(string.ascii_lowercase, k=8)), "SEEDED": str(SEEDED)}.items():
            env["TEST_RUNNER_WISP_TWO_" + key] = value
        subprocess.run(["sh", "-c", "command -v xcodegen >/dev/null || PATH=$PATH:/opt/homebrew/bin; xcodegen generate -q"], cwd=HERE, check=True)

        def xcodebuild(action, sim, extra, log):
            return subprocess.Popen(["xcodebuild", action, "-project", "Wisp.xcodeproj", "-scheme", "WispScreens", "-destination", "id=" + sim,
                                     "-derivedDataPath", os.path.join(HERE, "build", "dd-two")] + extra,
                                    cwd=HERE, env=env, stdout=open(log, "w"), stderr=subprocess.STDOUT, start_new_session=True)

        if xcodebuild("build-for-testing", FIRST, [], os.path.join(OUT, "build.log")).wait() != 0:
            sys.exit("the build failed: " + os.path.join(OUT, "build.log"))
        products = os.path.join(HERE, "build", "dd-two", "Build", "Products", "Debug-iphonesimulator", "Wisp.app")
        for sim in (FIRST, SECOND):
            subprocess.run(["xcrun", "simctl", "bootstatus", sim, "-b"], stdout=subprocess.DEVNULL, check=True)
            subprocess.run(["xcrun", "simctl", "uninstall", sim, "xyz.yashnas.wisp"], check=True)
            subprocess.run(["xcrun", "simctl", "install", sim, products], check=True)
        seed(FIRST)
        for sim, test in ((FIRST, "testFirst"), (SECOND, "testSecond")):
            log = os.path.join(OUT, test + ".log")
            sides.append(xcodebuild("test-without-building", sim, ["-only-testing:WispScreens/TwoDeviceScreens/" + test,
                                    "-test-timeouts-enabled", "YES", "-default-test-execution-time-allowance", "1800",
                                    "-maximum-test-execution-time-allowance", "1800",
                                    "-resultBundlePath", os.path.join(OUT, test + ".xcresult")], log))
        times, down, up = {}, False, False
        while any(s.poll() is None for s in sides):
            time.sleep(0.5)
            for flag in ("a-closing", "a-closed", "a-uploaded", "a-ready", "b-arrived", "a-moved"):
                if flag not in times and has(flag):
                    times[flag] = (time.time(), worker.puts())
                    print("%s: the server has taken %d records so far" % (flag, times[flag][1]), flush=True)
            if not down and has("b-offline"):
                worker.stop()
                down = True
                flags.add("server-down")
            if down and not up and has("b-tried"):
                worker.start()
                up = True
                flags.add("server-up")
            if any(s.poll() not in (None, 0) for s in sides):
                time.sleep(5)
                break
        codes = [s.wait(timeout=1500) if s.poll() is None else s.returncode for s in sides]

        far = [r for r in requests if "?far" in r[0]]
        proxied = {port for _, port in tunnels}
        around = [r for r in far if r[2] not in proxied]
        print("requests of the proxied profile: %d, of them around the proxy: %d" % (len(far), len(around)))
        work = [r for r in requests if r[0] == "/me"]
        print("requests for /me by the plain profile: %d, signed in: %d" % (len(work), sum(1 for r in work if r[1])))
        seeded = [r for r in requests if r[0].startswith("/seeded")]
        print("requests to the %d seeded profiles' sites: %d" % (SEEDED, len(seeded)))
        for test, code in zip(("testFirst", "testSecond"), codes):
            bundle, pictures = os.path.join(OUT, test + ".xcresult"), os.path.join(OUT, test)
            subprocess.run(["xcrun", "xcresulttool", "export", "attachments", "--path", bundle, "--output-path", pictures], capture_output=True)
            print("%s: %s" % (test, "passed" if code == 0 else "FAILED (%s)" % os.path.join(OUT, test + ".log")))
        sys.exit(0 if codes == [0, 0] and not around and far and not seeded else 1)
    finally:
        for s in sides:
            if s.poll() is None:
                os.killpg(s.pid, signal.SIGTERM)
        worker.stop()
        shutil.rmtree(worker.data, ignore_errors=True)


main()
