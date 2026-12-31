# wisp accounts: design

Yash's decisions, 2026-12-30: everyone needs an account; username, password and a recovery code, no email; all profiles
belong to the account and arrive signed in on a new device; one device at a time; sync at login, at logout and with a Sync
button (changed 2026-12-31: **profiles stay on the device until they are backed up**, so that 800 accounts fit Cloudflare's
free daily traffic); people who use wisp today are asked to make an account and their profiles move into it; a warning says that sharing
the account hands over every profile. The server keeps the profiles; pages still open on the device.

## What the user sees

**First start, no profiles.** "Log in" and "Make an account". wisp does not open without one.

**First start after the update, profiles already here.** "Make an account to keep using wisp. Your N profiles move into it, and
you can log in with the same username and password on your other devices." Also "Log in" for someone who already made one
elsewhere: the profiles here join that account; one whose name is taken there is renamed here to "-2" first, then sent. Nothing is deleted or changed on this device
until the server has it.

**Make an account.** Username (3 to 32 of a-z, 0-9, . _ -, starting with a letter or digit; capitals are made small), password
(10 characters or more) typed twice, then the recovery code, shown once, with Copy, and a tick "I saved it" before going on.

**The warning**, on both screens, not hidden behind a link: "Anyone who logs in to this account gets all your profiles, already
signed in to your sites. Do not share it." To hand over one profile, use Share.

**Settings, Account:** username, this device's name, when it was last backed up, Back up, Change password, Log out, Delete account.

**Back up.** wisp backs up only when something changed: at the Back up button, when the user closes or leaves wisp (iPhone:
going to the background; Mac and Windows: quit), and at login and logout. Nothing runs on a timer, and nothing when a profile
goes to sleep. Settings shows when the last backup was, and names what is not backed up: "until then it is only on this device".

**Log out:** backs up, then removes the profiles from this device. If the backup fails: "These profiles have changes that are not
saved: ..." with Try again, Log out anyway, Cancel.

**Delete account** erases it from the server and leaves the profiles on this device, which then asks to make an account again.

**Logging in elsewhere** takes over at once and gets the last backup. The login screen says: press Back up on your other device
first. The old device learns it when wisp is next opened or comes to the front there (one `GET /state`), says "You logged in on
<device>, so your profiles moved there.", and:

- removes the profiles that are in the account unchanged;
- keeps, and names, those changed since the last backup (compared by content, open pages too);
- adds to the account those never backed up (new record ids only: it cannot overwrite anything).

When the user logs in there again, a profile that was signed in since its last backup and now differs from the account's newer
copy is kept beside it under another name (`work-2`); the account's copy keeps the name. If the device had given it a proxy, both
are locked to need one. One deleted elsewhere meanwhile is kept and is new to the account again. Bookmarks added or removed since
the last backup are applied on top of the account's.

**Forgotten password** (Yash, 2026-12-31): the recovery code and a new password log this device in **at once**. It does not wait
for the other device, which is shut out: it saves nothing more, and keeps what the account does not have. The screen says that
what the other device had not backed up is not in the account.

**What does not travel**, said on the login and logout screens in one line: downloads, and sites that keep their login in
IndexedDB (WhatsApp Web, for one); they ask to sign in again. Sites may also ask when a login appears on another kind of device.

**No network, server down:** a device that is logged in keeps working and backs up later. Only making an account and logging in
need the server.

## Never lose or leak profiles

- Local profiles are removed only after the user logs out, or after the server answers `GET /state`, over TLS, with status 200
  and exactly `"state":"replaced"`. Never because of a 401, 404, 5xx, a timeout or an answer that cannot be read: then wisp
  keeps everything, works on, and says it could not sync ("Log in again" for a 401).
- Before removing, a replaced device sends profiles the server has never had (new record ids). The server takes those.
- A profile that could not be sent (over 6 MB) is not removed silently: it is named, and log out needs a second yes.
- "Sent" means the server answered 200 with `{"version": <the one sent>}` for this content, or already has it. A 200 with anything else, such as
  a Wi-Fi login page, is not an answer: every reply that is not a record's bytes must be a JSON object with what the table below promises. A 409 is not sent: the next backup settles it, and until then
  the profile counts as not saved. One that is still not sent when the device is replaced stays.
- `account_id` and version belong to one `data` key, not to a username: an account can be deleted and its name taken again. When a login or
  a new account brings another `data` key, every profile here is new to it: a new id, version 0. So is a profile whose id is missing from
  `GET /records`, which lists deleted ones too.
- A list of records counts only with status 200 and a `records` list whose every entry has a valid id and version. Anything else ends the
  sync with nothing changed: an unreadable answer must not look like an empty account.
- The shared record is never deleted by a wisp and never goes back. A server that leaves it out, calls it deleted or
  lists a lower version than the device has seen is not believed: the device takes nothing, sends nothing (sent as
  version 1 it would forget what it has seen), keeps its copy and says so. A device that never saw the record cannot
  tell an old copy from a new one.
- Bookmarks, home page and search (the shared record) follow the same rules as a profile: when they could not be saved, log out names them and
  asks, and a replaced device keeps them.
- Logins that wait sealed for a profile's first opening can only be read with the old `data` key. Before that key goes (another account,
  delete account), open them and put them in place, or seal them again so that they stay readable. Never drop a waiting record that
  cannot be opened without saying so.
- Nothing about the account, a key, a cookie or a profile name goes in a log or an error message sent anywhere.
- Account requests go straight from the device to browser.yashnas.xyz over TLS, not through any profile's proxy: they belong to
  the device, not to a profile, and hold nothing readable. No site is contacted. A profile with a proxy arrives locked: it
  loads nothing until its proxy is in place (the share format's "lock").

## Keys

All hashes are SHA-256. `HKDF(key, info)` is HKDF-SHA256 with an empty salt and 32 bytes out. Text is UTF-8.

- `user` = the username, trimmed, lowercase.
- `root` = PBKDF2-HMAC-SHA256(password in Unicode NFC, salt = "wisp account 1:" + user, 600,000 rounds, 32 bytes).
- `auth` = HKDF(root, "wisp auth"), sent to the server to log in. `wrap` = HKDF(root, "wisp wrap"), never sent.
- `data` = 32 random bytes, made with the account. Everything is locked with keys from it. A new password does not change it.
- `recovery` = 20 random bytes, shown as 32 characters of Crockford base32 (0-9 A-Z without I L O U), in 8 groups of 4 with "-".
  Reading it back: ignore case, spaces and dashes; I and L are 1, O is 0.
- `recovery_auth` = HKDF(recovery, "wisp recovery auth"); `recovery_wrap` = HKDF(recovery, "wisp recovery wrap").
- `wrapped` = seal(wrap, data, "wisp data key"); `wrapped_recovery` = seal(recovery_wrap, data, "wisp data key").
- `seal(key, plain, extra)` = "WSA1" + 12 random bytes (nonce) + AES-256-GCM ciphertext and 16-byte tag, with
  extra data "WSA1" + extra.
- A record's key = HKDF(data, "wisp record " + id); its extra data = "record " + id + " " + version (decimal). So the server
  cannot swap records or pass an old version off as a new one. A device refuses a version lower than one it has seen.

`site/worker/account-vectors.json` has an example of each step. Every platform tests against it.

The server stores SHA-256(auth) and SHA-256(recovery_auth). It can read the username, the device names, and the number, sizes
and times of records. It cannot read a profile's name.

## Records

A record's id is 32 lowercase hex digits (16 random bytes), kept in the profile's folder as `account_id`, so a rename keeps it.
Its content is the JSON of a shared profile ("WSP1", see `Share.kt`, `Share.swift`, `share.rs`), whole: logins, site storage,
history, proxy with password, device look, flags, plus these when set (strings, like the others): `ads_on` (sites, one a line),
`home` and other per-profile settings a platform has.

**Unknown keys are kept.** A platform that reads a record must store the top-level keys it does not know and write them back
unchanged, or a day on the iPhone would erase what Android knows about a profile. The same goes for words in `flags` it does not know, for
a setting it cannot use, and for a proxy it cannot read (the profile then stays locked).

**Site storage has to be asked for origin by origin** on every platform. Ask the sites in the history, the domains of the cookies, the
origins the record already has, and what the web view lists. An origin that could not be read, or was not asked because there are too many, keeps what the record had.

The record with id `00000000000000000000000000000001` holds what is not of one profile, as JSON: `{"wisp":"1","bookmarks":[[url,title],...],
"home":"...","search":"..."}`, with the same rule for unknown keys. `search` is "google" or "duckduckgo"; `home` is there only when set. Things about the device itself (memory limits, DNS, data
counts, update checks) are not synced.

**Packed.** What is sealed in a record is its JSON compressed with raw DEFLATE (RFC 1951, no zlib or gzip header; Apple's
`zlib` algorithm is this), every record, the common one too. A reader stops at **32 MB** unpacked and takes nothing; a writer
does not send more than that, and names the profile as too big. `site/worker/account-vectors.json` holds records made by
several compressors, and every platform opens all of them.

Limits: 6 MB a record as sent (packed and sealed), 2,000 records; no size limit on an account. A full server answers 507.

## Server

`site/worker/account.js`, under `https://browser.yashnas.xyz/api/account`. One Durable Object per username. Bodies and answers are JSON,
binary values in it base64url without padding; a record's body is the sealed bytes. Errors: `{"error":"words for the user"}`, sometimes with
`"code"`. Signed-in requests carry `X-Wisp-User: <user>` and `Authorization: Bearer <session>`. The username is never in an address.

| Request | Body | Answer |
|---|---|---|
| `POST /new` | user, auth, recovery_auth, wrapped, wrapped_recovery, device | 201 `{session}`; 409 `code:"taken"` |
| `POST /login` | user, auth, device | 200 `{session, wrapped, state, other}`; 403 `code:"wrong"`; 429 |
| `POST /recover/open` | user, recovery_auth | 200 `{wrapped_recovery}`; 403 `code:"wrong"` |
| `POST /recover` | user, recovery_auth, auth, wrapped, device | as login, but always `active`; the password is now the new one and every other session is shut out |
| `GET /state` | | 200 `{state, other}`; writes nothing |
| `POST /release` | | 200; this device logged out |
| `POST /password` | old_auth, auth, wrapped | 200, also when `auth` and `wrapped` are the account's already (the request sent again after a lost answer); 403 `code:"wrong"` |
| `GET /records` | | 200 `{records:[{id, version, size, at, gone}]}` |
| `GET /records/<id>` | | the bytes, `X-Wisp-Version` |
| `PUT /records/<id>` | sealed bytes, `X-Wisp-Version: <the new version>` | 200 `{version}`; 409 `{version}` when it is not one more than the server's; 413 |
| `DELETE /records/<id>` | `X-Wisp-Version` as above | 200; the record stays listed as gone |
| `DELETE /` | auth | 200; everything is erased at once |

**States of a session.** `active`: the one device. A login makes its session `active` at once. `replaced`: another device
logged in since; `other` says which and when. Unknown sessions get 401. A replaced session may only `GET /state` and `PUT`
version 1 of an id the server never had (a "no" for one it was sending means that it arrived: nobody else writes its ids).
A new password, by `/password` or `/recover`, shuts out every other session: it hears `replaced`, and every `PUT` of its gets 409
`{version: 0}` ("not saved"), so it keeps what the server does not have.

Ten wrong passwords lock login for 15 minutes. Wrong recovery codes are not counted, and a code works during the lock (it is 160
random bits, and a stranger must not be able to lock the owner out of both ways in). Devices that are logged in are not affected: changing the password
and deleting the account count their wrong passwords apart, ten and 15 minutes of their own. A device that was replaced or
shut out has a request allowance apart from the one device's. Requests without a session are limited
per address (10 a minute, 3 new accounts). Requests that carry one, real or made up, are limited per address before the account is asked (3,000 a
minute: a backup or restore is one request a profile).

## The device's side of a backup

Per profile it keeps: `account_id`, the version it has, and a hash of the content at that version.

A look (wisp opened or brought to the front): `GET /state`, nothing else. replaced: see above.

A backup, in this order:

1. `GET /state`.
2. `GET /records`. For each one with a higher version than here: fetch, check, put in place (kept beside, as above, if this one was
   signed in since its last backup). A gone one removes the profile here, unless it was signed in since. A changed local profile
   whose content equals the server's just takes the version (a lost answer).
3. Send every profile whose content hash differs, new ones as version 1, deleted ones as DELETE.

After a failed backup nothing is retried by itself; the next button press, close or leave does it. A login's first download is
retried until it is through, waiting longer each time, 5 minutes at most. A failed look is retried the same way.

Reading a profile's storage can open hidden pages, so a backup reads only profiles used since the last one and those that are open. A fetched
profile is put into its web view the first time it is opened; until then the sealed record waits in its folder, so logging in with
hundreds of profiles is quick. A backup never closes or reloads the page on screen, unless its profile was changed elsewhere.

The session and `data` are kept like the platform's other secrets (Keychain on iPhone and Mac, Keystore on Android, DPAPI on Windows),
on this device only, never in a backup.

## Order of work

Server and vectors, then iPhone, desktop (Mac and Windows) and Android against a local server. Going live (deploying the
Worker) and each release need Yash's yes. The Worker must be live before any app that needs an account is released.
