# Android 0.3.0 on the emulator

Emulator only: API 36, x86_64, WebView 133.0.6943.137. No real phone. By the laptop session, 2026-12-24.

## 1. scripts/test-android.sh, at 8234f19
Unit tests pass, the release APK runs, 15 of 18 device tests pass. The three failures were faults in new tests, not in the app. Corrected in 4749185 on feat/android-0.3; those three then passed. A full run on the corrected branch is still to come.

- `o`: "no bookmark" never came, because test `a` leaves its bookmark behind. Bookmarks are now cleared after each test.
- `m`: `state.message` stayed null for `http://nobody.wisp-app-test.invalid/`. Without https the helper's 502 answer is the page itself ("wisp: Could not look up the site."), so WebView reports no error. The test now asks over https, where the message is as expected, and checks the page text for http.
- `p`: Android's own "Set wisp as your default browser app?" ignores Back. The test now taps Cancel.

`Wall.findLookups` finds its place here: no profile with a proxy said "(lookups, code N)", and `d`, `e` and `k` pass.

## Still to come
2. Name lookups with a packet capture. 3. The WebRTC attack page. 4. Update from 0.2.0, and the kill test.
