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
- **Developer console:** F12 or Ctrl+Shift+I, or "Console" in the sidebar, opens it for the page in front.
- **The script button:** off until you click it, and then only on that site in that profile. Where it runs, it presses the page's first button every 2 seconds, also Buy, Send or Delete. A list in the app's settings runs it on chosen websites in every profile. You can leave the button out when you make your account or log in.
- **Extensions, for profiles without a proxy:** put each unpacked extension in its own folder inside `%LOCALAPPDATA%\wisp\profiles\.extensions`. A profile gets it the next time it wakes. There is no screen for this, extensions are not backed up, and a profile with a proxy never gets one, because an extension could change the proxy. To remove one, delete its folder and restart wisp.
- **Search shortcuts:** `!yt cats` searches YouTube; `!g`, `!ddg`, `!gh`, `!w`, `!r`, `!maps` and `!amz` work the same way. Words are searched with DuckDuckGo, or Google if you choose "Search with Google".
- **Pages:** choose the page new profiles start on, and use "Open this page in" to move a page to another profile.

**Fixed**
- A shared link now belongs to whoever opens it first: anyone who tries after that is told it was already used. Closing the preview without adding the profile uses the link up too.
- A page in a profile with a proxy can no longer hand a link to another app, which would have connected without the proxy.
- In a profile with a proxy, closing the share window while a link was uploading cancelled the link over your own connection. It now goes through the profile's proxy.
- **With a proxy, update:** in 0.4.0 a profile "work" could be opened a second time as "Work" from the find box, and that second one used your own connection. Both names are now the same profile.
- A profile named `nul` (and on older Windows `con`, `aux` and a few more) is refused with a message; Windows keeps those names.

**Good to know**
- Profiles are locked on your PC before they are sent. The server sees your username, your device names, and the number, sizes and times of profiles, not what is in them or what they are called.
- wisp talks to its account server directly, not through any profile's proxy.
- A profile's proxy, with its password, travels with the profile.
- Downloads do not travel. Sites that keep their login in IndexedDB (WhatsApp Web, for one) ask you to sign in again, and others may when they see another kind of device.
- A profile over 6 MB is not backed up; wisp names it. An account holds up to 2,000 profiles.
- If hundreds of profiles have changed, press Back up before closing wisp: closing gives the backup 10 seconds, and the rest waits for the next one.
- When you take a proxy off a profile, what sites had stored in IndexedDB before the proxy was set comes back.

**Install:** extract the zip and run `wisp.exe`. It needs no other file next to it. The file is not signed, so Windows may say "Windows protected your PC": choose **More info**, then **Run anyway**. **To update**, close wisp and put the new `wisp.exe` over the old one. Your profiles stay.
