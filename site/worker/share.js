// Sharing a wisp profile by link. wisp encrypts the profile on the sender's device and puts the key only in the link's #part,
// which browsers never send to a server. So this holds bytes it cannot read, hands them out once, and then forgets them.
//
//   POST   /api/share           body: the sealed bytes; X-Wisp-Hours: 1, 24 or 168  -> { id, revoke, expires }
//   GET    /api/share/<id>      -> { size, expires }; does not use the link up
//   POST   /api/share/<id>/take -> the bytes, and the share is gone
//   DELETE /api/share/<id>      X-Wisp-Revoke: the token the sender got
import { DurableObject } from "cloudflare:workers";

export const MAX_BYTES = 6 * 1024 * 1024;
const CHUNK = 1024 * 1024; // a SQLite row in a Durable Object holds at most 2 MB
const HOURS = [1, 24, 168];
const MAGIC = "WSP1"; // every sealed profile starts with this, so the store is no use as a general file host
const ID = /^[A-Za-z0-9_-]{22}$/;

const token = () => btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(16)))).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
const hash = async (text) => new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(text)));
const headers = { "cache-control": "no-store", "x-content-type-options": "nosniff", "referrer-policy": "no-referrer" };
const json = (body, status = 200) => Response.json(body, { status, headers });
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

  /** The bytes, once: they are deleted in the same step that reads them, so two people can never both get them. */
  take() {
    const m = this.meta();
    if (!m) return null;
    const out = new Uint8Array(m.size);
    let at = 0;
    for (const { bytes } of this.sql.exec("SELECT bytes FROM part ORDER BY n")) { out.set(new Uint8Array(bytes), at); at += bytes.byteLength; }
    this.wipe();
    return out;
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

/** The body, or null once it passes `max` bytes: a sender that lies about Content-Length is cut off too. */
async function readUpTo(request, max) {
  const parts = [];
  let size = 0;
  for await (const chunk of request.body ?? []) {
    size += chunk.byteLength;
    if (size > max) return null;
    parts.push(chunk);
  }
  const all = new Uint8Array(size);
  let at = 0;
  for (const p of parts) { all.set(p, at); at += p.byteLength; }
  return all;
}

export async function share(request, env) {
  const path = new URL(request.url).pathname.slice("/api/share".length);
  const who = request.headers.get("cf-connecting-ip") ?? "local";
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
    return m ? json(m) : gone();
  }
  if (request.method === "POST" && action === "take") {
    const bytes = await stub.take();
    return bytes ? new Response(bytes, { headers: { ...headers, "content-type": "application/octet-stream" } }) : gone();
  }
  if (request.method === "DELETE" && action === undefined) {
    return (await stub.cancel(await hash(request.headers.get("x-wisp-revoke") ?? ""))) ? json({ cancelled: true }) : gone();
  }
  return json({ error: "Not found" }, 404);
}
