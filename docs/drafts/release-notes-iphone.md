# Release notes: iPhone, first release

Draft for the first iPhone release. What is still needed to release is in `docs/release-checklist.md`. The accounts build still needs a run on a real iPhone. The website adds the download when the IPA is present. `ios/build-ipa.sh` builds the unsigned IPA for sideloading.

---

**wisp for iPhone: many profiles, each signed in on its own, each with its own proxy if you want. Read the part about the recovery code first.**

**Before you start: your account**
- wisp now needs an account: a username (3 to 32 characters) and a password (10 or more). No email. You need the server only to make the account and to log in; after that wisp works offline too.
- **Save the recovery code.** It is shown when you make the account. Without your password or this code nobody can open the account, us included. You cannot get a new code later.
- **One device at a time.** Logging in on another device logs this one out, and the profiles move there.
- **Back up before you switch.** The other device gets the last backup. wisp backs up when you press Back Up in Settings, when you leave the app, and when you log in or out. Nothing is backed up on a timer. It says what is not backed up yet.
- Profiles you already have move into the account you make. If you log in to an account made elsewhere, they join it; a profile whose name is taken there is renamed.
- **Anyone who logs in to your account gets all your profiles, already signed in to your sites. Do not share it.** To hand over one profile, use Share.
- A forgotten password is set anew with the recovery code. That logs the other device out, and what it had not backed up is not in the account.

**What it does**
- **Profiles** that keep their logins apart.
- **A proxy for each profile**, HTTP or SOCKS5, with or without a login. If it fails, pages do not load. Only choosing None lets the profile go direct again.
- **Ads and trackers blocked**, with the same list of about 92,000 hosts as on Android, and a switch per site.
- **Choose your DNS** for profiles without a proxy: Cloudflare, AdGuard, Google or a service of your own.
- **Share a profile**, or several at once, by links that open once. Whoever opens one is signed in to the same accounts as you, so wisp warns you first.
- **Import cookies**, bookmarks and history, a data counter per profile, and a notice when there is a newer version.

- **Developer console,** under Menu > Page > Console: a panel under the page, which stays in view and usable. It shows what the page logs, warns and fails at, and has a line to run code in that page. Drag its handle to make it taller or shorter. It hears the page from when you open it; reload to see what the page says while it loads.
- **Script button,** next to the address. It does nothing until you tap it or add a website. Where it runs, every 2 seconds it enables the first disabled button and presses the first button on the page, also **Buy, Send or Delete**. A tap runs it in that profile until you leave that site or the profile sleeps; tap again to stop. It does not run in frames. A profile behind the one on screen may be paused by iOS, and the button's script with it.
- **Websites where it always runs:** in Settings, paste a link and it runs on that host, with or without `www.`, in every profile. The list stays on this iPhone.
- The log in and account screens ask whether you want the button, with the switch on. Off takes it away and the list does nothing. You can change it in Settings.
- **As on Android:** Forward, share a page's link without its tracking parts, open a page in another profile, print or save as PDF, choose the page new profiles start on, pull down to refresh, a list of downloads, "Search with Google", `!yt`-style searches, clear a profile's data, hold the profile count for the one before, and swipe the bar between awake profiles. A site's own name and password box is shown.
- **Page settings:** Text Size, browser Identity and userscripts. Proxy settings show the exit address, and the card shows when an awake profile’s proxy is down.
- **Userscripts** as on Android: `@require`, `@resource` and saved values; a script’s menu commands are under **Script Commands** in the menu. Before installing you see where a script runs and what it uses, and you can read its source later.
- **Profile files:** Export settings and history as a ZIP. Include Logins also copies cookies and site storage. Keep any ZIP with logins private.
- **One-use links:** Review a profile before adding it. A link belongs to whoever opens it first: if you close the preview without adding it, the link is used up.

**In a profile with a proxy**
- Video calls do not work, and link previews and Safe Browsing warnings are off.
- Enable Follow proxy under Identity to use the exit time zone, language and approximate location in pages. WebKit can still use device settings for system features and HTTP headers.
- The long-press menu can still offer "Open in" an app, which then uses your normal connection.

**Proxy: one gap wisp cannot close.** A site can make iOS itself fetch a certificate's missing issuer from an address the site names, and iOS does that over your own connection, not the profile's proxy. A site set up to do this learns your network address. Only a system-wide VPN covers it. 

**Good to know**
- Profiles are locked on your iPhone before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- Pages in the background pause until you come back, unless one is playing audio.

**Install:** iOS 17 or newer. wisp is not in the App Store: install `wisp-ios.ipa` with SideStore or iloader, which sign it with your Apple ID. With a free Apple ID you have to sign it again every 7 days, and only 3 such apps fit on the phone. The notice about a newer version opens the download page; iOS does not let an app update itself.
