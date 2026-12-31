# Release checklist

Nothing is deployed or published without your yes. Each numbered step below is a separate yes.

## Before the release builds

- Android speaks the current account protocol. Run the Windows PC device checks in [android-to-check.md](android-to-check.md).
- The website shows the iPhone download instructions when the IPA is present, and shows its status when the file is absent.
- The Mac download currently serves 0.3.2 from `site/mac`. Replace that artifact and update `MAC` in `site/build.py` when the Mac release is approved. Check signing and distribution on a second Mac.
- Increment each platform’s version at release. Draft notes are in [drafts](drafts).
- Run the desktop tests, including the Windows WebView2 checks. On macOS, run `--selftest` from the built app bundle. Run the full iPhone unit and five-device screen suites.

## What you approve, in order

1. **Deploy the server and website.** Follow [deploy-accounts.md](deploy-accounts.md) and check the asset list in the dry run first. The owner’s Free plan and sign-up decisions are recorded there. The deploy replaces the website. Run the build from a checkout with the intended download files.
2. **Hand test** on a real iPhone and Mac, using a separate account after the deployment is approved. Follow the steps below and verify the Windows and Android builds too.
3. **Release the apps**, one approval each for Windows, Mac, iPhone and Android. Set the version, build and sign the artifact, and publish the release notes with it.
4. **Deploy the website again** after approval so it offers the new files.

Apps that require an account depend on the Worker from step 1.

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
11. iPhone: paste the link in the address bar and open the preview. Dismiss it, then reopen it and add the profile. Check that the site is signed in.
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
