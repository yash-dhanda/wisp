# wisp

Small multi-profile browser. Rust shell, system web engine (WebKitGTK on Linux, WebView2 on Windows).

- Each profile has its own folder, so cookies, logins and storage never mix.
- Only `limit` profiles stay in RAM. Past that, the least recently used one is
  unloaded and reopens on the same page when clicked.
- Ad and tracker hosts in `src/blocked_hosts.txt` are blocked (Linux only for now). Autoplay is off.

## Run

    cargo run --release

Linux needs `webkit2gtk-4.1`. Windows 10/11 already ships WebView2.
Profiles live in `~/.local/share/wisp/profiles` (Linux) or `%LOCALAPPDATA%\wisp\profiles` (Windows).

The sidebar is the whole browser chrome: page controls, address, how many profiles are awake
against the limit, and one box that finds a profile or creates it (type a name, press Enter).

## Check

    cargo test -- --include-ignored

Two quick logic checks plus one that opens a real window against a local test site and proves
the live pool, address restore, per-profile cookies, ad blocking, rename and delete. Needs a display.

## Measure RAM

    cargo run --release -- --bench https://example.com 20

Opens up to 20 throwaway profiles on that address, lets them run, then prints RAM per profile
and per engine process, CPU in use, video state and disk per profile, and deletes them.
Give a big count (say 500) to find the ceiling: it stops opening profiles once free RAM drops
under 5 GB. In a bench run pages are muted and media may autoplay, so it measures the worst case.
Linux only for now.

## NVIDIA on Linux

NVIDIA's driver crashes WebKit's GL video path, which kills a page as soon as a visible video
starts. wisp sets `WEBKIT_GST_DISABLE_GL_SINK=1` by itself when that driver is loaded.
If a page's engine process still dies, the profile is put back to sleep and the sidebar says so.

## Work on another machine

    git clone git@github.com:yash-dhanda/wisp.git
    cd wisp && cargo run --release

Needs Rust (https://rustup.rs). Linux also needs `webkit2gtk-4.1`; macOS and Windows need nothing else.
Profiles stay on the machine that made them: they hold logins, so they are not in the repo.

macOS: needs macOS 14 or newer (older systems cannot give each profile its own data).
No ad blocking and no RAM numbers there yet.

## Windows build

Push to GitHub: the `build` workflow uploads `wisp.exe` as an artifact.
