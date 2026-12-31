// wisp accounts: a username's profiles, sealed on the device with a key this server never sees, for the one device that is logged in.
// The design, with every request and state: docs/superpowers/specs/2026-12-30-accounts-design.md.
import { DurableObject } from "cloudflare:workers";
import { headers, json, readUpTo, sender } from "./common.js";

const MB = 1024 * 1024;
const MAX_RECORD = 6 * MB;
const MAX_RECORDS = 2000;
const CHUNK = MB; // a SQLite row in a Durable Object holds at most 2 MB
const MAGIC = "WSA1";
const USER = /^[a-z0-9][a-z0-9._-]{2,31}$/;
const RECORD = /^[0-9a-f]{32}$/;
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
    // Requests of the one device, and of all the others: those cannot use up its allowance.
    this.rates = { mine: { at: 0, n: 0 }, others: { at: 0, n: 0 } };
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
      this.sql.exec("CREATE TABLE IF NOT EXISTS account (auth TEXT, recovery TEXT, wrapped TEXT, wrapped_recovery TEXT, fails INTEGER, locked INTEGER, in_fails INTEGER, in_locked INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS session (id TEXT PRIMARY KEY, state TEXT, device TEXT, at INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS record (id TEXT PRIMARY KEY, version INTEGER, size INTEGER, at INTEGER, gone INTEGER)");
      this.sql.exec("CREATE TABLE IF NOT EXISTS part (id TEXT, n INTEGER, bytes BLOB, PRIMARY KEY (id, n))");
      this.sql.exec("INSERT INTO account VALUES (?, ?, ?, ?, 0, 0, 0, 0)", a, r, wrapped, wrapped_recovery);
      this.sql.exec("INSERT INTO session VALUES (?, 'active', ?, ?)", session, device, Date.now());
    });
    return ok({ session: token }, 201);
  }

  /**
   * Whether `secret` is the account's `column`. Null when it is; else the answer to give. Wrong passwords are counted.
   * Recovery codes are not, and no lock stops them: nobody can guess 160 random bits, and it is the owner's way in while
   * a stranger's wrong passwords keep the account locked. `inside`: the session of the one device, which has a count and
   * a lock of its own, so that a stranger's wrong passwords do not stop it from changing the password. Another request
   * may come in while the secret is hashed, so whether it is still the one device is asked after that.
   */
  async refuse(column, secret, what, inside) {
    const [count, lock] = inside ? ["in_fails", "in_locked"] : ["fails", "locked"];
    const given = await hash(secret);
    const out = inside && this.notTheOne(inside);
    if (out) return out;
    const acc = this.account();
    if (!acc) return wrong(what);
    if (column === "recovery") return same(acc.recovery, given) ? null : wrong(what);
    if (acc[lock] > Date.now()) return no("Too many wrong tries. Wait 15 minutes.", 429);
    if (same(acc[column], given)) {
      if (acc[count]) this.sql.exec(`UPDATE account SET ${count} = 0`);
      return null;
    }
    const fails = acc[count] + 1;
    if (fails >= TRIES) this.sql.exec(`UPDATE account SET ${count} = 0, ${lock} = ?`, Date.now() + LOCK_MS);
    else this.sql.exec(`UPDATE account SET ${count} = ?`, fails);
    return wrong(what);
  }

  /** Null while `id` is the session of the one device, else the answer to give. Read without a wait: nothing comes between this and what follows. */
  notTheOne(id) {
    if (!this.account() || !this.sql.exec("SELECT 1 FROM session WHERE id = ?", id).toArray().length) return unknown();
    const { state, other } = this.describe(id);
    return state === "active" ? null : no("You logged in on another device.", 403, { state, other });
  }

  async login({ auth, device }) {
    const next = await newSession(); // first: nothing may come between checking the password and letting in
    return (await this.refuse("auth", auth, "password")) ?? this.enter(next, device);
  }

  async openRecovery({ recovery_auth }) {
    return (await this.refuse("recovery", recovery_auth, "recovery code")) ?? ok({ wrapped_recovery: this.account().wrapped_recovery });
  }

  async recover({ recovery_auth, auth, wrapped, device }) {
    const [a, next] = [await hash(auth), await newSession()];
    const refused = await this.refuse("recovery", recovery_auth, "recovery code");
    if (refused) return refused;
    this.sql.exec("UPDATE account SET auth = ?, wrapped = ?, fails = 0, locked = 0, in_fails = 0, in_locked = 0", a, wrapped);
    this.shutOut();
    return this.enter(next, device);
  }

  /**
   * The password is new: whoever got in with the old one is out, but for the session `but`. The rows stay, as "shut": an
   * honest device among them must learn that it was replaced, not only that it has to log in again.
   */
  shutOut(but = "") {
    this.sql.exec("UPDATE session SET at = ? WHERE state = 'active' AND id != ?", Date.now(), but);
    this.sql.exec("UPDATE session SET state = 'shut' WHERE id != ?", but);
  }

  /**
   * A new session, the one device from now on. The one before is not asked for anything: it backs up when its user
   * says or leaves wisp, and finds out here when it next looks.
   */
  enter({ token, id }, device) {
    const now = Date.now();
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("UPDATE session SET state = 'replaced', at = ? WHERE state = 'active'", now);
      this.sql.exec("INSERT INTO session VALUES (?, 'active', ?, ?)", id, device, now);
      this.sql.exec("DELETE FROM session WHERE state IN ('replaced', 'shut') AND id NOT IN (SELECT id FROM session WHERE state IN ('replaced', 'shut') ORDER BY at DESC LIMIT ?)", OLD_SESSIONS);
    });
    return ok({ session: token, wrapped: this.account().wrapped, ...this.describe(id) });
  }

  /** What `GET /state` says about a session. One that is shut out hears "replaced", which every wisp knows. */
  describe(id) {
    if (this.sql.exec("SELECT state FROM session WHERE id = ?", id).one().state === "active") return { state: "active", other: null };
    const other = this.sql.exec("SELECT device, at FROM session WHERE state = 'active'").toArray()[0];
    return { state: "replaced", other: other ?? null };
  }

  /** The session of a token, or null. Nothing is written: a look costs no row. */
  async session(token) {
    const id = await hash(token);
    if (!this.account()) return null;
    const me = this.sql.exec("SELECT state FROM session WHERE id = ?", id).toArray()[0];
    return me ? { id, shut: me.state === "shut", ...this.describe(id) } : null;
  }

  /** Whether a token is of any use, asked before a big body is read. */
  async knows(token) { return !!(await this.session(token)); }

  busy(whose) {
    const now = Date.now(), rate = this.rates[whose];
    if (now - rate.at > 60_000) Object.assign(rate, { at: now, n: 0 });
    return ++rate.n > 3000;
  }

  /** Everything a logged-in device asks. `bytes` is a record's new content. */
  async ask(token, method, path, { body, bytes, version } = {}) {
    const s = await this.session(token);
    if (!s) return unknown(); // not counted: anybody can send these, and the allowance is the owner's
    const { id, state, other, shut } = s;
    if (this.busy(state === "active" ? "mine" : "others")) return no("Too many requests. Wait a minute.", 429);
    if (method === "GET" && path === "/state") return ok({ state, other });
    // Logging out. One that was taken over meanwhile is not forgotten: it has to be able to learn that,
    // or it keeps its profiles.
    if (method === "POST" && path === "/release") {
      if (state === "active") this.sql.exec("DELETE FROM session WHERE id = ?", id);
      return ok();
    }
    const works = state === "active";
    const record = path.startsWith("/records/") ? path.slice(9) : null;
    if (record !== null && !RECORD.test(record)) return no("Not found", 404);
    // Not a 403: a wisp whose earlier answer got lost takes that for "the server has it already", and would remove the profile.
    // This says "not saved", whatever is here, so the profile stays on the device.
    if (method === "PUT" && record && shut) return no("The password was changed. Log in again to save this.", 409, { version: 0 });
    if (method === "PUT" && record && (works || state === "replaced")) return this.put(record, version, bytes, works);
    if (!works) return no("You logged in on another device.", 403, { state, other });
    if (method === "POST" && path === "/password") {
      const a = await hash(body.auth);
      // Sent again because the answer got lost: what it asks for is so already. Only who has the new password can ask this.
      const acc = this.account();
      if (!this.notTheOne(id) && same(acc.auth, a) && acc.wrapped === body.wrapped) return ok();
      const refused = await this.refuse("auth", body.old_auth, "password", id);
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

  /**
   * How many records are not deleted: kept in a row of its own, for counting them reads every record. An account without
   * the row yet is counted once. Whatever changes `record` changes this with it, in one transaction. An account has no
   * size limit of its own: what Cloudflare can hold is the limit, and index.js says so when it is reached.
   */
  total() {
    this.sql.exec("CREATE TABLE IF NOT EXISTS total (n INTEGER)");
    const kept = this.sql.exec("SELECT n FROM total").toArray()[0];
    if (kept) return kept;
    this.sql.exec("INSERT INTO total SELECT COUNT(*) FROM record WHERE gone = 0");
    return this.sql.exec("SELECT n FROM total").one();
  }

  /** `n` records more than before, or fewer. */
  count(n) { this.sql.exec("UPDATE total SET n = n + ?", n); }

  /** A new version of a record: exactly one more than the last. A replaced device may only add what was never here. */
  put(id, version, bytes, works) {
    const old = this.record(id);
    if (!works && old) return no("You logged in on another device.", 403, { state: "replaced" });
    if (version !== (old?.version ?? 0) + 1) return no("Another version was saved first.", 409, { version: old?.version ?? 0 });
    const had = old && !old.gone ? 1 : 0; // what this one takes the place of
    if (this.total().n - had >= MAX_RECORDS) return no(`An account holds ${MAX_RECORDS} profiles at most.`, 413, { code: "full" });
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM part WHERE id = ?", id);
      for (let n = 0; n * CHUNK < bytes.byteLength; n++) this.sql.exec("INSERT INTO part VALUES (?, ?, ?)", id, n, bytes.slice(n * CHUNK, (n + 1) * CHUNK));
      this.sql.exec("INSERT OR REPLACE INTO record VALUES (?, ?, ?, ?, 0)", id, version, bytes.byteLength, Date.now());
      this.count(1 - had);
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
    this.total(); // first: an account without one yet is added up with this record still in it
    this.ctx.storage.transactionSync(() => {
      this.count(-1);
      this.sql.exec("DELETE FROM part WHERE id = ?", id);
      this.sql.exec("UPDATE record SET version = ?, size = 0, at = ?, gone = 1 WHERE id = ?", version, Date.now(), id);
    });
    return ok({ version });
  }

  /** The whole account, on the active device and with the password. */
  async erase(token, { auth }) {
    const s = await this.session(token);
    if (!s) return unknown();
    if (s.state !== "active") return no("You logged in on another device.", 403, { state: s.state });
    const refused = await this.refuse("auth", auth, "password", s.id);
    if (refused) return refused;
    await this.ctx.storage.deleteAll();
    return ok();
  }
}

const newToken = () => b64(crypto.getRandomValues(new Uint8Array(32)));
const newSession = async () => { const token = newToken(); return { token, id: await hash(token) }; };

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
  // A made-up session costs a call of the object to find out, so an address is limited before it. A backup or a restore
  // is one request a profile: the limit is as high as the object's own, and even an account of 2,000 profiles fits.
  if (env.ACCOUNT_SESSION_LIMIT && !(await env.ACCOUNT_SESSION_LIMIT.limit({ key: sender(request.headers.get("cf-connecting-ip")) })).success) return json({ error: "Too many requests. Wait a minute." }, 429);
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
    const tooBig = () => json({ error: "This profile is too big to back up (6 MB at most).", code: "big" }, 413);
    if (Number(request.headers.get("content-length") ?? 0) > MAX_RECORD) return tooBig();
    if (!(await stub.knows(token))) return json({ error: "Log in again." }, 401);
    more.bytes = await readUpTo(request, MAX_RECORD);
    if (!more.bytes) return tooBig();
    if (more.bytes.byteLength < 33 || new TextDecoder("latin1").decode(more.bytes.subarray(0, 4)) !== MAGIC) return bad();
  }
  return answer(await stub.ask(token, request.method, path, more));
}
