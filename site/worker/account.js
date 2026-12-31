// wisp accounts: a username's profiles, sealed on the device with a key this server never sees, for the one device that is logged in.
// The design, with every request and state: docs/superpowers/specs/2026-12-30-accounts-design.md.
import { DurableObject } from "cloudflare:workers";
import { headers, json, readUpTo, sender } from "./common.js";

const MB = 1024 * 1024;
const MAX_RECORD = 6 * MB;
const MAX_ACCOUNT = 300 * MB;
const MAX_RECORDS = 2000;
const CHUNK = MB; // a SQLite row in a Durable Object holds at most 2 MB
const MAGIC = "WSA1";
const USER = /^[a-z0-9][a-z0-9._-]{2,31}$/;
const RECORD = /^[0-9a-f]{32}$/;
const SEEN_MS = 45_000; // a device heard from this recently is probably still running
const WAIT_MS = 40_000;
const TRIES = 10;
const LOCK_MS = 15 * 60_000;
const OLD_SESSIONS = 10; // so many replaced and shut out devices still learn that they were

const b64 = (bytes) => btoa(String.fromCharCode(...new Uint8Array(bytes))).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
const hash = async (text) => b64(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
const same = (a, b) => a.length === b.length && crypto.subtle.timingSafeEqual(new TextEncoder().encode(a), new TextEncoder().encode(b));
const no = (error, status, more = {}) => ({ status, body: { error, ...more } });
const ok = (body = {}, status = 200) => ({ status, body });
const wrong = (what) => no(`The username or ${what} is not right.`, 403, { code: "wrong" });
const unknown = () => no("Log in again.", 401);

/** One account. The object is named by the username. */
export class Account extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
    this.rate = { at: 0, n: 0 };
  }

  account() {
    // Asking about a name nobody took must not write anything.
    if (!this.sql.exec("SELECT 1 FROM sqlite_master WHERE name = 'account'").toArray().length) return null;
    return this.sql.exec("SELECT * FROM account").toArray()[0] ?? null;
  }

  async make({ auth, recovery_auth, wrapped, wrapped_recovery, device }) {
    const [a, r, token] = [await hash(auth), await hash(recovery_auth), newToken()];
    const session = await hash(token);
    if (this.account()) return no("That username is taken.", 409, { code: "taken" });
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("CREATE TABLE IF NOT EXISTS account (auth TEXT, recovery TEXT, wrapped TEXT, wrapped_recovery TEXT, fails INTEGER, locked INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS session (id TEXT PRIMARY KEY, state TEXT, device TEXT, at INTEGER, seen INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS record (id TEXT PRIMARY KEY, version INTEGER, size INTEGER, at INTEGER, gone INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS part (id TEXT, n INTEGER, bytes BLOB, PRIMARY KEY (id, n))");
      this.sql.exec("INSERT INTO account VALUES (?, ?, ?, ?, 0, 0)", a, r, wrapped, wrapped_recovery);
      this.sql.exec("INSERT INTO session VALUES (?, 'active', ?, ?, ?)", session, device, Date.now(), Date.now());
    });
    return ok({ session: token }, 201);
  }

  /**
   * Whether `secret` is the account's `column`. Null when it is; else the answer to give. Wrong passwords are counted.
   * Recovery codes are not, and no lock stops them: nobody can guess 160 random bits, and it is the owner's way in while
   * a stranger's wrong passwords keep the account locked.
   */
  async refuse(column, secret, what) {
    const given = await hash(secret);
    const acc = this.account();
    if (!acc) return wrong(what);
    if (column === "recovery") return same(acc.recovery, given) ? null : wrong(what);
    if (acc.locked > Date.now()) return no("Too many wrong tries. Wait 15 minutes.", 429);
    if (same(acc[column], given)) {
      if (acc.fails) this.sql.exec("UPDATE account SET fails = 0");
      return null;
    }
    const fails = acc.fails + 1;
    if (fails >= TRIES) this.sql.exec("UPDATE account SET fails = 0, locked = ?", Date.now() + LOCK_MS);
    else this.sql.exec("UPDATE account SET fails = ?", fails);
    return wrong(what);
  }

  async login({ auth, device }) {
    return (await this.refuse("auth", auth, "password")) ?? this.enter(device);
  }

  async openRecovery({ recovery_auth }) {
    return (await this.refuse("recovery", recovery_auth, "recovery code")) ?? ok({ wrapped_recovery: this.account().wrapped_recovery });
  }

  async recover({ recovery_auth, auth, wrapped, device }) {
    const a = await hash(auth);
    const refused = await this.refuse("recovery", recovery_auth, "recovery code");
    if (refused) return refused;
    this.sql.exec("UPDATE account SET auth = ?, wrapped = ?, fails = 0, locked = 0", a, wrapped);
    this.shutOut();
    return this.enter(device);
  }

  /**
   * The password is new: whoever got in with the old one is out, but for the session `but`. The rows stay, as "shut": an
   * honest device among them must learn that it was replaced, not only that it has to log in again.
   */
  shutOut(but = "") {
    this.sql.exec("UPDATE session SET at = ? WHERE state IN ('active', 'waiting') AND id != ?", Date.now(), but);
    this.sql.exec("UPDATE session SET state = 'shut' WHERE id != ?", but);
  }

  /** A new session: active at once, or waiting while the device that is active now is still there to send its changes. */
  async enter(device) {
    const token = newToken();
    const id = await hash(token);
    const now = Date.now();
    this.settle();
    const active = this.active();
    const wait = active && active.seen > now - SEEN_MS;
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("UPDATE session SET state = 'replaced', at = ? WHERE state = 'waiting'", now); // only the newest one waits
      if (!wait) this.sql.exec("UPDATE session SET state = 'replaced', at = ? WHERE state = 'active'", now);
      this.sql.exec("INSERT INTO session VALUES (?, ?, ?, ?, ?)", id, wait ? "waiting" : "active", device, now, now);
      this.sql.exec("DELETE FROM session WHERE state IN ('replaced', 'shut') AND id NOT IN (SELECT id FROM session WHERE state IN ('replaced', 'shut') ORDER BY at DESC LIMIT ?)", OLD_SESSIONS);
    });
    return ok({ session: token, wrapped: this.account().wrapped, ...this.describe(id) });
  }

  active() { return this.sql.exec("SELECT * FROM session WHERE state = 'active'").toArray()[0]; }
  waiting() { return this.sql.exec("SELECT * FROM session WHERE state = 'waiting'").toArray()[0]; }

  promote(id) {
    const now = Date.now();
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("UPDATE session SET state = 'replaced', at = ? WHERE state = 'active'", now);
      this.sql.exec("UPDATE session SET state = 'active', at = ? WHERE id = ?", now, id);
    });
  }

  /** The waiting device's time is up. */
  settle() {
    const w = this.waiting();
    if (w && (w.at + WAIT_MS <= Date.now() || !this.active())) this.promote(w.id);
  }

  /** What `GET /state` says about a session. One that is shut out hears "replaced", which every wisp knows. */
  describe(id) {
    const me = this.sql.exec("SELECT * FROM session WHERE id = ?", id).toArray()[0];
    const next = this.waiting();
    const state = me.state === "active" && next ? "handover" : me.state === "shut" ? "replaced" : me.state;
    const other = state === "waiting" || state === "replaced" ? this.active() : state === "handover" ? next : null;
    return { state, other: other ? { device: other.device, at: other.at } : null };
  }

  /** The session of a token, now seen, or null. */
  async session(token) {
    const id = await hash(token);
    if (!this.account()) return null;
    this.settle();
    const me = this.sql.exec("SELECT state FROM session WHERE id = ?", id).toArray()[0];
    if (!me) return null;
    this.sql.exec("UPDATE session SET seen = ? WHERE id = ?", Date.now(), id);
    return { id, shut: me.state === "shut", ...this.describe(id) };
  }

  /** Whether a token is of any use, asked before a big body is read. */
  async knows(token) { return !!(await this.session(token)); }

  busy() {
    const now = Date.now();
    if (now - this.rate.at > 60_000) this.rate = { at: now, n: 0 };
    return ++this.rate.n > 3000;
  }

  /** Everything a logged-in device asks. `bytes` is a record's new content. */
  async ask(token, method, path, { body, bytes, version } = {}) {
    const s = await this.session(token);
    if (!s) return unknown(); // not counted: anybody can send these, and the allowance is the owner's
    if (this.busy()) return no("Too many requests. Wait a minute.", 429);
    const { id, state, other, shut } = s;
    if (method === "GET" && path === "/state") return ok({ state, other });
    if (method === "POST" && path === "/release") {
      // Not one that was taken over meanwhile: it has to be able to learn that, or it keeps its profiles.
      this.sql.exec("DELETE FROM session WHERE id = ? AND state = 'waiting'", id);
      if (state === "handover") this.promote(this.waiting().id); // this one is "replaced" now, and can still ask why
      else if (state === "active") this.sql.exec("DELETE FROM session WHERE id = ?", id);
      return ok();
    }
    if (method === "POST" && path === "/now" && state !== "replaced") {
      if (state === "waiting") this.promote(id);
      return ok(this.describe(id));
    }
    const works = state === "active" || state === "handover";
    const record = path.startsWith("/records/") ? path.slice(9) : null;
    if (record !== null && !RECORD.test(record)) return no("Not found", 404);
    // Not a 403: a wisp whose earlier answer got lost takes that for "the server has it already", and would remove the profile.
    // This says "not saved", whatever is here, so the profile stays on the device.
    if (method === "PUT" && record && shut) return no("The password was changed. Log in again to save this.", 409, { version: 0 });
    if (method === "PUT" && record && (works || state === "replaced")) return this.put(record, version, bytes, works);
    if (!works) return no(state === "waiting" ? "The other device is still sending its changes." : "You logged in on another device.", 403, { state, other });
    if (method === "POST" && path === "/password") {
      const a = await hash(body.auth);
      const refused = await this.refuse("auth", body.old_auth, "password");
      if (refused) return refused;
      this.sql.exec("UPDATE account SET auth = ?, wrapped = ?", a, body.wrapped);
      this.shutOut(id);
      return ok();
    }
    if (method === "GET" && path === "/records") {
      const records = this.sql.exec("SELECT * FROM record ORDER BY id").toArray();
      return ok({ records: records.map((r) => ({ ...r, gone: !!r.gone })) });
    }
    if (method === "GET" && record) return this.get(record);
    if (method === "DELETE" && record) return this.remove(record, version);
    return no("Not found", 404);
  }

  record(id) { return this.sql.exec("SELECT * FROM record WHERE id = ?", id).toArray()[0]; }

  /** A new version of a record: exactly one more than the last. A replaced device may only add what was never here. */
  put(id, version, bytes, works) {
    const old = this.record(id);
    if (!works && old) return no("You logged in on another device.", 403, { state: "replaced" });
    if (version !== (old?.version ?? 0) + 1) return no("Another version was saved first.", 409, { version: old?.version ?? 0 });
    const sum = this.sql.exec("SELECT COUNT(*) AS n, COALESCE(SUM(size), 0) AS size FROM record WHERE gone = 0 AND id != ?", id).one();
    if (sum.n >= MAX_RECORDS) return no(`An account holds ${MAX_RECORDS} profiles at most.`, 413, { code: "full" });
    if (sum.size + bytes.byteLength > MAX_ACCOUNT) return no("This account is full (300 MB).", 413, { code: "full" });
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM part WHERE id = ?", id);
      for (let n = 0; n * CHUNK < bytes.byteLength; n++) this.sql.exec("INSERT INTO part VALUES (?, ?, ?)", id, n, bytes.slice(n * CHUNK, (n + 1) * CHUNK));
      this.sql.exec("INSERT OR REPLACE INTO record VALUES (?, ?, ?, ?, 0)", id, version, bytes.byteLength, Date.now());
    });
    return ok({ version });
  }

  get(id) {
    const r = this.record(id);
    if (!r || r.gone) return no("Not found", 404);
    const out = new Uint8Array(r.size);
    let at = 0;
    for (const { bytes } of this.sql.exec("SELECT bytes FROM part WHERE id = ? ORDER BY n", id)) { out.set(new Uint8Array(bytes), at); at += bytes.byteLength; }
    return { status: 200, bytes: out, version: r.version };
  }

  remove(id, version) {
    const old = this.record(id);
    if (!old) return no("Not found", 404);
    if (old.gone) return ok({ version: old.version });
    if (version !== old.version + 1) return no("Another version was saved first.", 409, { version: old.version });
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM part WHERE id = ?", id);
      this.sql.exec("UPDATE record SET version = ?, size = 0, at = ?, gone = 1 WHERE id = ?", version, Date.now(), id);
    });
    return ok({ version });
  }

  /** The whole account, on the active device and with the password. */
  async erase(token, { auth }) {
    const s = await this.session(token);
    if (!s) return unknown();
    if (s.state !== "active" && s.state !== "handover") return no("You logged in on another device.", 403, { state: s.state });
    const refused = await this.refuse("auth", auth, "password");
    if (refused) return refused;
    await this.ctx.storage.deleteAll();
    return ok();
  }
}

const newToken = () => b64(crypto.getRandomValues(new Uint8Array(32)));

// What a request may say: exact lengths, for these are all made by wisp. 32 bytes, and 32 sealed ones (4 + 12 + 32 + 16).
const KEY = /^[A-Za-z0-9_-]{43}$/;
const WRAPPED = /^[A-Za-z0-9_-]{86}$/;
const SHAPES = {
  auth: KEY, old_auth: KEY, recovery_auth: KEY, wrapped: WRAPPED, wrapped_recovery: WRAPPED,
  user: USER, device: /^[^\p{Cc}]{1,60}$/u,
};
const OPEN = {
  "/new": ["make", "auth", "recovery_auth", "wrapped", "wrapped_recovery", "device"],
  "/login": ["login", "auth", "device"],
  "/recover/open": ["openRecovery", "recovery_auth"],
  "/recover": ["recover", "recovery_auth", "auth", "wrapped", "device"],
};

/** The named fields of a JSON body, or null when one is missing or odd. */
async function fields(request, names) {
  const raw = await readUpTo(request, 4096);
  let body;
  try { body = JSON.parse(new TextDecoder().decode(raw ?? new Uint8Array())); } catch { return null; }
  if (typeof body !== "object" || body === null) return null;
  const out = {};
  for (const n of names) {
    if (typeof body[n] !== "string" || !SHAPES[n].test(body[n])) return null;
    out[n] = body[n];
  }
  return out;
}

const answer = (r) => r.bytes
  ? new Response(r.bytes, { headers: { ...headers, "content-type": "application/octet-stream", "x-wisp-version": String(r.version) } })
  : json(r.body, r.status);
const of = (env, user) => env.ACCOUNTS.get(env.ACCOUNTS.idFromName(user));

export async function account(request, env) {
  const path = new URL(request.url).pathname.slice("/api/account".length).replace(/^\/$/, "");
  const bad = () => json({ error: "wisp could not read that request." }, 400);

  if (Object.hasOwn(OPEN, path)) {
    if (request.method !== "POST") return json({ error: "Not found" }, 404);
    const who = sender(request.headers.get("cf-connecting-ip"));
    const limited = async (limit) => limit && !(await limit.limit({ key: who })).success;
    if ((await limited(env.ACCOUNT_LIMIT)) || (path === "/new" && (await limited(env.ACCOUNT_NEW_LIMIT)))) return json({ error: "Too many tries. Wait a minute." }, 429);
    const [method, ...names] = OPEN[path];
    const body = await fields(request, ["user", ...names]);
    if (!body) return bad();
    return answer(await of(env, body.user)[method](body));
  }

  const user = request.headers.get("x-wisp-user") ?? "";
  const token = /^Bearer ([A-Za-z0-9_-]{43})$/.exec(request.headers.get("authorization") ?? "")?.[1];
  if (!USER.test(user) || !token) return json({ error: "Log in again." }, 401);
  const stub = of(env, user);
  if (path === "" && request.method === "DELETE") {
    const body = await fields(request, ["auth"]);
    return body ? answer(await stub.erase(token, body)) : bad();
  }
  const more = {};
  if (path === "/password") {
    more.body = await fields(request, ["old_auth", "auth", "wrapped"]);
    if (!more.body) return bad();
  }
  if (path.startsWith("/records/") && (request.method === "PUT" || request.method === "DELETE")) {
    const v = request.headers.get("x-wisp-version") ?? "";
    if (!/^[1-9][0-9]{0,14}$/.test(v)) return bad();
    more.version = Number(v);
  }
  if (request.method === "PUT") {
    const tooBig = () => json({ error: "This profile is too big to sync (6 MB at most).", code: "big" }, 413);
    if (Number(request.headers.get("content-length") ?? 0) > MAX_RECORD) return tooBig();
    if (!(await stub.knows(token))) return json({ error: "Log in again." }, 401);
    more.bytes = await readUpTo(request, MAX_RECORD);
    if (!more.bytes) return tooBig();
    if (more.bytes.byteLength < 33 || new TextDecoder("latin1").decode(more.bytes.subarray(0, 4)) !== MAGIC) return bad();
  }
  return answer(await stub.ask(token, request.method, path, more));
}
