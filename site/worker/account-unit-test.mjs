// Checks of the account object itself, for what no request to a running server can time or see: node site/worker/account-unit-test.mjs
// The class runs here on Node's own SQLite, with "cloudflare:workers" and the Workers-only timingSafeEqual stood in for.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { registerHooks } from "node:module";
import { DatabaseSync } from "node:sqlite";

registerHooks({
  resolve: (spec, context, next) => spec === "cloudflare:workers"
    ? { url: "data:text/javascript,export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }", shortCircuit: true }
    : next(spec, context),
});
const { subtle } = globalThis.crypto;
subtle.timingSafeEqual = crypto.timingSafeEqual;
const { Account } = await import("./account.js");
const { default: worker } = await import("./index.js");

/** An object with a database of its own. `plans` collects how SQLite reads for every statement run while it is an array. */
function object() {
  let db = new DatabaseSync(":memory:");
  const o = { plans: null };
  const sql = {
    exec(text, ...values) {
      // Full storage, as Cloudflare reports it: writes fail, reads and deletes work.
      if (o.full && /^(INSERT|UPDATE)/.test(text)) throw new Error("database or disk is full: SQLITE_FULL");
      if (o.plans) o.plans.push(...db.prepare("EXPLAIN QUERY PLAN " + text).all(...values).map((r) => ({ text, detail: r.detail })));
      const rows = db.prepare(text).all(...values);
      return { toArray: () => rows, one: () => (assert.equal(rows.length, 1, text), rows[0]), [Symbol.iterator]: () => rows[Symbol.iterator]() };
    },
  };
  const transactionSync = (run) => {
    db.exec("BEGIN");
    try { run(); db.exec("COMMIT"); } catch (e) { db.exec("ROLLBACK"); throw e; }
  };
  const storage = { sql, transactionSync, deleteAll: async () => { db = new DatabaseSync(":memory:"); } };
  return Object.assign(o, { account: new Account({ storage }, {}), sql });
}

const key = () => crypto.randomBytes(32).toString("base64url");
const id = () => crypto.randomBytes(16).toString("hex");
const MB = 1024 * 1024;

async function made() {
  const o = object(), auth = key();
  const r = await o.account.make({ auth, recovery_auth: key(), wrapped: "w", wrapped_recovery: "r", device: "Mac" });
  assert.equal(r.status, 201);
  return Object.assign(o, { auth, token: r.body.session });
}
const put = (o, rid, version, size = 40, token = o.token) => o.account.ask(token, "PUT", "/records/" + rid, { version, bytes: new Uint8Array(size) });
const del = (o, rid, version) => o.account.ask(o.token, "DELETE", "/records/" + rid, { version });

/** Runs `during` while `run` waits for the hash of `secret`, as another request may on Cloudflare. */
async function interleaved(secret, during, run) {
  const real = subtle.digest.bind(subtle);
  let ran = false;
  subtle.digest = async (algorithm, data) => {
    if (!ran && new TextDecoder().decode(data) === secret) { ran = true; await during(); }
    return real(algorithm, data);
  };
  try { const out = await run(); assert.ok(ran, "the other request came in between"); return out; }
  finally { subtle.digest = real; }
}

const checks = {
  async "a login while a password change waits: the replaced device changes nothing and shuts nobody out"() {
    const o = await made();
    let other;
    const r = await interleaved(o.auth, async () => { other = (await o.account.login({ auth: o.auth, device: "iPhone" })).body.session; },
      () => o.account.ask(o.token, "POST", "/password", { body: { old_auth: o.auth, auth: key(), wrapped: "new" } }));
    assert.deepEqual([r.status, r.body.state, r.body.other?.device], [403, "replaced", "iPhone"]);
    assert.equal((await o.account.ask(other, "GET", "/state")).body.state, "active");
    assert.equal((await o.account.login({ auth: o.auth, device: "x" })).body.wrapped, "w", "the password is the old one still");
  },
  async "a login while an erase waits: nothing is erased"() {
    const o = await made();
    let other;
    const r = await interleaved(o.auth, async () => { other = (await o.account.login({ auth: o.auth, device: "iPhone" })).body.session; },
      () => o.account.erase(o.token, { auth: o.auth }));
    assert.deepEqual([r.status, r.body.state], [403, "replaced"]);
    assert.equal((await o.account.ask(other, "GET", "/state")).body.state, "active");
  },
  async "a release while a password change waits: the session is gone, and nothing changes"() {
    const o = await made();
    const r = await interleaved(o.auth, () => o.account.ask(o.token, "POST", "/release"),
      () => o.account.ask(o.token, "POST", "/password", { body: { old_auth: o.auth, auth: key(), wrapped: "new" } }));
    assert.equal(r.status, 401);
    assert.equal((await o.account.login({ auth: o.auth, device: "x" })).body.wrapped, "w");
  },
  async "wrong tries of a device replaced meanwhile are not counted against the one that is in"() {
    const o = await made(), wrong = key();
    let other;
    await interleaved(wrong, async () => { other = (await o.account.login({ auth: o.auth, device: "iPhone" })).body.session; },
      () => o.account.erase(o.token, { auth: wrong }));
    assert.equal(o.sql.exec("SELECT in_fails FROM account").one().in_fails, 0);
    assert.equal((await o.account.erase(other, { auth: o.auth })).status, 200);
  },
  async "a put reads no other records"() {
    const o = await made(), a = id();
    for (let i = 0; i < 5; i++) await put(o, id(), 1);
    o.plans = [];
    assert.equal((await put(o, a, 1)).status, 200);
    assert.equal((await put(o, a, 2)).status, 200);
    assert.equal((await del(o, a, 3)).status, 200);
    assert.deepEqual(o.plans.filter((p) => /^SCAN (record|part)\b/.test(p.detail)), []);
  },
  async "the running total is what the records add up to, after every kind of change"() {
    const o = await made(), a = id(), b = id(), c = id();
    const check = (what) => {
      const sum = o.sql.exec("SELECT COUNT(*) AS n FROM record WHERE gone = 0").one();
      assert.deepEqual({ ...o.sql.exec("SELECT n FROM total").one() }, { ...sum }, what);
    };
    await put(o, a, 1, 100); check("a first record");
    await put(o, b, 1, 3 * MB); check("a second, of several rows");
    await put(o, a, 2, 50); check("a smaller version");
    await put(o, a, 2, 999); check("a refused version");
    await del(o, b, 2); check("a delete");
    await del(o, b, 2); check("the same delete again");
    await put(o, b, 3, 70); check("a deleted one saved again");
    await o.account.ask(o.token, "POST", "/password", { body: { old_auth: o.auth, auth: o.auth, wrapped: "new" } }); check("a new password");
    const first = o.token;
    o.token = (await o.account.login({ auth: o.auth, device: "iPhone" })).body.session;
    assert.equal((await put(o, c, 1, 60, first)).status, 200); check("an addition by a replaced device");
    assert.equal((await o.account.erase(o.token, { auth: o.auth })).status, 200);
    const again = await o.account.make({ auth: o.auth, recovery_auth: key(), wrapped: "w", wrapped_recovery: "r", device: "Mac" });
    o.token = again.body.session;
    await put(o, a, 1, 40); check("a new account of the same name");
    assert.equal(o.sql.exec("SELECT n FROM total").one().n, 1, "nothing of the erased one is counted");
  },
  async "an account that has rows from before the total is counted once, and its limits hold"() {
    // Rows as the earlier code left them: no total anywhere. 49 of 6 MB and a deleted one.
    const o = await made(), rows = Array.from({ length: 49 }, id), dead = id();
    for (const rid of rows) o.sql.exec("INSERT INTO record VALUES (?, 1, ?, 0, 0)", rid, 6 * MB);
    o.sql.exec("INSERT INTO record VALUES (?, 2, 0, 0, 1)", dead);
    assert.equal((await put(o, id(), 1, 6 * MB)).status, 200);
    assert.equal((await put(o, id(), 1, 40)).status, 200, "an account has no size limit of its own: this is past 300 MB");
    assert.equal((await put(o, rows[0], 2, 6 * MB)).status, 200, "a new version of one takes its place");
    assert.equal((await del(o, rows[1], 2)).status, 200);
    assert.equal((await put(o, dead, 3, 6 * MB)).status, 200);
  },
  async "an account with rows from before, whose first change is a delete"() {
    const o = await made(), a = id(), b = id();
    for (const rid of [a, b]) o.sql.exec("INSERT INTO record VALUES (?, 1, 10, 0, 0)", rid);
    assert.equal((await del(o, a, 2)).status, 200);
    assert.equal(o.sql.exec("SELECT n FROM total").one().n, 1);
  },
  async "a full server says so, keeps what it has, and saves again when there is room"() {
    const o = await made(), a = id(), b = id();
    const env = { ACCOUNTS: { idFromName: (n) => n, get: () => o.account } };
    const ask = async (method, path, more = {}, body) => {
      const r = await worker.fetch(new Request("https://x/api/account" + path, { method, body, headers: { "x-wisp-user": "yash", authorization: "Bearer " + o.token, ...more } }), env);
      return { status: r.status, body: r.headers.get("content-type").startsWith("application/json") ? await r.json() : new Uint8Array(await r.arrayBuffer()) };
    };
    const record = Buffer.concat([Buffer.from("WSA1"), Buffer.alloc(40)]);
    const save = (rid, version) => ask("PUT", "/records/" + rid, { "x-wisp-version": String(version) }, record);
    assert.equal((await save(a, 1)).status, 200);
    o.full = true;
    for (const [rid, version] of [[b, 1], [a, 2]]) {
      const no = await save(rid, version);
      assert.deepEqual([no.status, no.body.code], [507, "server-full"]);
      assert.match(no.body.error, /server is full.*Nothing on this device is lost/);
    }
    assert.deepEqual((await ask("GET", "/records")).body.records.map((r) => [r.id, r.version]), [[a, 1]], "what was saved is as it was");
    assert.equal((await ask("GET", "/records/" + a)).body.length, record.length);
    o.full = false;
    assert.equal((await save(b, 1)).status, 200);
    assert.equal((await save(a, 2)).status, 200);
    assert.equal(o.sql.exec("SELECT n FROM total").one().n, 2);
  },
  async "requests with a session are limited per address before the object is asked"() {
    const o = await made(), asked = [], keys = [];
    let left = 4;
    const stub = new Proxy(o.account, { get: (it, name) => typeof it[name] === "function" ? (...args) => (asked.push(name), it[name](...args)) : it[name] });
    const never = { limit: async () => assert.fail("that limit is for logins and new accounts") };
    const env = {
      ACCOUNTS: { idFromName: (n) => n, get: () => stub },
      ACCOUNT_LIMIT: never, ACCOUNT_NEW_LIMIT: never,
      ACCOUNT_SESSION_LIMIT: { limit: async ({ key }) => (keys.push(key), { success: left-- > 0 }) },
    };
    const record = Buffer.concat([Buffer.from("WSA1"), Buffer.alloc(40)]);
    const ask = (env, method, path, body) => worker.fetch(new Request("https://x/api/account" + path, {
      method, body, headers: { "x-wisp-user": "yash", authorization: "Bearer " + key(), "x-wisp-version": "1", "cf-connecting-ip": "2001:db8:1:2:3:4:5:6" },
    }), env);
    const all = [["GET", "/state"], ["GET", "/records"], ["PUT", "/records/" + id(), record], ["DELETE", "", JSON.stringify({ auth: key() })]];
    for (const [method, path, body] of all) assert.equal((await ask(env, method, path, body)).status, 401, method + " " + path);
    assert.deepEqual(keys, Array(4).fill("2001:db8:1:2::/64"), "counted by sender, once each");
    asked.length = 0;
    for (const [method, path, body] of all) {
      const r = await ask(env, method, path, body);
      assert.deepEqual([r.status, await r.json()], [429, { error: "Too many requests. Wait a minute." }], method + " " + path);
    }
    assert.deepEqual(asked, [], "the object hears nothing of it");
    // No such binding (dev.sh, an older config): as before.
    assert.equal((await ask({ ACCOUNTS: env.ACCOUNTS }, "GET", "/state")).status, 401);
    assert.deepEqual(asked, ["ask"]);
  },
  async "2,000 records at most, and a deleted one makes room"() {
    const o = await made(), rows = Array.from({ length: 1999 }, id);
    for (const rid of rows) o.sql.exec("INSERT INTO record VALUES (?, 1, 1, 0, 0)", rid);
    const last = id();
    assert.equal((await put(o, last, 1)).status, 200);
    const over = await put(o, id(), 1);
    assert.deepEqual([over.status, over.body.code], [413, "full"]);
    assert.equal((await put(o, last, 2)).status, 200);
    assert.equal((await del(o, rows[0], 2)).status, 200);
    assert.equal((await put(o, id(), 1)).status, 200);
  },
};

let failed = 0;
for (const [what, run] of Object.entries(checks)) {
  try { await run(); console.log("ok    " + what); } catch (e) { failed++; console.log("FAIL  " + what + "\n" + e.stack.split("\n").slice(0, 8).join("\n")); }
}
console.log(failed ? `account object: ${failed} checks failed` : "account object: all checks passed");
process.exit(failed ? 1 : 0);
