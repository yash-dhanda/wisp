# Release checklist

Nothing is deployed or published without your yes. Each numbered step below is a separate yes.

## What you approve, in order

1. **Deploy the server and website** from `next` ([deploy-accounts.md](deploy-accounts.md); read the asset list in the dry run
   first). Server and website are both `next`'s as of 908bc03 (2026-12-31). The website is safe to build from `next` now: it claims
   accounts only for apps whose released version has them. **Check that `dist/wisp-ios.ipa` does not exist** in the folder
   you build in, unless you mean to publish the iPhone app.
2. **Hand test** (below), with a test account.
3. **Release the apps**, one approval each.
4. **Build and deploy the website again** after each release. Only then does the page offer the new file, do installed Windows,
   Android and iPhone apps hear of it (they read `releases.json`), and does the wording change to say that app has accounts.

## What each app still needs

### All four
- The hand test below on the build you release.
- Release notes: [drafts](drafts). Remove the lines above `---`, and use the rest as the GitHub release text (the website
  shows it under "What changed", leaving out numbered lines and lines that mention GitHub).
- Share links: a retry after a lost answer from the server needs the app to keep its claim token. The iPhone and desktop apps
  keep one for each link while they run. Android uses the older one-step request, so there a lost answer still loses the link.

### Windows
- `Cargo.toml` and `assets/wisp.res` say 0.5.0. Notes: [releases/windows-0.5.0.md](releases/windows-0.5.0.md).
- On the Windows PC: unit tests, `--apptest` (all parts), and by hand: a proxied page that opens a `mailto:` link must open
  nothing; quit while a proxy change is still moving logins, start again, still signed in.
- Build with `scripts/build-windows.ps1`. Release with tag `v0.5.0`, asset `wisp-windows-x64.zip`. The file is unsigned.

### Android
In this order. Nothing here is published until step 7.

1. **The signing key.** The old one was not found; a new one was made (HANDOFF, Open points). The update does **not**
   install over 0.3.1 or older: people have to uninstall, which deletes their profiles. The release notes say so. Read
   that paragraph and decide before releasing.
2. The account server the app talks to is the one that is deployed (step 1 of "What you approve").
3. `versionName` 0.4.0 and `versionCode` 18 are in `android/app/build.gradle.kts` (done).
4. Unit tests (`testReleaseUnitTest`) and device tests on Android 14 and on Android 16. `MeetTest` with
   `wisp --apptest iphone` on a computer: one account both ways.
5. Build the signed file with `scripts/build-android.sh` (`dist/wisp-android.apk`); it asks for the key's password, prints
   the certificate and copies the file only if it is wisp's. Run it from a terminal (on Windows, Git Bash) in the repo, with
   `JAVA_HOME` (a JDK, 17 or newer) and `ANDROID_HOME` set. Note its sha256. `scripts/test-android.sh`
   also starts the signed, shrunk app on an emulator.
6. **On a real phone**, with a test account: on 0.3.1 with a signed-in profile and a proxied one, share both to yourself,
   uninstall, install the signed file, make the account and open the links (not tried yet). Both arrive signed in, the
   proxied one shows the proxy's address, and with the proxy stopped its page fails. Sleep all profiles, sign in nowhere new, change a bookmark, leave wisp at once, wait a
   minute: the other device has the change (Android may freeze an app with nothing awake before the backup ends).
7. Release with tag `android-0.4.0`, asset `wisp-android.apk`, the text under `---` in
   [drafts/release-notes-android.md](drafts/release-notes-android.md). Then build and deploy the website (step 4 above),
   and check on the phone that the update is offered.

### Mac
- 0.4.1 is published (2027-01-01); see HANDOFF. The next one is 0.5.0, with the console and the script button. The number
  comes from `Cargo.toml`, shared with Windows. It says 0.5.0, and `assets/wisp.res` does too.
- The 0.5.0 zip is built and in `site/mac`, so **building the website now offers 0.5.0**: deploy only with your yes for the
  Mac release. Rebuild the zip if anything in `src/` changes.
- **The zip is older than `src/`:** it does not have the 92,000-host ad list on the Mac. Before releasing, rebuild and
  pack it, and change what says the Mac has a shorter list (`site/functions.txt`, the Mac notes, README).
- `--apptest press` can miss by timing under load ("pressed 1 times"); run it again.
- Notes: the 0.5.0 part of [drafts/release-notes-mac.md](drafts/release-notes-mac.md).
- `scripts/bundle-macos.sh`, then `--selftest` from the built app, and `--apptest`. Try it by hand as the normal app: the
  accounts build never has been.
- Signing: it is signed for this Mac only and not notarized, so another Mac blocks it at first start. Notarizing needs a
  Developer ID certificate from the paid team; decide whether to do that or to keep the warning.
- The Mac app does not look for updates: people with an older version are not told of a new version. They have to see it on the
  website, or hear it from you.
- Put the zip at `site/mac/wisp-macos-arm64.zip` and change `MAC` in `site/build.py` (version, date and `notes`, its entry
  under "What changed"), and look at the "Mac users with a proxy" note in `site/page.html`.

### iPhone
- A run on a real iPhone with accounts, which has not happened, and `ios/screens.sh` passing on all five simulators (the last
  broad run was stopped).
- `ios/build-ipa.sh` writes `dist/wisp-ios.ipa`, unsigned, for sideloading; its version is `MARKETING_VERSION` in
  `ios/project.yml`. Building the website with that file there publishes it: there is no separate switch.
- With a sideloaded app each user signs it with their own Apple ID. The App Store would need another build (wisp uses
  private WebKit switches, which the store does not allow).

## Hand test: the console and the script button

On each app you release, with a test page that has a button (not a site where a press costs anything):

1. The console opens (keys and menu on a computer, menu on a phone). The page stays usable, and nothing of the sidebar
   can be inspected.
2. The script button: nothing happens until it is clicked. Clicked, the page's first button is pressed every 2 seconds and
   the button shows it is running. Another profile and another site stay untouched. A second click stops it.
3. Add a website to the list: it runs there in every profile, with and without `www.`, and on no other host. Remove it: it stops.
4. Switch the button off (settings, or the switch on the log in screen): the button is gone and the listed site is left alone.

## Hand test: a real iPhone and a real Mac

About 20 minutes. Make a new test account; use only sites and logins you do not mind testing with.

**Get the apps on**

- Mac: in a new macOS user (System Settings > Users & Groups), so your own profiles are not touched. Build with
  `scripts/bundle-macos.sh` as yourself, then copy `target/release/wisp.app` to `/Users/Shared` and open it as that user.
- iPhone: `cd ios && xcodegen generate && open Wisp.xcodeproj`, pick your paid team, press Run.

**Back up, and a second device**

1. Mac: open wisp, make an account, save the recovery code.
2. Make a profile "one" and sign in to a site in it.
3. Sidebar: Account…, then **Back up**. It should finish with no error and nothing left "only on this device".
4. iPhone: Log in with the same account. "one" appears. Open it: you should be signed in.
5. Mac: switch to wisp. It should say you logged in on the iPhone and remove "one" (if the site changed something since the
   backup, it keeps "one" and names it instead).
6. iPhone: make a profile "two", sign in somewhere, then go to the Home Screen (this backs up). Open wisp again, Settings:
   "Last Backup" is recent.
7. Mac: log in again. Both profiles are there and signed in.
8. Mac: sign in to another site, do not press Back up, quit with Cmd+Q. Log in on the iPhone: that sign-in is there.
9. Turn Wi-Fi and mobile data off on the iPhone, press Back Up: it says it could not, and the profiles stay. Turn them on,
   press it again: it works.

**Sharing**

10. Mac (log in again): the share button on "one". Read the warning, tick trust, Make link, Copy link.
11. iPhone: paste the link in the address bar, open the preview and add the profile. Check that the site is signed in. (Do not dismiss
    the preview first: the link belongs to that first opening, and once wisp is closed nothing can open it again.)
12. Open the same link again: it should say it was already used.

**A proxied profile** (needs a proxy of your own)

13. Mac: make a profile with the proxy, open a "what is my IP address" site: it shows the proxy's address, not yours.
14. Back up, log in on the iPhone, open that profile: again the proxy's address.
15. Stop the proxy (or give a wrong port) and reload: the page must **fail**. If it loads with your own address, stop: do not
    release.

**End**

16. On the device that is logged in, delete the account (iPhone: Settings; Mac: Account…). Logging in with that name should now fail.

Note the macOS and iOS versions and any discrepancies. Apple can fetch a missing certificate issuer outside the profile proxy. Carry the same limitation into release notes and website copy.

## Mac 0.3.2 (proxy leaks in 0.3.1): published 2026-12-31

Published with its warning, on Yash's approval (master 87a9878). By hand, on a Mac, if not yet done: add a proxy to a profile
you have used; wisp must say to quit it first. Quit, open, and check the address the site shows.
