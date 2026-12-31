# Android accounts: faults to fix on the Windows PC

From a security review of accounts (2026-12-31, code at 45b2554) and a second model's check of it. All were found by
**reading** the code: nothing Android was built or run (the Mac it was done on has no Android SDK). Write the failing
test first.

## Fix before Android ships with accounts

**A4 (high): a replaced phone deletes profiles with changes it never sent.** `Account.kt`, `replaced()` (about line 332).
It removes every profile that has a `version`, no `unsent` mark and is not too big, even one used or changed since its
last send. Happens offline (`GET /state` fails before anything is marked `unsent`) and in a handover where `push()` fails
or takes over 40 s. Fix as the desktop does (`src/sync.rs`, about line 903): keep a candidate that is dirty or awake unless
reading it again gives the same hash. Do not just keep `!clean || awake`: profiles sent in a handover would then be on two
devices.

**A5 (high): sign-ins made after a sync are never sent once the profile sleeps.** `send()` marks an awake profile clean
(about line 459). Page loads and sign-ins call only `loginsChanged` (`Hub.kt` 828, 842), and `sleep()` (317) marks nothing,
so `push()` skips it. Example: open a profile, switch apps (that syncs), come back, sign in, sleep it, log out: the sign-in
is gone, with no warning. Fix: in `send`, create `clean` only when the profile is not awake, and call
`account.touched(name)` in `sleep()`.

**A2 (medium): a new account's recovery code is only in memory.** `Account.kt` (about lines 80-98). If Android stops the app
or the answer is lost, the code is never shown again. Keep a draft in a preferences file of its own (`signedIn` calls
`clearState()`, which wipes the account's), and show the code screen again at start. After a "name taken" answer, show the
code only if the data key matches the draft.

## Smaller

**A1 (low, but it breaks the proxy rule).** `Share.kt` (about line 97): a proxy Android cannot use, without the "lock" word,
gives an unlocked profile that goes direct. For a profile that already has a proxy, `Hub.kt` (about 574) also calls
`setProxy(None)`, which removes its lock. Fix: lock it whenever a proxy was meant and cannot be used; `["none"]` and no
proxy stay unlocked. No current writer makes such a record.

**A3 (very low).** `Hub.kt` (about 558 and `adopt()` about 498): a new proxied profile's folder exists a moment before its
lock is written. Make a hidden folder, put the lock in it, then rename it.

## Since the server changed (accounts/review)

A password change or a recovery now shuts the other logins: their saves get `409 {version: 0}` and they are told
`replaced`. From reading, Android keeps a profile that gets 409, but A4 applies when it is then replaced, so A4 and A5 come
first.

## Second review (2026-12-31, code at 0734eb0)

Also found by reading only; nothing Android was built or run. Line numbers are at 0734eb0; `Account.kt` unless another file is named.
The device tests named here go in `AccountTest.kt`, with its own server. Severity is the reviewer's judgement.

**A6 (high): after a lost answer, later changes are marked as backed up.** `take()`, lines 395-401. A `PUT` is stored but its
answer is lost, so `send()` marks the profile changed and `unsent`. The user signs in to a site and sleeps the profile. The next
`pull` sees the higher version, `sent` matches, and `note()` creates `clean` and deletes `unsent`. `push` then skips the profile,
so the sign-in is never sent, and `replaced()` or log out removes it. A rename made in between is lost from the account too
(`note` writes `name = got.name`, `local = folder`).
Test first: the server stores a `PUT` and drops the connection; add a cookie, sleep the profile, sync; the server's record must
hold the cookie. A second case renames instead.
Fix: on this path record only `id`, `version`, `hash`, `record` and `sealed`. Do not create `clean` (delete it), keep `unsent`,
and leave `name` and `local` as they are: `send()` then reads the profile, and clears `unsent` when nothing differs.

**A7 (medium): a profile deleted while it is being sent comes back.** `send()` line 483 and `deleting()` lines 220-224. The
screens work during a background sync. On a first send there is no `version` yet, so `deleting` records nothing; the `PUT`
lands, and the next `pull` adds the profile again. With a version, `gone` holds `id:v`, the `PUT` makes `v+1`, and line 376 takes
that for a change from another device. The same after a lost answer. A rename during the send leaves the renamed folder with the
old `version`, so its next save gets 409.
Test first: hold the server's answer to a `PUT`, delete the profile, answer, sync twice; it stays deleted here and is `gone` on
the server. Once for a new profile, once for one already saved.
Fix: after a successful `PUT`, look for the folder by its `id` file, not by name. If none is left, add `id:before+1` to `gone`;
if it was renamed, write the version there. For a lost answer, have `gone` also keep the `sent` hash, so that `pull` knows its
own upload and still deletes it.

**A8 (medium): storage that could not be written counts as put in place.** `place()`, line 251: `writeStorage(...) { end(true) }`
ignores how many sites took theirs. A hidden page that times out, a renderer that dies or a full quota still deletes `pending`.
The next read finds the site empty, `AccountRecord.storage` drops it, and the sign-in is removed from the account.
Test first: make one origin's write fail (a value over the quota); the profile must stay `pending`, and a sync must not remove
that origin from the record.
Fix: `end(n == got.storage.size)`. Do not do the same with cookies: WebView may refuse one for good. A site that can never take its
storage then keeps the profile closed, so tell the user which one and let them open it without it, keeping the record's copy.

**A9 (medium): a newer copy that arrives while logins are being placed is never placed.** `place()`, lines 243-247, against
`take()`, line 411. Writing storage takes seconds and the main thread is free meanwhile. A sync can then take a newer version,
which gives the profile a new empty engine and creates `pending` again. The older placement ends, deletes that `pending` and
opens the profile; the next send uploads it signed out.
Test first: start `place` with a slow storage write, take version v+1, let the first finish; the v+1 cookies must end up in the
profile and the server's record must keep them.
Fix: remember `sealed` (the version) when placement starts. At the end, if it changed, keep `pending` and place again before
running the waiting callbacks.

**A10 (medium): logging out without the server forgets deletions.** `logOut()`, lines 160-168. `gone` is not counted as unsaved,
and `clearState()` erases it. Delete a profile offline and log out while other profiles are clean: it comes back at the next login.
Test first: sync two profiles, stop the server, delete one, log out; the log out must ask first (`unsaved` is not empty).
Fix: when `round()` fails and `gone()` is not empty, list the deletions among the unsaved ("deleted profiles") before going on.

**A11 (low): an account profile with a proxy stops every profile on a WebView without proxy support.** `Hub.kt`, `applyRecord`
(line 558). `adopt` and import refuse such a profile because "its lock would stop every other profile here too";
`applyRecord` does not check `ProxyNet.supported()`.
Test first: with proxy support reported as absent, sync an account holding a proxied and a plain profile; the plain one opens.
Fix: skip the locked record on such a WebView without noting its version, and say why. Never add it without the lock.

**A12 (low): a kill between two writes empties a profile in the account.** `take()`, lines 410-411. `note()` writes `version` before
`pending` is created. If Android stops wisp between them, the profile looks complete but its engine is empty, and the next send
uploads it that way.
Test first: a unit test of the write order, or a test hook that throws between the two, then sync.
Fix: create `pending` before `note()`; for a record with no logins delete it after.

**A13 (low): a first backup can leave out a site's storage without saying so.** `logins()`, lines 531-533. A site that does not
answer is kept from the old record; on a first send there is none, `send` returns true and the profile is marked `clean`. Log
out then removes it. Sharing reports these sites; the account does not.
Test first: one origin that never answers on a new profile; the sync must report the profile as not saved.
Fix: if a silent origin has nothing in the old record, send what there is but leave the profile changed and name it as not saved.

## Records are now packed: what Android must do

Desktop and iPhone compress a record's JSON with raw DEFLATE (RFC 1951: no zlib header, no checksum) before sealing it
(`src/account.rs`, `seal_record` and `open_record`). Android seals and opens the plain JSON (`AccountCrypto.kt` lines 60-61), so
neither side can read the other's records. This covers profile records and the shared record of bookmarks, home page and search.

- Put it inside `AccountCrypto.sealRecord` and `openRecord`, so that `record()`, `pull`, `pullShared`, `send` and `pushShared` all
  get it. The key, the extra data `record <id> <version>` and the `WSA1` layout do not change. The data key is not packed.
- Pack with `Deflater(6, true)`; unpack with `Inflater(true)`. Java's documentation asks for one extra zero byte of input with
  `nowrap`. Loop until `finished()`; if `inflate` returns 0 and it is not finished, fail (cut off or bad), never spin. Call `end()`.
- Unpack at most 32 MB (33,554,432 bytes, `UNPACKED_MAX`): count while unpacking and stop, do not unpack first and measure
  after. Exactly 32 MB is allowed, one byte more is not. Fail with a `GeneralSecurityException`, so "nothing was changed" is shown.
- Do not send a record whose unpacked JSON is over 32 MB: the others could not read it. Treat it like a too-big one (`unsent`,
  named as not saved). The 6 MB limit (`MAX_RECORD`, line 473) stays and is measured on the sealed, packed bytes.
- `hash`, `sent` and the other comparisons stay on the unpacked JSON. A debug install that has unpacked `record` files or an
  account holding unpacked records cannot read them any more; log in with a new account.

Tests first, in `AccountCryptoTest.kt`, against `site/worker/account-vectors.json`: `record.packed` unpacks to `record.text`;
`record.sealed` and every `made[].sealed` (with its `version`) open to their `text`; what Android seals opens back; 32 MB opens and
32 MB + 1 fails; cut-off and unpacked input fail. Do not require the packed bytes to equal `record.packed`: compressors may
differ. An Android-made entry can be added
to `made`; `src/account.rs` (about line 567) expects exactly two entries, so raise that too, and run the desktop and iPhone tests.
