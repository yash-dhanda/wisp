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

Opens 20 throwaway profiles on that address, prints RAM per profile and per engine process,
then deletes them. Linux only for now.

## Windows build

Push to GitHub: the `build` workflow uploads `wisp.exe` as an artifact.
