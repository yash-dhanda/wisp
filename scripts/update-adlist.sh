#!/bin/sh
# Renews android/app/src/main/assets/adlist.txt, the big list of ad and tracker hosts in the Android app, from the newest
# release of github.com/StevenBlack/hosts (MIT; its notice is in the file). Run it before a release and look at the diff's size.
set -eu
cd "$(dirname "$0")/.."
TMP=$(mktemp -d)
trap 'rm -r "$TMP"' EXIT
TAG=$(curl -fsSL -m 60 https://api.github.com/repos/StevenBlack/hosts/releases/latest | sed -n 's/^ *"tag_name": *"\([0-9.]*\)".*/\1/p')
[ -n "$TAG" ] || { echo "update-adlist: GitHub names no newest release of StevenBlack/hosts; the list stays as it is" >&2; exit 1; }
curl -fsSL -m 120 -o "$TMP/hosts" "https://raw.githubusercontent.com/StevenBlack/hosts/$TAG/hosts"
curl -fsSL -m 60 -o "$TMP/license" "https://raw.githubusercontent.com/StevenBlack/hosts/$TAG/license.txt"
python3 -I - "$TMP" "$TAG" android/app/src/main/assets/adlist.txt <<'P'
import os, re, sys
tmp, tag, out = sys.argv[1:]
# Pages wait for these before they show anything, or cannot ask for consent without them.
KEEP = {"cdn.cookielaw.org", "geolocation.onetrust.com", "cdn.optimizely.com"}
# If one of these is ever listed, something is wrong with the list: better no update than a broken web.
NEVER = """google.com www.google.com accounts.google.com apis.google.com www.gstatic.com fonts.googleapis.com fonts.gstatic.com
ajax.googleapis.com maps.googleapis.com youtube.com www.youtube.com i.ytimg.com facebook.com www.facebook.com instagram.com
www.instagram.com whatsapp.com web.whatsapp.com amazon.com www.amazon.com x.com twitter.com abs.twimg.com t.co reddit.com
www.reddit.com tiktok.com www.tiktok.com linkedin.com www.linkedin.com netflix.com paypal.com www.paypal.com js.stripe.com
checkout.razorpay.com github.com cloudflare.com challenges.cloudflare.com cdnjs.cloudflare.com cdn.jsdelivr.net unpkg.com
code.jquery.com hcaptcha.com js.hcaptcha.com www.recaptcha.net discord.com web.telegram.org t.me login.microsoftonline.com
login.live.com appleid.apple.com yashnas.xyz browser.yashnas.xyz greasyfork.org wikipedia.org""".split()
hosts = {l.split()[1].lower() for l in open(f"{tmp}/hosts", encoding="utf-8") if l.startswith("0.0.0.0 ")} - KEEP - {"0.0.0.0"}
odd = [h for h in hosts if not re.fullmatch(r"[a-z0-9_-]+(\.[a-z0-9_-]+)+", h)]
bad = sorted(hosts & set(NEVER))
if odd or bad or not 40_000 < len(hosts) < 400_000:
    sys.exit(f"the new list looks wrong: {len(hosts)} hosts, odd {odd[:5]}, never {bad}")
old = {l.strip() for l in open(out) if l[0] != "#"} if os.path.exists(out) else set()
note = "\n".join(("# " + l).rstrip() for l in open(f"{tmp}/license", encoding="utf-8").read().strip().splitlines())
os.makedirs(os.path.dirname(out), exist_ok=True)
with open(out, "w", encoding="utf-8", newline="\n") as f:
    f.write(f"# Hosts that serve ads, trackers or malware: github.com/StevenBlack/hosts {tag}, made by scripts/update-adlist.sh.\n# Each line is that host only, not its subdomains.\n#\n{note}\n")
    f.write("\n".join(sorted(hosts)) + "\n")
print(f"{tag}: {len(hosts)} hosts, {len(hosts - old)} new, {len(old - hosts)} gone")
P
