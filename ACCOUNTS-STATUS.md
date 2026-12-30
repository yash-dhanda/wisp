# iPhone accounts: where this stands (30 December 2026)

Branch `ios/accounts`, worktree `/Users/yash/wisp-work/accounts`, cut from `next` at `ae99ddd`. Nothing is pushed or merged. The work is
**not finished**: the sync is built and tested, the screens are built but not walked through, the whole scheme was never run.
The spec in this worktree is older than the one in `/Users/yash/wisp/docs/superpowers/specs/2026-12-30-accounts-design.md`; the newest one counts.

## Done

- `ios/Wisp/Account.swift`: keys, recovery code, sealed records, the API (strict about every reply), the Keychain item.
- `ios/Wisp/Sync.swift`: the small functions that decide what to pull, send and remove, and the account's files in a profile's folder.
- `ios/Wisp/AccountKeeper.swift`: who is logged in, timers, background, the sync, handing over, log in and out, passwords, delete account.
- `ios/Wisp/HubAccount.swift`: reading a profile, putting a fetched one in place out of sight, lazy placing at first opening.
- `ios/Wisp/Views/AccountView.swift`: the gate, first start, make account, log in, forgot password, code, joining, moved, the part in Settings.
- `ios/accounttest.sh`: starts a local Worker on 8802, runs `AccountWorkerTests`, stops it. **The script itself was never run.**
- Tests: `AccountKeysTests`, `SyncTests`, `HubAccountTests`, `AccountPagesTests` (real WebKit), `AccountWorkerTests` (real local Worker),
  `AccountServer.swift` (the server in the test's process, with odd answers), `WispScreens/AccountScreens.swift`.

Shared files changed: `Hub.swift` (gate in `wake` and `restore`, `fill`, `remove`, `touch` calls, `hushed`, `openBehind`), `HubAds.swift`,
`HubSharing.swift` (`pack` of a profile that waits, gate in `adopt`, `inEmptyPage` not private), `Profiles.swift` (delete moves the folder
away first), `Share.swift` (a proxy that cannot be read now locks, also from a share link), `WispApp.swift`, `SettingsView.swift`, `project.yml`,
and the three older screen tests. The menu in `BrowserView.swift` is not touched.

## Tested, on the iPhone 18 Pro Max simulator (iOS 27.3)

Each class or test passed the last time it ran, but **not all together on the last code**.

| | Last result |
|---|---|
| `AccountKeysTests` | 7 of 7 |
| `SyncTests` | 15 of 15, before the last changes to `Account.swift`, `AccountKeeper.swift` and `HubAccount.swift` |
| `HubAccountTests` | the last whole run was 31 of 33; both failures were fixed and passed alone. Three tests were added later and passed alone |
| `AccountPagesTests` | 6 of 6 |
| `AccountWorkerTests` | 3 of 3 against a Worker started by hand, before the last changes to `Account.swift` and `HubAccount.swift` |
| `AccountScreens` | **fails**, see below |

Measured: 300 profiles arrive in 12 s; storage of 40 sites is placed in 2 s and read in 4 s.

## "Never lose or leak profiles", rule by rule

Tests are in `HubAccountTests` unless named.

| Rule | Followed | Test |
|---|---|---|
| Removed only after log out or 200 with exactly "replaced"; never for 401, 404, 5xx, timeout, unreadable | yes | `testNoOddAnswerRemovesAnything` (22 answers in 4 places) |
| A replaced device first sends what the server never had | yes | `testNotWaiting`, `testReplacedWithProfilesThatCannotBeSent` |
| Too big: named, stays, log out needs a second yes | yes | `testTooBigIsNamedAndStays`; the second yes is only in the view, not tested |
| Saved only for 200 with the version sent; every other reply a JSON object with its fields | yes | `testA200ThatIsNotTheAnswerIsNotSaved`, `testEveryOtherReplyMustBeTheServers` |
| A 409 is not sent; what is not sent stays when replaced | yes | `testAConflictIsNotSentWhenReplaced`, `testAConflictIsNamedAtLogOutAndSettledByTheNextSync` |
| Id and version belong to one data key | yes | `testAnAccountDeletedElsewhereAndItsNameTakenAgain`; on the Worker `testTheSameNameWithAnotherKey` |
| An id that is not listed is new | yes | `testAnIdTheServerDoesNotListIsNewToIt` |
| A list counts only whole and valid | yes | `testAListThatCannotBeReadChangesNothing`, with an unsent change |
| Waiting logins outlive their key, never dropped silently | yes | `testWaitingLoginsOutliveTheirAccount`, `testAWaitingRecordThatNoKeyOpensIsNamedAndNeverDropped`, `testStoppedAnywhereWhileMovingToAnotherAccount` |
| Stopped between any two steps | yes | the five `testStoppedAnywhere…` |
| A proxied profile never goes around its proxy; lock first | yes | `AccountPagesTests`: through the proxy, dead proxy, missing proxy. **The leak tests were not run** |
| Nothing secret in a log | by reading the code | only `testNothingSecretIsDescribed` |

## Not done, not tested

- The whole Wisp scheme, `ios/leaktest/run.sh`, `ios/accounttest.sh`: not run.
- The two simulators as two devices (arrives signed in to a local page, the first one loses it): not written. Two phones in one process are tested.
- Dark and very large text: not looked at. Only first start and "Make an Account" were seen, in light. No other new screen was looked at.
- `ScreensTests`, `DnsScreensTests`, `UpdateScreens` got an account of their own; not run since. In `UpdateScreens` the sign-up is new.
- Timers, the 30 seconds in the background, and the three-second look at the server at start have no test.
- Android's version was not compared: `origin/android/accounts` is not here.

## Known problems

- **Make an Account in the screen tests:** the first "New password" field keeps one character of what is typed; the second takes all 13.
  So the form says the password is too short. The cause is not known: it may be iOS's own password suggestion in the simulator, or a real
  fault of the form. Type into it by hand before trusting it.
- `HubShareTests.testACopyWhoseProxyStayedBehindLoadsNothingUntilToldTo` fails, and fails the same on `ae99ddd` without this work
  (12 of 12 on the iPhone Air): a cookie without an end date is gone after the proxy is taken off. Not looked into.
- The name of a real iPhone is just "iPhone" to apps since iOS 16, so "You logged in on iPhone" is all it can say.

## Next step

1. Find out why the first new-password field keeps one character: `AccountScreens/testTheCodeAndProfilesWithoutAnAccount`, `fill` in
   `ios/WispScreens/AccountScreens.swift`, `NewPasswordFields` in `AccountView.swift`.
2. Then `AccountScreens` in light, dark and large text; look at the pictures; the three older screen tests.
3. The two-simulator run, `ios/accounttest.sh`, the whole Wisp scheme, `ios/leaktest/run.sh`.

Simulators used: iPhone 18 Pro Max `F825CE14-D3B6-4DE0-A3BA-4038ABE63F30` and iPhone Air `93E29493-0BF2-450F-89E6-6B7DCB670690`, both left on.
Not the 15, 16, 17, 17 Pro or 17 Pro Max: `ios/screens.sh` uses those.
