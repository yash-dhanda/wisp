# Release notes: Windows, accounts release

Draft, not published. What is still needed to release is in `docs/release-checklist.md`. No version number chosen yet. The website reads these from the GitHub release. Before publishing: try the external-app block with a registered mail app.

---

**One account for your profiles on every device, and sharing several profiles at once. Read the part about the recovery code before you update.**

**Before you start: your account**
- wisp now needs an account: a username (3 to 32 characters) and a password (10 or more). No email. You need the server only to make the account and to log in; after that wisp works offline too.
- **Save the recovery code.** It is shown when you make the account. Without your password or this code nobody can open the account, us included. You cannot get a new code later.
- **One device at a time.** Logging in on another device logs this one out, and the profiles move there.
- **Back up before you switch.** The other device gets the last backup. wisp backs up when you press Back up under Account… in the sidebar, when you close wisp, and when you log in or out. Nothing is backed up on a timer. It says what is not backed up yet.
- Profiles you already have move into the account you make. If you log in to an account made elsewhere, they join it; a profile whose name is taken there is renamed.
- **Anyone who logs in to your account gets all your profiles, already signed in to your sites. Do not share it.** To hand over one profile, use Share.
- A forgotten password is set anew with the recovery code. That logs the other device out, and what it had not backed up is not in the account.

**New**
- **Accounts:** log in on a Mac, an Android phone or an iPhone that has the accounts version of wisp, and your profiles are there.
- **Bookmarks and history:** one list of bookmarks for all profiles, and each profile's last 200 pages. History stays on this computer.
- **Share several profiles at once:** one link each, after one warning that names them. Links are made one after another, and "Stop" keeps the ones already made. Paste several links together and wisp offers them one at a time.

**Fixed**
- A shared link now belongs to whoever opens it first: anyone who tries after that is told it was already used. Closing the preview without adding the profile uses the link up too.
- A page in a profile with a proxy can no longer hand a link to another app, which would have connected without the proxy.
- In a profile with a proxy, closing the share window while a link was uploading cancelled the link over your own connection. It now goes through the profile's proxy.

**Good to know**
- Profiles are locked on your PC before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- If hundreds of profiles have changed, press Back up before closing wisp: closing gives the backup 10 seconds, and the rest waits for the next one.

**Install:** extract the zip and run `wisp.exe`. It needs no other file next to it. The file is not signed, so Windows may say "Windows protected your PC": choose **More info**, then **Run anyway**. **To update**, close wisp and put the new `wisp.exe` over the old one. Your profiles stay.
