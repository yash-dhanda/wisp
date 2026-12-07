#!/usr/bin/env python3
"""Gather wisp's builds and render the download site into site/public.

    python3 site/build.py            # reuse a Mac app already built, download the rest
    python3 site/build.py --rebuild  # build the Mac app first (scripts/bundle-macos.sh)

Needs the GitHub CLI (`gh`, logged in, since the repo is private) and, for the Mac build, a Rust
toolchain and macOS. Output: site/public/{index.html,releases.json,_headers,downloads/}.
Nothing in site/public is committed; deploy that folder.
"""
import datetime
import hashlib
import html
import json
import os
import re
import pathlib
import shutil
import subprocess
import sys

REPO = "yash-dhanda/wisp"
ROOT = pathlib.Path(__file__).resolve().parent.parent
SITE = ROOT / "site"
OUT = SITE / "public"
DOWN = OUT / "downloads"


def run(*cmd, **kw):
    return subprocess.run(cmd, check=True, text=True, capture_output=True, cwd=ROOT, **kw).stdout.strip()


def gh():
    for candidate in (shutil.which("gh"), os.path.expanduser("~/.local/bin/gh")):
        if candidate and os.path.exists(candidate):
            return candidate
    sys.exit("build.py: the GitHub CLI (gh) is needed to fetch the Android and Windows builds")


def latest_release(prefix):
    """(tag, published date) of the newest release whose tag starts with `prefix`."""
    out = run(gh(), "release", "list", "--repo", REPO, "--limit", "50", "--json", "tagName,publishedAt")
    rows = [r for r in json.loads(out) if r["tagName"].startswith(prefix)]
    if not rows:
        return None
    best = max(rows, key=lambda r: r["publishedAt"])
    return best["tagName"], best["publishedAt"][:10]


def fetch_asset(tag, asset, dest_name):
    run(gh(), "release", "download", tag, "--repo", REPO, "--pattern", asset, "--output", str(DOWN / dest_name), "--clobber")
    return DOWN / dest_name


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def size_label(n):
    return f"{n / 1_000_000:.1f} MB"


def cargo_version():
    for line in (ROOT / "Cargo.toml").read_text().splitlines():
        if line.startswith("version"):
            return line.split('"')[1]
    return "0"


def package_mac(rebuild):
    app = ROOT / "target/release/wisp.app"
    if rebuild or not app.exists():
        subprocess.run([str(ROOT / "scripts/bundle-macos.sh")], check=True, cwd=ROOT)
    dest = DOWN / "wisp-macos-arm64.zip"
    # No resource forks, extended attributes or quarantine flag in the zip, so it unpacks to just
    # wisp.app, with no __MACOSX folder beside it.
    subprocess.run(["ditto", "-c", "-k", "--norsrc", "--noextattr", "--noqtn", "--keepParent", str(app), str(dest)], check=True)
    commit = run("git", "rev-parse", "--short", "HEAD")
    date = run("git", "log", "-1", "--format=%cs")
    return dest, cargo_version(), date


# One entry per platform: id, title, requirements, install steps (HTML), how to find the file.
STEPS = {
    "macos": """<ol>
        <li>Open the zip and drag <code>wisp</code> to Applications.</li>
        <li>The first time, right-click <code>wisp</code>, choose Open, then Open again. The app is not notarized.</li>
        <li>If macOS says it is damaged, run <code>xattr -dr com.apple.quarantine /Applications/wisp.app</code> in Terminal.</li>
        <li>Profiles are stored in <code>~/Library/Application Support/wisp</code>.</li></ol>""",
    "windows": """<ol>
        <li>Extract the zip somewhere you will keep it, for example <code>C:\\Apps</code>. It makes a <code>wisp-windows-x64</code> folder.</li>
        <li>Run <code>wisp.exe</code> from that folder, with <code>WebView2Loader.dll</code> left next to it.</li>
        <li>If SmartScreen stops it, choose More info, then Run anyway. The exe is not signed.</li>
        <li>Windows 10 and 11 already include the WebView2 runtime wisp uses.</li></ol>""",
    "android": """<ol>
        <li>Open the downloaded file. Android asks once to let your browser or Files app install apps; allow it.</li>
        <li>Updates install over the old version and keep your profiles when the file is signed with the same key.</li>
        <li>If Play Protect asks to scan the app, choose Scan, or More details, then Install anyway.</li></ol>""",
    "ios": """<ol>
        <li>There is no App Store build. The IPA is unsigned, so it is installed with your own Apple ID.</li>
        <li>Install it with <a href="https://github.com/nab138/iloader">iloader</a> or <a href="https://sidestore.io">SideStore</a>.</li>
        <li>Free Apple IDs expire the app after 7 days; SideStore can refresh it for you.</li></ol>""",
}


ICONS = {"macos": "i-laptop", "windows": "i-windows", "android": "i-android", "ios": "i-phone"}


def card(pid, title, req, entry):
    """HTML for one platform. `entry` is a dict with file, version, size, sha256, date or None."""
    if entry:
        btn = f'<a class="btn" href="/downloads/{entry["file"]}" download><svg class="ic" aria-hidden="true"><use href="#i-down"/></svg>Download</a>'
        meta = f'<span class="meta">Version {entry["version"]} &middot; {entry["size"]} &middot; {entry["date"]}</span>'
        sha = f'<p class="hash">SHA-256 {entry["sha256"]}</p>'
    else:
        btn = '<span class="btn off">Not published yet</span>'
        meta = '<span class="meta">The build exists in the repository but has no public file yet.</span>'
        sha = ""
    return f"""        <article class="card dl rv tilt" id="card-{pid}">
          <h3><svg class="ic" aria-hidden="true"><use href="#{ICONS[pid]}"/></svg>{title}</h3>
          <p class="req">{req}</p>
          <div class="row2">{btn}{meta}</div>
          {sha}
          <details><summary>How to install</summary>{STEPS[pid]}</details>
        </article>"""


def inline(text):
    """Escape, then turn **bold** and `code` into HTML."""
    text = html.escape(text, quote=False)
    text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text)
    return re.sub(r"`(.+?)`", r"<code>\1</code>", text)


# Release-note lines that only make sense inside the private repository.
SKIP = ("private", "github", "hostel", "signed in")


def notes_html(body):
    lines = [l.rstrip() for l in body.splitlines()]
    out, bullets = [], []

    def flush():
        if bullets:
            out.append("<ul>" + "".join(f"<li>{inline(b)}</li>" for b in bullets) + "</ul>")
            bullets.clear()

    for line in lines[:40]:
        low = line.lower()
        if not line.strip() or any(k in low for k in SKIP) or re.match(r"^\s*\d+\.\s", line) or line.strip() in ("Install", "**Install**"):
            flush()
            continue
        if line.lstrip().startswith(("- ", "* ")):
            bullets.append(line.lstrip()[2:])
        else:
            flush()
            out.append(f"<p>{inline(line.strip())}</p>")
    flush()
    return "".join(out[:14])


def changelog(mac_version, mac_date):
    entries = [(mac_date, f"wisp {mac_version} for Mac", notes_html(
        "The first Mac build you can download here.\n"
        "- The Mac look: traffic lights in the sidebar, light or dark following System Settings.\n"
        "- A real menu bar: Cmd+C, V, X, A and Z work in pages, and Cmd+Q and Cmd+W save every profile's page.\n"
        "- Pinned profiles, lite mode, ad and tracker blocking, and a memory floor that keeps your Mac out of swap.\n"
        "- Two-finger swipe for back and forward."))]
    rows = json.loads(run(gh(), "release", "list", "--repo", REPO, "--limit", "30", "--json", "tagName,publishedAt,name"))
    for r in sorted(rows, key=lambda r: r["publishedAt"], reverse=True):
        body = run(gh(), "release", "view", r["tagName"], "--repo", REPO, "--json", "body", "--jq", ".body")
        entries.append((r["publishedAt"][:10], r["name"], notes_html(body)))
    entries.sort(key=lambda e: e[0], reverse=True)
    return "\n".join(
        f'      <div class="rel rv"><h3>{html.escape(name)} <time>{date}</time></h3>{notes}</div>' for date, name, notes in entries)


def main():
    rebuild = "--rebuild" in sys.argv
    shutil.rmtree(OUT, ignore_errors=True)
    DOWN.mkdir(parents=True)

    releases = {}

    mac, mac_ver, mac_date = package_mac(rebuild)
    releases["macos"] = dict(file=mac.name, version=mac_ver, date=mac_date)

    win = latest_release("v")
    if win:
        path = fetch_asset(win[0], "wisp-windows-x64.zip", "wisp-windows-x64.zip")
        releases["windows"] = dict(file=path.name, version=win[0].lstrip("v"), date=win[1])

    droid = latest_release("android-")
    if droid:
        path = fetch_asset(droid[0], "wisp-android.apk", "wisp-android.apk")
        releases["android"] = dict(file=path.name, version=droid[0].removeprefix("android-"), date=droid[1])

    ipa = ROOT / "dist/wisp-ios.ipa"
    if ipa.exists():
        shutil.copy(ipa, DOWN / "wisp-ios.ipa")
        releases["ios"] = dict(file="wisp-ios.ipa", version=cargo_version(), date=datetime.date.today().isoformat())

    for entry in releases.values():
        path = DOWN / entry["file"]
        entry["size"] = size_label(path.stat().st_size)
        entry["bytes"] = path.stat().st_size
        entry["sha256"] = digest(path)

    cards = "\n".join([
        card("macos", "Mac", "macOS 14 or newer, Apple Silicon", releases.get("macos")),
        card("windows", "Windows", "Windows 10 or 11, 64-bit", releases.get("windows")),
        card("android", "Android", "Android 8 or newer", releases.get("android")),
        card("ios", "iPhone", "iOS 17 or newer, sideloaded", releases.get("ios")),
    ])
    built = "Built " + datetime.date.today().isoformat() + " from " + run("git", "rev-parse", "--short", "HEAD") + "."
    page = (SITE / "page.html").read_text()
    page = page.replace("{{CARDS}}", cards).replace("{{BUILT}}", built).replace("{{VERSION}}", cargo_version())
    page = page.replace("{{CHANGELOG}}", changelog(releases["macos"]["version"], releases["macos"]["date"]))
    (OUT / "index.html").write_text(page)
    (OUT / "releases.json").write_text(json.dumps(releases, indent=2) + "\n")
    shutil.copy(SITE / "_headers", OUT / "_headers")

    for pid, entry in releases.items():
        print(f"{pid:8} {entry['version']:>14}  {entry['size']:>8}  {entry['file']}")
    if "ios" not in releases:
        print("ios      no dist/wisp-ios.ipa, so the iPhone card says not published yet")
    print(f"site written to {OUT}")


if __name__ == "__main__":
    main()
