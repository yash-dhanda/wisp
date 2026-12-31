// Hostile requests to the account and share server: huge, cut off, wrong types, deep nesting, odd paths and methods.
// Every one must be refused in words (no 5xx), and leave what is stored as it was: node site/worker/hostile-test.mjs
// The Worker runs here on Node's own SQLite, as in account-unit-test.mjs.
import assert from "node:assert/strict";
import crypto from "node:crypto";
import { registerHooks } from "node:module";
import { DatabaseSync } from "node:sqlite";

registerHooks({
  resolve: (spec, context, next) => spec === "cloudflare:workers"
    ? { url: "data:text/javascript,export class DurableObject { constructor(ctx, env) { this.ctx = ctx; this.env = env; } }", shortCircuit: true }
    : next(spec, context),
});
globalThis.crypto.subtle.timingSafeEqual = crypto.timingSafeEqual;
const { default: worker, Account, Share } = await import("./index.js");

/** Objects by name, each with a database of its own. */
function namespace(Class) {
  const all = new Map();
  const make = () => {
    let db = new DatabaseSync(":memory:");
    const sql = {
      exec(text, ...values) {
        const rows = db.prepare(text).all(...values);
        return { toArray: () => rows, one: () => (assert.equal(rows.length, 1, text), rows[0]), [Symbol.iterator]: () => rows[Symbol.iterator]() };
      },
    };
    const transactionSync = (run) => {
      db.exec("BEGIN");
      try { run(); db.exec("COMMIT"); } catch (e) { db.exec("ROLLBACK"); throw e; }
    };
    const storage = { sql, transactionSync, setAlarm: async () => {}, deleteAll: async () => { db = new DatabaseSync(":memory:"); } };
    const object = new Class({ storage, waitUntil: () => {} }, {});
    const dump = () => db.prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").all()
      .map(({ name }) => [name, db.prepare(`SELECT * FROM ${name}`).all()]);
    return { object, dump };
  };
  return {
    idFromName: (name) => name,
    get: (name) => (all.get(name) ?? all.set(name, make()).get(name)).object,
    /** Everything stored in all of them. A name that was only asked about holds nothing. */
    stored: () => JSON.stringify([...all].map(([name, o]) => [name, o.dump()]).filter(([, tables]) => tables.length)),
  };
}

const env = { ACCOUNTS: namespace(Account), SHARES: namespace(Share), ASSETS: { fetch: async () => new Response("static") } };
const stored = () => env.ACCOUNTS.stored() + env.SHARES.stored();

async function ask(method, path, { headers = {}, body } = {}) {
  const init = { method, headers, body, duplex: "half" };
  // Node's Request refuses a body on GET and HEAD, and some method names; the Worker reads only these four things.
  let request;
  try { request = new Request("https://x" + path, init); }
  catch { request = { url: new URL("https://x" + path).href, method, headers: new Headers(headers), body: null }; }
  const r = await worker.fetch(request, env);
  const text = await r.text();
  let json = null;
  try { json = JSON.parse(text); } catch {}
  return { status: r.status, json, text };
}

/** A body that comes in pieces and says nothing about its length; `cut` ends it with an error, as a lost connection does. */
function pieces(chunks, { cut } = {}) {
  let at = 0;
  return new ReadableStream({
    pull(c) {
      if (at < chunks.length) c.enqueue(chunks[at++]);
      else if (cut) c.error(new Error("Network connection lost."));
      else c.close();
    },
  });
}

/** No end of it: the Worker has to stop reading by itself. `sent.bytes` is how much it took. */
function endless(sent) {
  const chunk = new Uint8Array(64 * 1024).fill(65);
  return new ReadableStream({ pull(c) { sent.bytes += chunk.length; c.enqueue(chunk); } });
}

const key = () => crypto.randomBytes(32).toString("base64url");
const hex = () => crypto.randomBytes(16).toString("hex");
const MB = 1024 * 1024;
const sealed = (magic, n = 40) => { const b = new Uint8Array(n); b.set(new TextEncoder().encode(magic)); return b; };

const wrapped = "w".repeat(86), auth = key(), recovery = key(), rid = hex();
const good = { user: "yash", auth, recovery_auth: recovery, wrapped, wrapped_recovery: wrapped, device: "Mac" };
const made = await ask("POST", "/api/account/new", { body: JSON.stringify(good) });
assert.equal(made.status, 201);
const signed = { "x-wisp-user": "yash", authorization: "Bearer " + made.json.session };
assert.equal((await ask("PUT", "/api/account/records/" + rid, { headers: { ...signed, "x-wisp-version": "1" }, body: sealed("WSA1") })).status, 200);
const link = (await ask("POST", "/api/share", { body: sealed("WSP1") })).json;
assert.ok(link.id);
const start = stored();

/** Refused with words, and nothing stored or lost. */
function refused(r, what, statuses = [400, 401, 403, 404, 409, 413]) {
  assert.ok(statuses.includes(r.status), `${what}: ${r.status} ${r.text.slice(0, 200)}`);
  if (r.text) assert.equal(typeof r.json?.error, "string", `${what}: ${r.text.slice(0, 200)}`);
  assert.equal(stored(), start, what + ": what is stored changed");
}

const open = ["/api/account/new", "/api/account/login", "/api/account/recover/open", "/api/account/recover"];
// Where a JSON body is read: the four open ones, a new password, and erasing the account.
const reading = [...open.map((path) => ["POST", path, {}]), ["POST", "/api/account/password", signed], ["DELETE", "/api/account", signed]];

const checks = {
  async "JSON bodies cut off, of the wrong type, deeply nested or huge"() {
    const bodies = [
      "", " ", "{", '{"user":"yash"', JSON.stringify(good).slice(0, -1), "null", "true", "7", '"yash"', "[]", "[null]", "{}",
      "[".repeat(4096), "[".repeat(2048) + "]".repeat(2048), '{"a":'.repeat(800), "\0\0\0\0", new Uint8Array([0xff, 0xfe, 0x7b]),
      '{"__proto__":{"user":"yash"}}', "1e999999", JSON.stringify({ ...good, pad: "x".repeat(5000) }), new Uint8Array(8 * MB),
    ];
    for (const [method, path, headers] of reading) {
      for (const body of bodies) refused(await ask(method, path, { headers, body }), `${method} ${path} ${String(body).slice(0, 30)}`, [400]);
    }
  },
  async "each field of the wrong type, size or alphabet"() {
    const odd = [undefined, null, true, 7, [], {}, { toString: 1 }, "", "x".repeat(3000)];
    const shaped = {
      user: [...odd, ["yash"], "ab", "a".repeat(33), "Yash", "-ash", "yash\n", "../yash", "yash\0"],
      auth: [...odd, [auth], auth.slice(1), auth + "A", auth.slice(1) + "=", auth.slice(1) + "+"],
      recovery_auth: [...odd, [recovery], recovery.slice(1), recovery + "\n"],
      wrapped: [...odd, wrapped.slice(1), wrapped + "w"],
      wrapped_recovery: [...odd, wrapped.slice(1), wrapped + "w"],
      device: [...odd, "a".repeat(61), "a\nb", "a\0b", "\u001b[2J", "a\u0085"],
    };
    const takes = { "/api/account/new": Object.keys(shaped), "/api/account/login": ["user", "auth", "device"], "/api/account/recover/open": ["user", "recovery_auth"], "/api/account/recover": ["user", "recovery_auth", "auth", "wrapped", "device"] };
    for (const [path, names] of Object.entries(takes)) {
      for (const name of names) {
        for (const value of shaped[name]) refused(await ask("POST", path, { body: JSON.stringify({ ...good, [name]: value }) }), `${path} ${name}=${JSON.stringify(value)?.slice(0, 30)}`, [400]);
      }
    }
    for (const name of ["old_auth", "auth", "wrapped"]) {
      for (const value of shaped[name === "wrapped" ? "wrapped" : "auth"]) {
        refused(await ask("POST", "/api/account/password", { headers: signed, body: JSON.stringify({ old_auth: auth, auth, wrapped, [name]: value }) }), `password ${name}`, [400]);
      }
    }
  },
  async "a body with no end is not read to the end"() {
    for (const [method, path, headers, max] of [
      ...reading.map((r) => [...r, 4096]),
      ["PUT", "/api/account/records/" + rid, { ...signed, "x-wisp-version": "2" }, 6 * MB],
      ["POST", "/api/share", {}, 6 * MB],
    ]) {
      for (const length of [undefined, "1", "-1", "abc"]) {
        const sent = { bytes: 0 };
        const r = await ask(method, path, { headers: { ...headers, ...(length && { "content-length": length }) }, body: endless(sent) });
        refused(r, `${method} ${path} ${length}`, [400, 413]);
        assert.ok(sent.bytes <= max + MB, `${path}: ${sent.bytes} bytes taken`);
      }
    }
  },
  async "a body whose connection is lost stores nothing"() {
    const half = [sealed("WSA1", 100)];
    for (const [method, path, headers, chunk] of [
      ...reading.map((r) => [...r, [new TextEncoder().encode('{"user":"ya')]]),
      ["PUT", "/api/account/records/" + rid, { ...signed, "x-wisp-version": "2" }, half],
      ["POST", "/api/share", {}, [sealed("WSP1", 100)]],
    ]) {
      // 503: nobody is left to hear it, but it must not count as saved.
      refused(await ask(method, path, { headers, body: pieces(chunk, { cut: true }) }), `${method} ${path}`, [503]);
    }
  },
  async "profiles of the wrong kind or size"() {
    const bad = [undefined, "", "WSA1", "WSP1", sealed("WSA1", 32), sealed("WSP1", 32), sealed("WSA2"), sealed("wsa1"), sealed("<htm"), JSON.stringify(good), new Uint8Array(100)];
    for (const body of bad) {
      refused(await ask("PUT", "/api/account/records/" + rid, { headers: { ...signed, "x-wisp-version": "2" }, body }), "record " + String(body).slice(0, 20), [400]);
      refused(await ask("POST", "/api/share", { body }), "share " + String(body).slice(0, 20), [400]);
    }
    refused(await ask("PUT", "/api/account/records/" + rid, { headers: { ...signed, "x-wisp-version": "2" }, body: sealed("WSA1", 6 * MB + 1) }), "big record", [413]);
    refused(await ask("POST", "/api/share", { body: sealed("WSP1", 6 * MB + 1) }), "big share", [413]);
    refused(await ask("POST", "/api/share", { body: pieces([sealed("WSP1", 6 * MB), new Uint8Array(1)]) }), "big share in pieces", [413]);
  },
  async "odd headers"() {
    const record = "/api/account/records/" + rid;
    for (const version of ["", "0", "-1", "02", "2.0", "2e0", "0x2", "+2", "2, 2", "NaN", "Infinity", "9".repeat(16), "1".repeat(10_000)]) {
      for (const method of ["PUT", "DELETE"]) refused(await ask(method, record, { headers: { ...signed, "x-wisp-version": version }, body: sealed("WSA1") }), `${method} version ${version.slice(0, 20)}`, [400]);
    }
    refused(await ask("PUT", record, { headers: { ...signed, "x-wisp-version": "9".repeat(15) }, body: sealed("WSA1") }), "a version far ahead", [409]);
    for (const authorization of ["", "Bearer", "Bearer ", "bearer " + made.json.session, "Bearer " + made.json.session + "x", "Basic eWFzaDp4", "Bearer " + "a".repeat(100_000), "Bearer " + key()]) {
      refused(await ask("GET", "/api/account/records", { headers: { ...signed, authorization } }), "authorization " + authorization.slice(0, 20), [401]);
    }
    for (const user of ["", "ab", "nobody", "YASH", "yash, yash", "../yash", "a".repeat(100_000), "y\u00e9sh"]) {
      refused(await ask("GET", "/api/account/records", { headers: { ...signed, "x-wisp-user": user } }), "user " + user.slice(0, 20), [401]);
    }
    for (const hours of ["", "0", "-1", "2", "1e9", "NaN", "24h", "1,24", "1".repeat(10_000)]) {
      refused(await ask("POST", "/api/share", { headers: { "x-wisp-hours": hours }, body: sealed("WSP1") }), "hours " + hours.slice(0, 20), [400]);
    }
    for (const revoke of ["", "x", link.id, "a".repeat(100_000), "\u00ff\u00e9"]) {
      refused(await ask("DELETE", "/api/share/" + link.id, { headers: { "x-wisp-revoke": revoke } }), "revoke " + revoke.slice(0, 20), [404]);
    }
  },
  async "odd paths and methods, signed in and not"() {
    const tails = [
      "", "/", "//", "/x", "/new/", "/login/x", "/NEW", "/__proto__", "/constructor", "/toString", "/hasOwnProperty", "/state/", "/state/x",
      "/records/", "/records//", "/records/x", "/records/" + rid + "/", "/records/" + rid.toUpperCase(), "/records/" + rid.slice(1), "/records/" + rid + "0",
      "/records/%2e%2e", "/records/../../share", "/records/%00", "/records/%zz", "/records/\u202e", "/%73tate", "/" + "a".repeat(20_000),
      "/password/", "/release/x", "/records", "/records/" + rid, "/state", "/password", "/release", ...open.map((p) => p.slice("/api/account".length)),
    ];
    const shares = ["", "/", "//", "/x", "/__proto__", "/" + link.id + "/", "/" + link.id + "/take/", "/" + link.id + "/take/x", "/" + link.id + "/TAKE", "/" + link.id + "/look", "/" + link.id + "x", "/" + link.id.slice(1), "/%2e%2e", "//" + link.id, "/" + "a".repeat(20_000)];
    const paths = [...tails.map((t) => "/api/account" + t), ...shares.map((t) => "/api/share" + t), "/api", "/api/", "/api/x", "/api/accounts", "/api/shares", "/api//account/state"];
    for (const method of ["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE", "OPTIONS", "PROPFIND", "post"]) {
      for (const path of paths) {
        for (const headers of [{}, signed]) {
          // The one request here that needs no body and is meant to change something: logging out.
          if (/^post$/i.test(method) && headers === signed && path === "/api/account/release") continue;
          const r = await ask(method, path, { headers, body: ["GET", "HEAD"].includes(method) ? undefined : "junk" });
          const what = `${method} ${path.slice(0, 60)} ${headers === signed ? "signed in" : ""}`;
          assert.ok(r.status < 500, `${what}: ${r.status} ${r.text.slice(0, 200)}`);
          assert.equal(stored(), start, what + ": what is stored changed");
        }
      }
    }
  },
  async "after all of it, the record and the link are still there"() {
    assert.equal((await ask("GET", "/api/account/records/" + rid, { headers: signed })).text.length, 40);
    assert.equal((await ask("POST", `/api/share/${link.id}/take`)).text.length, 40);
  },
};

const log = console.error;
console.error = () => {}; // index.js logs each cut-off body
let failed = 0;
for (const [what, run] of Object.entries(checks)) {
  try { await run(); console.log("ok    " + what); } catch (e) { failed++; console.log("FAIL  " + what + "\n" + e.stack.split("\n").slice(0, 8).join("\n")); }
}
console.error = log;
console.log(failed ? `hostile input: ${failed} checks failed` : "hostile input: all checks passed");
process.exit(failed ? 1 : 0);
