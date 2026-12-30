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
