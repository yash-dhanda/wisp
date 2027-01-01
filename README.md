# wisp

Small multi-profile browser. Rust shell, system web engine (WebKitGTK on Linux, WebKit on macOS,
WebView2 on Windows).

- Each profile has its own folder, so cookies, logins and storage never mix.
- Only `limit` profiles stay in RAM. Past that, the least recently used one is
  unloaded and reopens on the same page when clicked.
- Ad and tracker hosts in `src/blocked_hosts.txt` are blocked, with their subdomains. Autoplay is off. Android,
  Windows and macOS add a list of about 92,000 hosts (on macOS most of them only where a page asks another site), made by `scripts/update-adlist.sh` from [StevenBlack/hosts](https://github.com/StevenBlack/hosts) (MIT).
- A pinned profile is never put to sleep automatically. Lite mode, per profile, blocks images,
  video, fonts and other sites' scripts to save RAM.

## Download (Windows)

The latest Windows build is on the [Releases page](https://github.com/yash-dhanda/wisp/releases):
download `wisp-windows-x64.zip`, extract it and run `wisp.exe`. The exe is not signed, so SmartScreen may ask first: More info, then Run anyway.

## Run

    cargo run --release

Linux needs `webkit2gtk-4.1`. macOS 14 or newer and Windows 10/11 already ship their web engine.
Profiles live in `~/.local/share/wisp/profiles` (Linux), `~/Library/Application Support/wisp/profiles`
(macOS) or `%LOCALAPPDATA%\wisp\profiles` (Windows).

The sidebar is the whole browser chrome: page controls, address, one box that finds a profile
(by name or by the site it is on) or creates it (type a name, press Enter), the profiles with an
avatar each and the site each awake one is on, and at the bottom how many are awake and the RAM
they use. With no profile on screen, the sidebar takes the whole window as a profile picker.
The look follows Windows 11 (also on Linux); macOS gets its own.

Switching profiles from the keyboard: Ctrl+K (Cmd+K on macOS) from the sidebar or from any page
jumps to that box with the previous profile already picked, so Ctrl+K then Enter flips between
two profiles; type a few letters or use the arrow keys for any other. A site that uses the key
itself (Slack, Discord, GitHub) keeps it while its page has focus.
Ctrl+1 to Ctrl+9 (Cmd on macOS) show the awake profile with that number in the sidebar, like tabs.
Also from any page: Ctrl+L goes to the address box, Ctrl+R reloads, Alt+Left / Alt+Right or
Ctrl+[ / Ctrl+] go back and forward, and Ctrl with + / - / 0 zooms the page (Cmd in place of
Ctrl on macOS). Zoom is remembered per profile.
Ctrl+F opens a find-in-page box in the sidebar: Enter for the next match, Shift+Enter for the
previous one, Escape to close.

Each profile looks like a device of its own to the sites it visits (`src/fingerprint.rs`): processor count, memory, screen, and
how it draws pictures and plays sound, in frames and in the workers a page makes from its own code too. A worker that a site
loads from its own address (`new Worker('/x.js')`) still sees the computer's real processor count and draws without the
difference, so a site that looks there can tell that two profiles are on the same kind of computer.
Camera and microphone: the web engine asks you, for each site. The Mac app has no macOS permission for them yet, so there they do not work.

## Share a profile, import cookies

The share button on a profile's row (Windows and macOS; "Share" in a profile's menu on Android and
iPhone) makes a link to a
copy of that profile: its cookies, so whoever opens it is signed in to the same accounts without a
password, and if you leave them ticked the page it is on and its proxy with the proxy's login. On
Windows, macOS, Android and iPhone what sites keep in localStorage goes along too; IndexedDB does not, so a site that
keeps its login there asks again. wisp says all this first and makes no link until you tick that you
trust the person.

The copy is encrypted on your PC (AES-256-GCM). `browser.yashnas.xyz` holds the sealed bytes; the key is
in the part of the link after `#`, which browsers never send to a server. A link works once, expires after 1 hour, 1 day or 7 days, and can be cancelled until it is used. It belongs to
whoever opens it first: anyone who tries after that is told it was already used, also when the first one closed it
without adding the profile. It cannot be taken back after it was
opened: sign out of all devices on the sites themselves. To open one, paste it in the address box or in
"Add a shared profile...". wisp shows what is inside before it adds anything. If the owner's proxy was
left out, the copy opens nothing until it has a proxy of its own or is told to go without.

**Several profiles at once** get a link each, after one warning that names them and one tick. Start with
"Share several profiles…" in the share dialog (Windows, macOS), "Share several" in a card's long-press
menu (Android) or "Select" in the profile list (iPhone). The server takes 5 new links a minute, so wisp
waits when it has to. "Stop" keeps the links already made, and "Copy all" copies them with their names.
Paste several links together and wisp offers them one at a time; none is opened before you say so.

"Import cookies" in the same place takes what cookie extensions export (JSON), a `cookies.txt` file, or
`name=value; name=value` with the site they belong to.

A profile is one page: a link or script that asks for a new window opens in that same page.
Sign-in popups that report back to the page that opened them may not finish.
On macOS a page's own questions ("Are you sure?") show in the sidebar, with the site's name; one from a profile that is not on
screen is answered with no, and a page that keeps asking can be told to stop.

**Searching and pages.** `!yt cats` searches YouTube; `!g`, `!ddg`, `!gh`, `!w`, `!r`, `!maps` and `!amz` work the
same way. Words are searched with DuckDuckGo, or Google with "Search with Google" in the sidebar. "New profiles start
on this page" sets what a new profile opens, and "Open this page in" moves the page on screen to another profile. On
macOS, View > Print (Cmd+P) prints or saves as PDF, and Go > Copy Page Link (Cmd+Shift+C) copies the address without
its tracking parts.
"Clear this profile's data" (macOS) signs it out of every site; its name and settings stay. A site's own name and
password box is asked in the sidebar.

## Downloads (macOS)

A file goes to your Downloads folder, through the profile's proxy if it has one. The sidebar says when it is saved, with a button
to show it in Finder, or to stop one that is on its way. Until it is whole it is called `<name>.part`. A second file of the same name gets a
number. A profile is not put to sleep to save memory while it downloads; if you put it to sleep, delete it or quit wisp, the download
stops and what there was of it is removed. macOS checks a downloaded app before its first start, as with other browsers. At most 20 at
once for each profile.

## Userscripts (Windows, macOS, Linux)

Settings > Scripts. Open a `.user.js` address in a profile, or paste a script, and wisp shows what it is, where it runs, what it uses and
which files it loads before you install it. Each script can be off everywhere or for one profile, and is read again from its address only
when you press Update. A change counts from the profile's next wake; "Restart this profile" does that at once. wisp reads scripts and the files they
need (`@require`, `@resource`) through the profile that is open, so through its proxy.

A script can read and change every page it runs on, with your logins there. Install only what you trust. Scripts run in the page itself,
so the page can also see what a script does, and:

- what a script saves (`GM_setValue`) is kept in that site's own storage in that profile. It is there again on the next visit, separate for
  each site and profile, goes with the site's data, and the site can read it: do not give a script a password to keep.
- a script's requests (`GM_xmlhttpRequest`) go out as the page's own, through the profile's proxy, and reach other sites only where those let any page read them.
- the commands a script puts in a menu are under its name in the Scripts panel, for the page that is open.
- `GM_cookie`, `GM_webRequest` and tab functions are not there; the install panel says so for a script that asks for them.

## Extensions (Windows)

Put each unpacked extension (the folder with its `manifest.json`) inside `%LOCALAPPDATA%\wisp\profiles\.extensions`. A profile
gets them the next time it wakes; restart wisp after removing one. A profile with a proxy never gets any: an extension can
change the browser's proxy. They are not backed up with the account and there is no screen for them. The Mac, iPhone and Android
apps have no extensions.

## Data counter and profile files (macOS)

A profile with a proxy is counted: its pages go through wisp's relay, which goes on to the proxy. "Count data for every
profile" in the sidebar counts the others too, from the next start. The Data panel shows this run, every run, all
profiles together and the sites that used most.

"Save to a file instead" in the share dialog writes `wisp-<profile>.zip` to Downloads: settings, history, device look
and proxy address, without logins or the proxy's password. "Add a shared profile…" takes such a file too. It is the
same file Android writes and reads.

## Bookmarks and history (Windows, macOS, Linux)

The star by the page's controls adds the page you are on, or takes it off (Cmd+D on macOS). "Bookmarks and history…" (Cmd+Y)
lists them; click one to go there in the profile you are on. One list for every profile, the same one the account
keeps for the iPhone and Android apps.

Under them is the history of the profile you are on: its last 200 pages, with one to remove or all of it. History is
kept on this computer only. It is not in the account or in a share link, and goes with the profile when that is deleted
or leaves this computer (logging out, or logging in elsewhere).

## Accounts

The account server is online, but no published version of the apps uses it yet.

On Windows, macOS, Linux, Android and iPhone wisp needs an account: a username and a password, no email. All your profiles belong to
it. Log in on another device and they are there, already signed in and with their proxies; the device before is logged
out, for an account is on one device at a time. If you used wisp before, your profiles move into the account you make.
Save the recovery code: without it and the password nobody can open the account, us included. Profiles are locked on
your device before they are sent; the server sees your username, device names, and the number, sizes and times of
profiles, never what is in them or what they are called. A forgotten password is set anew with the code; that logs the other device out, and what it had not backed up is not in the account.

**Anyone who logs in to your account gets all your profiles, already signed in to your sites. Do not share it.** To
hand over one profile, use Share.

**Profiles stay on the device until they are backed up.** wisp backs up what changed with Account > Back up (on iPhone in
Settings), when you quit it (on iPhone: when you leave it), and when you log in or out; it says what is not backed up yet.
Logging in on another device gets the last backup, so press Back up on the first one before. The first one learns it when
wisp is next opened there, and keeps what was never backed up. Once logged in wisp also works offline. Downloads do not
travel, a profile over 6 MB is named and not sent, and sites that keep their login in IndexedDB (WhatsApp Web, for one) ask
you to sign in again.

Testing, on this computer only: start `site/worker/dev.sh 8801 <new folder>`, then `wisp --apptest accounts`. On a Mac
also `ios/accounttest.sh` (two iPhones on one account) and `ios/mactest.sh` (an account made on the Mac, used on an
iPhone, and back).

## Check

    cargo test -- --include-ignored

A few quick logic checks plus one that opens a real window against a local test site and proves
the live pool, address restore, per-profile cookies, ad blocking, rename and delete. Needs a display.
On macOS use the command in the macOS section.

    cargo run -- --apptest
    cargo run -- --apptest second-lock    # Windows: WebRTC with only the second of its two locks

On macOS and Windows: opens the real app and clicks through its sidebar against a site, a share server
and proxies on this PC. It proves that a shared profile arrives signed in, that a link opens once, that
cookies import, that several profiles can be shared and taken in at once, and that a profile with a proxy
never reaches a site any other way. Takes under a minute.

The macOS code can be type-checked from Linux (`rustup target add aarch64-apple-darwin` once);
`DOCS_RS=1` skips a small Objective-C helper that only Apple's compiler builds:

    DOCS_RS=1 cargo check --target aarch64-apple-darwin

## Measure RAM

    cargo run --release -- --bench https://example.com 20

Opens up to 20 throwaway profiles on that address, lets them run, then prints RAM per profile
and per engine process, CPU in use, video state and disk per profile, and deletes them. On macOS
their data stores, which WebKit keeps outside the profile folder, go too, also after Ctrl+C. Those of a
run killed outright go at the next `--bench`, `--selftest` or `--apptest`.
Give a big count (say 500) to find the ceiling: it stops opening profiles once free RAM drops
under 5 GB (2 GB on macOS), or on macOS once the system reports memory pressure, because macOS keeps
free RAM looking plentiful by swapping. The pool goes by the same signal: under pressure it wakes
nothing by itself and puts one profile to sleep at a time, unless "Keep free" is empty. On 2026-12-30
(48 GB M5 Pro), with a page holding 192 MB that does not compress, a run of 500 stopped at 117 profiles
and swap did not grow. WebKit runs at most about 400 web processes for one app and ends the oldest
page's process past that; wisp names that limit instead of calling it a crash. With an ordinary page a run
of 1,000 opened all 1,000 (399 with a running page, 15 GB). Past about 900 web views held at once, macOS
takes 15 s to make each new one; closing a view frees it, so sleeping profiles do not count. In a bench run
pages are muted and media may autoplay, so it measures the worst case.
The numbers are PSS on Linux, physical footprint on macOS and private bytes on Windows, so do not
compare them across systems.

## NVIDIA on Linux

NVIDIA's driver crashes WebKit's GL video path, which kills a page as soon as a visible video
starts. wisp sets `WEBKIT_GST_DISABLE_GL_SINK=1` by itself when that driver is loaded.
If a page's engine process still dies, the profile is put back to sleep and the sidebar says so.

## macOS

Needs macOS 14 or newer (older systems cannot give each profile its own data) and Rust.
Run it with `cargo run --release`, or build an app you can double-click:

    scripts/bundle-macos.sh

That makes `target/release/wisp.app`, signed ad hoc for this Mac (not notarized). Open it with
`open target/release/wisp.app`, or drag it to Applications. Both ways use the same profiles, in
`~/Library/Application Support/wisp/profiles`.

In a profile with a proxy, WebRTC and WebTransport are off, because both send UDP around a proxy, so video calls
do not work there. Off too is Apple's measurement of clicks on ad links (Private Click Measurement): for such a click WebKit asks the
page's site for a key over a connection of its own, which showed that site your address (in 0.4.0 and before). Pages cannot open the
system's share sheet, link previews and Safe Browsing warnings are off, and so is AirPlay. The right-click menu has
no Search, Look Up, Translate, Share or Apple Intelligence items, Services get no selected text, and a link never
opens another app, since each of those can connect outside the proxy. wisp uses WebKit's own switches for WebRTC,
WebTransport and app links, which are not public API.

One way round the proxy is left open, and wisp cannot close it: a site can make macOS itself fetch a certificate's
missing issuer from an address the site names, and macOS does that over your own connection. A site set up to do this
learns your network address. A system-wide VPN covers it.

It behaves like a Mac app:

- The Edit menu makes Cmd+C, Cmd+V, Cmd+X, Cmd+A, Cmd+Z work in pages and in the sidebar.
- Cmd+Q and Cmd+W save each profile's page before closing, so each one reopens at the page it was on.
  While a file is downloading the first one only says so; press it again within 10 seconds to quit.
- Two-finger swipe on the trackpad goes back and forward.
- The window has the Mac look: traffic lights in the sidebar, light or dark following System Settings.

- wisp's shortcuts are in the menu bar, with Cmd: View has Reload (Cmd+R), Zoom In / Out /
  Actual Size (Cmd+= / Cmd+- / Cmd+0) and Find in Page (Cmd+F); Go has Switch Profile (Cmd+K),
  Open Location (Cmd+L), Back / Forward (Cmd+[ / Cmd+]) and Awake Profile 1 to 9 (Cmd+1..9).
  They work wherever the keyboard is, so a site's own Cmd+K (Slack, Discord) does not get it.
  Control+K, Control+F and the rest stay text editing keys.

Run on a Mac on 2026-12-30 (M5 Pro): it builds, `cargo test --release`, `cargo run --release -- --selftest`
(which includes Cmd+K and the other menu shortcuts) and `-- --apptest` pass, and `bundle-macos.sh` makes an
app that opens.

`--bench` RAM numbers on macOS are physical footprint (what Activity Monitor shows), not PSS as on
Linux, so do not compare the two. Bench pages are muted by a script, so a few may still make sound.

Window test (opens a real window, so run it in a logged-in session, not over SSH). The window
must run on the main thread, hence one test thread:

    cargo test --release -- --include-ignored --test-threads=1

## Work on another machine

    git clone git@github.com:yash-dhanda/wisp.git
    cd wisp && cargo run --release

Needs Rust (https://rustup.rs). Linux also needs `webkit2gtk-4.1`; macOS (14 or newer) and
Windows need nothing else. Profiles hold logins, so they are not in the repo.

## iPhone

Native Swift app in `ios/` (iOS 17 or newer). Each profile is a WebKit view with a data store of its
own, so logins never mix.

**Ads.** wisp blocks the short list desktop has and the same 92,000 ad and tracker hosts as Android. The long
list is prepared once, in the background, at the first start. "Block Ads" in the menu shows how
many addresses this page was kept from loading, and switches blocking off for that site in that profile.

**DNS.** Under Settings, a DNS over HTTPS service (Cloudflare, AdGuard, Google or your own) looks names up for
profiles without a proxy; it is tried before it is saved. If it does not answer, or the saved setting cannot
be read, pages do not load until you change it: wisp never falls back to the phone's DNS by itself. Names like
`router` or `printer.local`, video calls, and finding a service of your own that is given by name still use
the phone's DNS.

**Data.** Turn on "Count data" in Settings to see how much each profile uses: this run, every run, and by
site, under "Data Used…" in the menu or on a card. Counted are the bytes sent and received, secure sites
encrypted, as a proxy bills them; video calls and pages on the phone itself are not. Unlike on Android nothing
is counted while it is off, for proxied profiles too.

For DNS and data, pages and downloads pass through a small helper inside wisp on the phone, which only wisp can
use. A proxied profile still reaches nothing but its proxy, except for the certificate-issuer fetch described under
**Proxy per profile** below. Such pages do not use HTTP/3.

**Console.** "Console" under Page in the menu puts the page's console under the page: its logs, warnings and
errors from then on, and a line to run code in it. The page stays in view and cannot use the console to reach wisp.

**Script button.** Next to the address. Tapped, it enables the page's first disabled button and presses its first button
every 2 seconds, in that profile while it stays on that website; tap again to stop. Settings keeps a list of websites
where it always runs, the same for every profile, and a switch to have no button at all. The log in and account screens
ask too.

**As on Android.** Menu > Page has Forward, Share Link (tracking parts cut off), Open in Another Profile, Print or Save
as PDF, and the page new profiles start on. Hold the number of awake profiles to go back to the one before, or swipe
along the bar to step through them. Pull down to refresh, "Search with Google" and the list of downloads are in Settings.
"Clear Data" on a profile's card signs it out of every site. `!yt cats` and other !bangs search that site. A site's own
name and password box is shown. The start page and search engine stay on the phone; on Android they go with the account.

**Page settings.** Text size scales the whole page in five steps. Identity selects the browser appearance and can turn off
WebRTC. Settings > Userscripts installs and manages scripts with per-profile switches. These settings stay on the phone.

**Profile files.** Export from a profile card as a ZIP, then choose the file from Add a Shared Profile on the other device.
Settings Only is compatible with Android. Include Logins also stores cookies and site storage in the ZIP in readable form,
so keep that file private.

**Updates.** wisp looks at browser.yashnas.xyz for a newer version shortly after it starts and every 12 hours,
and shows a small notice when there is one. iOS does not let an app update itself, so "Get It" opens the
download page. The check goes out directly, not through a profile's proxy, and sends nothing about you;
"Check for Updates" in Settings turns it off.

**Bookmarks and history.** Bookmarks are one list for every profile: "Bookmark" in the menu. Each
profile keeps its own history (the last 200 pages), which goes with the profile when it is deleted.
Both show under the address bar as you type, and in "Bookmarks and History" in the menu, where you can
search, swipe a line away or clear the profile's history. The files are the same as Android's.

**Import cookies.** "Cookies…" in the menu or "Import Cookies…" on a profile's card takes a cookie extension's JSON
export, a `cookies.txt` file, or `name=value;` pairs with the site they belong to, pasted or chosen as a
file. They sign that profile in and no other. WebKit keeps a cookie at most 400 days.

**Share a profile.** "Share…" in the menu or on a card, or "Select" for several: see
"Share a profile, import cookies" above. The links are the same as on the other systems. Take one in with
"Add a shared profile…" in the profile list, by pasting it in the address bar, or by tapping it on a page
in wisp. Tapping a link in another app does not open wisp.

**Proxy per profile.** HTTP or SOCKS5, with or without a login: "Proxy…" in the menu,
"Proxy…" on a profile's card, or "Create … with a proxy…". A proxied profile loads through its proxy or
not at all. Only choosing None lets it go direct again. In a proxied profile:

- WebRTC and WebTransport are off, because both send UDP around a proxy. Video calls do not work there.
- Apple's measurement of clicks on ad links is off, because on the Mac it was seen to ask the page's site around the proxy, and pages
  cannot open the share sheet.
  wisp uses WebKit's own switches, which are not public API, so an App Store build could not do this.
- Safe Browsing warnings and link previews are off.
- A site can make iOS itself fetch a certificate's missing issuer from an address the site names, outside the proxy,
  and so learn your network address. wisp cannot stop this; a system-wide VPN covers it.
- A link that only another app can open asks first. A tapped link to another site never opens that site's
  app. The long-press menu can still offer "Open in" an app, which then uses the normal connection.
- Identity > Follow proxy asks ipwho.is, through the proxy, where it comes out, for the time zone, language and approximate
  location exposed to page JavaScript. Until the first answer a page is told what was last seen through that proxy, or UTC and
  American English, never the phone's own. With Follow proxy off ipwho.is is asked only when you press Test in the proxy settings. Some WebKit and system settings, including the HTTP language header, can still reflect the device.
- A profile card and the browser show when an awake profile's proxy stops answering. Proxy settings show its exit address when the lookup succeeds.
  Both go through the proxy: whether it answers about every 3 minutes for each awake profile, the exit only as said above. ipwho.is sees the proxy's address, not the phone's.

Leak tests: `ios/leaktest/run.sh` (local HTTP and SOCKS5 proxies, a STUN listener, a name-lookup listener
and a page that tries to get around them) and `ios/leaktest/http3.sh` (HTTP/3, in a throwaway Simulator).
`run.sh` runs everything twice, with "Count data" off and on. Passed on 2026-12-30 on the iOS 27.3 Simulator:
nothing reached the test site except through the proxy.
These tests do not cover the certificate-issuer fetch above, and it does get out past the proxy.
Not covered: a real iPhone, older iOS versions, and ordinary DNS (only `.local` lookups were watched).
Requests to the phone's own addresses stay on the phone and are not sent to the proxy.

Build it on a Mac with Xcode 15 or newer:

    brew install xcodegen
    cd ios && xcodegen generate && open Wisp.xcodeproj

The team in `ios/project.yml` is the author's paid one: put your own there as `DEVELOPMENT_TEAM`, plug in the iPhone, and press Run. For a
sideload IPA instead (iloader / SideStore), run `ios/build-ipa.sh`; it writes `dist/wisp-ios.ipa`.
If Xcode says the bundle id `xyz.yashnas.wisp` is taken, change `PRODUCT_BUNDLE_IDENTIFIER` in
`ios/project.yml` too. A team picked in Xcode is lost at the next `xcodegen generate`.

Simulator tests use Xcode 27.3 and iOS 27.3. The first app without accounts started on a real iPhone 17 Pro Max. The
accounts build has been tested in the Simulator.

The screens are checked on the iPhone 15, 16, 17, 17 Pro and 17 Pro Max: `ios/screens.sh` walks through
them on all five at once, fails if a control is off screen, covered or under the keyboard, and leaves
pictures in `ios/build/screens/pictures`. It passed on 2026-12-30.

Limits iOS sets: pages in the background run only while one plays audio; everything else pauses
until you come back. Hidden pages are slowed down by WebKit. When iOS needs memory it closes pages;
those profiles go to sleep and reload when tapped. Unit tests: open the project and press Cmd+U.

## Windows build

On Windows, with rustup's MSVC toolchain; releases are made this way:

    powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1

It makes `target\wisp-windows-x64.zip` with one file, `wisp.exe`, which needs nothing next to it.

From Linux:

    scripts/build-windows.sh

It cross-builds with zig (needs nightly Rust with the `x86_64-pc-windows-gnu` target, zig,
`cargo install cargo-zigbuild`, llvm-rc and zip) and makes `target/wisp-windows-x64.zip`: `wisp.exe`
plus `WebView2Loader.dll`, which the GNU target links as a DLL. It also remakes `assets/wisp.res`
(icon and version info, from `assets/wisp.rc.in`) for the version in Cargo.toml; commit that file
after a version bump. The GitHub workflow is there as well, but Actions does not run on this account.
`python3 scripts/scripts_test.py` tests the build scripts and `site/worker/dev.sh` in two seconds, with stand-ins for the compilers.
On Windows all profiles share one WebView2 folder (`profiles\.webview2`), so they also share one
browser and GPU process instead of starting their own; each profile is a separate WebView2 profile
in it, which keeps cookies and site data apart. Deleting a profile removes its site data, or does
so at the next start if WebView2 still holds it.

DNS and identity on macOS: both are in the sidebar, as on Android. A DNS over HTTPS service is used by profiles
without a proxy, from the next start of wisp: their pages and downloads pass through a relay inside wisp, which only
they can use, and it asks the service. It must speak HTTP/1.1. If it does not answer, pages do not load. Video calls,
hints in a page, and wisp's own requests for a profile (userscripts, sharing) still use the Mac's DNS. Identity
(browser, language, timezone, Follow proxy, WebRTC) is per profile. Follow proxy asks ipwho.is, through the proxy,
where it comes out. The headers sent with each request keep the Mac's language, and a worker loaded from a site sees
the Mac's own timezone.

DNS on Windows: WebView2 reads who looks names up from `EBWebView\Local State` in its folder, once, when it
starts. wisp writes the service chosen in the sidebar there (`.dns` in the profiles folder) before the first
page opens, so a change needs a new start of wisp. The folder of the profiles with a proxy always gets an
address where nobody answers: they have no name to look up, and no page can make them.

Hidden pages run at normal priority (`--disable-renderer-backgrounding`). At Chromium's idle priority they got no
turn on a busy PC, and opening a profile, which waits for one, froze the window for up to 18 seconds.

Profiles with a proxy share a second folder (`profiles\.webview2-proxy`), whose browser sends everything
to a small relay inside wisp on 127.0.0.1. The relay knows each profile by a random password and passes
its traffic to that profile's own proxy, which is how SOCKS5 proxies with a login work and why
changing a proxy keeps the profile signed in. It never connects to a site itself: when the proxy does not
answer, the page fails and the sidebar says why. Only turning the proxy off in the profile's Network
settings lets it go direct.

Ad blocking on Windows checks each request against the host list as it is made. Profiles in the
background ask WebView2 to use less memory. RAM numbers on Windows are private bytes of wisp and its WebView2
processes, read the same way Task Manager does; the pool's RAM floor and `--bench` use them.

## Android

wisp also runs on Android (8.0 or newer) as a native app with its own multi-profile browser.
Download `wisp-android.apk` from the newest release tagged `android-*` on GitHub and open it; Android asks
once to allow installs from this source. Each profile has its own cookies, logins and storage, and
profiles stay on the phone. Profiles and logins are not backed up anywhere (no Android
backup, no cloud); uninstalling wisp or wiping the phone loses them. This is true of the released version only:
the next one needs a wisp account and backs profiles up to it (see the account section above).

What keeps running: the profiles you open stay awake in the background (a small notification keeps
the app alive). While any profile is awake the keeper holds a wake lock, which costs battery;
"Sleep all" in the notification stops it. The pool watches free RAM and puts the least recently used profiles to sleep when
memory gets low; a sleeping profile keeps its logins and reopens at the page it was on. If Android kills a
profile's renderer, the switcher shows that it went to sleep instead of a blank page.

Getting around: the square with a number opens the profile grid (awake profiles first, the one
used last on top); hold it to jump back to the profile you were on before. Swipe left or right
along the bottom bar to step through the awake profiles. wisp reopens on the page you left. A link
opened from another app, or "Open in another profile" from a long press on a link, waits for you to
tap the profile it should load in. Long press also copies or shares links and saves images. Video
in full screen hides the system bars and turns with the phone.

Bookmarks are one list for every profile: "Add bookmark" in the menu saves the page, and the list
shows when you tap the address. "New profiles start on this page" picks where a new profile opens.
"Clear data", on a hold of a profile's card, signs that profile out of every site and keeps the
profile. Files are saved to the phone's Download folder, and "Downloads" opens the list. A profile with a
proxy downloads through that proxy, or not at all. A page whose security certificate is not
trusted is not loaded, and wisp says so.

Each profile keeps its own history (the last 200 pages): it shows under the bookmarks when you tap
the address, and the X on a line forgets that page. "Clear data" forgets all of it. "Search with
Google" in the menu switches the search engine; DuckDuckGo is the default.

Proxy: "Proxy for this profile" in the menu (or the globe on a profile) gives that profile its own
HTTP or SOCKS5 proxy, with a login if it needs one. Leave it on Auto and wisp asks the proxy which
kind it is. Paste the whole thing into Host (`1.2.3.4:1080`, `user:pass@host:port`,
`host:port:user:pass`, or `socks5://user:pass@host:port`) and the fields fill themselves. Test makes
one request through it. wisp tries each awake profile's proxy every few minutes: a card says PROXY DOWN
and a banner appears when one stops answering.

Per profile, from the menu: Text size (steps through 80 to 200%) and Identity, which makes the profile
look like one device: Android Chrome, Windows Chrome or Linux Chrome (user-agent, client hints, platform,
no touch, a plausible graphics card and PDF viewer for the desktop ones), a chosen language, a timezone and
WebRTC handling. "Follow proxy" asks ipwho.is, through the proxy, where it exits and sets the timezone (and the place a site
gets if it asks for location, moved a little per profile) to match; it re-checks when the proxy changes.
With a proxy WebRTC is removed, so the phone's own address cannot leak; Off removes it without one too. wisp also stops sending the `X-Requested-With` header that names the app. Limits: the TLS and
HTTP/2 fingerprint stays Chromium's (the same family as desktop Chrome), the language header the phone
sends does not change, local-time setters use the phone's zone, and screen, fonts and WebGL limits stay
phone-like. Address box: `!yt cats` style searches (`!g !ddg !gh !w !r !maps !amz !yt`); copied and shared
links lose tracking parts (utm_*, fbclid, gclid...). Export to a file (long press
a card) saves a profile's settings, history, device look and proxy address as a zip; Import on the
profiles screen makes a profile from one. Logins and the proxy password are not in the
file, so an imported profile starts signed out; "Share this profile" is the way to send those (see "Share a
profile" above).

Data: the menu shows how much data a profile's pages moved this run, and its card shows this run and every
run; tap "Data" for the sites that took the most. It counts bytes on the wire (both directions, secure sites
encrypted, as a proxy bills them) as they pass through wisp's local helper, so it covers profiles that have
a proxy, their downloads too. "Count data for every profile" in the menu sends the others through the helper
too; a download in one of those is made by Android's download manager and is not counted.

Console: "Console" in the menu opens a panel under the page with what the page logs and its errors, and a line to run
code in it. Drag its top bar to size it.

Script button (the triangle by the address): it does nothing until you tap it or add a website. Where it runs, it
enables and presses the first button of the page every 2 seconds, also Buy, Send or Delete, in the top page only. A tap
runs it in that profile while it stays on that website; tap again to stop. "Script button…" under Settings lists
websites where it always runs, in every profile (kept on the phone, not in the account), and takes the button away. The
screens where you make an account or log in ask whether you want it.

Ads: "Block ads and trackers" in the menu shows how many requests of the page were stopped and switches blocking
off for that site in that profile.

DNS: under Settings, a DNS over HTTPS service (Cloudflare, AdGuard, Google or your own; it must speak HTTP/1.1, which
Quad9 does not) looks names up for profiles without a proxy. Their pages then go through wisp's local helper, which asks
the service. If it does not answer, pages do not load: wisp never falls back to the phone's DNS by itself. Names like
`router` or `printer.local`, video calls, `dns-prefetch` hints and Android's own downloads still use the phone's DNS.

Name lookups with a proxy: WebView runs its network code in wisp's process and would ask the phone's DNS for a
`dns-prefetch` hint, proxy or not. Before a profile with a proxy opens, `libwall.so` (`cpp/wall.c`) replaces
`getaddrinfo` in WebView's own library with a function that refuses while the switch is on.

From the moment a profile with a proxy opens until wisp starts again, all profiles go through the helper, also when that
profile is deleted: WebView goes on asking for a page's pictures for a moment after the page is gone. Pages on the phone
itself (`127.0.0.1`) do not load in that time.

Battery: awake profiles keep their pages running, so many YouTube-style profiles cost battery.
Keep few awake, or let the pool sleep them.

The web engine is the system Android System WebView (or Chrome). Keep it updated in the Play Store;
an old WebView is the first thing to check if a site misbehaves. Separate profiles need an Android
System WebView that supports them: if wisp says so, update it from the Play Store.

Build it yourself with `scripts/build-android.sh` (JDK 17 or newer and the Android SDK; signing key and
password come from `~/.config/wisp/signing.env`, outside the repo, or, without that file, the key is
`~/.config/wisp/wisp.keystore` and the script asks for the password). It writes `dist/wisp-android.apk` only if the APK is
signed with wisp's own certificate (in the script: change `CERT` for a key of your own). Make a key once and put its
details in that file:

```
keytool -genkeypair -v -keystore ~/.config/wisp/wisp.keystore -alias wisp \
  -keyalg RSA -keysize 4096 -validity 10000
```

```
WISP_KEYSTORE=/home/you/.config/wisp/wisp.keystore
WISP_KEYSTORE_PASSWORD=your-password
WISP_KEY_ALIAS=wisp
```
