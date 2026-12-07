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
import json
import os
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


def card(pid, title, req, entry):
    """HTML for one platform. `entry` is a dict with file, version, size, sha, date or None."""
    if entry:
        btn = f'<a class="btn" href="/downloads/{entry["file"]}" download>Download</a>'
        meta = f'<span class="meta">Version {entry["version"]} &middot; {entry["size"]} &middot; {entry["date"]}</span>'
        sha = f'<p class="hash">SHA-256 {entry["sha256"]}</p>'
    else:
        btn = '<span class="btn off">Not published yet</span>'
        meta = '<span class="meta">The build exists in the repository but has no public file yet.</span>'
        sha = ""
    return f"""    <article class="card" id="card-{pid}">
      <h2>{title}</h2>
      <p class="req">{req}</p>
      <div class="row">{btn}{meta}</div>
      {sha}
      <details><summary>How to install</summary>{STEPS[pid]}</details>
    </article>"""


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
    page = (SITE / "page.html").read_text().replace("{{CARDS}}", cards).replace("{{BUILT}}", built)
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
