// Checks accounts against a running site/worker/dev.sh, as two devices would use them: node site/worker/account-test.mjs [http://127.0.0.1:8799]
// Takes about a minute: some checks wait for a device to be given up on.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import * as k from "./account-crypto.mjs";
import { sender } from "./common.js";

const base = (process.argv[2] ?? "http://127.0.0.1:8799") + "/api/account";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const post = async (path, body, init = {}) => { const r = await fetch(base + path, { method: "POST", body: typeof body === "string" ? body : JSON.stringify(body), ...init }); return [r.status, await r.json()]; };
const name = () => "t" + crypto.randomBytes(6).toString("hex");
const id = () => crypto.randomBytes(16).toString("hex");

/** A logged-in device. */
class Device {
  constructor(user, session) { this.head = { "x-wisp-user": user, authorization: "Bearer " + session }; }
  async raw(method, path, body, version) { return fetch(base + path, { method, body, headers: { ...this.head, ...(version === undefined ? {} : { "x-wisp-version": String(version) }) } }); }
  async do(method, path, body, version) { const r = await this.raw(method, path, body, version); return [r.status, await r.json()]; }
  async state() { const [s, b] = await this.do("GET", "/state"); return s === 200 ? b.state : s; }
}
async function made(user = name(), password = "correct horse") {
  const a = k.newAccount(user, password);
  const [s, b] = await post("/new", { ...a.body, device: "Mac" });
  assert.equal(s, 201, JSON.stringify(b));
  return { ...a, user, one: new Device(user, b.session) };
}
async function login(a, device = "iPhone") {
  const [s, b] = await post("/login", { user: a.user, auth: a.body.auth, device });
  assert.equal(s, 200, JSON.stringify(b));
  return { device: new Device(a.user, b.session), ...b };
}
/** The requests that give account `a` a new password: from a logged-in device, and with the recovery code. */
const renewed = (a) => k.newAccount(a.user, "a new password", a.data, a.recovery).body;
const change = (a, device) => { const n = renewed(a); return device.do("POST", "/password", JSON.stringify({ old_auth: a.body.auth, auth: n.auth, wrapped: n.wrapped })); };
const recover = (a) => { const n = renewed(a); return post("/recover", { user: a.user, recovery_auth: a.body.recovery_auth, auth: n.auth, wrapped: n.wrapped, device: "owner" }); };
/** What a device that got in with the old password may still do: ask, and leave. A PUT gets 409, not 403, which wisp could take for "the server has it". */
async function isShut(a, device, there) {
  const fresh = id();
  assert.equal(await device.state(), "replaced");
  assert.equal((await device.do("POST", "/now"))[0], 403);
  for (const path of ["/records", "/records/" + there]) assert.equal((await device.do("GET", path))[0], 403, path);
  assert.equal((await device.do("DELETE", "/records/" + there, undefined, 2))[0], 403);
  for (const [rid, v] of [[fresh, 1], [there, 1], [there, 2]]) {
    const [s, b] = await device.do("PUT", "/records/" + rid, sealed(a, rid, v, "planted"), v);
    assert.deepEqual([s, b.version, b.state], [409, 0, undefined]);
  }
}
const sealed = (a, rid, version, text) => k.seal(k.recordKey(a.data, rid), text, k.recordExtra(rid, version));

const checks = {
  async "a new account, and the name is taken after that"() {
    const a = await made();
    assert.equal(await a.one.state(), "active");
    const [s, b] = await post("/new", { ...k.newAccount(a.user, "another one").body, device: "x" });
    assert.deepEqual([s, b.code], [409, "taken"]);
    assert.equal(await a.one.state(), "active", "and the first is untouched");
  },
  async "two people who want the same name at once: one gets it"() {
    const user = name();
    const all = await Promise.all([1, 2, 3, 4].map(() => post("/new", { ...k.newAccount(user, "correct horse").body, device: "x" })));
    assert.deepEqual(all.map((r) => r[0]).sort(), [201, 409, 409, 409]);
  },
  async "records: saved, listed, read back and opened"() {
    const a = await made();
    const r = id(), big = "x".repeat(3_500_000); // four rows
    assert.deepEqual(await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, big), 1), [200, { version: 1 }]);
    const [, { records }] = await a.one.do("GET", "/records");
    assert.equal(records.length, 1); assert.equal(records[0].id, r); assert.equal(records[0].version, 1); assert.equal(records[0].gone, false);
    const back = await a.one.raw("GET", "/records/" + r);
    assert.equal(back.headers.get("x-wisp-version"), "1");
    const bytes = Buffer.from(await back.arrayBuffer());
    assert.equal(k.open(k.recordKey(a.data, r), bytes, k.recordExtra(r, 1)).toString(), big);
    assert.throws(() => k.open(k.recordKey(a.data, r), bytes, k.recordExtra(r, 2)), "an old version does not pass as a new one");
    assert.deepEqual(await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "b"), 1), [409, { error: "Another version was saved first.", version: 1 }]);
    assert.equal((await a.one.do("PUT", "/records/" + r, sealed(a, r, 3, "b"), 3))[0], 409, "no version is skipped");
    assert.equal((await a.one.do("PUT", "/records/" + r, sealed(a, r, 2, "small"), 2))[0], 200);
    const small = Buffer.from(await (await a.one.raw("GET", "/records/" + r)).arrayBuffer());
    assert.equal(k.open(k.recordKey(a.data, r), small, k.recordExtra(r, 2)).toString(), "small", "nothing of the longer one is left");
    assert.deepEqual(await a.one.do("DELETE", "/records/" + r, undefined, 3), [200, { version: 3 }]);
    assert.equal((await a.one.raw("GET", "/records/" + r)).status, 404);
    const gone = (await a.one.do("GET", "/records"))[1].records[0];
    assert.deepEqual([gone.gone, gone.version, gone.size], [true, 3, 0]);
  },
  async "what does not fit is refused"() {
    const a = await made();
    const r = id();
    assert.equal((await a.one.do("PUT", "/records/" + r, "<html>".padEnd(100, "x"), 1))[0], 400, "not sealed by wisp");
    const big = Buffer.alloc(6 * 1024 * 1024 + 1); big.write("WSA1");
    const [s, b] = await a.one.do("PUT", "/records/" + r, big, 1);
    assert.deepEqual([s, b.code], [413, "big"]);
    for (const p of ["/records/../state", "/records/xyz", "/records/" + r.toUpperCase().replace(/^./, "A"), "/nope"]) assert.equal((await a.one.do("GET", p))[0] === 200 && p !== "/records/../state", false, p);
    for (const v of ["0", "-1", "1.5", "x", ""]) assert.equal((await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "a"), v))[0], 400, "version " + v);
    for (const body of ["", "[]", "null", "{", JSON.stringify({ user: "x" }), JSON.stringify({ ...a.body, user: "UPPER", device: "x" }), JSON.stringify({ ...a.body, user: name(), auth: 5, device: "x" }), JSON.stringify({ ...a.body, user: name(), device: "a\nb" }), "x".repeat(5000)])
      assert.equal((await post("/new", body))[0], 400, body.slice(0, 40));
    assert.equal((await fetch(base + "/login")).status, 404, "GET never logs in");
  },
  async "nobody without the session gets anything"() {
    const a = await made(), b = await made();
    const token = b.one.head.authorization;
    for (const head of [{}, { "x-wisp-user": a.user }, { "x-wisp-user": a.user, authorization: token }, { "x-wisp-user": name(), authorization: token }, { "x-wisp-user": a.user, authorization: "Bearer x" }])
      for (const path of ["/state", "/records"]) assert.equal((await fetch(base + path, { headers: head })).status, 401);
  },
  async "wrong passwords: the same answer as for no account, then a lock that spares the device in use"() {
    const a = await made();
    const bad = { user: a.user, auth: b64rand(), device: "x" };
    const [s, b] = await post("/login", bad);
    assert.deepEqual([s, b.code], [403, "wrong"]);
    assert.deepEqual(await post("/login", { ...bad, user: name() }), [s, b], "an account that does not exist looks the same");
    for (let i = 0; i < 9; i++) await post("/login", bad);
    assert.equal((await post("/login", { user: a.user, auth: a.body.auth, device: "x" }))[0], 429, "the right one has to wait too");
    assert.equal(await a.one.state(), "active");
  },
  async "log out, then log in: at once"() {
    const a = await made();
    assert.equal((await a.one.do("POST", "/release"))[0], 200);
    assert.equal(await a.one.state(), 401, "a device that logged out is forgotten");
    const two = await login(a);
    assert.equal(two.state, "active");
    assert.equal(k.open(k.hkdf(k.root(a.user, "correct horse"), "wisp wrap"), Buffer.from(two.wrapped, "base64url"), "wisp data key").compare(a.data), 0, "the key comes back with the password");
  },
  async "taking over from a device that is running: it sends its changes first"() {
    const a = await made();
    const two = await login(a);
    assert.deepEqual([two.state, two.other.device], ["waiting", "Mac"]);
    assert.equal((await two.device.do("GET", "/records"))[0], 403, "not before it has everything");
    const [, h] = await a.one.do("GET", "/state");
    assert.deepEqual([h.state, h.other.device], ["handover", "iPhone"]);
    const r = id();
    assert.equal((await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "last words"), 1))[0], 200);
    assert.equal((await a.one.do("POST", "/release"))[0], 200);
    assert.equal(await two.device.state(), "active");
    assert.equal((await two.device.do("GET", "/records"))[1].records.length, 1);
    const [s, gone] = await a.one.do("GET", "/state");
    assert.deepEqual([s, gone.state, gone.other.device], [200, "replaced", "iPhone"]);
    const mine = id();
    assert.equal((await a.one.do("PUT", "/records/" + r, sealed(a, r, 2, "too late"), 2))[0], 403, "a replaced device changes nothing");
    assert.equal((await a.one.do("DELETE", "/records/" + r, undefined, 2))[0], 403);
    assert.equal((await a.one.do("GET", "/records/" + r))[0], 403);
    assert.equal((await a.one.do("PUT", "/records/" + mine, sealed(a, mine, 1, "never seen"), 1))[0], 200, "but may bring what was never here");
    assert.equal((await a.one.do("PUT", "/records/" + mine, sealed(a, mine, 2, "x"), 2))[0], 403);
  },
  async "not waiting for it"() {
    const a = await made();
    const two = await login(a);
    assert.equal((await two.device.do("POST", "/now"))[1].state, "active");
    assert.equal(await a.one.state(), "replaced");
    assert.equal((await a.one.do("POST", "/now"))[0], 403, "a replaced device cannot take it back without the password");
    const three = await login(a, "PC"), four = await login(a, "Tablet");
    assert.equal(await three.device.state(), "replaced", "only the newest one waits");
    assert.equal(await two.device.state(), "handover");
    assert.equal((await four.device.do("POST", "/release"))[0], 200, "changed its mind");
    assert.equal(await two.device.state(), "active");
  },
  async "a device that was taken over in the middle of handing over is still told so"() {
    const a = await made();
    const two = await login(a);
    assert.equal(await a.one.state(), "handover");
    assert.equal((await two.device.do("POST", "/now"))[1].state, "active"); // the other one stops waiting
    assert.equal((await a.one.do("POST", "/release"))[0], 200, "it had not heard, and says it is done");
    assert.equal(await a.one.state(), "replaced", "a 401 would leave it with its profiles, in use on both");
  },
  async "two devices that log in at the same moment: one is next, the other is told"() {
    const a = await made();
    const both = await Promise.all([login(a, "PC"), login(a, "iPhone")]);
    assert.deepEqual((await Promise.all(both.map((d) => d.device.state()))).sort(), ["replaced", "waiting"]);
    assert.equal(await a.one.state(), "handover");
    await a.one.do("POST", "/release");
    assert.deepEqual((await Promise.all(both.map((d) => d.device.state()))).sort(), ["active", "replaced"]);
    assert.equal(await a.one.state(), "replaced");
  },
  async "two devices that log in at the same moment with none active: only one gets in at once"() {
    const a = await made();
    await a.one.do("POST", "/release");
    const both = await Promise.all([login(a, "PC"), login(a, "iPhone")]);
    assert.deepEqual(both.map((d) => d.state).sort(), ["active", "waiting"]);
  },
  async "a device that stopped answering is not waited for longer than 40 seconds"() {
    const a = await made();
    const two = await login(a);
    assert.equal(two.state, "waiting");
    await sleep(41_000);
    assert.equal(await two.device.state(), "active");
    await sleep(5_000); // the second was seen just now, the first 46 s ago
    assert.equal(await a.one.state(), "replaced");
  },
  async "a device not heard from for 45 seconds is not waited for at all"() {
    const a = await made();
    await sleep(46_000);
    assert.equal((await login(a)).state, "active");
    assert.equal(await a.one.state(), "replaced");
  },
  async "a forgotten password, with the recovery code"() {
    const a = await made();
    await a.one.do("POST", "/release");
    const code = k.recoveryBytes(k.recoveryText(a.recovery));
    const recovery_auth = k.b64(k.hkdf(code, "wisp recovery auth"));
    assert.equal((await post("/recover/open", { user: a.user, recovery_auth: b64rand() }))[1].code, "wrong");
    const [, { wrapped_recovery }] = await post("/recover/open", { user: a.user, recovery_auth });
    const data = k.open(k.hkdf(code, "wisp recovery wrap"), Buffer.from(wrapped_recovery, "base64url"), "wisp data key");
    assert.equal(data.compare(a.data), 0);
    const now = k.newAccount(a.user, "a new password", data, code).body;
    const [s, b] = await post("/recover", { user: a.user, recovery_auth, auth: now.auth, wrapped: now.wrapped, device: "x" });
    assert.deepEqual([s, b.state], [200, "active"]);
    assert.equal((await post("/login", { user: a.user, auth: a.body.auth, device: "x" }))[0], 403, "the old password is dead");
    assert.equal((await post("/login", { user: a.user, auth: now.auth, device: "x" }))[0], 200);
  },
  async "a new password, and deleting the account"() {
    const a = await made();
    const now = k.newAccount(a.user, "a new password", a.data, a.recovery).body;
    const change = (old_auth) => a.one.do("POST", "/password", JSON.stringify({ old_auth, auth: now.auth, wrapped: now.wrapped }));
    assert.equal((await change(b64rand()))[1].code, "wrong");
    assert.equal((await change(a.body.auth))[0], 200);
    const r = id();
    await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "a"), 1);
    assert.equal((await a.one.do("DELETE", "", JSON.stringify({ auth: a.body.auth })))[0], 403, "not with the old password");
    assert.equal((await a.one.do("DELETE", "", JSON.stringify({ auth: now.auth })))[0], 200);
    assert.equal(await a.one.state(), 401);
    const again = await made(a.user);
    assert.deepEqual((await again.one.do("GET", "/records"))[1].records, [], "the name is free and nothing is left");
  },
  async "nobody can lock the owner out of the recovery code"() {
    const a = await made();
    for (let i = 0; i < 10; i++) await post("/login", { user: a.user, auth: b64rand(), device: "x" });
    const right = { user: a.user, auth: a.body.auth, device: "x" };
    assert.equal((await post("/login", right))[0], 429);
    assert.equal((await post("/recover/open", { user: a.user, recovery_auth: a.body.recovery_auth }))[0], 200);
    assert.equal((await post("/login", right))[0], 429, "looking opens no lock");
    assert.equal((await recover(a))[0], 200);
    assert.equal((await post("/login", { ...right, auth: renewed(a).auth }))[0], 200, "the new password works at once");
    const b = await made();
    for (let i = 0; i < 11; i++) assert.equal((await post("/recover/open", { user: b.user, recovery_auth: b64rand() }))[0], 403);
    assert.equal((await post("/login", { user: b.user, auth: b.body.auth, device: "x" }))[0], 200, "wrong codes do not lock the password");
  },
  async "requests with a made-up session do not use up the owner's"() {
    const a = await made(), junk = new Device(a.user, b64rand());
    let left = 3001;
    await Promise.all(Array.from({ length: 24 }, async () => { while (left-- > 0) await junk.state(); }));
    assert.equal(await a.one.state(), "active");
  },
  async "a made-up session is refused before its profile is read"() {
    const a = await made();
    const bytes = Buffer.alloc(6 * 1024 * 1024, "x"); // read, this would be a 400
    assert.equal((await new Device(a.user, b64rand()).do("PUT", "/records/" + id(), bytes, 1))[0], 401);
    assert.equal((await new Device(name(), b64rand()).do("PUT", "/records/" + id(), bytes, 1))[0], 401);
    assert.equal((await a.one.do("PUT", "/records/" + id(), bytes, 1))[0], 400);
  },
  async "a new password shuts out who got in with the old one"() {
    const a = await made(), r = id();
    await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "mine"), 1);
    const old = await login(a, "old"), waits = await login(a, "thief"); // the second login replaces the first
    assert.equal(waits.state, "waiting");
    assert.equal((await change(a, a.one))[0], 200);
    assert.equal(await a.one.state(), "active");
    for (const d of [old, waits]) await isShut(a, d.device, r);
    assert.deepEqual((await a.one.do("GET", "/records"))[1].records.map((x) => [x.id, x.version, x.gone]), [[r, 1, false]], "nothing was planted or changed");
    assert.equal((await waits.device.do("POST", "/release"))[0], 200);
    assert.equal(await waits.device.state(), "replaced", "a release from it takes nothing from it: it can still learn why");
    assert.equal(await a.one.state(), "active");
  },
  async "so does the recovery code, and it waits for nobody"() {
    const a = await made(), r = id();
    await a.one.do("PUT", "/records/" + r, sealed(a, r, 1, "mine"), 1);
    const thief = await login(a, "thief");
    await thief.device.do("POST", "/now");
    const [s, b] = await recover(a);
    assert.deepEqual([s, b.state, b.other], [200, "active", null]);
    for (const d of [a.one, thief.device]) await isShut(a, d, r);
    const owner = new Device(a.user, b.session);
    assert.deepEqual((await owner.do("GET", "/records"))[1].records.map((x) => [x.id, x.version, x.gone]), [[r, 1, false]]);
  },
  async "a login with the old password at the moment it changes gets nothing"() {
    for (let i = 0; i < 40; i++) {
      const a = await made();
      const [[changed], ...ins] = await Promise.all([sleep(i % 8).then(() => change(a, a.one)), ...Array.from({ length: 8 }, () => post("/login", { user: a.user, auth: a.body.auth, device: "thief" }))]);
      assert.equal(changed, 200);
      for (const [s, b] of ins) if (s === 200) assert.equal(await new Device(a.user, b.session).state(), "replaced");
      assert.equal(await a.one.state(), "active");
    }
  },
  async "only the last ten that were shut out are remembered"() {
    const a = await made(), all = [a.one];
    for (let i = 0; i < 12; i++) all.push(new Device(a.user, (await recover(a))[1].session));
    const states = [];
    for (const d of all) states.push(await d.state());
    assert.deepEqual(states, [401, 401, ...Array(10).fill("replaced"), "active"]);
  },
  async "one home counts as one sender, however many IPv6 addresses it has"() {
    assert.equal(sender("203.0.113.7"), "203.0.113.7");
    assert.equal(sender("2001:db8:1:2:aaaa::1"), sender("2001:db8:1:2:3:4:5:6"));
    assert.notEqual(sender("2001:db8:1:2::1"), sender("2001:db8:1:3::1"));
    assert.equal(sender("2001:db8::1"), sender("2001:db8:0:0:ffff::"), "zeros that were left out count");
    assert.equal(sender("2001:DB8:01:2::1"), sender("2001:db8:1:2::1"));
    assert.notEqual(sender("::ffff:203.0.113.7"), sender("::ffff:203.0.113.8"), "an IPv4 address in IPv6 clothes");
    assert.equal(sender(null), "local");
  },
  async "the example keys are what this code makes"() {
    const v = JSON.parse(fs.readFileSync(new URL("account-vectors.json", import.meta.url)));
    assert.equal(k.root(v.user, v.password_decomposed).toString("hex"), v.root);
    assert.equal(k.recoveryBytes(v.recovery_typed).toString("hex"), v.recovery);
    assert.equal(k.open(Buffer.from(v.record.key, "hex"), Buffer.from(v.record.sealed, "hex"), k.recordExtra(v.record.id, 7)).toString(), v.record.text);
    assert.equal(k.open(Buffer.from(v.wrap, "hex"), Buffer.from(v.wrapped, "hex"), "wisp data key").toString("hex"), v.data);
    assert.equal(k.recoveryBytes("U".repeat(32)), null);
  },
};
function b64rand() { return k.b64(crypto.randomBytes(32)); }

let failed = 0;
await Promise.all(Object.entries(checks).map(async ([what, run]) => {
  try { await run(); console.log("ok    " + what); } catch (e) { failed++; console.log("FAIL  " + what + "\n" + e.stack.split("\n").slice(0, 12).join("\n")); }
}));
console.log(failed ? `accounts: ${failed} checks failed` : "accounts: all checks passed");
process.exit(failed ? 1 : 0);
