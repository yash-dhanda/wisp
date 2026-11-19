# wisp on macOS: port, new look, stress tests

Date: 2026-11-19. Status: design approved in conversation, spec awaiting review.

## Goal

Make wisp a first-class Mac app: every feature that works on Linux works on macOS, it looks and
behaves like a Mac app, and it can be stress-tested on this machine. It must keep working on
Linux and Windows.

## Where things stand

Verified on an Apple Silicon Mac, macOS 27, Rust 1.100.0:

- `cargo build --release` is clean; `cargo test --release` passes its 2 unit tests.
- macOS-aware code already exists: per-profile WebKit data stores (`store_id`, needs macOS 14+),
  data-store removal on delete, and a web-process-terminated handler that sends `Msg::Died`.
- Linux-only today: ad and tracker blocking (`mod adblock`), the RAM and CPU bench (`mod mem`),
  the end-to-end window test, and the unit test for `rules_json`.
- Missing on macOS: an Edit menu (so Cmd+C, V, A, X are likely dead in pages), Cmd+Q and Cmd+W
  handling that saves each profile's last page, swipe navigation, an idiomatic data folder
  (profiles currently land in `~/.local/share/wisp`), and a double-clickable `.app`.
- `objc2`, `objc2-foundation`, `objc2-web-kit`, `objc2-app-kit`, `block2` and `libc` are already
  in `Cargo.lock` through `wry`/`tao`. `objc2-web-kit` 0.3.2 contains `WKContentRuleListStore`.
  wry exposes `WebViewExtMacOS::manager()` (the `WKUserContentController`).
  `responsibility_get_pid_responsible_for_pid` resolves on this Mac.

## Approach

New macOS code goes in new files under `src/mac/` and in `src/ui.html`. Existing Linux code stays
byte-for-byte, except that the pure function `rules_json` (plus `HOSTS` and `TEST_HOST`) moves to a
shared `src/rules.rs`; the Linux module re-exports it so the Linux unit test keeps compiling.
Reason: Linux cannot be run on this Mac, so Linux code is touched as little as possible. No new
crates are downloaded; the macOS dependencies are declared directly with feature flags.

Rejected: the `sysinfo` crate for the bench (changes Linux numbers, and cannot find WebKit's
processes on macOS, which are not children of the app); a trait-based platform abstraction (more
code than the four differences justify).

## Phases

Each phase ends with a commit pushed to `origin/master` of `yash-dhanda/wisp`.

### 1. End-to-end window test on macOS

- The test body in `main.rs` is shared. Platform differences shrink to two helpers: how the event
  loop is built and how it is pumped while waiting.
- macOS needs the event loop on the main thread. Run with
  `cargo test --release -- --ignored --test-threads=1`, which runs tests on the main thread. The
  macOS pump is `CFRunLoopRunInMode` with a 5 ms slice, the analogue of the GTK
  `main_iteration_do` loop.
- The test opens a real window for a few seconds, so it runs from the Terminal panel (the
  sandboxed shell has no window server).
- Fallback if macOS will not run the loop inside a test: a `wisp --selftest` flag runs the same
  checks from `main()`.
- Assertions are unchanged: live pool cap, last-page restore, per-profile cookie isolation and
  persistence, rename, delete. The ad-block assertion is enabled for macOS in phase 2.

### 2. Ad and tracker blocking

- `src/rules.rs`: shared `rules_json()`. Its unit test now runs on every OS.
- `src/mac/adblock.rs`:
  - `init(store_dir)`: create `WKContentRuleListStore::storeWithURL(<root>/.filters)`, compile
    the JSON as list `wisp-hosts`, keep the compiled `WKContentRuleList` in a thread-local.
  - `apply(view)`: `view.manager().addContentRuleList(&list)` when the list is ready.
  - On a compile error print `ad blocking is off: the rule list did not compile`, as Linux does.
- Same caveat as Linux: a profile opened before compilation finishes runs unfiltered until its
  next load.
- Cargo: macOS-only direct dependencies `objc2`, `objc2-foundation`, `objc2-web-kit` (features
  `WKContentRuleList`, `WKContentRuleListStore`, `WKUserContentController`, `NSString`, `NSURL`,
  `NSError`, `block2`) and `block2`, at the versions already locked.
- Window test asserts the blocked host is never requested.

### 3. Mac glass look

Chosen from four mockups (option B).

- `src/ui.html` only changes presentation; element ids, the IPC messages and the script logic
  stay as they are.
- Light by default, dark through `prefers-color-scheme`. System font stack, system blue accent,
  7 px row radius, soft raised fields. Awake profile: filled accent dot. Asleep: hollow grey dot.
  The current amber and graphite palette is removed.
- The new styling applies on all platforms, because the sidebar is shared. If that is unwanted
  elsewhere, gate the palette on a `data-os` attribute; decide when reviewing the first build.
- macOS window: transparent title bar, full-size content view, hidden title, so the traffic
  lights sit inside the sidebar. An initialization script sets `data-os="mac"`, which adds a
  top inset to the sidebar. The inset strip posts a `drag` message and Rust calls
  `drag_window()`.
- Translucent sidebar (native blur via `NSVisualEffectView` behind a transparent webview) is
  optional and last. Ship the solid version first; add blur only if it works with the
  multi-webview layout.
- Verification is by screenshots from the user, since the window cannot be viewed from the
  sandbox. Expect a round or two of adjustments.

### 4. Mac app basics

- Menu bar built with `objc2-app-kit`: App (About, Hide, Hide Others, Show All, Quit), Edit (Undo,
  Redo, Cut, Copy, Paste, Select All, using the standard responder-chain selectors), View
  (Enter Full Screen), Window (Minimize, Zoom, Close). Quit and Close end through the existing
  `CloseRequested` path so `close_all` saves each profile's last page.
- `with_back_forward_navigation_gestures(true)` on macOS for trackpad swipe.
- `data_root()` on macOS: `~/Library/Application Support/wisp/profiles`. No migration, since no
  macOS profile data exists yet. The empty `~/.local/share/wisp` created by earlier runs stays
  untouched.
- `scripts/bundle-macos.sh`: release build, then `wisp.app` with `Info.plist` (bundle id
  `dev.wisp.browser`, `LSMinimumSystemVersion` 14.0), ad-hoc `codesign --sign -`. No icon yet.
- README gets a macOS section: data folder, bundle script, test command, limits.

### 5. RAM and CPU bench on macOS

- `src/mac/mem.rs` provides the same four functions as the Linux `mem` module.
- Which processes: wisp itself plus every process whose
  `responsibility_get_pid_responsible_for_pid` is wisp's pid, found by scanning
  `proc_listallpids`. This must be confirmed on a real run first. If WebKit's processes do not
  report wisp as responsible, fall back to diffing the process list before and after the run.
- Memory metric: `ri_phys_footprint` from `proc_pid_rusage(RUSAGE_INFO_V2)`, the figure Activity
  Monitor shows. It is not PSS, so the report prints the metric name and the numbers are not
  compared across operating systems.
- CPU: user plus system time, converted from mach time units with `mach_timebase_info` into
  hundredths of a second, so `Bench::report` stays unchanged.
- Free RAM: `host_statistics64(HOST_VM_INFO64)`: (free + inactive + purgeable + speculative)
  pages times page size. The existing 5 GB floor logic is unchanged.
- Report text "RAM and CPU measurement is Linux-only for now" becomes "not available on this OS
  yet" (only Windows remains).
- WebKit has no public mute switch, so bench pages on macOS are muted by an injected script that
  mutes media elements; some pages may still make sound.

## Stress and soak testing

Run on macOS after phase 5; items marked (auto) are `#[ignore]` tests, the rest are scripts in
`scripts/stress-macos.sh` that log to a file.

1. Pool churn (auto): limit 2 to 3, then 200 rounds of open, sleep, rename and delete across a
   rotating set of profiles. Live count never exceeds the limit; after `close_all` the process
   count returns to baseline; the folders on disk match `names()`.
2. RAM ceiling: `--bench <url> <count>` at 5, 10, 20 and 50 profiles on a heavy page; record per
   profile footprint and the point where the 5 GB free-RAM floor stops the run.
3. Crash recovery: `kill -9` each web process of a running wisp; each affected profile must go to
   sleep with the "stopped" message in the sidebar, and wake normally when clicked.
4. Scale (auto): 20,000 profile folders; time `names()` and sidebar render, checking the README's
   20,000 claim.
5. IPC fuzz (auto): thousands of random and hostile strings into `on_ui` (`..`, `/`, unicode,
   10,000 characters, malformed `ren::`, `del:` of missing names). No panic, no path outside the
   profile root. Uses a seeded loop, no new crate.
6. Soak: 10 profiles loaded for 60 minutes on a media-heavy page; sample footprint each minute;
   flag growth beyond 25 percent after the first 10 minutes.
7. Layout hammer (auto): 500 rapid window resizes with 10 profiles loaded; no panic, bounds match
   the final size.
8. Large block list: compile 50,000 hosts (WebKit's rule limit is 150,000); record compile time and
   page-load overhead on a known page.

## Risks

- Linux cannot be run here. After pulling, run `cargo test` on a Linux machine.
- The window test may not run in `libtest` on macOS; fallback is `--selftest` (phase 1).
- Process attribution for the bench is unproven until tried (phase 5); fallback is defined.
- The translucent sidebar may not work with the multi-webview layout; the solid look ships first.
- The menu and shortcut behaviour, and the whole look, can only be judged on screen by the user.

## Out of scope

Windows work, EasyList-scale ad blocking, user-agent spoofing, an app icon, notarization,
tabs, and any change to Linux behaviour.
