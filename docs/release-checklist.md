# Release checklist

Nothing is deployed or published without your yes. Each numbered step below is a separate yes.

## Not ready yet

- **Android** on this branch still speaks the old account protocol and does not work with this server. It also has two ways to
  lose sign-ins (`docs/android-accounts-findings.md`). Do not release it with accounts until both are fixed.
- **iPhone:** the website has no iPhone download card and says there is no iPhone app. Both must be written before an iPhone
  release.
- **Mac:** the website serves a fixed old file (0.3.1, no accounts) from `site/mac`. A new Mac release means replacing that file
  and `MAC` in `site/build.py`. The app is signed for your own Mac only and is not notarized, so other Macs will block it.
- **Versions** must go up: Windows is 0.4.0 (`Cargo.toml`, also used by the Mac), Android 0.3.1 (code 17), iPhone 0.1.0.

## What you approve, in order

1. **Answer the questions** in `docs/deploy-accounts.md` (who may sign up, how big an account may be). Compression, if you want
   it, is best done before step 4.
2. **Deploy the server and website.** Follow `docs/deploy-accounts.md`, "Deploy" and "Check it is up". It replaces the whole
   website. If `dist/wisp-ios.ipa` exists, it is put on the public website too, so delete it first if you do not want that. A
   deploy that adds accounts cannot be rolled back, only switched off.
3. **Hand test** on your iPhone and Mac (below). The apps talk to the real server, so this comes after step 2. Release nothing
   until it passes.
4. **Release the apps**, one yes each: Windows, Mac, iPhone, Android. For each: raise the version, build, write the release
   notes (`docs/releases/`), publish on GitHub.
5. **Deploy the website again** so it offers the new files (`python3 site/build.py`, then deploy). Another yes each time.

Never before step 2: any app that needs an account.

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
11. iPhone: paste the link in the address bar. It shows what is inside before adding. Add it: you are signed in.
12. Open the same link again: it should say it was already used.

**A proxied profile** (needs a proxy of your own)

13. Mac: make a profile with the proxy, open a "what is my IP address" site: it shows the proxy's address, not yours.
14. Back up, log in on the iPhone, open that profile: again the proxy's address.
15. Stop the proxy (or give a wrong port) and reload: the page must **fail**. If it loads with your own address, stop: do not
    release.

**End**

16. On the device that is logged in, delete the account (iPhone: Settings; Mac: Account…). Logging in with that name should now fail.

Note the macOS and iOS versions, and anything odd, before saying yes to a release.

## Mac 0.3.2 (proxy leaks in 0.3.1): ready, waiting for your yes

1. Copy `/Users/yash/wisp-work/mac-0.3.2-ready/wisp-macos-arm64.zip` over `site/mac/wisp-macos-arm64.zip`, and set the version and date in
   `MAC` in `site/build.py`.
2. Add the warning from `docs/drafts/mac-0.3.1-warning.md` to the website.
3. Deploy the website **from `master`, not `next`**: `next` also deploys the account server.
4. By hand, on the Mac: add a proxy to a profile you have used; wisp must say to quit it first. Quit, open, and check the
   address the site shows.
