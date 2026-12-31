# Release notes: Mac 0.4.1

Built from 90feb58 and packed as `site/mac/wisp-macos-arm64.zip`. Published 2027-01-01 with Yash's yes. The shorter form is `MAC` in `site/build.py`. Not notarized; tested with `--selftest` and `--apptest`, not by hand as the normal app.

- **If you use a proxy, please update.** In 0.4.0 and older, a click on an ad link made for Apple's click measurement made macOS ask that site for a key outside the proxy, which showed it your network address. The measurement is now off in a profile with a proxy, and pages there cannot open the share sheet.
- Files a site offers can be saved. They go to the Downloads folder, through the profile's proxy if it has one.
- Userscripts keep the values they save, can use `@resource` files and have their menu. One broken script no longer stops the others, and scripts install from GitHub too.
- A page's alert, confirm and prompt are asked in the sidebar. Before, nothing showed and every question was answered no.
- The sidebar loads no page but its own, such as one from a link dropped on it.
- Bookmarks, userscripts and a profile's sign-ins are no longer replaced when a file cannot be read for a moment.

---

# Release notes: Mac, accounts release

Version 0.4.0, built from b0067f6. The website shows a shorter form, `MAC` in `site/build.py`. The app is not notarized, and was tested with `--apptest` and `--selftest` but not by hand as the normal app.

---

**One account for your profiles on every device, sharing, cookie import and userscripts. If you use proxies, please update. Read the part about the recovery code first.**

**Before you start: your account**
- wisp now needs an account: a username (3 to 32 characters) and a password (10 or more). No email. You need the server only to make the account and to log in; after that wisp works offline too.
- **Save the recovery code.** It is shown when you make the account. Without your password or this code nobody can open the account, us included. You cannot get a new code later.
- **One device at a time.** Logging in on another device logs this one out, and the profiles move there.
- **Back up before you switch.** The other device gets the last backup. wisp backs up when you press Back up under Account… in the sidebar, when you quit wisp, and when you log in or out. Nothing is backed up on a timer. It says what is not backed up yet.
- Profiles you already have move into the account you make. If you log in to an account made elsewhere, they join it; a profile whose name is taken there is renamed.
- **Anyone who logs in to your account gets all your profiles, already signed in to your sites. Do not share it.** To hand over one profile, use Share.
- A forgotten password is set anew with the recovery code. That logs the other device out, and what it had not backed up is not in the account.

**New**
- **Accounts:** log in on a Windows PC, an Android phone or an iPhone that has the accounts version of wisp, and your profiles are there.
- **Share a whole profile** by a link, with its cookies and, if you want, its page and its proxy. Whoever opens it is signed in to the same accounts as you, so wisp warns you first and makes no link until you confirm. The link is encrypted on your Mac, opens once, runs out after 1 hour, 1 day or 7 days, and can be cancelled until then.
- **Share several profiles at once:** one link each, after one warning that names them. Links are made one after another, and "Stop" keeps the ones already made. Paste several links together and wisp offers them one at a time.
- **Bookmarks and history:** one list of bookmarks for all profiles, and each profile's last 200 pages. History stays on this computer.
- **Import cookies** from a cookie extension, a cookies.txt file, or plain name=value pairs.
- **Userscripts**, with installs from Greasy Fork. wisp shows what a script can use before you agree.

**Better**
- Adding or changing a proxy takes effect at once; you no longer have to quit wisp. The profile's cookies and local storage go along. Other data a site saved, such as IndexedDB, does not.
- In a profile with a proxy there is no AirPlay, the right-click menu cannot search, look up, translate or share, and a link never opens another app, since each of those could connect outside the proxy.
- Frames inside a page see the profile's own device look too, so a site cannot tell two profiles are one computer that way.
- A site has to ask before it uses the camera or microphone. macOS gives this app neither yet, so for now they do not work.
- If the connection drops while you open a share link, wisp can try again as long as it stays open.
- Links and forms inside frames that ask for a new window open.
- Pages with plain `http://` addresses load in the app.
- Quitting from the Dock or with Cmd+Q keeps a fresh sign-in.

**Proxy: one gap wisp cannot close.** A site can make macOS itself fetch a certificate's missing issuer from an address the site names, and macOS does that over your own connection, not the profile's proxy. A site set up to do this learns your network address. Only a system-wide VPN covers it. Every earlier Mac version has this too.

**Good to know**
- Profiles are locked on your Mac before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- In a profile with a proxy, video calls do not work.

**Install:** for Apple Silicon Macs with macOS 14 or newer. wisp is not notarized by Apple, so macOS blocks it when you first open it. **To update**, quit wisp and replace the old app with the new one. Your profiles stay.
