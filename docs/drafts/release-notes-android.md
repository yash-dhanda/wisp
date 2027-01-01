# Release notes: Android, accounts release

Draft, not published. For version **0.4.0** (versionCode 18), tag `android-0.4.0`, asset `wisp-android.apk`. What is still
needed to release is the Android part of `docs/release-checklist.md`.

**This release is signed with a new key** (the old one was not found), so Android will not install it over 0.3.1 or older.
The way over (share each profile to yourself before uninstalling) has not been tried.

---

**One account for your profiles on every device, sharing several profiles at once, a console and a script button. This version cannot be installed over the old one: read "To update" first.**

**Before you start: your account**
- wisp now needs an account: a username (3 to 32 characters) and a password (10 or more). No email. You need the server only to make the account and to log in; after that wisp works offline too.
- **Save the recovery code.** It is shown when you make the account. Without your password or this code nobody can open the account, us included. You cannot get a new code later.
- **One device at a time.** Logging in on another device logs this one out, and the profiles move there.
- **Back up before you switch.** The other device gets the last backup. wisp backs up when you press Back up under Account, when you leave wisp, and when you log in or out. Nothing is backed up on a timer. It says what is not backed up yet.
- Profiles you already have move into the account you make. If you log in to an account made elsewhere, they join it; a profile whose name is taken there is renamed.
- **Anyone who logs in to your account gets all your profiles, already signed in to your sites. Do not share it.** To hand over one profile, use Share.
- A forgotten password is set anew with the recovery code. That logs the other device out, and what it had not backed up is not in the account.

**New**
- **Accounts:** log in on a Windows PC, a Mac or an iPhone that has the accounts version of wisp, and your profiles are there.
- **Console:** "Console" in the menu opens a panel under the page with what the page logs and its errors, and a line to run code in it. Drag its top bar to size it.
- **Script button,** the triangle by the address. It does nothing until you tap it or add a website. Where it runs, every 2 seconds it enables the first disabled button and presses the first button on the page, also **Buy, Send or Delete**. A tap runs it in that profile while you stay on that website; tap again to stop. It does not run in frames.
- **Websites where it always runs:** under Settings, Script button, paste a link. It runs on that host, with or without `www.`, in every profile. The list stays on this phone.
- The log in and account screens ask whether you want the button, with the switch on. Off takes it away and the list does nothing.
- **Userscripts** get their `@resource` files and their menu commands are in wisp's menu. A script also installs from a GitHub raw link.
- **Share several profiles at once:** one link each, after one warning that names them. Start with "Share several" in a card's long-press menu. Links are made one after another, and "Stop" keeps the ones already made. Paste several links together and wisp offers them one at a time.

**Fixed**

- A page could show another site's address over its own content, by asking for that site and getting no answer. The address shown is now that of the page on screen.
- A download sent on to another website could take the profile's cookie for the first one along. It no longer does.
- A profile's plain `http://` connection kept open could pass wisp's own local login on to the site or proxy. Each connection now carries one request.
- A worker made by a page's own code sees the profile's processor count, not the phone's.
- A file that cannot be read for a moment (bookmarks, scripts, a proxy password, a shared profile) is no longer replaced or thrown away.

**Good to know**
- Browser extensions are not possible with Android's web engine. Userscripts do part of that job.
- Profiles are locked on your phone before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- A profile with a proxy needs a System WebView that supports proxies. On a phone without it, such a profile stays in the account and wisp says why.

**To update from 0.3.1 or older:** Android refuses to install this version over it, because it is signed with a new key. You have to uninstall the old app first, **which deletes every profile and its logins**. Before you do, share each profile to yourself (Share profile in a card's long-press menu), with a lifetime long enough to install the new one, and open the links there after making your account. Sites that keep their login in IndexedDB will ask you to sign in again. Get the file from browser.yashnas.xyz.
