# Android: known faults to check on the Windows PC

The faults under "Found and not changed" in `HANDOFF.md`, looked for in `android/` at 4b144e3. **Found by reading only**:
nothing Android was built or run. Write the failing test first. Paths are under `android/app/src/main/java/app/wisp/`;
tests are device tests in `androidTest/java/app/wisp/`.

## Status (2026-12-31)

Fixed on `next`, each with a device test that failed first: H1, H2, H3 (the phone's side), 4, 3, 1, E1, and A-1, A-2, A-3 of the
Codex review. Items 2 and 5 were not present. Below is the list as it was found.

Left open:

- H2 for the shared record (bookmarks, home page, search): its id is fixed, so a server that leaves it out once can still serve an
  older copy over it.
- Item 3: the server can now reserve a link (`reserve`, `finish`, `release`); the phone still uses `take` and keeps the bytes itself.
  A download cut off after the server answered is still lost.
- Item 3: the second try after logins could not be placed has no test (nothing here can make WebView refuse on demand).
- A-1 is tested by looking at what is on disk while the upload waits, not by stopping wisp.

| # | Fault (as on desktop or iPhone) | Android |
|---|---|---|
| 1 | Killed during "Log out anyway": profiles join the next account | Yes, a narrow window. Fix it. |
| 2 | A profile refused by a full account is later called "too big" | No. |
| 3 | A share link is spent even if adding the profile fails | Yes. Fix it. |
| 4 | A page replaces the share link that waits for a yes | Yes, and worse. Fix first. |
| 5 | A proxy changed while another profile's logins move | Not found. A related fault is at the end (E1). |

Order: 4, 3, 1, E1.

## 4. A page can replace, or throw away, the share that is waiting

**Where.** `Engine.kt:324` hands any main-frame navigation to a share link (a script or redirect too, no tap needed) to
`Hub.onShareLink` (`Hub.kt:881`), which calls `Sharing.offer` when the profile is on screen. `offer` (`Sharing.kt:313-320`)
always does `waiting.clear()` and `following()` (`Sharing.kt:323-328`), which replaces `incoming` and raises `gen`. The page
keeps running behind the dialog.

**Triggers.** A page on screen does `location.href = "https://browser.yashnas.xyz/p/#..."`:

- before "Open": the dialog looks the same, and the user opens the page's link instead of their own;
- while "Opening...": `fetch` drops its result (`Sharing.kt:350`, `me != gen`), and the server has already deleted the share;
- at "Add profile": the fetched profile (`incoming.got`) is gone, and its link is spent.

`setPending` (`Hub.kt:630`, a link from another app), the address box (`Hub.kt:613`) and the import dialog also go through
`offer`, so a second link from the user throws the first away the same way.

**Failing test** (`AppTest.kt`, with `Stage`): share two profiles. `offer(A)`, `fetch()`, wait for `shareIn.got`; then in
`main { }` call `hub.onShareLink(<profile on screen>, B)`. Expect `shareIn.got` still to be A's. It is null today. A second
case calls `onShareLink(B)` before `fetch()` and expects A's profile after it.

**Fix.** A link from a page (`onShareLink`) is ignored while `incoming` is not null (still swallowed, so the page does not
load it). A link from the user is added to `waiting` (and `total`) while one is waiting, instead of replacing it.

## 3. A share link is spent even if adding the profile fails

**Where.** `Sharing.fetch` (`Sharing.kt:334-355`): `/take` deletes the share on the server, and what came back is held only in
memory (`incoming.got`; `link` is set to null).

**Already right:** when `Hub.adopt` throws, `accept` keeps `got` (`Sharing.kt:364`) and "Add profile" can be pressed again.

**Still lost:**

- wisp is stopped before "Add profile" succeeds. The sure case: `adopt` refuses a locked profile on a WebView without proxy
  support (`Hub.kt:500`); updating WebView, the only way on, ends wisp.
- the logins cannot be placed (`Sharing.kt:366-374`): `end()` calls `following()`, so `got` is dropped. That covers the
  `catch`, cookies WebView refused and site storage it could not write. wisp being stopped during the writing does the same.
- `SharedProfile.open` fails with "Update wisp" (`Share.kt:66`): the bytes are dropped.

A download cut off after the server answered cannot be helped by the phone alone.

**Failing test** (`AppTest.kt`): share a profile with `locked`, set `ProxyNet.without = true`, `offer`, `fetch`, `accept`
(it fails as it should). Then make `Sharing(app, app, hub)`, as after a restart, and expect `incoming?.got` to be that
profile. It is null today.

**Fix.** As soon as `/take` answers, write the sealed bytes to a file of the app's own, with the key sealed by `Vault`
(`ProxyStore.kt:15`). Read it back at start and show the dialog again. Delete it only when the logins are in place or the user
taps "Throw away". When placing fails after `adopt`, keep the dialog, and on a second try write into the profile already
made instead of adopting another. This adds a local file only, nothing to a backup or account record.

## 1. Killed during "Log out anyway", the profiles stay and can join another account

**Where.** `Account.logOut` (`Account.kt:187-199`) sends `/release` (line 197) and only then removes the profiles and calls
`clearState()` (line 198). Nothing on disk says that a removal is under way.

**Trigger.** Android stops wisp after the server has taken the release and before the removals on the main thread are done.
At the next start the session is still saved; the first request gets 401, so wisp says "Log in again. Your profiles are still
on this phone." Logging in to **another** account finds a different data key, `signedIn` unlinks every profile
(`Account.kt:336`, `368-371`), and they are sent to that account. The same window is there for a normal log out, and then
profiles already saved in the first account are copied into the second.

A second effect: a profile still waiting for its logins (`pending`) is not unlinked (`Account.kt:369`), and its `record` cannot
be opened with the new key.

**Failing test** (`AccountTest.kt`): add a hook like `noted` (`Account.kt:289`), called between lines 197 and 198, and let it
throw. Account A with "work", `logOut(force = true)`, then log in as account B and sync.
B's records must not hold "work", and "work" must be gone from the phone. Today it is in B. The throw leaves the same files on
disk as a kill.

**Fix.** Before `/release`, `commit()` a mark in the `account` preferences with the names being removed. At start
(`Account`'s `init`, posted to the main thread, since `Hub` is still being built) and at the top of `signedIn`, finish the
removal when the mark is there, then `clearState()`, which also clears the mark.

## 2. Full account: not present

`send` (`Account.kt:643-650`) handles 413 by marking the profile `unsent`, and the reason is not stored. Android has no "too
big" mark that could come back later; the screens say "Not saved: name" and "Only on this device until backed up".

Small gap, not this fault: the user is not told that the account is full (the server's words are dropped at line 649).

## 5. Proxy change while logins move: not found

`Hub.setProxy` (`Hub.kt:992`) changes the app-wide WebView override. It does not restart WebView or touch another profile's
data, and the hidden storage pages load nothing from the network (`ProfileData.kt:116`, `136-137`). Not run.

## E1. Also seen: a profile renamed or deleted while its logins are being placed comes back empty

**Where.** `Hub.open` (`Hub.kt:263-267`) waits with `account.place(name) { if (!account.pending(name)) open(name) }`. After a
rename or delete, `pending(old)` is false, so `open(old)` runs, and `wake` calls `profiles.create(old)` (`Hub.kt:284`).

**Trigger.** Open a profile whose logins are waiting and have much site storage (each site takes a moment), and rename or
delete it in the switcher before it opens. An empty profile with the old name appears, without the old proxy or lock, and it
is backed up as a new one. A rename by a sync during the wait (`take`) takes the same path.

**Failing test** (`AccountTest.kt`, as `aNewerCopyThatArrivesWhileLoginsArePlacedIsPlacedToo`): a waiting profile with 200
sites, `hub.open("work")`, then at once `hub.rename("work", "job")`; wait; `profiles.names()` must be `["job"]`. Also with
`delete`.

**Fix.** In the callback, return when `!profiles.exists(name)`. Check too that a renamed profile's `pending` mark stays (it
does by reading, `Account.kt:316`), so that `job` is placed when opened.

## Not looked at

The two flaky tests in `HANDOFF.md` are desktop tests (`--apptest`, and a Rust test seen on the PC's GNU toolchain). The 10 s
quit limit is the desktop's; wisp sets no such limit in `Account.foreground` (`Account.kt:233-243`).

## From the wider review of 2026-12-31 (read only, verify first)

**H1, HIGH: a proxied profile can lose its proxy.** Phone A backed up `work`, then gets a proxy on it without backing up;
phone B takes over, changes anything but a sign-in in `work`, and backs up; A logs in again. `replaced()` keeps `work`,
`pull()` sees a newer version, `signedInSince` is false, so `take()` overwrites it (`Account.kt` about 505-512) and
`Hub.applyRecord` (about 577) calls `setProxy(name, ProxySpec())`, removing proxy and lock. `work` then loads directly.
Test in `AccountTest`. Fix: if the local profile is not clean, has a proxy, and the incoming copy has none and no lock,
keep proxy and lock, as desktop `proxy_stays` does.

**H2: an old record can replace a newer profile (needs a hostile server).** An id missing from `GET /records` is handled with
`forgetSaved` (`Account.kt` about 461 and 365), which keeps the id; the spec, Swift and Rust give a new one. Omit a profile
once, let the phone upload it again as version 1, then serve the old version 7 bytes: they overwrite a clean sleeping profile.
Fix: write a fresh id there, as `AccountKeeper.exchange` does.

**H3: a lost answer to Change password.** The retry sends the old password (`Account.kt` about 158-165) and is told it is
wrong. A server change is being made for this; the phone should also try the new password when the old one fails.

## Account and share checks from the Mac handoff

- **Bookmark deletion after takeover.** Back up A and B, remove A offline, and on the second device add C and back up before the first device signs in again. Expect B and C. `Account.pullShared` skips the three-way merge when joining and calls `applyShared(..., merge = true)`. The first phone can pick A up again from the newer server copy. Repeat with A as the only original bookmark.
- **Share preview and failed imports.** The Worker supports `reserve`, `finish` and `release` for desktop and iPhone. Android still uses `take`. When porting, keep a link usable if the receiver dismisses the preview or adding the profile fails. Verify an older client waits during a reservation and that retrying a lost finish response leaves one local profile.
- **Malformed records.** Validate the types of cookie, storage, history and bookmark rows before applying a newer account record. Check that a malformed record leaves the current profile and any proxy lock intact.
