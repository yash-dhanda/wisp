// Checks the share store against a running `wrangler dev`: node site/worker/test.mjs http://127.0.0.1:8799
import assert from "node:assert/strict";
const base = process.argv[2] ?? "http://127.0.0.1:8799";
const loopback = ["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname);
const api = (path, init) => fetch(base + "/api/share" + path, init);
const sealed = (n) => { const b = crypto.getRandomValues(new Uint8Array(Math.min(n, 65536))); const all = new Uint8Array(n); for (let i = 0; i < n; i += b.length) all.set(b.subarray(0, Math.min(b.length, n - i)), i); all.set(new TextEncoder().encode("WSP1")); return all; };
const make = async (body, hours = "24") => { const r = await api("", { method: "POST", body, headers: { "x-wisp-hours": hours } }); return [r.status, await r.json()]; };

const big = sealed(3_500_000); // four rows
const [s1, a] = await make(big);
assert.equal(s1, 201); assert.match(a.id, /^[\w-]{22}$/); assert.notEqual(a.id, a.revoke);
assert.ok(Math.abs(a.expires - Date.now() - 24 * 3600_000) < 60_000);
let noRateLimit = false;
for (let i = 0; i < 2; i++) {
  const r = await api("/" + a.id);
  noRateLimit = loopback && r.headers.get("x-wisp-share-rate-limit") === "off";
  assert.equal(r.status, 200, "looking does not use the link up");
  assert.equal((await r.json()).size, big.length);
}
const both = await Promise.all([api(`/${a.id}/take`, { method: "POST" }), api(`/${a.id}/take`, { method: "POST" })]);
assert.deepEqual(both.map((r) => r.status).sort(), [200, 404], "only one of two takes at once gets it");
const got = new Uint8Array(await both.find((r) => r.status === 200).arrayBuffer());
assert.equal(Buffer.compare(Buffer.from(got), Buffer.from(big)), 0, "the bytes come back as they went in");
assert.equal((await api("/" + a.id)).status, 404);

const [, b] = await make(sealed(100), "1");
assert.equal((await api("/" + b.id, { method: "DELETE", headers: { "x-wisp-revoke": "nope" } })).status, 404, "a wrong token cancels nothing");
assert.equal((await api("/" + b.id)).status, 200);
assert.equal((await api("/" + b.id, { method: "DELETE", headers: { "x-wisp-revoke": b.revoke } })).status, 200);
assert.equal((await api(`/${b.id}/take`, { method: "POST" })).status, 404, "a cancelled link gives nothing");

assert.equal((await make(sealed(100), "9999"))[0], 400);
assert.equal((await make(new TextEncoder().encode("<html>".padEnd(200, "x"))))[0], 400, "not a wisp profile");
assert.equal((await make(sealed(6 * 1024 * 1024 + 1)))[0], 413);
assert.equal((await api("/" + "A".repeat(22))).status, 404);
assert.equal((await api("/../../x")).status, 404);
assert.equal((await api(`/${a.id}/take`)).status, 404, "GET never takes: link previews must not burn a link");
if (noRateLimit) {
  const [, c] = await make(sealed(100));
  const claim = (key, action) => api(`/${c.id}/${action}`, { method: "POST", headers: { "x-wisp-claim": key } });
  const one = "A".repeat(32), two = "B".repeat(32);
  // A link is bound to whoever reserves it first: nobody can take a copy and hand the link on unnoticed.
  const used = async (r, why) => { const got = await r; assert.equal(got.status, 404, why); assert.match((await got.json()).error, /already used/, why); };
  const whole = async (r) => Buffer.from(await (await r).arrayBuffer()).length;
  assert.equal(await whole(claim(one, "reserve")), 100);
  await used(claim(two, "reserve"), "another receiver is told the link was used");
  await used(api(`/${c.id}/take`, { method: "POST" }), "an older client too");
  await used(api("/" + c.id), "and looking at it");
  assert.equal((await claim(one, "release")).status, 200);
  await used(claim(two, "reserve"), "release does not free the link");
  await used(api(`/${c.id}/take`, { method: "POST" }), "for an older client neither");
  assert.equal(await whole(claim(one, "reserve")), 100, "the same receiver can try again");
  await used(claim(two, "finish"), "only the receiver finishes");
  assert.equal((await claim(one, "finish")).status, 200);
  assert.equal((await claim(one, "finish")).status, 200, "a lost reply can be retried");
  await used(claim(one, "reserve"), "no copy remains");
  await used(claim(two, "finish"), "nor for anybody else");
  const [, d] = await make(sealed(100));
  assert.equal((await api(`/${d.id}/reserve`, { method: "POST", headers: { "x-wisp-claim": one } })).status, 200);
  assert.equal((await api("/" + d.id, { method: "DELETE", headers: { "x-wisp-revoke": d.revoke } })).status, 200, "the sender can still cancel");
  await used(api(`/${d.id}/reserve`, { method: "POST", headers: { "x-wisp-claim": one } }), "a cancelled link gives nothing");
  console.log("share store: skipped the rate-limit check (local Worker without rate limits)");
} else {
  // The limit is five links a minute, but Cloudflare counts loosely: on the live site it steps in after about twelve. These make no link.
  let s6, full;
  for (let i = 0; i < 25 && s6 !== 429; i++) [s6, full] = await make(new TextEncoder().encode("not a profile, only a try for the limit"));
  assert.equal(s6, 429, "the limit steps in"); assert.match(full.error, /Too many/);
}
console.log("share store: all checks passed");
