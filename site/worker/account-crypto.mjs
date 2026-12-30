// The keys of an account as a device makes them (docs/superpowers/specs/2026-12-30-accounts-design.md), for the tests.
// `node site/worker/account-crypto.mjs` writes account-vectors.json, which every platform's tests read.
import crypto from "node:crypto";
import fs from "node:fs";

const MAGIC = Buffer.from("WSA1");
const LETTERS = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
export const b64 = (b) => Buffer.from(b).toString("base64url");
export const hkdf = (key, info) => Buffer.from(crypto.hkdfSync("sha256", key, Buffer.alloc(0), info, 32));
export const root = (user, password) => crypto.pbkdf2Sync(password.normalize("NFC"), "wisp account 1:" + user, 600_000, 32, "sha256");

export function seal(key, plain, extra, nonce = crypto.randomBytes(12)) {
  const c = crypto.createCipheriv("aes-256-gcm", key, nonce);
  c.setAAD(Buffer.concat([MAGIC, Buffer.from(extra)]));
  return Buffer.concat([MAGIC, nonce, c.update(plain), c.final(), c.getAuthTag()]);
}

export function open(key, sealed, extra) {
  const d = crypto.createDecipheriv("aes-256-gcm", key, sealed.subarray(4, 16));
  d.setAAD(Buffer.concat([MAGIC, Buffer.from(extra)]));
  d.setAuthTag(sealed.subarray(-16));
  return Buffer.concat([d.update(sealed.subarray(16, -16)), d.final()]);
}

export function recoveryText(bytes) {
  let bits = "";
  for (const b of bytes) bits += b.toString(2).padStart(8, "0");
  return bits.match(/.{5}/g).map((x) => LETTERS[parseInt(x, 2)]).join("").match(/.{4}/g).join("-");
}

export function recoveryBytes(text) {
  const t = text.toUpperCase().replace(/[\s-]/g, "").replace(/[IL]/g, "1").replace(/O/g, "0");
  if (!/^[0-9A-HJKMNP-TV-Z]{32}$/.test(t)) return null;
  const bits = [...t].map((c) => LETTERS.indexOf(c).toString(2).padStart(5, "0")).join("");
  return Buffer.from(bits.match(/.{8}/g).map((x) => parseInt(x, 2)));
}

export const recordKey = (data, id) => hkdf(data, "wisp record " + id);
export const recordExtra = (id, version) => `record ${id} ${version}`;

/** What a device sends to make an account. */
export function newAccount(user, password, data = crypto.randomBytes(32), recovery = crypto.randomBytes(20), n1, n2) {
  const r = root(user, password);
  return {
    data, recovery,
    body: {
      user, auth: b64(hkdf(r, "wisp auth")), recovery_auth: b64(hkdf(recovery, "wisp recovery auth")),
      wrapped: b64(seal(hkdf(r, "wisp wrap"), data, "wisp data key", n1)),
      wrapped_recovery: b64(seal(hkdf(recovery, "wisp recovery wrap"), data, "wisp data key", n2)),
    },
  };
}

if (import.meta.filename === process.argv[1]) {
  const count = (n, from) => Buffer.from(Array.from({ length: n }, (_, i) => from + i));
  const user = "demo.user-1", password = "Café déjà vu 42"; // typed with combining accents it must give the same keys
  const a = newAccount(user, password, count(32, 0), count(20, 100), count(12, 1), count(12, 21));
  const r = root(user, password);
  const id = "00112233445566778899aabbccddeeff";
  const text = '{"wisp":"1","name":"work"}';
  fs.writeFileSync(new URL("account-vectors.json", import.meta.url), JSON.stringify({
    about: "Every value but the texts is hex; what goes over the network is the same bytes in base64url. Made by account-crypto.mjs.",
    user, password, password_decomposed: password.normalize("NFD"),
    root: r.toString("hex"), auth: hkdf(r, "wisp auth").toString("hex"), wrap: hkdf(r, "wisp wrap").toString("hex"),
    data: a.data.toString("hex"), wrapped: Buffer.from(a.body.wrapped, "base64url").toString("hex"),
    recovery: a.recovery.toString("hex"), recovery_text: recoveryText(a.recovery),
    recovery_typed: recoveryText(a.recovery).toLowerCase().replaceAll("-", " ").replaceAll("1", "l").replaceAll("0", "o"),
    recovery_auth: hkdf(a.recovery, "wisp recovery auth").toString("hex"), recovery_wrap: hkdf(a.recovery, "wisp recovery wrap").toString("hex"),
    wrapped_recovery: Buffer.from(a.body.wrapped_recovery, "base64url").toString("hex"),
    record: { id, version: 7, text, key: recordKey(a.data, id).toString("hex"), sealed: seal(recordKey(a.data, id), text, recordExtra(id, 7), count(12, 41)).toString("hex") },
  }, null, 1) + "\n");
}
