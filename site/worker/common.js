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

/**
 * Who a limit counts: the address, and of an IPv6 one only the first half (/64). One home has all of the second half to
 * itself, and could take a new address for every try.
 */
export function sender(ip) {
  if (!ip?.includes(":") || ip.includes(".")) return ip ?? "local";
  const [start, end] = ip.split("::").map((part) => part.split(":").filter(Boolean));
  const all = end ? [...start, ...Array(8 - start.length - end.length).fill("0"), ...end] : start;
  return all.slice(0, 4).map((group) => parseInt(group, 16).toString(16)).join(":") + "::/64";
}
