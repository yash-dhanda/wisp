# wisp: handover to the MacBook session

Written 2026-12-30 by the session on the Windows PC `YASH`. Read this whole file, then README.md.

## Mac job, 2026-12-31 (`next`, nothing released)

- **Upgrade from 0.3.2 to accounts** (`--apptest upgrade`): profiles cut down to the files 0.3.2 writes keep their
  logins and proxies through making an account, with the server failing at each step. Fixed: a lost answer while the
  account was made, then a restart, never showed the recovery code. Not covered: profiles made by the 0.3.2 binary,
  the real Keychain (macOS may ask to let the new build read 0.3.2's proxy passwords: choose Always Allow), cookies
  with no end date.
- **Bookmarks and history** on the desktop (`src/library.rs`). Bookmarks are the account's list; history stays on the
  computer.
- **Older shared record:** refused, also after the server left it out or called it deleted. A device that never saw the
  record cannot tell. A server that lost data for real stays refused until the device logs out.
- **Account screens** when the server fails or what was typed is wrong: `--apptest screens`.
- **The one `--selftest` failure at "nor what a service worker asks"** was the check: the control profile without a
  proxy asked once or twice more after it was deleted, on a busy Mac, and the proxied round heard it on the same
  listeners. Under load that happened in 11 of 15 tries; the proxied profile on its own listeners leaked in 0 of 15.
  Every round now has its own. Released 0.3.2's code passes the same checks (3 runs, and 2 under load).

- **The address of a page** (2027-01-01): `WKWebView.URL` is already that of a page on its way, which a page can keep
  there for as long as it likes. Use `Profile::page` (there now) or `Profile::address` (also one the user asked for);
  on iPhone `address(_:)` and `shownAddress(_:)`. Not looked at on Linux.
- **One folder, two names**: on a disk that takes "Work" for "work", `App::known` finds the profile that is meant. It
  must not use `names()`, which clears away folders under names just deleted.
- For the PC to try: a profile named `con` or `nul`, also one that comes from another device's account.

## Codex handoff, 2026-12-31

The macOS, iPhone and Worker changes are on `next`. The previous session’s `p6-*` worktrees were read in place.
The Worker and the apps still need release approval and live-platform checks.

- **iPhone accounts.** A proxy added offline retains its lock across takeover and a later sign-in to the same account.
  Kept bookmarks retain the last common record for a three-way merge, including when all bookmarks were removed
  offline. A canceled join and an interrupted restore now have regression coverage. The profile and account
  wire formats are the same.
- **iPhone profiles.** Page Settings offers text size and Identity. Settings offers per-profile userscript switches.
  The proxy panel checks the exit address through the proxy and the app checks awake proxies periodically.
  Follow proxy sets the page’s JavaScript defaults for time zone and language and supplies approximate location
  when available. The HTTP language header and other WebKit settings can still reflect the phone.
  File export offers Android-compatible settings-only ZIPs and a ZIP with cookies and site storage. The latter
  carries readable logins and requires confirmation.
- **Desktop accounts and sharing.** A confirmed logout finishes on restart before another account signs in.
  The full-account message stays distinct from the record-size error. New desktop and iPhone clients reserve a
  share during preview, then finish the redemption after adding it. The first reservation binds the link to that
  receiver until it expires: release does not free it, and anyone else is told it was already used (decided
  2026-12-31, so that a copy cannot be taken unnoticed; deployed that night). Desktop ignores new offers while it has one
  awaiting confirmation. Opening a link from a proxied desktop page or address bar keeps the claim requests on its proxy. The Worker keeps the older take endpoint for shipped clients.
- **Windows.** The proxy-change porter queues its work and records incomplete moves for restart. A proxied
  WebView2 page cannot hand a link to another app. Windows runtime verification remains on the PC.
- **Tests and docs.** Both clients bound or validate malformed imports and records. The account Worker has a
  separate session rate limit. The website already has the account page and conditional iPhone download card.
  The release notes for all four apps and the release checklist are ready for review.

### Verification for this handoff

| Area | Result |
|---|---|
| Rust and Windows | 280 unit tests passed, 3 ignored. Windows MSVC `cargo check --all-targets` passed. The Mac desktop app test passed 42 checks, the bundled self-test passed 42, the second-lock run passed 5, and the live proxy-change check passed. The final share-route regression passed and Windows cross-checking passed again. |
| Desktop proxy routes | Six macOS listener checks passed, including a dead proxy, downloads, page close and delete, sleep and wake, service workers and restart. Separate listener names prevented pending mDNS from one run being counted in another. |
| iPhone account and import | The full suite ran 439 tests with 40 skips and 3 failures. Both data-helper failures and the device-identity failure passed in focused reruns after fixture and timing changes. The offline sign-in with a local proxy, bookmark removal and interrupted login regressions passed. The Mac-to-iPhone round trip and all 3 iPhone-to-Worker tests passed locally. |
| iPhone proxy routes | Two initial helper checks heard the Mac test's multicast DNS names. Both passed with names scoped to the iPhone test page. The other 29 tests in that leak run passed and the two HTTP/3 cases passed separately. Six focused checks passed for mid-page proxy failure, restore and data-helper behavior. WebKit did not expose service workers in the iPhone test configuration. |
| Worker and website | Account integration and unit checks passed locally. Share checks passed with limits enabled and explicitly reported the skip when the local Worker had no limits. Site generation and tests passed. Wrangler 4.177.0 dry run listed both Durable Objects, five rate limits and static assets at 26.21 KiB (7.53 KiB gzip). |

**Still open.** Real Windows and iPhone runtime checks, the Linux build, production Worker migration, and releases. The Mac has
no Linux target or WebKitGTK build environment. The Apple certificate-issuer fetch outside a profile's proxy remains documented.
Ordinary DNS, real-device proxy health, and a live exit-address lookup remain unverified.

- The 221-profile desktop stress retry passed seven checks, including four interrupted backups and a restart. It timed out
  waiting for all profiles to arrive after the second device took over. The earlier run timed out finishing a backup after quit.
  Takeover at this volume remains unverified.
- The broad five-model screen run was stopped during wrap-up. The focused Identity and Userscripts walk ran on five
  simulator models and reported that the test's Browser picker label could not be tapped. The focused WebKit identity and
  userscript tests passed. The screen suite has no clean pass for this handoff.

## The new split (Yash, 2026-12-30)

- **This MacBook session:** wisp is now worked on from the Mac, and the **iPhone app starts now**.
- **Windows PC session:** Android work only.
- This replaces the 2026-12-11 rule "Windows and Android only, no Mac or iPhone work".
- Not said yet: who looks after the Windows desktop app and the Mac desktop app. Ask Yash before releasing either.

## What wisp is

A small multi-profile browser: every profile has its own cookies, logins and storage, and can have its own proxy.
Private repo `yash-dhanda/wisp`. Trunk `master`, work branch `next` (both were 7b8e71d before this file).
Android (Kotlin/Compose, `android/`) is the main product. Desktop is Rust with the system web engine (`src/`).
iPhone is Swift (`ios/`). Website and profile-sharing server: `site/`.

## Released

| Platform | Version | Note |
|---|---|---|
| Android | 0.3.1 | tag `android-0.3.1` on 6ac38b9, versionCode 17, APK sha256 45b3e27155682294ec87374e8d2633ccc1d8f9b0dd14484d5759b6394a9c08d1 |
| Windows | 0.4.0 | tag `v0.4.0` |
| macOS | 0.4.0 | on the website (master 908bc03), app built from b0067f6, zip sha256 dde9f27b3528ea8d3ccf9d0c8119950738946a8ae04787d59549169b64807399; has accounts; not notarized |
| iPhone | none | the website says "not published yet" until `dist/wisp-ios.ipa` exists |

Website: https://browser.yashnas.xyz (Cloudflare Worker `wisp-site`, in Yash's account).
Redeploy on the Mac: `python3 site/build.py && ~/.local/bin/wrangler deploy` from the repo root.
Share server check: `node site/worker/test.mjs https://browser.yashnas.xyz`.

## iPhone: where it stands

- Plan: `docs/superpowers/plans/2026-12-03-iphone-app.md`. Design: `docs/superpowers/specs/2026-12-03-phone-apps-design.md`.
- Code in `ios/`: one `WKWebView` per profile with its own data store, switcher, pool, ad blocking, lite mode, per-profile device look, unit tests. Last change f00cae0 (2026-12-11).
- First build on 2026-12-30 (Xcode 27.3, iOS 27.3 Simulator): compiled with no code changes, 28 unit tests passed.
  In the Simulator two profiles kept separate cookies, and a login survived sleep/wake and an app restart.
  Not run on a real iPhone yet: the signed device build succeeded, but the install hit the free account's 3-app
  limit. Yash is getting the paid Apple Developer Program; after it is active, select that team in Xcode and install.
- Build: `brew install xcodegen; cd ios && xcodegen generate && open Wisp.xcodeproj` (the Mac had no Homebrew when last checked). Sideload IPA: `ios/build-ipa.sh`, installed with iloader/SideStore (free Apple ID: re-sign every 7 days, 3-app limit).
- Yash's phone: iPhone 17 Pro Max, paired with the Mac, Developer Mode on. Xcode was 27.2.
- The paid Apple Developer Program is active since 2026-12-30: team `7CH24JUX8M`, signatures last a year. Build wisp for Yash's
  phone with that team only, never the free one (Yash, 2026-12-31). The app's id is `xyz.yashnas.wisp`, set in `ios/project.yml`
  (`app.wisp.ios` is held by the free team `M7373YG3Y5`). The team is set there too, so a phone
  build needs only `-allowProvisioningUpdates`. Keep that id, or the phone gets a second wisp without the first one's
  profiles. First run on the real iPhone 17 Pro Max on 2026-12-31: `next` as of 642cae7 (without accounts). It installed and
  started; nothing in it was tried by hand. The account server it needs is deployed since that evening; no accounts build has gone there yet.
- Per-profile proxy added on 2026-12-30 (`ProxySpec`, `ProxyStore`, `ProxyNet`, `Hub`, `Views/ProxyView`), with leak
  tests in `ios/leaktest/` (`run.sh`, `http3.sh`). What it does and what was not checked: README, iPhone section.
  Found and closed by those tests: WebRTC and WebTransport sent UDP past the proxy (turned off with private WebKit
  switches), and a profile given a proxy while open kept using its old direct connection. On the Simulator, the Mac's
  own network address is never proxied, so the tests reach the site by the Mac's `.local` name.
  The later Codex handoff above covers proxy exit information and health checks.
- Bookmarks and history added on 2026-12-30 (`Library.swift`, `Views/PagesView.swift`), in Android's file format.
- Yash asked for the app to be made for the iPhone 15, 16, 17, 17 Pro and 17 Pro Max: run `ios/screens.sh`
  after any change to a screen (XCUITest in `ios/WispScreens/`, all five Simulators at once). Its first run found
  the address bar pushed under the keyboard when typing with the phone sideways; fixed.
- Cookie import added on 2026-12-30 (`Cookies.swift`, `Views/CookiesView.swift`), same rules as `src/share.rs`.
- Profile sharing added on 2026-12-30 (`Share.swift`, `HubSharing.swift`, `Sharing.swift`, `Views/ShareView`,
  `Views/IncomingView`), same format and server as the others. The tests use a stand-in share server
  (`WispTests/ShareServer.swift`); debug builds take its address from `WISP_SHARE_API`. No real link has
  been made on browser.yashnas.xyz from the iPhone app. `src/share_iphone.txt` checks desktop opens an
  iPhone share.
- Yash asked on 2026-12-30 for sharing several profiles at once on all four apps: one link per profile, one
  warning and one trust tick for the batch, links made one after another (the server takes 5 new ones a
  minute, so wait and retry on 429), "Stop" keeps the links already made, and pasted text holding several
  links offers them one at a time. No change to the format or the server. Done on iPhone, on desktop
  (tested on the Mac, and on Windows with 130 unit tests and `--apptest`, built with the GNU toolchain and
  rust-lld; the MSVC release build of it is still untested) and on Android (merge 160b015;
  Stop, Cancel links and a proxied profile in a batch were not tested there, nor a real phone).
- Fixed on desktop on the same day: closing the share dialog while a link was uploading cancelled it over
  the normal connection, also for a profile with a proxy. It now goes through the profile's proxy.
- Added on 2026-12-30, as on Android: DNS over HTTPS (`Doh.swift`, `HubDns.swift`), the data counter (`Traffic.swift`,
  `HubData.swift`), the big ad list and the per-site switch (`AdBlock.swift`, `HubAds.swift`), the update check
  (`Update.swift`, `HubUpdate.swift`), and a Settings screen. DNS and data use a local proxy in the app (`Helper.swift`,
  `HelperNet.swift`); it dials a profile's proxy itself, because the system's own proxy support in `NWConnection` was seen
  going direct. A page through each of the three real DNS services was loaded in the Simulator (`WISP_LIVE_DNS=1`).
  Not checked: a real iPhone, iOS taking the helper's socket from a suspended app, Wi-Fi to mobile data switches,
  the local network permission prompt. "Stopped" counts come from a private WebKit call.
- The website’s iPhone card and download answer follow whether `dist/wisp-ios.ipa` is present at build time.
- iOS only allows WebKit, so no Chromium engine or extensions there.
- Data stores by identifier need iOS 17.

## Accounts (being built since 2026-12-30)

Yash decided: an account for everyone (username, password, recovery code), all profiles in it, one device at a time. Since
2026-12-31 **profiles stay on the device until they are backed up** (button, closing or leaving wisp, login, logout; no
timers), and a login takes over at once with the last backup. Design and protocol: `docs/superpowers/specs/2026-12-30-accounts-design.md`. Server:
`site/worker/account.js`, **deployed 2026-12-31** (Yash approved; Worker version 2b4574cb since the second deploy, see below); run it here with `site/worker/dev.sh`, check it with
`node site/worker/account-test.mjs`. Deploying it, and releasing apps that need it, wait for Yash's yes, server first.

**Where it stands (2026-12-31):**

| Part | Where | State |
|---|---|---|
| iPhone | `next` | Built, reviewed, merged. Not run on a real iPhone. |
| Mac | `next` | Built, reviewed, merged. Tried with `--apptest`, never by hand as the normal app. |
| Windows | `next` (the same code as the Mac) | Built, run and tried by hand on the Windows PC (below). |
| Linux | `next` (the same code) | Asks for an account too. Neither built nor run there. |
| Android | `next` | Built on the Windows PC, merged 2026-12-31. Not run on a real phone by us yet. |
| iPhone, sign-ins kept when a profile sleeps | `next` | Fixed and merged 2026-12-31 (below). |

Checked on the merged code with backup instead of sync (2026-12-31, on the Mac): 240 desktop tests (3 ignored), `--selftest` 34,
`--apptest` 39, `--apptest stress` 8 (221 profiles), `--apptest proxy-change`, account server checks, Windows cargo check (MSVC
target; not run on Windows). iPhone: 363 tests (38 skipped, none failing), `ios/accounttest.sh` 3 of 3, `ios/mactest.sh` passed,
proxy leak tests none failing (31 run, 2 skipped). `ios/screens.sh` on the five iPhones: everything run passes after three
scrolling fixes in the tests (the last full walk failed only the large-text update test, then fixed and passed on all five);
Apple's accessibility audit of the account screens, light, finds nothing (iPhone 17). VoiceOver was not listened to by ear.
One `--apptest` run failed at "the recovery code must be saved first" while five simulators were busy, and passed when repeated.

**Sign-ins and sleeping profiles (fixed on the iPhone, 2026-12-31):** cookies with no end date are now saved, sealed, in the
profile's folder and put back before anything loads (`SessionCookies.swift`); a cookie with an end date was lost too when the
profile slept right after getting it, so a store is now held 1 s after its page closes. Checked on the merged code: 338 unit
tests (36 skipped, none failing), `ios/mactest.sh` 5 of 5, `ios/accounttest.sh` 3 of 3, proxy leak tests 29 (2 skipped, none
failing), `ios/screens.sh` on the five iPhones 80 run, 18 skipped, none failing.

**Proxy set or changed on the Mac (fixed 2026-12-31):** an awake profile that got a proxy went on connecting directly, and one
changed from proxy A to B stayed on A. A new proxy now gives the profile a new data store, with its cookies and local storage
carried over (other site data, such as IndexedDB, is not). Checked by `wisp --apptest proxy-change`, which asks for
`example.com` and so needs the internet. Do not judge a proxy by `127.0.0.1`: WebKit treats it apart. The iPhone does not have
this: it waits for the old store to be gone before opening again (`testAProxySetAfterAPageWentDirectTakesAllOfIt`, which asks
for this Mac's own network name, not a public site).

**Proxy changes on Windows (checked on the PC 2026-12-31):** no leak on `next` or v0.4.0, and nothing saved is lost. The
"loses saved data" seen first was the test's: with no proxy its first page reached the real example.com, which the browser
took to https, and the page loaded through the proxy afterwards was http, which keeps its own storage. `--apptest
proxy-change` now reads the storage where it was saved (and also takes the proxy off again); all cases pass on Windows.
They pass on the Mac too.

**Mac, sign-ins:** Quit (Dock or Cmd+Q) now sends the last changes and keeps a fresh sign-in (merged). A profile put to
sleep seconds before a quit keeps it too: its store is held for a minute (fixed 2026-12-31; checked with a test that the store
is still there, not by quitting the real app and starting it again).

**Security, stress and bug hunt (2026-12-31, merged):** `accounts/review` and S4, S5, H1, H2 are done; a second review fixed
four more faults. Android A1-A5 are fixed (below).

**The released Mac 0.3.1 leaks, checked 2026-12-31** (built from its source, commit 35ba55f, run as an app bundle, local
listeners only). With a proxy set: (1) a page's WebRTC sent UDP past it (4 packets; WebTransport sent none, 22 without a
proxy); (2) a proxy added or changed while wisp ran, on a used profile, was got round by a connection still open: the next
page was asked for directly and the proxy heard nothing. Quitting wisp ends (2). Requests to the Mac's own bare address are
never proxied, so test with its `.local` name, and keep the connection open.

**0.3.2 fixes both and is published** (2026-12-31, Yash approved; master 87a9878, with the warning on the website): branch `fix/mac-0.3.2` (0.3.1 and only these two fixes; its self-test checks both,
34 pass), app and zip in `/Users/yash/wisp-work/mac-0.3.2-ready/` on the Mac, sha256
c3697626ec039d615443df23bfb808c15c338831fd0a29d4dc2df83259428d26. Website warning: `docs/drafts/mac-0.3.1-warning.md`.
`next` has neither leak (both are in its `--selftest`).

**Mac app bundle and plain http (fixed on `next`, not released):** the app made by `scripts/bundle-macos.sh` did not load plain
`http://` pages (macOS blocks them in app bundles), released 0.3.1 and 0.3.2 included. Nothing was sent, so nothing leaked.
The bundle's `Info.plist` now allows it for web pages only; `--selftest` passes from the bundle (36) and checks that a proxied
profile's plain http page is asked of the proxy and never fetched directly. Run `--selftest` from the bundle before a release.

**Mac and iPhone: a site can learn a proxied profile's own address through its certificate (proven, not fixable in wisp).**
If a server sends a certificate without its issuer and names an address for it (AIA "CA Issuers"), Apple's `trustd` fetches
that address itself, outside the profile's proxy, before wisp is asked anything. The certificate need not be valid, and any
image or frame on a page can do it. Seen on macOS 27.3 and on an iPhone simulator: `trustd` opened a direct connection to the
documentation address 192.0.2.x:80 while the proxy saw only the page; the same page without the issuer address made none.
Cancelling the challenge, `SecTrustSetNetworkFetchAllowed(false)` and WebKit's fast-trust setting did not stop it. `trustd`
refuses local addresses and ports other than 80 seemed refused too, so use an outside-looking address on port 80 to repeat
it. **Mac 0.3.1 and 0.3.2 have it** (and every build so far). A real iPhone was not tried. Only a system-wide VPN covers it.
Windows and Android: checked 2026-12-31, they do not have it. With a proxied profile the issuer was asked of the proxy
(Android 14, WebView 133: `GET http://192.0.2.x/int.crt` at the proxy; Windows WebView2: `192.0.2.x:80` at the proxy), and
no direct connection to the address was seen. Without a proxy both did connect to it directly, so the test can see it.
wisp's own requests on Windows use the system's TLS, which may fetch directly; through a proxy they go only to wisp's share
server, so a website cannot choose the certificate.

**Full run on the Mac (2026-12-31, `next` with 5da5525):** 271 desktop tests (3 ignored), account server checks, `--selftest`
36 plain and from the app bundle, `--apptest` 40, `accounts` 18, `second-lock` 5, `proxy-change`, `stress` 8, Windows
`cargo check`, iPhone 391 unit tests (40 skipped: run by the other scripts, or needing real services), `accounttest.sh` 3,
`mactest.sh`, proxy leak tests 33 (2 HTTP/3 ones skipped), all passing. `site/worker/test.mjs` stops at "the limit steps
in" against `dev.sh`, which has no rate limits, as expected. A test site asked for by the Mac's name now also answers at
its network address.

**Mac app, full run (2026-12-31 evening, `next` at e34b9d6, Mac only):** 280 desktop tests (3 ignored), `--selftest` 42 plain
and 42 from the built app bundle, `--apptest` 42, `accounts` 19, `second-lock` 5, `proxy-change`, `share-route`, the account,
hostile-input and share server checks against `dev.sh`, all passing. `--apptest stress` (221 profiles) passed 6 times of 6 at
about 87 s. The takeover timeout seen earlier that day was on a busy Mac (a login took 38 s there, 8 s when idle); it was not
reproduced, so that cause is likely, not proven. Not done: trying the app by hand. Released 0.3.2 is what is in
`/Applications` on this Mac; the accounts build needs the account server, which was deployed later that evening (next entry).

**Account server deployed (2026-12-31 evening):** the Worker is from `next`; the **website files are still `master`'s**, because
`next`'s home page says the downloadable Windows and Android apps have accounts, and they do not yet. A plain `wrangler deploy`
from `next` would publish that wording: build `site/public` from `master` until the accounts apps are released. (Fixed
later on 2026-12-31: the builder now words the page by the released versions, so `next` can be built.) Checked live:
a share link made before the deploy still opened the old way, `test.mjs` passed, the account object answers. No test account
was made. Releasing apps that use accounts still needs Yash's yes.

**Second server deploy (2026-12-31, night):** Worker version 2b4574cb (before it 3cfac229, which can be rolled back to; no
new migration). A share link now belongs to whoever reserves it first, and a password change sent twice succeeds. All four
server tests passed locally and `test.mjs` passed live. Website files unchanged (`master`'s). The iPhone and
desktop apps on `next` keep one claim token for each link while they run, so a lost reply can be tried again; released apps do not. Since 244fc0b the home page on
`next` claims accounts only for released versions that have them, so the warning above about its wording is out of date.

**Known limits:** quitting has 10 seconds for the last backup. Large batches may finish at the next backup.
See [deploy-accounts.md](deploy-accounts.md) for the Free plan limits. The recovery code and data key stay with the account.

**On the Windows PC (2026-12-31):** Android: 155 unit tests (10 skipped), 31 of 31 device tests on Android 14 and on Android 16,
and `MeetTest` passed (one account made in the Windows app, taken over by an Android 16 emulator and back, proxied profile
included). Windows: 192 unit tests (1 ignored), `--apptest` 43, `--apptest accounts` 17, `--apptest second-lock` 5, all passing,
and quit, restart, log out and log in by hand with the key file checked. One unit test failed once on the GNU toolchain
(`userscripts::the_wrapper_runs_the_matching_scripts_at_their_time`) and not again.

**Run on the Windows PC (2026-12-31, `next` at 0734eb0, MSVC release build):** 226 unit tests (3 ignored), account server
checks, `--apptest`, `second-lock`, `accounts`, `proxy-change`, and `--apptest stress` with 221 profiles (8 checks; a quit
with all of them changed takes 10 s and leaves 74 for the next backup), all passing. A proxied profile sent no UDP past its
proxy; WebTransport tried alone was heard without a proxy (2 packets) and not with one, with or without `--disable-quic`.
`--selftest` is for Mac and Linux only. No fault found in the app. The stress test now runs on Windows too: it had been
left out because it did not build, and once built it panicked because it made its other devices outside the event loop.

**Not tested:** real sites, a real iPhone with accounts, a real Android phone with accounts, Linux, VoiceOver by ear. There is no way to get a new recovery code. (The desktop has had a
screen for bookmarks and history since.)

**Mac 0.4.0 published, and the website is `next`'s (2026-12-31, late evening, Yash approved):** Worker version
e0b46e92-4a7b-4106-9481-09ed562963a7 (before it 2b4574cb, which can be rolled back to; the server code is the same). `master` =
908bc03. Checked live: the zip's sha256, `releases.json`, the pages byte for byte, the Windows and Android files, `test.mjs`,
`/api/account/state` answers 401, and there is no iPhone file. Nobody has tried 0.4.0 by hand as the normal app. After a deploy the old
zip can be served for up to 5 minutes (cache), while the page already shows the new checksum.

**A file that is there and cannot be read is not a missing one** (in the published Mac 0.4.1): reading `store_id`,
`fp_seed`, the bookmarks, the script index or `account_changed` used to take any error for "none yet" and write a new one, which
signed the profile out or dropped the list. The iPhone app also removed, at start, every store whose id it could not read. Now
`network::read_kept` / `readKept` (Swift) tell the two apart; use them for anything that is written back. Android the same day: `readKept` (Profiles.kt); a record,
the scripts, their saved values, a proxy password and a taken share that cannot be read are kept.

**Mac 0.4.1 is published** (2027-01-01, on Yash's approval; 429843e, which is also `master`; Worker version cbb11a33, before it e0b46e92;
built from 90feb58; zip sha256 98f439762a6e). Before the deploy: 291 release tests, `--selftest` 46 and the whole `--apptest` 82 checks against a
local server, the unzipped app's `--selftest`, the server tests and the site tests passed. Checked live: the three downloads' sha256,
`releases.json`, the home page, `test.mjs`, `/api/account/state` answers 401, no iPhone file. Not tried by hand as the normal app.

**Leak in Mac 0.4.0 and older, fixed in 0.4.1:** with a proxy, a click on a link with `attributionsourceid` and
`attributionsourcenonce` made WebKit connect to the page's site on port 443 around the proxy (heard twice by `--apptest outside`, not
after the fix). WebKit's `PrivateClickMeasurementEnabled` is now off with a proxy, and so is `WebShareEnabled`. The iPhone app had the
same default and has the same fix; the Simulator has no such service, so the leak itself was not seen there.

**Mac 0.4.0 and older cannot download files:** a download link does nothing. Fixed in 0.4.1 (`src/mac/downloads.rs`).

Open on Android, not from accounts: while a profile has a proxy, a profile whose first page is on 127.0.0.1 or localhost gets
"wisp: login needed", because the helper password is never given to loopback pages. Left as it is, on purpose.

Next, in this order:

1. Nothing open on cost: no paid plan, sign-ups unlimited (no daily limit, no invite code), no storage limit per
   account
   (`docs/deploy-accounts.md`; decided 2026-12-31, do not ask again).
2. Done: Android has the two losses fixed and the new protocol (below). A6 to A13 are fixed too.
3. The Worker is deployed. Ask Yash before each further deploy, and before each release (`docs/release-checklist.md`).
4. Put the accounts build on Yash's iPhone, if they say yes.

`ios/screens.sh` uses the iPhone 15, 16, 17, 17 Pro and 17 Pro Max simulators and removes wisp from them first; use others meanwhile.

### Android and the storage decision (2026-12-31)

Nothing to change, by reading `Account.kt`: the server's 507 answer becomes `Refused` with the server's words, and the
profile is kept. Not run; check it on a device against a server that answers 507.

### Android now matches (2026-12-31, Windows PC)

Records are packed, a session is only `active` or `replaced`, nothing is backed up on a timer or when a profile sleeps, and
A1 to A5 (`docs/android-accounts-findings.md`) are fixed, each with a test (`AccountTest`, `ShareTest`, `ProfilesTest`,
`AccountRecordTest`). A replaced phone compares by content and keeps what changed; logging in again with the same account
saves it, or keeps it beside the account's newer copy (`work-2`). Not tried: a real phone.
A6 to A13 are fixed, each with a device test that failed first. An existing profile whose newer copy adds a proxy on a WebView
without proxy support is still locked (it must not go direct); only new ones are left in the account.
Run on the PC: 162 unit tests (10 skipped), the device tests (50 then: 48, then the 28 account tests all passed after two fixes); before A6, on Android 14 and on Android 16, and `MeetTest` with the
Windows app (`--apptest iphone`), one account both ways, proxied profile included. That part now puts its profiles to sleep
before backing up: on Windows a cookie with no end date lasts only as long as wisp runs (asleep profiles keep theirs).

## Rules Yash set (keep them)

- Commit and push every change. Git author: `yash-dhanda <260124161+yash-dhanda@users.noreply.github.com>`.
- No `Co-Authored-By` or "Generated with" lines in commits or pull requests.
- A profile with a proxy must never use the normal connection when the proxy fails. Only the user turning the proxy off in the profile's settings lets it go direct.
- Profile sharing must come with a warning.
- Website design: no violet, lots of information about the browser, original code and art.
- Coordinate with the other sessions yourself; report results, not coordination.
- Android device tests: Android 14 and newer only.
- Publishing a release: Yash has approved these one at a time. Ask unless they already said to publish.

## Lessons worth carrying to iPhone

The proxy leaks found on Android all came from the engine doing things on its own: name lookups for `dns-prefetch`,
WebRTC, and requests of a page that was already closed or whose profile was just deleted
(fixed in 1a8d967). Test the same cases on iPhone, with packets counted, before saying a proxy profile is safe.
Results of the Android tests: branch `results/android-0.3-mass`.

## Open points

- **Android signing key.** The old one (Linux laptop) was not found. A new one was made on the Mac on 2027-01-01:
  `~/.config/wisp/wisp.keystore` there, alias `wisp`, PKCS12; only Yash has the password. Certificate SHA-256
  48:E9:5B:71:E2:7D:82:58:36:B9:ED:57:C0:92:1D:DF:31:95:6E:D7:15:9F:63:2A:0A:CD:18:FA:E7:BA:46:57.
  It cannot update an installed 0.3.1 or older: those must be removed first, which deletes their profiles. The next
  Android release must say so. Never commit it.
- Branch `counter/desktop` (a7bf11a, Mac data counter) was stopped by Yash and left unmerged.
- The copy of the repo at `C:\Mac\wisp` on the PC shows the three `libwall.so` files changed. They were not committed; the ones in git are the released ones.
- Known limit on Android: a page closed while loading can still ask a blocked ad host (about 6 %).
- Android 17 and 18 are not tested.

## Other machines

Tailscale network: Mac, Windows PC `yashpc` (3090 Ti), laptop `cachyos`. Files move with Taildrop.
On the Mac, `gh` is at `/opt/homebrew/bin/gh` and node in `~/.local/node/bin`. Rust comes from Homebrew's rustup, which puts no cargo on the
PATH and makes no `~/.cargo/bin`: `dirname "$(rustup which cargo)"` is the folder to add (now
`~/.rustup/toolchains/stable-aarch64-apple-darwin/bin`). `scripts/bundle-macos.sh` finds it by itself.

## Published 2027-01-01: Windows 0.5.0 and Android 0.4.0
Released (`v0.5.0`, `android-0.4.0`) and the website deployed (`master`). The Mac download stays 0.4.1 until the five Android
features are on the Mac; `next` has a 0.5.0 zip in `site/mac`, so do not build the website from `next` without a yes for it.
No iPhone file is published. Not tried: a real Android phone, moving from 0.3.1.

## Published 2027-01-01 (later): Mac 0.5.0 and iPhone 0.1.0
Website deployed from `master` with all four apps; `master` and `next` match. Not run for this release: iPhone proxy leak
tests (`ios/leaktest`), the two-device walk, anything on a real iPhone. Known: on iPhone, "Put to sleep" is scrolled out of
sight in the page menu.
The iPhone leak tests were then run on the published code (2027-01-01, iPhone 17 Pro Max simulator): `run.sh` 39 run,
4 skipped (HTTP/3, covered below; service workers, not offered by this WebKit), 0 failures; `http3.sh` 2 run, 0 failures.
