# wisp on phones: Android and iPhone apps

Date: 2026-12-03. Status: approved in chat, before the build plan.

## Goal

wisp's idea on phones: many profiles, each a browser of its own (own logins, cookies, storage),
switched in a tap, with as many running in parallel as the phone's RAM allows. The phone apps
become the main product; the desktop Rust app stays as it is.

Success means:

- Profiles never share logins.
- As many profiles stay awake as free RAM allows, with no fixed cap by default.
- When the system kills a page's engine, the app does not crash: the profile goes back to sleep
  and reloads on the next tap.
- Switching to any of dozens of profiles takes one or two taps, or a search.

Out of scope, as on desktop: per-profile proxies, fingerprint changes, scripted actions across
profiles. Also not in this round: sync between devices, extensions, tabs inside a profile
(a profile is one page, as on desktop).

## Platforms and stack

| | Android | iPhone |
|---|---|---|
| Language, UI | Kotlin, Jetpack Compose | Swift, SwiftUI (UIKit where SwiftUI lacks it) |
| Web engine | Android System WebView via `androidx.webkit` | `WKWebView` |
| Minimum | Android 8 (API 26), with a WebView that supports `WebViewFeature.MULTI_PROFILE` | iOS 17 |
| Project | Gradle, in `android/` | XcodeGen `project.yml`, in `ios/` |
| Built on | this laptop (needs a JDK 17) | the user's MacBook (Xcode, free Apple ID) |
| Installed by | APK from a GitHub release | iloader / SideStore sideload, re-signed every 7 days |

The desktop app's Rust code is not reused: phones force their own web engine and UI toolkits.
Shared as data only: `src/blocked_hosts.txt` (ad and tracker hosts) and the lite-mode rule
(block images, media, fonts and other sites' scripts).

## Units (same on both platforms)

Each unit is one file or a small group, with one job.

1. **ProfileStore**: the profiles on disk. One folder per profile under the app's files folder,
   named by the profile. Holds `last_url`, `pinned` and `lite` marker files, `snapshot.jpg`, and
   on iPhone `store_id` (16 random bytes, the data store's UUID, kept across renames). Names
   follow the desktop rule `[A-Za-z0-9_-]{1,64}`, which is also the path guard. Create, list,
   rename, delete. Delete also deletes the engine's data for that profile (Android
   `ProfileStore.deleteProfile`, iPhone `WKWebsiteDataStore.remove(forIdentifier:)`).
2. **Engine**: makes one isolated web view for a profile and wires its callbacks: page load
   start/finish, title and URL changes, new-window requests (load in the same page, as on
   desktop), downloads, file upload, camera/microphone permission requests, full-screen video,
   engine death. Android: `WebViewCompat.setProfile(view, name)` before the first load; refuse
   to open a second profile if `MULTI_PROFILE` is unsupported and tell the user to update
   Android System WebView. iPhone: `WKWebsiteDataStore(forIdentifier:)`.
3. **Pool**: which profiles are awake. Pure logic, unit-tested without a web view, modelled on the
   desktop `pool.rs`: awake set with last-used ticks, pins, `to_sleep(free RAM, floor)`,
   least recently used unpinned first, never the one on screen. No cap by default (a cap
   setting exists, empty = none). Free-RAM floor default: the system's low-memory threshold
   plus 400 MB on Android, adjustable; on iPhone the system's memory warnings drive it.
4. **Keeper**: keeps awake pages running while not on screen. Android: a foreground service with a
   persistent notification ("wisp: N profiles running", tap opens the app, action "Sleep all"),
   type `specialUse`; web views live in an app-wide holder with a `MutableContextWrapper` so
   they survive the activity being destroyed; renderer priority stays important when not
   visible. Offers the battery-optimization exemption once. iPhone: `UIBackgroundModes: audio`
   with an `AVAudioSession` playback category, so pages playing sound keep the app running;
   everything else pauses with the app, as iOS requires.
5. **Guard**: crash safety. Android `onRenderProcessGone` returns `true`, drops the affected web
   views and marks those profiles asleep (the shared renderer can take every awake profile down
   at once; each one wakes again on tap). iPhone `webViewWebContentProcessDidTerminate` does the
   same for one profile. Memory pressure (Android `onTrimMemory`, iPhone memory warnings) asks
   the Pool to sleep profiles. A failed web view creation shows a message, never crashes.
6. **Filters**: ad blocking (on) and lite mode (per profile). Android: `shouldInterceptRequest`
   with the host match and the lite rule, ported from desktop `rules.rs` with the same tests.
   iPhone: `WKContentRuleList` compiled from the same JSON the macOS build uses.
7. **UI**: two screens.
   - Browser: the page fills the screen; bottom bar with back, an address pill (shows the host,
     tap to type a URL or search), the switcher button with the awake count, and a menu (pin,
     lite mode, find in page, reload, sleep this profile). Android system back goes back in the
     page, then to the switcher.
   - Switcher: header with awake count and free RAM; search field that finds by name or site and
     creates a profile when the name is new; two-column grid of cards (page snapshot, colour
     and initials avatar as on desktop, name, site, awake dot), Awake section first, then Asleep;
     tap to open, swipe away to sleep, long-press for rename, pin, lite, delete (with confirm).
   - Follows the system light/dark setting. Avatar colours and initials use the desktop rule so
     a profile looks the same everywhere.

## Data flow

Tap a card: Pool wakes the profile if asleep (Engine makes its web view, loads `last_url`), then
shows it; Pool then sleeps others if free RAM is under the floor. Leaving a profile: snapshot
saved, page keeps running. Sleep: `last_url` and snapshot saved, web view destroyed, engine data
kept. Engine death or memory pressure: same as sleep, plus a short message.

## Testing

- JVM unit tests (Android) and XCTest unit tests (iPhone) for ProfileStore names, Pool decisions
  and the filter rules, mirroring the desktop tests.
- Android instrumented tests on an emulator or a USB phone: two profiles do not share a cookie
  set by a local test page; ad host request is blocked; killing the renderer
  (`WebViewRenderProcess.terminate()`) leaves the app running with those profiles asleep; a
  profile woken again restores its address.
- iPhone: built and run by the user on the MacBook first; the same checks as a UI test target.
  Nothing iPhone-side can be compiled on this laptop, so the first Mac build is expected to need
  a fix round.

## Order

1. Android app, end to end, with its tests, APK on a GitHub release.
2. iPhone app, then a fix round from the user's first Mac build.
