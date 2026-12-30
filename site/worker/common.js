// What sharing and accounts both use.
export const headers = { "cache-control": "no-store", "x-content-type-options": "nosniff", "referrer-policy": "no-referrer" };
export const json = (body, status = 200) => Response.json(body, { status, headers });

/** The body, or null once it passes `max` bytes: a sender that lies about Content-Length is cut off too. */
export async function readUpTo(request, max) {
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
