# Putting accounts online

**This was done on 2026-12-31** (Worker version 3cfac229, then 2b4574cb the same night; see [HANDOFF](HANDOFF.md)). The website
files online are still `master`'s. What follows is kept for the next deploy. Where it expects the server to have no accounts yet,
it says so.

The same Worker (`wisp-site`) at the same address got one new Durable Object (`Account`, migration `v2`), three account rate limits
and `/api/account`. Share links keep their storage (`Share`, migration `v1`) and their limits. The newer desktop and iPhone clients reserve a link when they open it and confirm it after adding the profile; a reserved link stays with that first
receiver until it runs out. Older clients use the original take endpoint. Rate limits count an IPv6 network (/64) as one sender.
**A deploy also replaces the whole website** with what is in `site/public`.

The numbers below were measured with `wrangler` 4.177.0 on this computer only, not on Cloudflare.

## Decide first

- **Plan.** It works on Workers Free (the config uses SQLite storage, the only kind Free has). Free has daily limits, and
  past them Durable Object requests fail, **share links too**
  ([pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)):
  - 5 GB stored in all. wisp sets no size limit on an account (see "Decided by the owner").
  - 100,000 requests and 100,000 rows written a day. Nothing runs on a timer: see "What the apps ask for" below.
- **Who may sign up.** Anyone who can reach the address can make an account (3 a minute per address).
- **iPhone file.** If `dist/wisp-ios.ipa` exists, `site/build.py` puts it on the public website.
- **Order.** Deploy this before releasing any app that needs an account.

## What the apps ask for

Counted on the local server, 20 profiles of 60 KB in the account. "Object requests" are calls of the `Account` object,
which Cloudflare counts on its own; a save makes two (one before the body is read).

| What happens | Requests | Object requests | Rows written |
|---|---|---|---|
| wisp is opened or comes to the front | 1 | 1 | 0 |
| A backup with one changed profile | 3 | 4 | 5 |
| Each further changed profile, deleted profile or changed bookmarks | +1 | +2 (delete: +1) | +4 new, +5 changed; a 6 MB one 15 |
| A backup from a phone with nothing changed and no page open | 0 | 0 | 0 |

So a device that is opened 10 times and backs up 5 times with 3 changed profiles each makes about 50 object requests and 75
rows a day. 800 such accounts use about **40,000 of the 100,000 object requests and 60,000 of the 100,000 rows written** (the
budget is 125 of each per account a day). Rows read (about 10 a request, plus one per profile listed) are far from their limit of
5,000,000.

## Does it fit the Free plan (about 800 accounts)

Yes for CPU and requests. **Storage runs out first** if accounts are big, and that depends on how much people keep.
Limits read on 2026-12-31: [Workers](https://developers.cloudflare.com/workers/platform/limits/),
[Durable Objects](https://developers.cloudflare.com/durable-objects/platform/limits/),
[Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/).

| Free limit | | 800 accounts |
|---|---|---|
| CPU, the Worker | 10 ms a request (occasional overruns are tolerated) | under it, see below |
| CPU, the Durable Object | 30 s a request | far under |
| Worker requests | 100,000 a day, all Workers of your Cloudflare account together; the website's files do not count | about 28,000 |
| Object requests | 100,000 a day | about 40,000 |
| Rows written / read | 100,000 / 5,000,000 a day | about 60,000 / under 1,000,000 |
| Duration | 13,000 GB-s a day, 128 MB an object; idle time that could hibernate is not counted | far under: our objects have no timers or sockets, share links have one alarm |
| Stored data | **5 GB in all**, accounts and share links together | see below |
| Memory, row size | 128 MB, 8 MB | at most 6 MB at once, rows of 1 MB |

Past a daily limit, object requests fail until 00:00 UTC. Past 5 GB, saving fails for everyone.

### CPU, measured

CPU time of the whole local `workerd` process divided by the number of requests, on an M5 Pro: Worker, object, SQLite and HTTP
together, so the Worker's own share (what the 10 ms is about) is less.

| Request | CPU | Request | CPU |
|---|---|---|---|
| an unknown address (for comparison) | 1.0 ms | `PUT` 400 KB | 1.5 ms |
| `GET /state` | 1.0 ms | `GET` 400 KB | 1.1 ms |
| `GET /records`, 20 profiles | 1.1 ms | `PUT` 6 MB | 5 to 6 ms |
| login | 0.8 to 1.1 ms | `GET` 6 MB | 2.5 to 2.7 ms |
| recover, both steps | 0.7 to 1.0 ms | | |

A 6 MB upload costs about the same when the Worker never reads the body, so most of it is the server taking the bytes in, not
our code. The password work (600,000 rounds) is done on the device. Cloudflare's machines are not this one: after the deploy,
look at CPU time in the dashboard, and for `exceededCpu` (error 1102) after saving a big profile.

### How big a backup is (estimates)

No real profile was looked at. These are made-up records in the shape of `src/share.rs`, with assumed numbers, and with random
cookie values and tokens so that they do not pack unfairly well. A record is packed (raw DEFLATE) on the device before it is
locked. History stops at 200 pages (from phones; a desktop's history is never sent).

| A profile | Assumed | Before packing | Saved size |
|---|---|---|---|
| Light | 60 cookies, 5 sites with 5 KB of storage, 50 pages of history | 41 KB | 19 KB |
| Ordinary | 300 cookies, 20 sites with 12 KB, 200 pages | 320 KB | 140 KB |
| Heavy | 1,500 cookies, 50 sites (4 with 400 KB), 200 pages | 3.2 MB | 1.4 MB |
| Largest allowed | 6 MB saved, and 32 MB unpacked | | 6 MB |

Sites that keep pictures or other packed data as text pack less.

On local `workerd`, an account takes its records plus about 1% and 40 KB. Saving a profile again reuses its space. A deleted
profile's space stayed in the account's database, free for its next saves; whether Cloudflare counts it is not known.
Deleting the account frees everything.

### How many accounts fit

| Every account holds | Size | Fit in 5 GB | What runs out first |
|---|---|---|---|
| 5 light profiles | 0.1 MB | about 36,000 | rows written, at about 1,300 accounts |
| 10 ordinary | 1.4 MB | about 3,400 | rows written, at about 1,300 |
| 20 ordinary | 2.8 MB | about 1,750 | rows written, at about 1,300 |
| 8 ordinary and 2 heavy | 3.9 MB | about 1,250 | **storage**, just |
| one account that keeps adding | up to 1 GB on Workers Free | 5 | **storage** |

So **800 accounts fit while the average account stays under about 6 MB** (about 44 ordinary profiles), less what share links
hold at the moment (up to 6 MB each, for up to 7 days). The rows figure is for the daily use assumed above; people who use
wisp less make it higher. Watch "stored data" in the dashboard.

### Decided by the owner (2026-12-31): do not ask again

- **No paid plan.** wisp has to stay inside Free.
- **Sign-ups are unlimited:** no daily limit and no invite code. The limit of 3 a minute per address stays.
- **Storage per account is unlimited:** the 300 MB total was removed. What stays: 6 MB a profile as sent and 32 MB unpacked
  (the server's memory and row sizes need it), and 2,000 profiles an account.

The owner accepted: one account, or a few, can fill the free 5 GB and stop everyone's backups and share links.

Share links can fill it too, without any account: one address may make 5 links of 6 MB a minute, each kept up to 7 days,
which is 5 GB in under three hours. A smaller limit on new links, or a shorter longest life, would slow that down.

Cloudflare documents a 1 GB cap per SQLite-backed Durable Object on Free and 10 GB on Paid. The account-wide Free storage limit is 5 GB across all Durable Objects. [Durable Objects limits](https://developers.cloudflare.com/durable-objects/platform/limits/)

**When it is full,** writes fail with `SQLITE_FULL`; reads and deletes still work. The Worker answers 507 "wisp's server is
full, so it cannot save anything new. Nothing on this device is lost. Try again later." (503 with a like sentence for any
other failure of the store, a used-up daily limit too). The apps show those words, keep every profile, ask before a logout
would lose one, and upload it once there is room. Logging in on another device writes a little, so it can fail too until
there is room. Make room by deleting accounts or their profiles, or wait for share links to run out.

## Cloudflare settings

| What | What you need to do |
|---|---|
| Login | `wrangler login` with the account that owns `yashnas.xyz` |
| Address `browser.yashnas.xyz` | Nothing. It is a custom domain already in the config, unchanged |
| Durable Objects `SHARES`, `ACCOUNTS` | Nothing to click. The deploy makes `Account` |
| Rate limits 4201 to 4205 | Nothing to click. Check that no other Worker of yours uses `namespace_id` 4203, 4204 or 4205: they would share the count |
| Secrets, variables, KV, D1, R2 | None |
| Firewall or bot rules on the zone | They must not challenge `/api/*`: the apps are not browsers |

Rate limits count roughly, and separately in each Cloudflare location
([docs](https://developers.cloudflare.com/workers/runtime-apis/bindings/rate-limit/)). The lock after ten wrong passwords is
kept by the account itself and is exact. Requests carrying a session are limited to 3,000 per address per minute before they reach the account object.

## Deploy

From the root of a checkout that has the accounts code. `site/build.py` needs `gh` logged in.

```sh
export WRANGLER_SEND_METRICS=false
npx --yes wrangler@4.177.0 login
npx --yes wrangler@4.177.0 deployments list          # write down the version that is live now
python3 site/build.py
ls site/public/index.html site/public/p/index.html site/public/static/p.js
curl -s https://browser.yashnas.xyz/releases.json; cat site/public/releases.json   # nothing should vanish or go back
npx --yes wrangler@4.177.0 deploy --dry-run
```

The dry run on 2026-12-31 listed `SHARES`, `ACCOUNTS`, five rate limits and `ASSETS` at 26.21 KiB (7.53 KiB gzip). It compiled locally and exited before upload.

Then make a share link to test with, and note its `id`:

```sh
printf 'WSP1%032d' 0 | curl -s -w '  [%{http_code}]\n' -H 'x-wisp-hours: 24' --data-binary @- https://browser.yashnas.xyz/api/share
curl -s -w '  [%{http_code}]\n' https://browser.yashnas.xyz/api/account/state
```

Expected: `{"id":"…","revoke":"…","expires":…}  [201]`, then `{"error":"Log in again."}  [401]` (accounts are there; before the first deploy it was `Not found`, 404).

Deploy:

```sh
npx --yes wrangler@4.177.0 deploy
```

Only `deploy` applies a migration: `versions upload` and gradual deployments do not
([docs](https://developers.cloudflare.com/durable-objects/reference/durable-objects-migrations/)).

## Check it is up

Put the `id` from before in place of `<id>`. A new version can take a minute to reach everywhere.

```sh
curl -s -w '  [%{http_code}]\n' https://browser.yashnas.xyz/api/share/<id>
curl -s -o /dev/null -w 'take [%{http_code}] %{size_download} bytes\n' -X POST https://browser.yashnas.xyz/api/share/<id>/take
curl -s -o /dev/null -w 'page [%{http_code}]\n' https://browser.yashnas.xyz/p/
curl -s -w '  [%{http_code}]\n' https://browser.yashnas.xyz/api/account/state
curl -s -w '  [%{http_code}]\n' -d '{"user":"deploy.check","auth":"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA","device":"check"}' https://browser.yashnas.xyz/api/account/login
```

Expected, in order:

```
{"size":36,"expires":…}  [200]                    the link made before the deploy is still there
take [200] 36 bytes
page [200]
{"error":"Log in again."}  [401]
{"error":"The username or password is not right.","code":"wrong"}  [403]     the Account object answers
```

Then a whole round: make an account, save, read back, delete it.

```sh
node --input-type=module <<'EOF'
import * as k from "./site/worker/account-crypto.mjs";
const base = "https://browser.yashnas.xyz/api/account", user = "check-" + Date.now(), id = "0".repeat(31) + "2";
const a = k.newAccount(user, crypto.randomUUID());
let head = {};
async function ask(name, method, path, body, more = {}) {
  const r = await fetch(base + path, { method, body, headers: { ...head, ...more } });
  console.log(name, r.status);
  return Buffer.from(await r.arrayBuffer());
}
const made = JSON.parse(await ask("make", "POST", "/new", JSON.stringify({ ...a.body, device: "deploy check" })));
head = { "x-wisp-user": user, authorization: "Bearer " + made.session };
await ask("save", "PUT", "/records/" + id, k.seal(k.recordKey(a.data, id), "hello", k.recordExtra(id, 1)), { "x-wisp-version": "1" });
const back = await ask("read", "GET", "/records/" + id);
console.log("opens:", k.open(k.recordKey(a.data, id), back, k.recordExtra(id, 1)).toString());
await ask("delete", "DELETE", "", JSON.stringify({ auth: a.body.auth }));
EOF
```

Expected: `make 201`, `save 200`, `read 200`, `opens: hello`, `delete 200`.

The full share test also runs against the live site: `node site/worker/test.mjs https://browser.yashnas.xyz` ends with
`share store: all checks passed` (it trips the limit on purpose, so wait a minute after). Do **not** run `account-test.mjs`
against the live site: it leaves accounts behind and runs into the sign-up limit.

## Undo

`npx --yes wrangler@4.177.0 rollback <version-id>` can go back to 3cfac229 or later. **It cannot go back to the version from before
accounts (cd398209).** Cloudflare blocks a rollback across a Durable
Object migration ([rollbacks](https://developers.cloudflare.com/workers/configuration/versions-and-deployments/rollbacks/)).

To switch accounts off, deploy forward. In `site/worker/index.js` replace

```js
return account(request, env).catch(failed);
```

with

```js
return Response.json({ error: "Accounts are off for a while." }, { status: 503 });
```

Leave the `Account` export, its binding and both migrations as they are. Then run `python3 site/build.py` and
`npx --yes wrangler@4.177.0 deploy`. Share links carry on. Apps already logged in keep their profiles and cannot sync. Nobody can log in, so a new
install cannot get past the first screen, and someone who logged out cannot get their profiles until accounts are back on.
Undo the edit and deploy to turn them on again; the accounts are still there.

### What cannot be undone

- The `Account` class and migration `v2` stay. Removing the class takes a delete migration, which **erases every account for
  good**. Do not add one.
- Do not deploy code from before accounts over this: it has no `Account` class. Cloudflare should refuse it (not tried).
- Never `wrangler delete` this Worker: that takes the share links and the accounts with it.
- Profiles that devices have moved into accounts stay on the server.

## Not checked (needs your Cloudflare account)

Your plan and its use, zone firewall rules, whether another Worker shares rate limit IDs 4203 through 4205, CPU time on Cloudflare's machines, and that the rate limit
bindings work on Free (their page does not say).
