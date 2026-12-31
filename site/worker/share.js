// Sharing a wisp profile by link. wisp encrypts the profile on the sender's device and puts the key only in the link's #part,
// which browsers never send to a server. So this holds bytes it cannot read, hands them out once, and then forgets them.
//
//   POST   /api/share           body: the sealed bytes; X-Wisp-Hours: 1, 24 or 168  -> { id, revoke, expires }
//   GET    /api/share/<id>      -> { size, expires }; does not use the link up
//   POST   /api/share/<id>/take -> the bytes, and the share is gone
//   POST   /api/share/<id>/{reserve,finish,release}  X-Wisp-Claim: a random token of the receiver
//   DELETE /api/share/<id>      X-Wisp-Revoke: the token the sender got
import { DurableObject } from "cloudflare:workers";
import { headers, json, readUpTo, sender } from "./common.js";

export const MAX_BYTES = 6 * 1024 * 1024;
const CHUNK = 1024 * 1024; // a SQLite row in a Durable Object holds at most 2 MB
const HOURS = [1, 24, 168];
const MAGIC = "WSP1"; // every sealed profile starts with this, so the store is no use as a general file host
const ID = /^[A-Za-z0-9_-]{22}$/;
const CLAIM = /^[A-Za-z0-9_-]{32}$/;
const RESERVE_MS = 5 * 60_000;
const busy = () => json({ error: "Someone is adding this profile. Try again in a few minutes." }, 409);
const sealed = (bytes) => new Response(bytes, { headers: { ...headers, "content-type": "application/octet-stream" } });

const token = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16)))).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
const hash = async (text) => new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
const gone = () => json({ error: "This link was already used, was cancelled, or has expired." }, 404);

/** One share. The object is named by the link's id; its storage is wiped on take, on cancel and at the expiry. */
export class Share extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.sql = ctx.storage.sql;
  }

  tables() {
    this.sql.exec("CREATE TABLE IF NOT EXISTS meta (size INTEGER, expires INTEGER, revoke BLOB)");
    this.sql.exec("CREATE TABLE IF NOT EXISTS part (n INTEGER PRIMARY KEY, bytes BLOB)");
  }

  meta() {
    // Asking about an id nobody made must not write anything.
    if (!this.sql.exec("SELECT 1 FROM sqlite_master WHERE name = 'meta'").toArray().length) return null;
    const row = this.sql.exec("SELECT size, expires, revoke FROM meta").toArray()[0];
    return row && row.expires > Date.now() ? row : null;
  }

  async put(bytes, hours, revoke) {
    if (this.meta()) return null; // an id is never written twice
    this.tables();
    const expires = Date.now() + hours * 3600_000;
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM meta");
      this.sql.exec("DELETE FROM part");
      for (let n = 0; n * CHUNK < bytes.byteLength; n++) this.sql.exec("INSERT INTO part VALUES (?, ?)", n, bytes.slice(n * CHUNK, (n + 1) * CHUNK));
      this.sql.exec("INSERT INTO meta VALUES (?, ?, ?)", bytes.byteLength, expires, revoke);
    });
    await this.ctx.storage.setAlarm(expires);
    return expires;
  }

  look() {
    const m = this.meta();
    return m && { size: m.size, expires: m.expires };
  }

  claim() {
    if (!this.sql.exec("SELECT 1 FROM sqlite_master WHERE name = 'claim'").toArray().length) return null;
    return this.sql.exec("SELECT token, until, finished FROM claim").toArray()[0] ?? null;
  }

  bytes(size) {
    const out = new Uint8Array(size);
    let at = 0;
    for (const { bytes } of this.sql.exec("SELECT bytes FROM part ORDER BY n")) { out.set(new Uint8Array(bytes), at); at += bytes.byteLength; }
    return out;
  }

  /** Receivers that support retry keep the bytes here until they finish adding the profile. */
  reserve(token) {
    const m = this.meta();
    if (!m) return gone();
    const held = this.claim(), now = Date.now();
    if (held && held.until > now && held.token !== token) return busy();
    this.sql.exec("CREATE TABLE IF NOT EXISTS claim (token TEXT, until INTEGER, finished INTEGER)");
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM claim");
      this.sql.exec("INSERT INTO claim VALUES (?, ?, 0)", token, Math.min(m.expires, now + RESERVE_MS));
    });
    return sealed(this.bytes(m.size));
  }

  finish(token) {
    const held = this.claim(), m = this.meta();
    if (held?.token !== token || held.until <= Date.now()) return m ? busy() : gone();
    if (held.finished) return json({ taken: true });
    if (!m) return gone();
    this.ctx.storage.transactionSync(() => {
      this.sql.exec("DELETE FROM meta");
      this.sql.exec("DELETE FROM part");
      this.sql.exec("UPDATE claim SET until = ?, finished = 1", m.expires);
    });
    return json({ taken: true });
  }

  release(token) {
    const held = this.claim();
    if (held?.token === token && !held.finished) this.sql.exec("DELETE FROM claim");
    return json({ released: true });
  }

  /** Older receivers still take the bytes in one step. */
  take() {
    const m = this.meta();
    if (!m) return gone();
    const held = this.claim();
    if (held && held.until > Date.now()) return busy();
    const out = this.bytes(m.size);
    this.wipe();
    return sealed(out);
  }

  cancel(revoke) {
    const m = this.meta();
    if (!m || !crypto.subtle.timingSafeEqual(new Uint8Array(m.revoke), revoke)) return false;
    this.wipe();
    return true;
  }

  /** The rows go at once, in the same step as the read; then the object's whole storage, its alarm too. */
  wipe() {
    this.sql.exec("DELETE FROM meta");
    this.sql.exec("DELETE FROM part");
    this.ctx.waitUntil(this.ctx.storage.deleteAll());
  }

  async alarm() {
    await this.ctx.storage.deleteAll();
  }
}

export async function share(request, env) {
  const path = new URL(request.url).pathname.slice("/api/share".length);
  const who = sender(request.headers.get("cf-connecting-ip"));
  if (env.SHARE_LIMIT && !(await env.SHARE_LIMIT.limit({ key: who })).success) return json({ error: "Too many tries. Wait a minute." }, 429);

  if (path === "" || path === "/") {
    if (request.method !== "POST") return json({ error: "Not found" }, 404);
    const hours = Number(request.headers.get("x-wisp-hours") ?? 24);
    if (!HOURS.includes(hours)) return json({ error: "A link lasts 1, 24 or 168 hours." }, 400);
    if (env.SHARE_MAKE_LIMIT && !(await env.SHARE_MAKE_LIMIT.limit({ key: who })).success) return json({ error: "Too many links at once. Wait a minute." }, 429);
    if (Number(request.headers.get("content-length") ?? 0) > MAX_BYTES) return json({ error: "This profile is too big to share by link (6 MB at most)." }, 413);
    const bytes = await readUpTo(request, MAX_BYTES);
    if (!bytes) return json({ error: "This profile is too big to share by link (6 MB at most)." }, 413);
    if (bytes.byteLength < 33 || new TextDecoder("latin1").decode(bytes.subarray(0, 4)) !== MAGIC) return json({ error: "That is not a wisp profile." }, 400);
    const id = token();
    const revoke = token();
    const expires = await env.SHARES.get(env.SHARES.idFromName(id)).put(bytes, hours, await hash(revoke));
    return expires ? json({ id, revoke, expires }, 201) : json({ error: "Try again." }, 503);
  }

  const [, id, action, extra] = path.split("/");
  if (!ID.test(id ?? "") || extra !== undefined) return json({ error: "Not found" }, 404);
  const stub = env.SHARES.get(env.SHARES.idFromName(id));
  if (request.method === "GET" && action === undefined) {
    const m = await stub.look();
    const response = m ? json(m) : gone();
    if (!env.SHARE_MAKE_LIMIT) response.headers.set("x-wisp-share-rate-limit", "off");
    return response;
  }
  if (request.method === "POST") {
    if (action === "take") return stub.take();
    const claim = request.headers.get("x-wisp-claim") ?? "";
    if (CLAIM.test(claim)) {
      if (action === "reserve") return stub.reserve(claim);
      if (action === "finish") return stub.finish(claim);
      if (action === "release") return stub.release(claim);
    }
  }
  if (request.method === "DELETE" && action === undefined) {
    return (await stub.cancel(await hash(request.headers.get("x-wisp-revoke") ?? ""))) ? json({ cancelled: true }) : gone();
  }
  return json({ error: "Not found" }, 404);
}
