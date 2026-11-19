# wisp on macOS Implementation Plan

> **For agentic workers:** tasks 1 to 7 run in parallel, one agent per task, each in its own git
> worktree. Each agent edits only the files its task owns. Spec:
> `docs/superpowers/specs/2026-11-19-macos-support-design.md`.

**Goal:** every Linux feature of wisp works on macOS, it looks like a Mac app (option B, "Mac
glass"), and it can be stress-tested on a Mac.

**Architecture:** a skeleton commit fixes the interfaces: `src/mac/{adblock,mem,menu,window}.rs`
hold stubs with final signatures, `src/rules.rs` holds the shared rule list, and `main.rs` already
calls everything. Each task replaces one stub (or one other file) with the real thing.

**Tech stack:** Rust 2024, tao 0.37.2, wry 0.57.2, objc2 0.6 / objc2-foundation, objc2-app-kit,
objc2-web-kit 0.3.2, block2 0.6, libc 0.2.

## Global constraints

- macOS 14 or newer (per-profile data stores). Apple Silicon test machine, macOS 27, Rust 1.100.0.
- No new crates. macOS dependencies are declared in `Cargo.toml` under
  `[target.'cfg(target_os = "macos")'.dependencies]`, `default-features = false`. Adding a feature
  flag to those lines is allowed; say so in the report.
- Linux and Windows behaviour must not change. Do not edit Linux-gated code.
- Keep the stub signatures in `src/mac/*.rs` exactly.
- Cargo is at `~/.cargo/bin/cargo`. Before committing: `cargo build --release`,
  `cargo test --release`, `cargo clippy --release --all-targets` with no new warnings in your files.
- Windows cannot be opened from the sandboxed shell. Never claim a window was seen; say what
  still needs an on-screen check.
- Commit on your worktree branch, do not push. End commit messages with
  `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Code style: match `main.rs` (short doc comments that say why, `ponytail:` notes for known
  limits, no dead code).

## Shared contract between tasks 3 and 4

- On macOS the sidebar HTML opens with `<html lang="en" data-os="mac">` (main.rs rewrites the
  tag; keep `<html lang="en">` exactly as the opening tag in `ui.html`).
- With `data-os="mac"`, the sidebar reserves a 38 px strip at its top for the traffic lights. The
  strip is an element `#drag`; a primary-button mousedown on it posts `drag`, and Rust calls
  `window.drag_window()`.
- Traffic lights sit inside that strip, about 14 px from the left edge, vertically centred.
- The page view starts at the top of the window (`TITLEBAR = 0`); webviews under a transparent
  title bar receive clicks.

## Tasks

### Task 1: ad and tracker blocking (`src/mac/adblock.rs`)

- `init(store_dir)`: `WKContentRuleListStore::storeWithURL(file URL of store_dir)`, then
  `compileContentRuleListForIdentifier_encodedContentRuleList_completionHandler("wisp-hosts",
  crate::rules::rules_json(), block)`. Keep the compiled `Retained<WKContentRuleList>` in a
  thread-local. On error print `ad blocking is off: the rule list did not compile` plus the error.
- `apply(view)`: `WebViewExtMacOS::manager(view).addContentRuleList(&list)` when ready.
- Same limit as Linux: a profile opened before compilation finishes is unfiltered until reloaded.
- Optional: an `#[ignore]` test that compiles the list, run with `--test-threads=1`.

### Task 2: RAM and CPU numbers (`src/mac/mem.rs`)

- Processes: wisp, plus processes whose responsible pid
  (`responsibility_get_pid_responsible_for_pid`) is wisp's pid, plus processes named
  `com.apple.WebKit.*` whose responsible pid equals wisp's own responsible pid and that started
  after wisp. Put this choice in a pure function with unit tests on synthetic data.
- Memory: `ri_phys_footprint` from `proc_pid_rusage(RUSAGE_INFO_V2)`, in KiB. `METRIC` names it.
- CPU: `ri_user_time + ri_system_time` converted with `mach_timebase_info` to hundredths of a second.
- Free RAM: `host_statistics64(HOST_VM_INFO64)`, (free + inactive + purgeable + speculative) pages
  times page size, in KiB.
- Tests: own process footprint is above 0, `available_kb() > 0`, CPU ticks grow after a busy loop.

### Task 3: window chrome (`src/mac/window.rs`)

- `configure`: transparent title bar, full-size content view, hidden title, traffic-light inset
  per the shared contract.
- `after_build`: window background color that matches the sidebar in light and dark, so resizing
  does not flash white or black.
- `TITLEBAR` stays 0 unless there is a concrete reason; explain any change.

### Task 4: Mac glass look (`src/ui.html`)

- Presentation only. Keep every element id, every `post(...)` message and the script's logic.
- Light by default, dark via `prefers-color-scheme`. System font stack, system blue accent
  (`#0a7cff` light, `#0a84ff` dark), raised fields, 7 px row radius, filled accent dot for awake,
  hollow grey dot for asleep. Remove the amber and graphite palette.
- Add `#drag` per the shared contract (hidden unless `data-os="mac"`).
- Keep focus rings, reduced-motion handling and text contrast at least 4.5:1.

### Task 5: menu bar (`src/mac/menu.rs`)

- App (About wisp, Hide wisp, Hide Others, Show All, Quit wisp), Edit (Undo, Redo, Cut, Copy,
  Paste, Select All via standard responder-chain selectors), View (Enter Full Screen), Window
  (Minimize, Zoom, Close Window).
- Quit and Close go through the window's close path (`performClose:`), so `CloseRequested` runs
  and every profile's last page is saved.
- Check whether tao installs its own menu at launch and would replace this one. If so, move the
  `mac::menu::install()` call within `main()` (the only main.rs edit allowed) and say why.

### Task 6: app bundle and README (`scripts/bundle-macos.sh`, `README.md`)

- Script: release build, `target/release/wisp.app/Contents/{MacOS/wisp, Info.plist}`, bundle id
  `dev.wisp.browser`, `LSMinimumSystemVersion` 14.0, `NSHighResolutionCapable` true, ad-hoc
  `codesign --force --sign -`. Prints the path. Verify with `codesign --verify` and `plutil -lint`.
- README: macOS section (data folder `~/Library/Application Support/wisp/profiles`, the bundle
  script, shortcuts, the window-test command, what is still Linux-only).

### Task 7: window test on macOS (`src/main.rs`, inside `mod tests` only)

- Make `real_window_pool_restore_isolation_and_ad_block` build and run on Linux and macOS. Keep
  every assertion. Only the event-loop construction and the wait pump differ per OS.
- macOS: event loop on the main thread (run with `cargo test --release -- --ignored
  --test-threads=1`); pump with `CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.005, true)` through a
  small `extern "C"` block linked to CoreFoundation.
- If libtest cannot host it on macOS, report what failed instead of adding a `--selftest` flag;
  that fallback is decided after merging.

## After the parallel round (orchestrator)

1. Merge the seven branches into `master`, resolve `Cargo.toml` feature conflicts, build, test.
2. Run the window test and the app from the Terminal panel; get screenshots for the look.
3. Stress tests from the spec, again in parallel where they do not share files.
4. Push after each verified step.
