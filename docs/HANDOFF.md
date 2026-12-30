# wisp: handover to the MacBook session

Written 2026-12-30 by the session on the Windows PC `YASH`. Read this whole file, then README.md.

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
| macOS | 0.3.1 | on the website, older than the others |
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
- Per-profile proxy added on 2026-12-30 (`ProxySpec`, `ProxyStore`, `ProxyNet`, `Hub`, `Views/ProxyView`), with leak
  tests in `ios/leaktest/` (`run.sh`, `http3.sh`). What it does and what was not checked: README, iPhone section.
  Found and closed by those tests: WebRTC and WebTransport sent UDP past the proxy (turned off with private WebKit
  switches), and a profile given a proxy while open kept using its old direct connection. On the Simulator, the Mac's
  own network address is never proxied, so the tests reach the site by the Mac's `.local` name.
  Not done compared with Android: time zone, language and location following the proxy; the periodic "proxy down"
  check; the exit address.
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
- The website has no iPhone download card and its questions say there is no iPhone app. `site/build.py` lists
  `dist/wisp-ios.ipa` in releases.json once it exists; the card and that answer have to be written before publishing
  (an older card is in `git show 0221c34:site/build.py`).
- Still missing compared with Android: time zone, language and location following the proxy, the "proxy down" check,
  device looks, userscripts, text size, export to a file.
- iOS only allows WebKit, so no Chromium engine or extensions there.
- Data stores by identifier need iOS 17.

## Accounts (being built since 2026-12-30)

Yash decided: an account for everyone (username, password, recovery code), all profiles in it, one device at a time, sync at
login, logout and with a button. Design and protocol: `docs/superpowers/specs/2026-12-30-accounts-design.md`. Server:
`site/worker/account.js`, **not deployed**; run it here with `site/worker/dev.sh`, check it with
`node site/worker/account-test.mjs`. Deploying it, and releasing apps that need it, wait for Yash's yes, server first.

**Where it stands (2026-12-30, evening):**

| Part | Branch | State |
|---|---|---|
| Android | `android/accounts-fixes` (83bcfa3, holds `android/accounts` and `-more-tests`) | Built on the Windows PC; 29 device tests pass there on Android 16. Not merged. |
| Android, script index | `android/fix-script-index` (c004c27) | One small fix. Not merged. |
| iPhone | `ios/accounts`, folder `~/wisp-work/accounts` on the Mac | The app's side is committed (fc92502); its screen tests were being written. Not reviewed. |
| Mac and Windows | `desktop/accounts`, folder `~/wisp-work/desktop` on the Mac | Built up to d34638b, last tests being written. Not reviewed, not run on Windows. |

The iPhone and desktop branches are only on the Mac until someone pushes them. Rules for the agents that worked there:
`~/wisp-work/RULES.md`. The design changed after those branches were cut (what counts as saved, a new data key, unreadable
answers): check both against "Never lose or leak profiles" in the version on `next`.

Open on Android, found by reading (not fixed yet): `GET /state` is believed on any 2xx, not only 200; with more than 200 origins the storage
of the rest is dropped from the record; bookmarks that could not be saved are cleared at log out or when replaced, without a word.

Next, in this order:

1. Finish and review `ios/accounts` and `desktop/accounts`; merge both, `android/accounts-fixes` and `android/fix-script-index` into `next`.
2. Run the apps against one local server (`site/worker/dev.sh`): make an account on one, log in on another, see the profiles arrive signed
   in and leave the first; a profile with a proxy must load nothing without it.
3. Test the desktop build on Windows.
4. Ask Yash before deploying the Worker, and again before each release. Before an iPhone release: the website's card and answer, above.
5. Yash's paid Apple Developer membership was not active yet at the last check. When it is: pick that team in Xcode, install on the iPhone.

`ios/screens.sh` uses the iPhone 15, 16, 17, 17 Pro and 17 Pro Max simulators and removes wisp from them first; use others meanwhile.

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

- **Android signing key.** It was only on the Linux laptop, `~/.config/wisp` (`wisp.keystore`, `signing.env`).
  The laptop has since been moved to Windows. A search on the Windows PC (the user folders looked at) found no copy.
  Without it no Android update installs over the current app. Never commit it.
- Branch `counter/desktop` (a7bf11a, Mac data counter) was stopped by Yash and left unmerged.
- The copy of the repo at `C:\Mac\wisp` on the PC shows the three `libwall.so` files changed. They were not committed; the ones in git are the released ones.
- Known limit on Android: a page closed while loading can still ask a blocked ad host (about 6 %).
- Android 17 and 18 are not tested.

## Other machines

Tailscale network: Mac, Windows PC `yashpc` (3090 Ti), laptop `cachyos`. Files move with Taildrop.
On the Mac, `gh` is at `~/.local/bin/gh`, cargo in `~/.cargo/bin`, node in `~/.local/node`, neither on the default PATH.
