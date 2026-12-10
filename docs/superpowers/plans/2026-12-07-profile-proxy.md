# Proxy per profile, chosen when the profile is created

> **For agentic workers:** six tasks run in parallel, one agent each, each in its own git worktree
> and editing only the files it owns. Global rules of the earlier plans still apply: Linux
> behaviour unchanged, `~/.cargo/bin/cargo` for Rust, build + test + clippy clean before committing,
> commit on your branch and do not push, end commits with
> `Co-Authored-By: Claude Sonnet 5.5 <noreply@anthropic.com>`. Never claim something works on a
> platform you could not run; say exactly what was and was not checked.

**Goal:** the user sets an HTTP or SOCKS5 proxy (with an optional login) while creating a profile,
can test it, and can change it later. Every profile's traffic then goes through its own proxy.

**Where it goes (from the user's screenshot):** the Mac app's welcome screen has a blue
"Create a profile" button under the find box. That button opens the new-profile dialog.

## UX (desktop `src/ui.html`; phones follow the same fields in their own UI)

New-profile dialog, opened by the "Create a profile" button, by a small "Options" button on the
"Create “name”" row, and (to edit) by a "Network" action on a profile row.
- **Name** (required, same rules as today).
- **Proxy:** a three-way switch: None (default), HTTP, SOCKS5.
- When HTTP or SOCKS5: **Host**, **Port**, **Username** (optional), **Password** (optional, hidden), a
  **Test** button showing "Connected in 142 ms" or the reason it failed, and one line saying where
  traffic goes.
- **Create profile** (Enter confirms). Typing a name and pressing Enter in the find box still
  creates a no-proxy profile instantly, as today.
- A row for a profile with a proxy shows a small "proxy" mark with host:port as its tooltip.
- Editing a profile's network puts it to sleep and wakes it again with the new proxy.

## Contract (desktop; fields separated by a tab, which the sidebar strips from every field)

Sidebar to Rust (`window.ipc.postMessage`):
- `newprofile:<name>\t<kind>\t<host>\t<port>\t<user>\t<pass>`: create the profile with that network,
  then open it. kind is `none`, `http` or `socks5`.
- `netget:<name>`: Rust answers by calling `netconfig(name, kind, host, port, user, hasPass)`.
- `netset:<name>\t<kind>\t<host>\t<port>\t<user>\t<pass>`: change an existing profile's network. A
  pass of the single character U+0001 means "keep the stored password".
- `nettest:<id>\t<kind>\t<host>\t<port>\t<user>\t<pass>`: Rust tests on a background thread, then
  calls `netresult(id, ok, message)` with `ok` true or false.

Rust to sidebar: the existing `render(all, live, active, address, max, extra)`, whose `extra` gains
`proxied: { "<name>": "socks5 host:1080" }` (only profiles that have a proxy), plus `netconfig` and
`netresult` above. Errors still use `fail(text)`.

On disk (no new crates): `<profile>/network` holds `kind=`, `host=`, `port=`, `user=` lines. The
password is never in that file: macOS Keychain (service `wisp`, account = the profile's store id,
so a rename keeps it); other desktops keep it in `<profile>/network.secret`, mode 0600.

Rust API (skeleton in `src/network.rs`): `Proxy { kind, host, port, user, pass }`, `Kind`,
`load(dir)`, `save(dir, &proxy)`, `forget(dir)`, `test(&proxy)`, `parse(fields)`. `main.rs` already
calls `network::load` in `load()` and `mac::proxy::apply(id, &proxy)` on macOS.

## What each platform can do (researched 2026-12-07, with sources)

| Platform | Per-profile proxy | Login |
|---|---|---|
| Mac | Yes: `WKWebsiteDataStore.proxyConfigurations` (macOS 14), HTTP CONNECT or SOCKS5 | Yes, `nw_proxy_config_set_username_and_password` |
| iPhone | Yes, same API (iOS 17) | Yes |
| Windows | Yes, but only per WebView2 environment: wisp shares one, so a proxied profile gets its own environment folder with `--proxy-server` | HTTP: yes (`BasicAuthenticationRequested`); SOCKS5: no |
| Android | Yes, through a loopback forwarder inside the app (app-wide `ProxyController` points at it; it routes by profile). Untested | HTTP and SOCKS5 |
| Linux | Yes via WebKitGTK network proxy settings | No (wry has no credentials field) |

Mac and iPhone caveats: HTTP CONNECT carries TCP only; set the proxy on a fresh store before the
first load; WebKit's proxy login relies on a 407 retry, so SOCKS5 is the dependable choice.

## Tasks

| # | Task | Owns | Where it lands |
|---|---|---|---|
| 1 | Desktop core | `src/network.rs`, `main.rs` (`on_ui` commands, `load`, delete and rename handling, Linux proxy), `Cargo.toml` if truly needed | master |
| 2 | Dialog | `src/ui.html` | master |
| 3 | Mac proxy | `src/mac/proxy.rs`, the proxy check in `src/selftest.rs` | master |
| 4 | Windows | `src/win.rs` and the `#[cfg(windows)]` parts of `main.rs` `load()` | branch `proxy/windows` (could not be compiled here) |
| 5 | iPhone | `ios/Wisp/*.swift` | branch `proxy/ios` (type-checked with swiftc) |
| 6 | Android | `android/app/src/main/java/app/wisp/*` | branch `proxy/android` (could not be compiled here) |

Tasks 4 to 6 stay off master until someone has built them on the real platform.
