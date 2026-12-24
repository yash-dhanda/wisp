# Android 0.3.0 on the emulator: everything passes

Emulator only: API 36, x86_64, WebView 133.0.6943.137. No real phone, no arm64. By the laptop session, 2026-12-24 and 25. App code of 8234f19, tests of 4749185, APK sha256 2798ed2cef6ca564b5a800efc875e3d80969e5b6b2ff8ccd6fdcbd7d74dfc13c.

## 1. scripts/test-android.sh, in full on 4749185
All passed: unit tests, 18 of 18 device tests with 0 ignored (`m` ran, with internet), the release APK runs and opens a profile.

The first run, on 8234f19, had 15 of 18. The three failures were faults in new tests, corrected in 4749185: `o` met the bookmark that `a` leaves behind; `m` asked over http, where the helper's 502 answer is the page itself and WebView reports no error, so it now asks over https and checks the page text for http; `p` used Back on Android's default browser question, which ignores it, so it now taps Cancel.

## 2. Name lookups
tcpdump inside the emulator, on every interface, Private DNS off so that names can be read. The page asks with `<link rel=dns-prefetch>`, the Link header, preconnect, a link, pictures, a WebSocket, fetch, a beacon, and WebRTC with STUN and TURN host names.

| Case | Names of the page looked up by the phone |
|---|---|
| 0.3.0, profile with a proxy, 3 loads | none |
| 0.3.0, the same after 3 cold starts, Private DNS at its default | none (port 853: only failed connection attempts, no data) |
| 0.3.0, proxy profile made while a page without a proxy was awake | none |
| 0.3.0, profile without a proxy, which has WebRTC, beside it, 2 loads | only what its own real requests need, by wisp's helper; no hint, STUN or TURN name |
| Control: 0.3.0, no proxy anywhere | all of them |
| Control: 0.2.0, profile with a proxy | 5: the three tags, the https tag, the header |

In the captures with a proxy a lookup made by hand, or wisp's own update check, was seen, so the capture worked.

## 3. WebRTC attack page
- Profile with a proxy: 0 leaks, no UDP packet, no direct TCP connection.
- Profile without a proxy beside it: 28 ways reach WebRTC, still 0 UDP packets and 0 TCP connections. The wall holds without the page scripts.
- Control, no proxy anywhere: UDP and TCP arrive.

## 4. Updates and logins
- 0.2.0 to 0.3.0, two profiles, one with a proxy: cookies, storage and proxy stay, 2 of 2. An earlier try updated 26 s after a sign-in and lost that one cookie: 0.2.0 had not written it down yet. The release note says so.
- 0.3.0 to a pretend 0.3.1, both release-signed, with only the update address changed to the laptop: offer, Update, Android's permission for the source, Update again, download, installer, "App installed". Both profiles kept cookie, storage and proxy, and the offer was gone.
- `kill -9` after a new login:

| | 1 s | 2 s | 3 s | Home, then 1 s |
|---|---|---|---|---|
| 0.3.0 | 5 of 5 kept | 5 of 5 | 5 of 5 | 5 of 5 |
| 0.2.0 | | | 0 of 5 | |

## Not checked
A real phone, arm64, another WebView version, and a download that ends while wisp is in the background.
