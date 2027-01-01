#!/usr/bin/env python3
"""The page build.py writes, with and without an iPhone build. No network and no gh: the releases are stand-ins.

    python3 site/build_test.py [folder to keep the two sites in]
"""
import colorsys
import json
import pathlib
import plistlib
import re
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
import build

KEEP = pathlib.Path(sys.argv.pop(1)) if len(sys.argv) > 1 else pathlib.Path(tempfile.mkdtemp())


SIZES = {"wisp-windows-x64.zip": 1_810_621, "wisp-android.apk": 2_121_402}  # of 0.4.0 and 0.3.1


def stand_in(tag, asset, name):
    (build.DOWN / name).write_bytes(bytes(SIZES[name]))


OLD = {"v": "0.4.0", "android-": "0.3.1"}  # the released apps without accounts
NEW = {"v": "0.5.0", "android-": "0.4.0"}
MAC = dict(build.MAC)
versions = dict(NEW)
failed = []


def check(what, yes):
    if not yes:
        failed.append(what)


# A release nobody can see yet, or one for trying out, is neither offered nor written about. As gh answers.
ROWS = [{"tagName": "v0.6.0", "publishedAt": "2027-01-03T00:00:00Z", "name": "", "isPrerelease": True},
        {"tagName": "v0.5.1", "publishedAt": "2027-01-02T00:00:00Z", "name": "", "isDraft": True},
        {"tagName": "v0.5.0", "publishedAt": "2027-01-01T00:00:00Z", "name": ""}]


def stand_in_gh(*cmd):
    if "view" in cmd:
        return f"Notes of {cmd[cmd.index('view') + 1]}"
    hidden = [flag for word, flag in (("--exclude-drafts", "isDraft"), ("--exclude-pre-releases", "isPrerelease")) if word in cmd]
    return json.dumps([row for row in ROWS if not any(row.get(flag) for flag in hidden)])


real_run, build.run = build.run, stand_in_gh
check("newest release: a draft or a prerelease is not offered", build.latest_release("v") == ("v0.5.0", "2027-01-01"))
notes = build.changelog()
check("release notes: the released version is there", "Notes of v0.5.0" in notes)
check("release notes: nothing of a draft or a prerelease", "v0.5.1" not in notes and "v0.6.0" not in notes)
build.run = real_run

build.latest_release = lambda prefix: (prefix + versions[prefix], "2026-12-31")
build.fetch_asset = stand_in
build.changelog = lambda: ""


def text_of(page):
    return " ".join(re.sub(r"<[^>]+>", " ", page).split())


def site(ipa, name=None):
    """The page's text, without tags, and its HTML."""
    out = KEEP / (name or ("with-iphone" if ipa else "without-iphone"))
    out.parent.mkdir(parents=True, exist_ok=True)
    build.OUT, build.DOWN, build.IPA = out, out / "downloads", KEEP / "wisp-ios.ipa"
    build.IPA.unlink(missing_ok=True)
    if ipa:
        with zipfile.ZipFile(build.IPA, "w") as z:
            z.writestr("Payload/Wisp.app/Info.plist", plistlib.dumps({"CFBundleShortVersionString": "0.1.0"}))
    build.main()
    page = (out / "index.html").read_text()
    return text_of(page), page


for ipa in (True, False):
    text, page = site(ipa)
    when = "with a build" if ipa else "without a build"
    check(f"{when}: iPhone card", ('id="get-ios"' in page) == ipa)
    check(f"{when}: says there is no iPhone app", "there is no iPhone app" not in text)
    check(f"{when}: says work has stopped", "stopped" not in text.lower().split("what about")[-1])
    check(f"{when}: certificate exception for Mac", "certificate" in text and "macOS itself" in text)
    check(f"{when}: the size it claims is that of the downloads", bool(re.search(r"About [0-9]+ MB on Windows, Mac and Android", text)))
    check(f"{when}: Mac card with its limits", 'id="get-macos"' in page and 'href="/downloads/wisp-macos-arm64.zip" download>Download for Mac' in page
          and "Apple Silicon" in text and "Open Anyway" in text and "does not look for updates" in text)
    check(f"{when}: a button for the Mac at the top", 'data-for="macos" href="#download"' in page)
    check(f"{when}: Mac no longer called left behind", "Still on a Mac" not in text)
    check(f"{when}: the camera is not promised on the Mac", "camera and microphone do not work" in text)
    fixed = build.newer(build.MAC["version"], "0.4.0")
    check(f"{when}: says that a Mac app up to 0.4.0 cannot download, and only of that", ("cannot save files" in text) != fixed)
    if ipa:
        check("card: links the file", 'href="/downloads/wisp-ios.ipa"' in page)
        check("card: proxy exception on the iPhone", "iOS itself" in text)
        check("card: VPN", "VPN" in text)
        check("answer: says how to get it", "Is there an iPhone app? Yes" in text)
        check("download intro counts three", "Four apps" in text)
    else:
        check("answer: not published", "Is there an iPhone app? Not to download yet" in text)
        check("download intro counts three", "Three apps" in text)

# The file offered is the version the page says it is.
with zipfile.ZipFile(build.SITE / "mac" / MAC["file"]) as z:
    packed = plistlib.loads(z.read("wisp.app/Contents/Info.plist"))["CFBundleShortVersionString"]
check(f"the Mac zip holds {packed}, the page says {MAC['version']}", packed == MAC["version"])

# The console and the script button: only of an app whose released version has them.
NEWEST = ("Developer console", "The script button", "Websites where it always runs", "A switch for the button")
for win, mac, droid, apps in (("0.4.0", "0.4.1", "0.3.1", ""), ("0.4.0", "0.5.0", "0.3.1", "m"), ("0.5.0", "0.4.1", "0.3.1", "w"),
                              ("0.4.0", "0.4.1", "0.4.0", "a"), ("0.5.0", "0.5.0", "0.4.0", "wma")):
    versions = {"v": win, "android-": droid}
    build.MAC = MAC | {"version": mac}
    text, page = site(False, f"newest-{apps or 'none'}")
    chips = {fn: on for on, fn in re.findall(r'<li data-on="([wma]+)"><b>([^<]+)</b>', page)}
    for row in NEWEST:
        check(f"newest '{apps}': '{row}' is said of those apps only", chips.get(row) == (apps or None))
    new = lambda had, gets: "".join(c for c in "wma" if c in had or (c in gets and c in apps))
    for row, had, gets in (("Search with Google", "a", "wm"), ("Search shortcuts", "a", "wm"), ("Choose the page new profiles start on", "a", "wm"),
                           ("Open this page in another profile", "", "wm"), ("Clear a profile's data", "a", "m"), ("Print or save as PDF", "a", "m"),
                           ("Cleaner links", "a", "m"), ("Sites with a name and password box", "a", "m"), ("Browser extensions", "", "w")):
        name = row.replace("'", "&#x27;")
        check(f"newest '{apps}': '{row}' is said of those apps only", chips.get(name) == (new(had, gets) or None))
    check(f"newest '{apps}': extensions in the limits", ("No browser extensions" in text) == ("w" not in apps) and ("extensions only on Windows" in text) == ("w" in apps))
    check(f"newest '{apps}': no empty group", "<ul class=\"fns\">\n      </ul>" not in page)
    check(f"newest '{apps}': the script button says what it presses", ("Buy, Send or Delete" in text) == bool(apps))
build.MAC = MAC
versions = dict(NEW)
for ipa in (True, False):
    text, page = site(ipa, f"top-{ipa}")
    top = page.split('id="scene-1"')[0]
    check(f"iPhone {ipa}: a button at the top", ('data-for="ios" href="#get-ios"' in top) == ipa)
    check(f"iPhone {ipa}: named in the description", ("Windows, Mac, Android and iPhone" in top.split("</head>")[0]) == ipa)
    check(f"iPhone {ipa}: named under the headline", ("a small browser for Windows, Mac, Android and iPhone" in text) == ipa)
    check(f"iPhone {ipa}: the list is called that of three apps", "is for Windows and Android" not in text)

account = " ".join(re.sub(r"<[^>]+>", " ", (build.SITE / "account.html").read_text()).split())
worker = (build.SITE / "worker" / "account.js").read_text()
check("account page: the 300 MB limit is gone from the server", "MAX_TOTAL" not in worker and "300 MB" not in account)
check("account page: the server writes no last-heard-from time", "last heard from" not in account)
check("account page: says what is stored", "What the server stores" in account)
for words in ("scrambled form", "name of the device that is logged in", "its size, how many times it was saved", "does not write down your internet address"):
    check(f"account page: stored: {words}", words in account)

# A link belongs to whoever opened it first (worker/share.js): their token is kept, and the copy stays until they have it.
check("account page: a link that was opened is not gone yet", "until it is opened," not in account)
check("account page: names the receiver's token", "the token of the device that opened it first" in account)

# The page claims accounts only for the apps whose released version has them.
CLAIMS = ("One username and password, no email", "Log in and they are there", "Why do I need an account")
APPS = ("Windows", "Android", "Mac", "iPhone")
for name, mine in (("no-accounts", ""), ("all-accounts", "wam"), ("all-accounts-iphone", "wami"), ("windows-accounts", "w"), ("android-accounts", "a"),
                   ("mac-accounts", "m"), ("mac-iphone-accounts", "mi"), ("windows-android-accounts", "wa"), ("iphone-accounts", "i")):
    windows, mac, iphone = "w" in mine, "m" in mine, "i" in mine
    versions = {"v": (NEW if windows else OLD)["v"], "android-": (NEW if "a" in mine else OLD)["android-"]}
    build.MAC = MAC | {"version": "0.4.1" if mac else "0.3.2"}
    text, page = site(iphone, name)
    note = text_of((build.OUT / "account" / "index.html").read_text())
    chips = {fn: apps for apps, fn in re.findall(r'<li data-on="([wma]+)"><b>([^<]+)</b>', page)}
    listed = "".join(c for c in "wma" if c in mine)  # the function list is about these three
    check(f"{name}: account functions are marked for the apps that have them", chips.get("Your profiles on another device") == (listed or None))
    check(f"{name}: 'no account' is marked for the apps without one", chips.get("No account") == ("".join(c for c in "wma" if c not in mine) or None))
    for row in ("History for each profile", "Bookmarks for all profiles"):
        check(f"{name}: '{row}' is Windows' and Mac's only once their release has it", chips.get(row) == ("w" if windows else "") + ("m" if mac else "") + "a")
    check(f"{name}: Windows and Mac have the per-profile script switch too", chips.get("Off for some profiles") == "wma")
    # What the published Mac app lacks, from its code. A line leaves this list with the release that has it.
    for row in ("Counts the data", "Choose who looks up names", "Tried before it is saved", "Switch it off for one site", "Tells you about updates"):
        check(f"{name}: '{row}' is not said of the Mac app", row in chips and "m" not in chips[row])
    for row in ("Downloads take the proxy too", "A proxy for each profile", "Never falls back to your connection", "Share a whole profile by link", "A limit on awake profiles", "Userscripts"):
        check(f"{name}: '{row}' is said of the Mac app", "m" in chips.get(row, ""))
    check(f"{name}: the function list can be narrowed to each app", re.findall(r'name="on" value="(\w*)"', page) == ["", "w", "m", "a"])
    check(f"{name}: the long blocklist is not said to be the Mac's", "Mac has a shorter list" in text)
    check(f"{name}: Android is not said to report another screen by itself", "processor, memory and screen" not in text and "processor count, memory and screen" not in text)
    check(f"{name}: the update check can be turned off on both", "turn the check off on Windows" not in text)
    check(f"{name}: names the service that is asked where a proxy comes out", "ipwho.is" in text)
    check(f"{name}: Mac users are told which version to leave", ("do not use 0.4.0 or older" if mac else "do not use 0.3.1") in text)
    check(f"{name}: certificate exception stays", "macOS itself" in text and "On Mac and iPhone, a proxy does not cover everything" in text)
    check(f"{name}: says that click measurement goes round a proxy up to Mac 0.4.0", ("do not count on a proxy to hide your address in wisp for Mac" in text) != mac)
    check(f"{name}: Mac answer", ("It has no accounts" in text) != mac)
    check(f"{name}: Mac version in the answer", f"Version {build.MAC['version']} for Apple Silicon" in text)
    have = [app for app in APPS if app[0].lower() in mine]
    lack = [app for app in APPS if app not in have and (app != "iPhone" or iphone)]
    if not mine:
        for words in CLAIMS:
            check(f"{name}: claims '{words}'", words not in text)
        check(f"{name}: says there is no account", "No account, nothing to set up" in text and "No sync and no backup" in text)
        check(f"{name}: account page says not out", "Accounts are not out yet" in note)
        continue
    check(f"{name}: account page no longer says not out", "Accounts are not out yet" not in note)
    check(f"{name}: an account is not a backup", "An account is not a backup" in text)
    check(f"{name}: does not say that no app has one", "No account, nothing" not in text and "No sync and no backup" not in text)
    if not lack:
        check(f"{name}: claims it for all", all(words in text for words in CLAIMS))
        check(f"{name}: nothing says an app has none", not re.search("ha(s|ve) (no account|none) yet", text + note))
    else:
        check(f"{name}: does not claim it for all", CLAIMS[0] not in text and CLAIMS[2] not in text)
        said = re.search(r"The ([\w, ]+?) apps? (?:has|have) no account yet", text)
        check(f"{name}: names the apps without an account", said and re.split(", | and ", said[1]) == lack)
        said = re.search(r"The ([\w, ]+?) apps? (?:has|have) accounts\. The ([\w, ]+?) apps? (?:has|have) none yet", note)
        check(f"{name}: account page names both kinds", said and [re.split(", | and ", part) for part in said.groups()] == [have, lack])
build.MAC = MAC

for css in [build.SITE / "static" / "site.css", build.SITE / "page.html", build.SITE / "account.html"]:
    for h in re.findall(r"#([0-9a-fA-F]{6})\b", css.read_text()):
        hue, light, sat = colorsys.rgb_to_hls(*(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)))
        check(f"{css.name}: #{h} is violet", not (250 <= hue * 360 <= 320 and sat > 0.2))

# Who goes through the page with Tab must see where they are, and where the search box is: 3 to 1 at least.
css = (build.SITE / "static" / "site.css").read_text()
colour = dict(re.findall(r"--(\w+): (#[0-9a-f]{6});", css))


def contrast(a, b):
    def light(h):
        parts = [int(h[i:i + 2], 16) / 255 for i in (1, 3, 5)]
        return sum(w * (c / 12.92 if c <= .04045 else ((c + .055) / 1.055) ** 2.4) for w, c in zip((.2126, .7152, .0722), parts))
    hi, lo = sorted((light(a), light(b)), reverse=True)
    return (hi + .05) / (lo + .05)


for place, grounds in {".day-body": ("paper", "fog", "mist"), ".read": ("paper", "fog"), ".film": ("ink",), "footer": ("marsh",)}.items():
    ring = re.search(re.escape(place) + r"[^{}]*\{ --ring: var\(--(\w+)\)", css)
    for ground in grounds:
        check(f"the focus ring is seen on {ground} in {place}", ring and contrast(colour[ring[1]], colour[ground]) >= 3)
check("the ring is what focus shows", ":focus-visible { outline: 3px solid var(--ring" in css)
border = re.search(r"input\[type=search\] \{[^}]*border: 1px solid (#[0-9a-f]{6})", css)
check("the search box's example text is readable", "::placeholder { color: var(--moss); opacity: 1; }" in css and contrast(colour["moss"], colour["paper"]) >= 4.5)
check("the search box has a border that is seen", border and min(contrast(border[1], colour[g]) for g in ("paper", "fog")) >= 3)

print("\n".join("FAIL " + f for f in failed) or "site: all checks passed")
sys.exit(1 if failed else 0)
