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


build.latest_release = lambda prefix: (prefix + "0.4.0", "2026-12-31")
build.fetch_asset = stand_in
build.changelog = lambda: ""


def site(ipa):
    """The page's text, without tags, and its HTML."""
    out = KEEP / ("with-iphone" if ipa else "without-iphone")
    out.parent.mkdir(parents=True, exist_ok=True)
    build.OUT, build.DOWN, build.IPA = out, out / "downloads", KEEP / "wisp-ios.ipa"
    build.IPA.unlink(missing_ok=True)
    if ipa:
        with zipfile.ZipFile(build.IPA, "w") as z:
            z.writestr("Payload/Wisp.app/Info.plist", plistlib.dumps({"CFBundleShortVersionString": "0.1.0"}))
    build.main()
    page = (out / "index.html").read_text()
    return " ".join(re.sub(r"<[^>]+>", " ", page).split()), page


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

for css in [build.SITE / "static" / "site.css", build.SITE / "page.html", build.SITE / "account.html"]:
    for h in re.findall(r"#([0-9a-fA-F]{6})\b", css.read_text()):
        hue, light, sat = colorsys.rgb_to_hls(*(int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)))
        check(f"{css.name}: #{h} is violet", not (250 <= hue * 360 <= 320 and sat > 0.2))

print("\n".join("FAIL " + f for f in failed) or "site: all checks passed")
sys.exit(1 if failed else 0)
