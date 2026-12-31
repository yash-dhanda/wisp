#!/usr/bin/env python3
"""The page build.py writes, with and without an iPhone build. No network and no gh: the releases are stand-ins.

    python3 site/build_test.py [folder to keep the two sites in]
"""
import colorsys
import pathlib
import plistlib
import re
import sys
import tempfile
import zipfile

sys.dont_write_bytecode = True
import build

KEEP = pathlib.Path(sys.argv.pop(1)) if len(sys.argv) > 1 else pathlib.Path(tempfile.mkdtemp())


def stand_in(tag, asset, name):
    (build.DOWN / name).write_bytes(b"stand-in")


OLD = {"v": "0.4.0", "android-": "0.3.1"}  # the released apps without accounts
NEW = {"v": "0.5.0", "android-": "0.4.0"}
MAC = dict(build.MAC)
versions = dict(NEW)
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


def check(what, yes):
    if not yes:
        failed.append(what)


failed = []
for ipa in (True, False):
    text, page = site(ipa)
    when = "with a build" if ipa else "without a build"
    check(f"{when}: iPhone card", ('id="get-ios"' in page) == ipa)
    check(f"{when}: says there is no iPhone app", "there is no iPhone app" not in text)
    check(f"{when}: says work has stopped", "stopped" not in text.lower().split("what about")[-1])
    check(f"{when}: certificate exception for Mac", "certificate" in text and "macOS itself" in text)
    if ipa:
        check("card: links the file", 'href="/downloads/wisp-ios.ipa"' in page)
        check("card: proxy exception on the iPhone", "iOS itself" in text)
        check("card: VPN", "VPN" in text)
        check("answer: says how to get it", "Is there an iPhone app? Yes" in text)
        check("download intro counts three", "Three apps" in text)
    else:
        check("answer: not published", "Is there an iPhone app? Not to download yet" in text)
        check("download intro counts two", "Two apps" in text)

account = " ".join(re.sub(r"<[^>]+>", " ", (build.SITE / "account.html").read_text()).split())
worker = (build.SITE / "worker" / "account.js").read_text()
check("account page: the 300 MB limit is gone from the server", "MAX_TOTAL" not in worker and "300 MB" not in account)
check("account page: the server writes no last-heard-from time", "last heard from" not in account)
check("account page: says what is stored", "What the server stores" in account)
for words in ("scrambled form", "name of the device that is logged in", "its size, how many times it was saved", "does not write down your internet address"):
    check(f"account page: stored: {words}", words in account)

# The page claims accounts only for the apps whose released version has them.
CLAIMS = ("One username and password, no email", "Log in and they are there", "Why do I need an account")
for name, windows, android, mac in (("no-accounts", False, False, False), ("all-accounts", True, True, True),
                                    ("windows-accounts", True, False, False), ("android-accounts", False, True, False)):
    versions = {"v": (NEW if windows else OLD)["v"], "android-": (NEW if android else OLD)["android-"]}
    build.MAC = MAC | ({"version": "0.4.0"} if mac else {})
    text, page = site(False, name)
    note = text_of((build.OUT / "account" / "index.html").read_text())
    chips = dict(re.findall(r'<li data-on="([wa]+)"><b>([^<]+)</b>', page)[i][::-1] for i in range(len(re.findall(r'<li data-on="', page))))
    mine = ("w" if windows else "") + ("a" if android else "")
    check(f"{name}: account functions are marked for the apps that have them", chips.get("Your profiles on another device") == (mine or None))
    check(f"{name}: 'no account' is marked for the apps without one", chips.get("No account") == ("".join(c for c in "wa" if c not in mine) or None))
    for row in ("History for each profile", "Bookmarks for all profiles"):
        check(f"{name}: '{row}' is Windows' only once its release has it", chips.get(row) == ("wa" if windows else "a"))
    check(f"{name}: certificate exception stays", "macOS itself" in text and "On Mac and iPhone, a proxy does not cover everything" in text)
    check(f"{name}: Mac answer", ("It has no accounts" in text) != mac)
    check(f"{name}: Mac version in the answer", f"Version {build.MAC['version']} for Apple Silicon" in text)
    if not mine:
        for words in CLAIMS:
            check(f"{name}: claims '{words}'", words not in text)
        check(f"{name}: says there is no account", "No account, nothing to set up" in text and "No sync and no backup" in text)
        check(f"{name}: account page says not out", "Accounts are not out yet" in note)
    else:
        check(f"{name}: account page no longer says not out", "Accounts are not out yet" not in note)
        check(f"{name}: an account is not a backup", "An account is not a backup" in text)
    if mine == "wa":
        for words in CLAIMS:
            check(f"{name}: says '{words}'", words in text)
        check(f"{name}: nothing says an app has none", "has no account yet" not in text + note and "No account, nothing" not in text)
    if len(mine) == 1:
        have, lack = ("Windows", "Android") if windows else ("Android", "Windows")
        check(f"{name}: names the app without an account", f"The {lack} app has no account yet" in text)
        check(f"{name}: account page names both", f"The {have} app has accounts" in note and f"The {lack} app has none yet" in note)
        check(f"{name}: does not claim it for both", "One username and password, no email" not in text)
build.MAC = MAC

for css in [build.SITE / "static" / "site.css", build.SITE / "page.html", build.SITE / "account.html"]:
    for h in re.findall(r"#([0-9a-fA-F]{6})\b", css.read_text()):
        hue, light, sat = colorsys.rgb_to_hls(*(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)))
        check(f"{css.name}: #{h} is violet", not (250 <= hue * 360 <= 320 and sat > 0.2))

print("\n".join("FAIL " + f for f in failed) or "site: all checks passed")
sys.exit(1 if failed else 0)
