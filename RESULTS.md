# Android 0.3.0 and 0.3.1, mass test on emulators

Emulators only, x86_64. By the laptop session, 2026-12-25 and 26. Part A is the released 0.3.0, part B is 0.3.1, built from `feat/android-0.3.1` with the faults of part A corrected.

# Part B: 0.3.1

Release APK of `feat/android-0.3.1` at 6ac38b9: versionCode 17, sha256 45b3e27155682294ec87374e8d2633ccc1d8f9b0dd14484d5759b6394a9c08d1, same signer as 0.3.0. 141 unit tests, 0 failed. Only test files changed after that commit; the runs below use the tests of a994a49.

**In short:** every on-device test passes on Android 10, 12, 13, 14, 15 and 16. The five faults of part A are gone, and so is a leak around the proxy that all earlier versions had. **Android 17 and 18 were not run**, by the owner's decision.

## A leak around the proxy, in all earlier versions

Delete the only profile that has a proxy while its page is still loading: WebView goes on with the page's requests for a moment, wisp had already taken its proxy setting away, and they went out **directly, with the phone's own address**. Putting the profile to sleep did not do it, nor did deleting it while another profile had a proxy.

Test page with 40 pictures, closed 0 to 80 ms after it arrived, 60 times each. Deletions with a direct request:

| Android | WebView | 26b34e6, before (same code in 0.3.0) | 6ac38b9 |
|---|---|---|---|
| 16 (36) | 133 | 33 of 60 | 0 of 60 |
| 15 (35) | its own, 124 | 29 of 60 | 0 of 60 |
| 12 (31) | 133 | 24 of 60 | 0 of 60 |

Asleep instead of deleted: 0 of 180 before, 0 of 180 after.

Corrected in 1a8d967: once a profile with a proxy was open, wisp's helper stays in the way until wisp starts again, and it refuses requests of a profile that is gone. New test `r`: failed 6 of 6 times before, passed 9 of 9 after. Clearing the data instead (6ac38b9, 60 times on each of the three): 0 of 180. Turning the proxy off (None), same count: 162 of 180 had a direct request with the old page's number. That is left so: the user chose to go without, and the same page opens again directly a moment later. (A cached copy of the page would carry the old number too.) A taken-back import goes through the same code as deleting; that was read, not measured.

Side effect: a page on the phone itself (`127.0.0.1`) does not load while the helper stays.

## Known limit: an ad host may be asked by a page that is closed while it loads

WebView does not ask wisp about requests of a page that is gone. Closed within 60 ms: 7 of 150 (API 36) and 11 of 150 (API 31) loads sent a request to a blocked host. With a proxy it still goes through the proxy. It made `HubTest` fail once in a full run and is not corrected. Stopping the page before closing it brought it down to 6 of 450, not to 0, and is not in this version.

## The final build: every on-device test, on every Android version

20 tests now; new are `a_question`, a site's question goes with its page, and `r`, see above. WebView 133.0.6943.137 except where another is named. In each run the release APK was also started, and opened a profile.

| Android | WebView | Tests |
|---|---|---|
| 18 and 17 | | not run |
| 16 (36) | 133 | 20 of 20 |
| 15 (35) | 133 | 20 of 20 |
| 15 (35) | its own, 124 | 20 of 20 |
| 14 (34) | 133 | 20 of 20 |
| 13 (33) | 133 | 20 of 20 |
| 12 (31) | 133 | 20 of 20 |
| 10 (29) | 133 | 20 of 20, of which `i` skipped |

The Android 15 run with 133 names 124 in its device record, which was written before Android had switched; its log shows only 133 in use.

On Android 10, `i` (light or dark) is skipped: only root can switch it there. Done by hand, see below.

## The faults of part A

| Fault | Now |
|---|---|
| Status bar unreadable after light or dark | Readable in all five states (light, dark, light, started dark, light), API 36 and 29, by hand and by picture |
| Question stays after its page | Goes with the page. By test, and by hand on hotstar.com |
| DNS message never goes | Goes with the next page. By test; after flight mode with Cloudflare DNS no old message was left |
| Android 12, CALL key stops wisp | Does nothing now, by test |
| Android 10, MENU key opens a stuck window | Four presses in the search box: no window, typing goes on. By hand and by test |

## A fault that the first 0.3.1 build added, and its correction

A site's question could close by itself right after it opened, and the site was told no. WebView tells late that a page has started; a page that asks at once can be earlier, and wisp took its question for one of the page before (`onLoading`, `closeQuestions`). It failed the test `a_question` (then `q`) once in a full run on Android 14. With the main thread kept busy: 2 of 20 questions lost. Corrected in 2d4ce2f, with a test that failed before; then 100 loads with a busy main thread, 0 lost.

This was never released.

## Test faults corrected

- `p` (printing) on Android 12: looked only at an empty print window that Android 12 goes on listing (09e2d98).
- `m` (DNS service) on Android 15: the page was right on the screen but the screen reader did not see it. The page is asked itself now (26b34e6).
- `d` (a profile with a proxy never goes direct): "0 of 6 lookups were refused" now and then, on Android 10, 12, 13, 14 and 16. **No leak:** Android 11 and later write a line for each lookup with the number of the app, and in the failures whose log was read wisp asked only for the site of its proxy test and for the control names. On Android 10, which has no such line, two failures were recorded with every packet: none of the page's names went out. As a control, six hints in a profile without a proxy gave six lines. The cause as far as it was traced, once: WebView gives one page view no lookups for as long as it lives; the same view stayed at 0, after sleep and in a new profile it was 6 of 6. Three tries now, each with a new profile. Only some refused, or any name asked of Android, is a failure at once, as before. On Android 10 a try without hints still fails the test.
- `g` (pull to refresh) on Android 12, "it scrolled": the keyboard sometimes comes up after the test has opened a profile, and the drag began on the keyboard. The drag is measured on the page now.
- `HubTest`, "n's second page": it left a page before its title had arrived, and the history is written with the title.
- `a_question` needs a page on 127.0.0.1, so it runs before any profile has a proxy.
- `e`, `m` and the site of `HubTest` expected the helper to go with the last proxy. It stays now.

## Update from 0.3.0 by the app's own button

Release-signed 0.3.0 with only the update address changed to the laptop, where 0.3.1 waited. "Update available: 0.3.1", Android's permission for installs, Android's question, "App installed.": all came. Both profiles kept cookies and storage, the second one still went through its proxy, 0 crashes. Done twice, with the two builds before the leak was corrected (2951386b... and 1e7ffdc4...). The final build was put over the released 0.3.0 by adb on Android 15: the login stayed, 0 crashes.

## Real sites

API 36, with the builds before the leak was corrected:

- Cloudflare DNS, 15 sites: 14 load to the end, github.com showed its text but sent no "load" event in time.
- Four seconds of flight mode during the load, with Cloudflare DNS, 6 sites: all load again, the first new page after 2 to 14 s, the same site after 3 to 31 s.
- hotstar.com, release build: the question for protected playback came and stayed. A link from another app opens the choice of profiles under that question, because the page is still open; Block or back closes it.
- Rotation and dark mode during the load, 8 sites: all there, as wide as the screen both ways, same process, 0 crashes.

## Seen, not explained

Asked by script for protected playback, a page that comes back after its question was left without an answer sometimes gets no question again, and is still waiting after Block. 0.3.0 does the same. For the microphone the question comes back, and the page is told no.

# Part A: 0.3.0

App: the released 0.3.0 APK, sha256 2798ed2cef6ca564b5a800efc875e3d80969e5b6b2ff8ccd6fdcbd7d74dfc13c (81b17ca). "Debug build" is the same code, built for tests. Nothing was published and no app code was changed.

**In short:** with a WebView that can keep profiles apart, no crash of wisp's own and no lost login. **One leak around the proxy, found only while testing 0.3.1: see part B, first section.** Five other faults, none of which loses data; the first is easy to meet.

## Faults in the app

1. **The status bar cannot be read after the phone switches between light and dark while wisp is open.** The bar changes colour, the clock and battery keep theirs: dark on dark or white on white, until wisp is started again. API 36 and API 29. `uiMode` is in `configChanges` (AndroidManifest.xml:29), so the activity is not made again, and `enableEdgeToEdge()` runs only in `onCreate` (MainActivity.kt:96). Picture: `statusbar.png` (light; then dark; light again; started in dark, then light).
2. **A site's permission question stays after its page has gone.** hotstar.com asks for "protected video playback"; the question was still there over three other sites, in both 40-site runs. `askPermission` (MainActivity.kt:240) never closes its dialog and nothing overrides `onPermissionRequestCanceled`. It names the right host and answers the old request.
3. **The message "<site>: The DNS service (Cloudflare) did not answer." never goes by itself.** After four seconds of flight mode it stayed for over ten minutes, over other sites that loaded well, and also after the DNS setting was changed back to the phone's own.
4. **Android 12, CALL key (keyevent 5): wisp stops.** `SecurityException ... CLOSE_SYSTEM_DIALOGS`, thrown in Android's own `PhoneFallbackEventHandler`; no line of wisp is in the stack (`android12-call-key.txt`). Android 13 is fine. Contacts and Settings on Android 12 do not stop, but they are system apps. Only a phone or keyboard with a CALL key can do it.
5. **Android 10, MENU key (keyevent 82) while the search box has the focus:** an empty options window can take the focus and never go; wisp then gets no keys. Contacts did not do it. Only with a MENU key.

Swallowing both keys in the activity would avoid 4 and 5. Not tried.

## 1. scripts/test-android.sh in full, on every Android version

Android 8 to 15 images carry an old WebView. "Own" is that one; "133" is WebView 133.0.6943.137 taken from the API 36 image, which needs Android 10 or later.

| Android | Own WebView | With its own | With 133 |
|---|---|---|---|
| 8.0 (26) | 69 | right message, 9,000 taps, no crash | cannot be installed |
| 9 (28) | 69 | right message, 9,000 taps, no crash | cannot be installed |
| 10 (29) | 74 | right message, no crash; the taps stopped at fault 5 | 17 of 18; `i` is a test fault, see below |
| 12 (31) | 91 | right message, 6,339 taps, then fault 4 | 17 of 18, twice; `p` is a test fault, see below |
| 13 (33) | 109 | right message, 9,000 taps, no crash | 18 of 18 |
| 14 (34) | 113 | right message, 9,000 taps, no crash | 18 of 18 |
| 15 (35) | 124 | profiles work: 9,000 taps, no crash; 18 of 18 | 18 of 18 |
| 16 (36) | 133 | see 2 | |

In each full run the release APK was also started, and opened a profile.

- Android 10: `i` (light or dark) fails because Android 10 lets only root change the setting with `cmd uimode`. By hand as root, pages are told the right value. The test is now skipped there.
- Android 12: `p` (printing) did not see wisp come back, though the picture shows it, in each full run; alone it passed 3 of 3. Android 12 goes on listing its print window after that has closed, empty and on top, and the test looked only there. Corrected in 09e2d98.
- Android 14, first run: thrown away. My random taps had left flight mode on.

## 2. API 36, again and again

Six full runs. 1 to 4: 18 of 18. Run 5: 17 of 18, `h` typed before the Import window was open. With the corrected tests, run 6: 18 of 18.

- `h` alone, corrected: 6 of 6.
- `d` (a profile with a proxy never goes direct) alone: 19 of 20. **The one failure is not explained:** "timed out waiting for its lookups to be refused", with the laptop at load 28. That run did not say how many of the 6 were refused and was not recorded. After it: 14 of 14 with every DNS packet recorded, and a page with 6 hints loaded 80 times, each with exactly 6 refusals. No name of the test went out; in the 14 runs a control name was seen, so the recording worked. `refused++` in `wall.c` is not atomic and several threads run it, so a lost count is possible, but this was not shown. The test now says how many were refused.

## 3. Random taps

Release build, new emulator, status bar locked, wisp's own site blocked. Seeds 101 to 103 (mostly without network) and 201 to 203 (with network, rotation, ten starting places), 20,000 each: 0 crashes, 0 "not responding", the process never changed.

## 4. 200 profiles

Release build, 4 GB emulator.

- All 200 made through the app. About 80 are awake at most, then the one used longest ago is put to sleep.
- wisp's own memory: 172 MB at 20 awake, 263 at 40, 348 at 60, 475 at 80, then 416 to 488 over more than 250 wakes.
- `kill -9` with 75 awake: started in 1.4 s, 75 of 75 back in 33 s, no login lost.
- On disk 200 cookie files with 200 different logins. 30 of 30 woken after another restart had their own.

## 5. Updates

Release-signed 0.1.5, 0.1.13 and 0.2.0 to 0.3.0, two profiles each, one with a proxy, more than 30 s after signing in: cookies, storage, proxy and proxy password kept, 3 of 3.

## 6. Real sites, debug build

- **40 sites, blocking on and off, not signed in:** no page breaks because of the big list, by text, pictures, links, height, script errors, and by eye for 12. eBay, Stack Overflow, Quora and Medium show the same bot check with both. With blocking, zomato, makemytrip and microsoft report a script error each; their pages are complete.
- **Cloudflare DNS, 15 sites:** all load. 59 names still went to the phone's DNS, from hints in the pages (`github.githubassets.com`, `en.wikipedia.org`, `securepubads.g.doubleclick.net`). This is the limit that the README and the DNS window name.
- **Rotation and dark mode during the load, 8 sites:** all there, as wide as the screen both ways, same process.
- **Four seconds of flight mode during the load, 6 sites:** all load again. The first new page took 13 to 33 s with Cloudflare DNS and 13 to 52 s with the phone's own, so the DNS service is not the reason. This was on a busy laptop and not compared with another browser.

## Not checked

A real phone and arm64; WebView newer than 133; Android 11 and 12L; playing video, buying, signing in to real sites; Android 8 and 9 with a WebView that works, as none was at hand.
