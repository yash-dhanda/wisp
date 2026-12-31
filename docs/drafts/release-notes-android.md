# Release notes: Android, accounts release

Draft, not published. For version **0.4.0** (versionCode 18), tag `android-0.4.0`, asset `wisp-android.apk`. What is still
needed to release is the Android part of `docs/release-checklist.md`.

**The "To update" line below is true only with the old signing key.** With any other key Android refuses the update, and
uninstalling deletes every profile. If the key is not found and you decide to release with a new one, do not publish this
text as it is: the way over (share each profile to yourself before uninstalling) has not been tried, and IndexedDB logins
would not come along.

---

**One account for your profiles on every device, and sharing several profiles at once. Read the part about the recovery code before you update.**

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
- **Share several profiles at once:** one link each, after one warning that names them. Start with "Share several" in a card's long-press menu. Links are made one after another, and "Stop" keeps the ones already made. Paste several links together and wisp offers them one at a time.

**Good to know**
- Profiles are locked on your phone before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- A profile with a proxy needs a System WebView that supports proxies. On a phone without it, such a profile stays in the account and wisp says why.

**To update**, open the new file over the old app. Your profiles stay, and join your account.

**If you have 0.2.0 or older:** the Update button in the app downloads this version but does not open the installer. Get the file from browser.yashnas.xyz and open it over the old app.
