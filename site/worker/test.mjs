// Checks the share store against a running `wrangler dev`: node site/worker/test.mjs http://127.0.0.1:8799
import assert from "node:assert/strict";
const args = process.argv.slice(2);
const base = args.find((arg) => !arg.startsWith("--")) ?? "http://127.0.0.1:8799";
const local = args.includes("--local");
if (local && !["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname)) throw new Error("--local requires a loopback server");
const api = (path, init) => fetch(base + "/api/share" + path, init);
const sealed = (n) => { const b = crypto.getRandomValues(new Uint8Array(Math.min(n, 65536))); const all = new Uint8Array(n); for (let i = 0; i < n; i += b.length) all.set(b.subarray(0, Math.min(b.length, n - i)), i); all.set(new TextEncoder().encode("WSP1")); return all; };
const make = async (body, hours = "24") => { const r = await api("", { method: "POST", body, headers: { "x-wisp-hours": hours } }); return [r.status, await r.json()]; };

const big = sealed(3_500_000); // four rows
const [s1, a] = await make(big);
assert.equal(s1, 201); assert.match(a.id, /^[\w-]{22}$/); assert.notEqual(a.id, a.revoke);
assert.ok(Math.abs(a.expires - Date.now() - 24 * 3600_000) < 60_000);
for (let i = 0; i < 2; i++) { const r = await api("/" + a.id); assert.equal(r.status, 200, "looking does not use the link up"); assert.equal((await r.json()).size, big.length); }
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
if (local) {
  const [, c] = await make(sealed(100));
  const claim = (key, action) => api(`/${c.id}/${action}`, { method: "POST", headers: { "x-wisp-claim": key } });
  const one = "A".repeat(32), two = "B".repeat(32);
  assert.equal((await claim(one, "reserve")).status, 200);
  assert.equal((await claim(two, "reserve")).status, 409, "another receiver waits");
  assert.equal((await api(`/${c.id}/take`, { method: "POST" })).status, 409, "an older client waits too");
  assert.equal((await claim(one, "release")).status, 200, "a failed import gives the link back");
  assert.equal((await claim(two, "reserve")).status, 200);
  assert.equal((await claim(two, "finish")).status, 200);
  assert.equal((await claim(two, "finish")).status, 200, "a lost reply can be retried");
  assert.equal((await claim(one, "reserve")).status, 404, "no copy remains");
  console.log("share store: skipped the rate-limit check (local Worker without rate limits)");
} else {
  // The limit is five links a minute, but Cloudflare counts loosely: on the live site it steps in after about twelve. These make no link.
  let s6, full;
  for (let i = 0; i < 25 && s6 !== 429; i++) [s6, full] = await make(new TextEncoder().encode("not a profile, only a try for the limit"));
  assert.equal(s6, 429, "the limit steps in"); assert.match(full.error, /Too many/);
}
console.log("share store: all checks passed");
