# wisp at 200+ profiles on one MacBook

Date: 2026-11-19. Status: plan, waiting for one decision (see "The decision").
Builds on `2026-11-19-macos-support-design.md`.

## The machine

MacBook Pro (MacBookPro18,1), Apple M1 Pro, 10 cores (8 performance, 2 efficiency), **16 GB RAM**,
103 GB free disk, process limit 2,666 per user. With macOS and everyday apps running, about
7 GB was in use when measured, so wisp can count on roughly **8 to 10 GB** if other heavy apps
are closed.

## What limits 200+

RAM, by a wide margin. On macOS every profile has its own WebKit data store, so every awake
profile is at least one web process of its own. Processes (about 200 to 250 for 200 profiles),
file handles and disk are nowhere near their limits.

Estimated cost of one awake profile (to be replaced by measured numbers in step 2):

| Kind of page | Per profile | Awake at once in ~9 GB |
|---|---|---|
| Light (static pages, simple dashboards) | 30 to 50 MB | 180 to 300 |
| Typical modern site | 100 to 200 MB | 45 to 90 |
| Heavy web app (mail, chat, social feeds, video) | 250 to 500 MB | 18 to 36 |

So "200+ awake at once" fits on this Mac only for light pages. For typical or heavy sites, 200+
profiles that are all logged in, with the right ones awake, is what fits. Asleep profiles
cost no RAM, keep their logins, and wake on their last page in a few seconds.

## The decision

What "run 200+" means decides how far the plan goes:

- **A. 200+ awake at the same time.** Needs light pages plus everything below, including lite
  mode, and still depends on the measured per-page cost.
- **B. 200+ logged-in profiles, as many awake as RAM allows (about 30 to 90 on typical sites),
  the rest asleep and one click away.** Fits this Mac comfortably with the same features.

The features are the same for both; A just leans harder on lite mode and the RAM numbers.

## Plan, in order

### 1. Finish the macOS port (from the earlier spec)

Mac glass look, window chrome, menu bar (an agent left an almost finished `src/mac/menu.rs` in its
worktree), and `wisp --selftest` so the real-window checks run on macOS.

### 2. Measure (before building the scale features)

Run `--bench` on the sites you actually use, at 10, 25, 50 and 100 profiles: RAM per profile,
CPU with all of them loaded, and where the free-RAM floor stops the run. This replaces the
estimates above and sets the defaults below. Needs you at the Mac, since windows open.

### 3. RAM-aware pool

- Today the pool has a fixed limit (default 30). Add a RAM floor next to it: whenever free RAM
  (`mem::available_kb`) drops under the floor (default 2 GB), the least recently used unpinned
  profile goes to sleep, checked after each load and every 10 seconds. wisp never pushes the Mac
  into swap.
- The fixed limit stays as an upper cap; a value of 0 means no cap, the floor decides.
- **Pinned profiles** never go to sleep automatically (only by hand).

### 4. Cheaper awake profiles

- **Lite mode per profile:** a second WebKit rule list that blocks images, media and web fonts,
  and third-party scripts, using resource-type and load-type rules. Turned on per profile from
  the sidebar. Expected to cut heavy pages a lot; step 2's bench measures by how much.
- **Hidden means quiet:** when a profile is not the visible one, its media is paused and muted
  by an injected script, and WebKit's own hidden-page timer throttling applies.
- **Disk cache trim:** when a profile goes to sleep, its disk cache is removed (cookies, local
  storage and logins stay), so 200+ profiles do not fill the disk.

### 5. Start-up and switching at scale

- wisp remembers which profiles were awake and pinned. On launch it wakes them in priority order
  (pinned first, then most recently used), at most 3 loading at a time, so start-up does not
  freeze the Mac.
- Waking a sleeping profile when RAM is at the floor first puts the least recently used one to
  sleep.

### 6. Sidebar for 200+

- Quick switcher (Cmd+K): type to jump to any profile; arrow keys and Enter.
- RAM gauge instead of the "awake / limit" bar: wisp's total footprint and the Mac's free RAM,
  with the floor marked.
- Row actions: pin, lite mode, sleep, rename, delete. Pinned and lite shown as small marks.
- "Sleep all except pinned" in one click.
- Per-profile RAM is not shown: macOS does not say which web process belongs to which profile
  without private API. The gauge shows the total; the bench gives the average.

### 7. Stress at 200

The earlier stress plan, sized up: 200 profiles with the pool churning, the bench to the RAM
floor on your sites, a one-hour soak at the measured awake count, crash recovery with many
awake, and start-up time with 200 profiles and the awake set restored.

## Parallel work (one agent per file, as in the first round)

Contract fixed first by the orchestrator (new IPC messages and sidebar state):

- Sidebar to Rust: `pin:<name>`, `unpin:<name>`, `lite:<name>`, `unlite:<name>`, `sleepall`,
  `floor:<MB>`.
- Rust to sidebar: `render(all, live, active, address, max, extra)` where `extra` is
  `{ pinned: [...], lite: [...], wispMB, freeMB, floorMB }`.
- Per-profile flags stored as empty marker files `pinned` and `lite` in the profile's folder.

Then in parallel:

| Agent | Owns | Work |
|---|---|---|
| Pool | `src/pool.rs` (new, pool logic moved out of `App`) | RAM floor, pins, priority wake, staggered start |
| Lite | `src/rules.rs`, `src/mac/adblock.rs` | second rule list, per-view apply and remove |
| Quiet | `src/mac/quiet.rs` (new) | pause and mute on hide, cache trim on sleep |
| Sidebar | `src/ui.html` | switcher, gauge, row actions, marks |
| Tests | `src/selftest.rs` | selftest additions for pins, floor, lite |

Linux keeps working: pool, pins and the sidebar are shared; lite mode and quiet start on macOS,
and Linux gets lite mode through the same rule format afterwards.

## Risks

- The per-page cost is the whole game, and it is not measured yet (step 2).
- Lite mode breaks some sites' layout (no web fonts, no third-party scripts); it is per profile
  for that reason.
- Sites may log out or flag accounts that are woken and slept often; pinning is the answer for
  those.
- 16 GB is fixed. If A is the goal and the bench shows typical-site costs, the honest answer is
  fewer awake profiles or a Mac with more RAM.
