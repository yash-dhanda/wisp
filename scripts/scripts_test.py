#!/usr/bin/env python3
"""Tests of the build scripts: python3 scripts/scripts_test.py

Each runs in a copy of the repository's scripts under a path with a space, with stand-ins for the
compilers, so it takes seconds, builds nothing and needs no toolchain."""
import json, os, pathlib, shutil, signal, socket, subprocess, sys, tempfile, time, zipfile

REPO = pathlib.Path(__file__).resolve().parent.parent
bad = []


def check(what, ok, more=""):
    print(("ok   " if ok else "FAIL ") + what + ("" if ok else f": {str(more)[-600:]}"))
    if not ok:
        bad.append(what)


class Lab:
    def __init__(self, folder):
        self.top = pathlib.Path(folder) / "a b"
        self.repo, self.home, self.bin = self.top / "wisp", self.top / "home", self.top / "bin"
        for d in (self.repo / "assets", self.repo / "android", self.home, self.bin):
            d.mkdir(parents=True)
        shutil.copytree(REPO / "scripts", self.repo / "scripts")
        (self.repo / "site").mkdir()
        shutil.copytree(REPO / "site/worker", self.repo / "site/worker", ignore=shutil.ignore_patterns("node_modules", ".wrangler"))
        shutil.copy(REPO / "assets/wisp.rc.in", self.repo / "assets")
        (self.repo / "Cargo.toml").write_text('[package]\nname = "wisp"\nversion = "1.2.3"\n')

    def tool(self, name, body):
        f = self.bin / name
        f.write_text("#!/bin/sh\n" + body)
        f.chmod(0o755)

    def run(self, script, *args, cwd=None, **env):
        path = f"{self.bin}:/usr/bin:/bin:/usr/sbin:/sbin"
        r = subprocess.run([str(self.repo / script), *args], cwd=cwd or self.top, capture_output=True, text=True, timeout=30,
                           env={"PATH": path, "HOME": str(self.home), "TMPDIR": str(self.top), "LOG": str(self.top / "log"), **env})
        return r.returncode, r.stdout + r.stderr

    def log(self):
        f = self.top / "log"
        text = f.read_text() if f.exists() else ""
        f.unlink(missing_ok=True)
        return text


# A cargo that notes how it was called and leaves a program behind. $SAYS is in it.
CARGO = """echo "args: $*" >> "$LOG"
printf 'flags: %s\\n' "$CARGO_ENCODED_RUSTFLAGS$RUSTFLAGS" | tr '\\037' ' ' >> "$LOG"
[ -z "$BROKEN" ] || { echo 'error: it does not compile' >&2; exit 101; }
for d in target/release target/x86_64-pc-windows-gnu/release; do mkdir -p $d; echo "program $SAYS" > $d/wisp; cp $d/wisp $d/wisp.exe; done
"""


def windows(lab):
    lab.tool("llvm-rc", 'echo resource > wisp.res')
    lab.tool("cargo", CARGO)
    lab.tool("zig", "exit 0")
    lab.tool("cargo-zigbuild", "exit 0")
    script, out = "scripts/build-windows.sh", lab.repo / "target/wisp-windows-x64.zip"
    code, said = lab.run(script)
    check("windows: without WebView2's loader it says what is missing, before it builds", code != 0 and "WebView2Loader.dll" in said and "zigbuild" not in lab.log(), said)
    loader = lab.home / ".cargo/registry/src/index/webview2-com-sys-0.39.1/x64"
    loader.mkdir(parents=True)
    (loader / "WebView2Loader.dll").write_text("loader")
    code, said = lab.run(script)
    log = lab.log()
    check("windows: builds in a path with a space", code == 0 and out.exists(), said)
    check("windows: only with the locked versions", "--locked" in log, log)
    check("windows: the builder's folders are written as other names", all(f"--remap-path-prefix={d}=" in log for d in (lab.home, lab.repo)), log)
    if out.exists():
        check("windows: the zip has the program and the loader", sorted(n for n in zipfile.ZipFile(out).namelist() if not n.endswith("/")) == ["wisp-windows-x64/WebView2Loader.dll", "wisp-windows-x64/wisp.exe"])
    before = out.read_bytes() if out.exists() else b""
    code, said = lab.run(script, SAYS=f"built in {lab.home}/x")
    check("windows: a program that names the builder's folder is refused", code != 0 and "folder" in said, said)
    code, said = lab.run(script, BROKEN="1")
    check("windows: a build that fails is said, and the zip from before stays", code != 0 and out.exists() and out.read_bytes() == before and "built" not in said, said)
    check("windows: nothing half-made is left", not (lab.repo / "assets/wisp.rc").exists(), os.listdir(lab.repo / "assets"))
    (lab.bin / "llvm-rc").unlink()
    code, said = lab.run(script)
    check("windows: names the tool that is missing", code != 0 and "llvm-rc" in said and "needs" in said.lower(), said)


def macos(lab):
    lab.tool("cargo", CARGO)
    lab.tool("codesign", 'echo "codesign $*" >> "$LOG"; [ -z "$NOSIGN" ]')
    script, app = "scripts/bundle-macos.sh", lab.repo / "target/release/wisp.app"
    code, said = lab.run(script)
    log = lab.log()
    check("mac: builds in a path with a space, locked, with other folder names", code == 0 and "--locked" in log and f"--remap-path-prefix={lab.home}=" in log and (app / "Contents/MacOS/wisp").exists(), said + log)
    plist = (app / "Contents/Info.plist").read_text() if app.exists() else ""
    check("mac: the app says its version", plist.count("<string>1.2.3</string>") == 2)
    code, said = lab.run(script, NOSIGN="1", SAYS="new")
    check("mac: an app that could not be signed does not take the place of the one before", code != 0 and "new" not in (app / "Contents/MacOS/wisp").read_text(), said)
    code, said = lab.run(script, SAYS=f"{lab.home}/x")
    check("mac: a program that names the builder's folder is refused", code != 0 and "folder" in said, said)
    (lab.bin / "cargo").unlink()
    if not os.path.exists("/opt/homebrew/bin/rustup"):  # the script would find that one, and it would fetch a toolchain
        (lab.bin / "cargo").unlink()
        code, said = lab.run(script)
        check("mac: says that Rust is missing", code != 0 and "Rust" in said, said)


def android(lab):
    code, said = lab.run("scripts/build-android.sh")
    check("android: without a signing key it says where it is looked for", code != 0 and "signing.env" in said and "key" in said, said)
    keys = lab.home / ".config/wisp"
    keys.mkdir(parents=True)
    (keys / "signing.env").write_text("A=1\n")
    code, said = lab.run("scripts/build-android.sh")
    check("android: without a JDK it says so", code != 0 and "JDK" in said, said)


def dev(lab):
    lab.tool("npx", 'echo "npx $*" >> "$LOG"; [ -z "$STAY" ] || { echo $$ > "$STAY"; exec sleep 20; }')
    script, away = "site/worker/dev.sh", lab.top / "else where"
    away.mkdir()
    code, said = lab.run(script, "18997", "my data", cwd=away)
    ok = (away / "my data/wrangler.json").exists()
    check("dev server: a folder is taken from where you are", code == 0 and ok, said)
    if ok:
        check("dev server: its settings are right in a path with a space", json.loads((away / "my data/wrangler.json").read_text())["main"] == str(lab.repo / "site/worker/index.js"))
    for port in ("abc", "0", "70000"):
        code, said = lab.run(script, port, "p")
        check(f"dev server: {port} is no port", code != 0 and "port" in said, said)
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        s.listen()
        lab.log()
        code, said = lab.run(script, str(s.getsockname()[1]), "p")
        check("dev server: a port that is taken is said, and nothing starts", code != 0 and "in use" in said and "npx" not in lab.log(), said)
    for how in (signal.SIGTERM, signal.SIGINT):
        tmp, stay = lab.top / f"tmp{how}", lab.top / f"stay{how}"
        tmp.mkdir()
        p = subprocess.Popen([str(lab.repo / script), "18998"], cwd=away, start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             env={"PATH": f"{lab.bin}:/usr/bin:/bin:/usr/sbin:/sbin", "HOME": str(lab.home), "TMPDIR": str(tmp), "LOG": str(lab.top / "log"), "STAY": str(stay)})
        for _ in range(100):
            if stay.exists() and stay.read_text().strip():
                break
            time.sleep(0.05)
        made = len(list(tmp.iterdir()))
        os.kill(p.pid, how)
        try:
            p.wait(5)
        except subprocess.TimeoutExpired:
            os.killpg(p.pid, signal.SIGKILL)
        time.sleep(0.2)
        child = int(stay.read_text())
        try:
            os.kill(child, 0)
            lives = True
            os.kill(child, signal.SIGKILL)
        except ProcessLookupError:
            lives = False
        check(f"dev server: with no folder its data is gone when it stops ({how.name}), and so is the server", made == 1 and not list(tmp.iterdir()) and not lives, (made, list(tmp.iterdir()), lives))


for part in (windows, macos, android, dev):
    with tempfile.TemporaryDirectory() as folder:
        part(Lab(os.path.realpath(folder)))
print("scripts: all checks passed" if not bad else f"scripts: {len(bad)} FAILED")
sys.exit(bool(bad))
