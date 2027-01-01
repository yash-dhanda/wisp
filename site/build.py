#!/usr/bin/env python3
"""Gather wisp's newest releases and write the download site into site/public.

    python3 site/build.py

Needs the GitHub CLI (`gh`, logged in, since the repo is private). The page is page.html, its list of
functions functions.txt, the page a share link opens p.html, the film's frames film/ (made by
render/marsh.py and render/pack.py), the page about accounts account.html. Nothing in site/public is committed; deploy it with
`wrangler deploy`.
"""
import concurrent.futures
import datetime
import hashlib
import html
import json
import os
import re
import pathlib
import plistlib
import shutil
import subprocess
import sys
import zipfile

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


# Only what is released to everyone: a draft is seen by nobody else yet.
PUBLIC = ("--exclude-drafts", "--exclude-pre-releases")


def latest_release(prefix):
    """(tag, published date) of the newest release whose tag starts with `prefix`."""
    out = run(gh(), "release", "list", *PUBLIC, "--repo", REPO, "--limit", "50", "--json", "tagName,publishedAt")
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


# The last Mac build. Kept here (site/mac) and served as it is.
# "notes" is this version's entry under "What changed": change it with the version.
MAC = {"file": "wisp-macos-arm64.zip", "version": "0.5.0", "date": "2027-01-01",
       "notes": """<p>A developer console, a script button, and more of what the Android app does.</p>
<ul><li>Data counter: how much each profile has moved, in this run and in all, and the sites that used most. Profiles with a proxy are counted; a switch counts the others too.</li>
<li>Identity for each profile: Chrome on a Mac, Windows or Linux, the language, a timezone or the one of its proxy's place, and WebRTC off.</li>
<li>Choose who looks up names (Cloudflare, AdGuard, Google or your own DNS over HTTPS service) for profiles without a proxy, from the next start.</li>
<li>More ads and trackers are blocked, from a list of about 92,000 hosts, and you can show them again for one site.</li>
<li>Save a profile to a file, without its logins, and import it on another Mac or on Android. The start page and search engine now go with your account.</li>
<li>Developer console: F12, Cmd+Option+I, Ctrl+Option+I, the View menu or the sidebar opens the web engine's own console under the page on screen.</li>
<li>Script button, in the sidebar and the menu bar. It does nothing until you click it or add a website. Where it runs, every 2 seconds it enables the first disabled button and presses the first button on the page, also <strong>Buy, Send or Delete</strong>. A click runs it in that profile until you leave that site or the profile sleeps. A website on your list has it in every profile. The log in and account screens ask whether you want the button, with the switch on; off takes it away.</li>
<li>Searches such as !yt or !gh go straight to that site, and you can have plain words searched with Google.</li>
<li>Choose the page new profiles start on, open the page on screen in another profile, or clear a profile's data.</li>
<li>Print or save as PDF (Cmd+P), and copy a page's link without its tracking parts (Cmd+Shift+C).</li>
<li>Sites that ask for a name and password with a box of their own can be signed in to.</li>
<li><strong>With a proxy, update:</strong> a profile opened again under other capitals ("work" and "Work") was opened twice, and a proxy given to one did not reach the other.</li>
<li>A page could show another site's address over its own content. The address shown is now that of the page on screen.</li>
<li>Closing wisp while a file is downloading says so first, and a full disk no longer empties a profile's last page or zoom.</li></ul>
<p>To update, quit wisp and replace the old app. Your profiles and sign-ins stay.</p>"""}
# Earlier ones, for the list of changes: date, version, notes.
MAC_BEFORE = [("2027-01-01", "0.4.1", """<p><strong>If you use a proxy, please update.</strong> In 0.4.0 and older, a click on an ad link made for Apple's click measurement made macOS ask that site for a key outside the proxy, which showed it your network address. That measurement is now off in a profile with a proxy, and pages there cannot open the share sheet.</p>
<ul><li>Files a site offers can be saved. They go to your Downloads folder, through the profile's proxy if it has one, and the sidebar says when they are saved.</li>
<li>Userscripts keep the values they save, can use files that come with them (@resource) and have their menu. One broken script no longer stops the others, and scripts install from GitHub too.</li>
<li>A page's questions and messages now show in the sidebar. Before, nothing showed and every question was answered no.</li>
<li>The sidebar loads no page but its own, such as one from a link dropped on it.</li>
<li>Bookmarks, userscripts and a profile's sign-ins are no longer replaced when a file cannot be read for a moment.</li></ul>"""),
              ("2026-12-31", "0.4.0", """<p>One account for your profiles, sharing, cookie import, userscripts, bookmarks and history. wisp now needs an account: a username and a password, no email. Your profiles go into the one you make.</p>
<ul><li><strong>Save the recovery code</strong> that wisp shows when you make the account. Without your password or this code nobody can open it.</li>
<li>An account is on one device at a time: logging in on another moves your profiles there, as of the last backup. Anyone who logs in to it gets all your profiles, signed in, so do not share it.</li>
<li>Share a profile, or several, with its logins by a link that opens once. If the connection drops while you open one, wisp can try again as long as it stays open.</li>
<li>Bookmarks for all profiles, and the last 200 pages of each. History stays on this computer.</li>
<li>Userscripts, with installs from Greasy Fork, and cookies from a cookie extension or a cookies.txt file.</li>
<li>A new or changed proxy works at once, without quitting wisp. The profile's cookies and local storage go along; other data a site saved, such as IndexedDB, does not.</li>
<li>Frames inside a page now see the profile's own device look too, and links and forms in them that ask for a new window open.</li>
<li>A site has to ask before it uses the camera or microphone. macOS gives this app neither yet, so for now they do not work.</li></ul>
<p>One gap stays: a site can make macOS itself fetch a certificate's missing issuer outside the profile's proxy, and so learn your network address. Only a system-wide VPN covers that.</p>""")]


# Written by ios/build-ipa.sh. Until it exists there is no iPhone entry, and the iPhone app says so.
IPA = ROOT / "dist" / "wisp-ios.ipa"


def iphone(ipa, down):
    """The iPhone entry of releases.json, with the file copied to `down`, or None when there is no build."""
    if not ipa.exists():
        return None
    try:
        with zipfile.ZipFile(ipa) as z:
            version = plistlib.loads(z.read("Payload/Wisp.app/Info.plist"))["CFBundleShortVersionString"]
    except (zipfile.BadZipFile, KeyError, plistlib.InvalidFileException) as e:
        sys.exit(f"build.py: cannot read the version in {ipa}: {e}")
    if not re.fullmatch(r"[0-9]{1,6}(\.[0-9]{1,6}){0,5}", version):  # the app would refuse the entry
        sys.exit(f"build.py: {ipa} has an odd version: {version}")
    shutil.copy(ipa, down)
    return dict(file=ipa.name, version=version, date=datetime.date.fromtimestamp(ipa.stat().st_mtime).isoformat())


STEPS = {
    "macos": """<ol>
            <li>Open the zip and drag <code>wisp</code> into Applications.</li>
            <li>Open it once. macOS stops it, because the app is not notarized by Apple. Close that message; do not move wisp to the Trash.</li>
            <li>In System Settings, open Privacy &amp; Security, scroll down to the line about wisp and choose Open Anyway.</li>
            <li>To update, quit wisp and replace the old app. Your profiles are kept elsewhere, in <code>~/Library/Application Support/wisp</code>.</li></ol>""",
    "windows": """<ol>
            <li>Extract the zip somewhere you will keep it, for example <code>C:\\Apps</code>.</li>
            <li>Run <code>wisp.exe</code> from the folder it made.</li>
            <li>If Windows shows a blue SmartScreen box, choose More info, then Run anyway.</li>
            <li>To update, close wisp and replace the folder. Your profiles are kept elsewhere, in <code>%LOCALAPPDATA%\\wisp\\profiles</code>.</li></ol>""",
    "android": """<ol>
            <li>Open the downloaded file. Android asks once to let your browser or Files app install apps; allow it.</li>
            <li>If Play Protect asks to scan the app, choose Scan, or More details, then Install anyway.</li>
            <li>To update, install over the old version. Your profiles stay.</li></ol>""",
    "ios": """<ol>
            <li>wisp is not in the App Store. The file is unsigned: you sign and install it from your computer with your own Apple ID, using <a href="https://github.com/nab138/iloader">iloader</a> or <a href="https://sidestore.io">SideStore</a>. Others make those tools, and they ask for your Apple ID.</li>
            <li>On the iPhone, turn on Developer Mode (Settings, Privacy &amp; Security) and, if asked, trust your Apple ID under VPN &amp; Device Management.</li>
            <li>With a free Apple ID the app stops opening after 7 days until it is signed again, and only 3 such apps fit on a phone.</li>
            <li>To update, install the new file over the old one with the same Apple ID. Do not delete the app first: that deletes the profiles.</li></ol>""",
}

# What the iPhone card says before anybody downloads: the two places a proxy does not reach, and what is not there.
IPHONE_LIMITS = """<p class="small">A proxy does not cover everything on the iPhone. A site can make iOS itself fetch a certificate's missing issuer outside the proxy, and so learn your network address; only a system-wide VPN covers that. "Open in" another app uses the normal connection. In a profile with a proxy, video calls do not work. The list of functions further down is for Windows, Mac and Android, and the iPhone app does not do all of it yet. It has a developer console under the page, and a script button that, where you run it, presses the first button every 2 seconds, also Buy, Send or Delete.</p>"""


def mac_limits(version):
    files = "The camera and microphone do not work in it."
    if not newer(version, "0.4.0"):
        files = f"Version {version} cannot save files a site offers to download, and the camera and microphone do not work in it."
    return f"""<p class="req">Not for Intel Macs. This app does not look for updates, so come back here for them. {files} With a proxy, read the note above first.</p>"""


def card(pid, title, req, entry, note=""):
    """HTML for one download. `entry` has file, version, size, sha256 and date."""
    return f"""        <article class="dl" data-for="{pid}" id="get-{pid}">
          <h3>{title}</h3>
          <p class="req">{req}</p>
          <a class="btn dark" href="/downloads/{entry["file"]}" download>Download for {title}</a>
          <p class="meta">Version {entry["version"]}, {entry["size"]}, {nice(entry["date"])}</p>{note}
          <details><summary>How to install</summary>{STEPS[pid]}</details>
          <details><summary>Checksum (SHA-256)</summary><p class="hash">{entry["sha256"]}</p></details>
        </article>"""


def about_iphone(entry):
    """The words that depend on whether there is an iPhone build to download."""
    if entry:
        return {
            "PLATFORMS": "Windows, Mac, Android and iPhone",
            "IPHONE_TOP": f'\n        <a class="btn quiet" data-for="ios" href="#get-ios">Download for iPhone<small>Version {entry["version"]}, {entry["size"]}</small></a>',
            "DOWNLOAD_INTRO": "Four apps with the same idea of a profile. Each uses the web engine your system already has and keeps up to date, which is why they are so small.",
            "FUNCTIONS_INTRO": "The complete list for Windows, Mac and Android, and which of them does each thing.",
            "IPHONE_ANSWER": 'Yes, for iOS 17 or newer. It is not in the App Store, so you install it yourself with your own Apple ID; <a href="#get-ios">the download says how</a>. It does not yet do everything the other apps do.',
        }
    return {
        "PLATFORMS": "Windows, Mac and Android",
        "IPHONE_TOP": "",
        "DOWNLOAD_INTRO": "Three apps with the same idea of a profile. Each uses the web engine your system already has and keeps up to date, which is why they are so small.",
        "FUNCTIONS_INTRO": "The complete list for Windows, Mac and Android, and which of them does each thing.",
        "IPHONE_ANSWER": "Not to download yet. An iPhone app is being made, and none is published.",
    }


# The last release of each app that has no account. A newer one has accounts, and only then does the site say so.
NO_ACCOUNTS_UP_TO = {"windows": "0.4.0", "android": "0.3.1", "macos": "0.3.2"}
NAMES = {"windows": "Windows", "android": "Android", "macos": "Mac", "ios": "iPhone"}
APPS = {"w": "Windows", "m": "Mac", "a": "Android"}  # those of the function list
# The last release of each without the developer console and the script button.
NO_BUTTON_UP_TO = {"windows": "0.4.0", "android": "0.3.1", "macos": "0.4.1"}


def with_button(releases):
    """The letters of the function list whose released app has the console and the script button."""
    return "".join(mark for mark, pid in (("w", "windows"), ("m", "macos"), ("a", "android")) if newer(releases[pid]["version"], NO_BUTTON_UP_TO[pid]))


def listed(names):
    """("Mac", "iPhone") as "The Mac and iPhone apps"."""
    return f"The {' and '.join(filter(None, (', '.join(names[:-1]), names[-1])))} app{'s' if len(names) > 1 else ''}"


def newer(version, than):
    return tuple(map(int, version.split("."))) > tuple(map(int, than.split(".")))


def about_accounts(releases):
    """The words that depend on which of the released apps have accounts. Returns (the letters of the function list for
    those of Windows, Mac and Android that do, the words)."""
    with_one = [pid for pid in NAMES if pid in releases and (pid not in NO_ACCOUNTS_UP_TO or newer(releases[pid]["version"], NO_ACCOUNTS_UP_TO[pid]))]
    have = [NAMES[pid] for pid in with_one]
    lack = [NAMES[pid] for pid in NAMES if pid in releases and pid not in with_one]
    words = {
        "CLOSING": "No account, nothing to set up.",
        "LOSS": "<b>No sync and no backup.</b> Lose the device and its profiles are gone.",
        "WHY_ACCOUNT": "",
        "UPDATE_ACCOUNT": "",
        "MAC_VERSION": releases["macos"]["version"],
        "MAC_ACCOUNT": "" if "macos" in with_one else " It has no accounts.",
        "ACCOUNT_NOTE": "<b>Accounts are not out yet.</b> The wisp you can download today works without an account and has no sync. This page is about the next version, which asks you to make an account or log in before it opens a profile.",
    }
    marks = "".join(mark for mark, pid in (("w", "windows"), ("m", "macos"), ("a", "android")) if pid in with_one)
    if not have:
        return marks, words
    several = len(have) > 1
    none_yet = f"{listed(lack)} {'have' if len(lack) > 1 else 'has'} no account yet" if lack else ""
    words["CLOSING"] = f"{listed(have)} take{'' if several else 's'} a username and a password, no email. {none_yet}." if lack else "One username and password, no email."
    words["LOSS"] = "<b>An account is not a backup.</b> It holds only the newest copy of each profile, for one device at a time, as of the last backup. Lose the password and the recovery code and nobody can open it." + (f" {none_yet}: lose a device with {'one of those' if len(lack) > 1 else 'it'} and its profiles are gone." if lack else "")
    asks = f"{'do' if several else 'does'} {listed(have).replace('The', 'the')} ask for" if lack else "do I need"
    words["WHY_ACCOUNT"] = f"""        <details><summary>Why {asks} an account?</summary><p>It holds your profiles, sealed before they leave your device, so they can move to another {"device" if lack else "device, between your computer and your phone"}, one device at a time. It is a username and a password, with no email. Do not share it: whoever has both gets every profile with its logins. <a href="/account/">What the server can see, and what the recovery code is for</a>.</p></details>"""
    words["UPDATE_ACCOUNT"] = " The first version with accounts asks you to make one, and your profiles go into it."
    words["ACCOUNT_NOTE"] = (f"<b>{listed(have)} {'have' if several else 'has'} accounts. {listed(lack)} {'have' if len(lack) > 1 else 'has'} none yet:</b> what you can download for {'those' if len(lack) > 1 else 'it'} today works without an account and has no sync."
                             if lack else "<b>The newest version of every wisp app has accounts.</b> An older version works without one until you update.")
    return marks, words


def nice(date):
    d = datetime.date.fromisoformat(date)
    return f"{d.day} {d:%B %Y}"


# functions.txt describes this Windows version. Until it is the released one, the page says what the older one lacks.
WINDOWS_LISTED = "0.4.0"


def windows_note(released):
    if tuple(map(int, released.split("."))) >= tuple(map(int, WINDOWS_LISTED.split("."))):
        return ""
    return f'      <p class="soon"><b>For Windows, this list describes version {WINDOWS_LISTED}, which is not out yet.</b> Version {released}, the one to download today, has no proxies, no profile sharing and no cookie import.</p>\n'


def functions(accounts, button):
    """The list in functions.txt as HTML. `accounts` are those of "wma" whose released app has accounts: a line that
    starts with @ holds only for those, one that starts with ! only for the others. A capital W, M or A: that app has the
    function once it is one of those. Letters after a + (a+wm) are of apps that have it only if they are in `button`, the
    apps released with the newest functions."""
    out, group = [], None
    for line in (SITE / "functions.txt").read_text().splitlines():
        if line.startswith("# ") and " | " not in line and not line.endswith("."):
            group = line[2:]
        elif line.count(" | ") == 2 and not line.startswith("#"):
            name, on, text = line.split(" | ")
            had, _, newest = on.partition("+")
            had = "".join(c.lower() for c in had if c.islower() or c.lower() in accounts)
            on = "".join(c for c in "wma" if c in had or (c in newest and c in button))
            if name[0] in "@!":
                on = "".join(c for c in on if (c in accounts) == (name[0] == "@"))
                name = name[1:]
            if not on:
                continue
            if group:
                out.append(f'{"      </ul></div>" if out else ""}\n      <div class="group"><h3>{html.escape(group)}</h3><ul class="fns">')
                group = None
            chips = "".join(f"<span>{APPS[c]}</span>" for c in on)
            out.append(f'        <li data-on="{on}"><b>{html.escape(name)}</b><p>{html.escape(text)}</p><div class="on">{chips}</div></li>')
        elif line and not line.startswith("#"):
            sys.exit(f"build.py: functions.txt has a line it cannot read: {line}")
    return "\n".join(out) + "\n      </ul></div>"


def inline(text):
    """Escape, then turn **bold** and `code` into HTML."""
    text = re.sub(r" \(sites like [^)]*\)", "", text)  # which sites somebody tested on is nobody's business
    text = html.escape(text, quote=False)
    text = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", text)
    return re.sub(r"`(.+?)`", r"<code>\1</code>", text)


# Release-note lines that only make sense inside the private repository.
SKIP = ("github", "hostel")


def notes_html(body):
    lines = [l.rstrip() for l in body.splitlines()]
    out, bullets = [], []

    def flush():
        if bullets:
            out.append("<ul>" + "".join(f"<li>{inline(b)}</li>" for b in bullets) + "</ul>")
            bullets.clear()

    for line in lines[:40]:
        low = line.lower().replace("github.com/stevenblack/hosts", "")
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


def release_name(tag):
    for prefix, app in (("android-", "Android"), ("ios-", "iPhone"), ("mac-", "Mac"), ("v", "Windows")):
        if tag.startswith(prefix):
            return f"{app} {tag.removeprefix(prefix)}"
    return tag


def changelog():
    """Every release's notes, the newest four in view."""
    entries = [(MAC["date"], f"Mac {MAC['version']}", MAC["notes"])] + [(date, f"Mac {version}", notes) for date, version, notes in MAC_BEFORE]
    rows = json.loads(run(gh(), "release", "list", *PUBLIC, "--repo", REPO, "--limit", "40", "--json", "tagName,publishedAt,name"))
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        bodies = list(pool.map(lambda r: run(gh(), "release", "view", r["tagName"], "--repo", REPO, "--json", "body", "--jq", ".body"), rows))
    for r, body in zip(rows, bodies):
        tag = r["tagName"]
        name = release_name(tag)
        entries.append((r["publishedAt"][:10], name, notes_html(body)))
    entries.sort(key=lambda e: e[0], reverse=True)
    rels = [f'      <article class="rel"><h3>{html.escape(name)}<time datetime="{date}">{nice(date)}</time></h3><div>{notes}</div></article>' for date, name, notes in entries]
    older = "\n".join(rels[4:])
    return "\n".join(rels[:4]) + (f'\n      <details class="more"><summary>Older versions</summary>\n{older}\n      </details>' if older else "")


def main():
    # Emptied, not removed: `wrangler dev` stops seeing a folder that was replaced.
    OUT.mkdir(exist_ok=True)
    for old in OUT.iterdir():
        shutil.rmtree(old) if old.is_dir() else old.unlink()
    DOWN.mkdir()

    shutil.copy(SITE / "mac" / MAC["file"], DOWN)
    releases = {"macos": {k: v for k, v in MAC.items() if k != "notes"}}

    def fetch(pid, prefix, asset):
        found = latest_release(prefix)
        if not found:
            sys.exit(f"build.py: no {pid} release found")
        fetch_asset(found[0], asset, asset)
        return pid, dict(file=asset, version=found[0].removeprefix(prefix), date=found[1])

    pool = concurrent.futures.ThreadPoolExecutor(8)
    changes = pool.submit(changelog)
    fetching = [pool.submit(fetch, *what) for what in (("windows", "v", "wisp-windows-x64.zip"), ("android", "android-", "wisp-android.apk"))]
    releases |= dict(f.result() for f in fetching)
    if ios := iphone(IPA, DOWN):
        releases["ios"] = ios
    for entry in releases.values():
        path = DOWN / entry["file"]
        entry["size"] = size_label(path.stat().st_size)
        entry["bytes"] = path.stat().st_size
        entry["sha256"] = digest(path)

    win, droid, mac = releases["windows"], releases["android"], releases["macos"]
    cards = [card("windows", "Windows", "Windows 10 or 11, 64-bit", win), card("macos", "Mac", "macOS 14 or newer, Apple Silicon", mac, "\n          " + mac_limits(mac["version"])), card("android", "Android", "Android 8 or newer", droid)]
    if "ios" in releases:
        cards.append(card("ios", "iPhone", "iOS 17 or newer, installed by hand", releases["ios"], "\n          " + IPHONE_LIMITS))
    accounts, account_words = about_accounts(releases)
    fill = about_iphone(releases.get("ios")) | account_words | {
        "CARDS": "\n".join(cards),
        "EXTENSIONS": "<b>Browser extensions only on Windows.</b> Unpacked ones, put in a folder by hand, and never in a profile with a proxy. On the other systems userscripts cover part of what they do."
        if "w" in with_button(releases) else "<b>No browser extensions.</b> Userscripts cover part of what they do.",
        "SMALL": f"About {max(round(app['bytes'] / 1_000_000) for app in (win, mac, droid))} MB on Windows, Mac and Android.",
        "WINDOWS_META": f'Version {win["version"]}, {win["size"]}',
        "MAC_LEAVE": "0.4.0 or older" if newer(mac["version"], "0.4.0") else "0.3.1",
        "MAC_LEAKED": "In those versions a profile with a proxy could show sites your own network address: up to 0.3.1 through in-page video calls or a connection left open from before the proxy was set, up to 0.4.0 also through a click on an ad link made for Apple's click measurement. Newer versions close all of these."
        if newer(mac["version"], "0.4.0") else "In that version a profile with a proxy could show sites your own network address, through in-page video calls or a connection left open from before the proxy was set. Later versions close both.",
        "MAC_CLICKS": "" if newer(mac["version"], "0.4.0") else f"<p>A second one is open in {mac['version']}: a click on an ad link made for Apple's click measurement makes macOS ask that site for a key outside the proxy, which shows it your network address. The next version closes it. Until then, do not count on a proxy to hide your address in wisp for Mac.</p>",
        "MAC_META": f'Version {mac["version"]}, {mac["size"]}',
        "ANDROID_META": f'Version {droid["version"]}, {droid["size"]}',
        "FUNCTIONS": windows_note(win["version"]) + functions(accounts, with_button(releases)),
        "CHANGELOG": changes.result(),
        "BUILT": f"Last changed {nice(datetime.date.today().isoformat())}.",
    }
    page = (SITE / "page.html").read_text()
    for key, value in fill.items():
        page = page.replace("{{" + key + "}}", value)
    if "{{" in page:
        sys.exit("build.py: a {{MARK}} in page.html was not filled in")
    (OUT / "index.html").write_text(page)
    note = (SITE / "account.html").read_text().replace("{{ACCOUNT_NOTE}}", account_words["ACCOUNT_NOTE"])
    (OUT / "p").mkdir()
    shutil.copy(SITE / "p.html", OUT / "p" / "index.html")
    (OUT / "account").mkdir()
    (OUT / "account" / "index.html").write_text(note)
    (OUT / "releases.json").write_text(json.dumps(releases, indent=2) + "\n")
    shutil.copy(SITE / "_headers", OUT / "_headers")
    shutil.copytree(SITE / "static", OUT / "static")
    shutil.copytree(SITE / "film", OUT / "film")

    for pid, entry in releases.items():
        print(f"{pid:8} {entry['version']:>8}  {entry['size']:>8}  {entry['file']}")
    missing = [f"{s}-{n}.film" for s in ("wide", "tall") for n in ("idle", *"123456") if not (OUT / "film" / f"{s}-{n}.film").exists()]
    if missing:
        print("not rendered yet:", ", ".join(missing))
    print(f"site written to {OUT}")


if __name__ == "__main__":
    main()
