// browser.yashnas.xyz: static files from site/public, plus the profile-sharing store under /api/share
// and accounts under /api/account.
import { Share, share } from "./share.js";
import { Account, account } from "./account.js";
import { json } from "./common.js";
export { Share, Account };

/** What to answer when the store could not do it. Both apps show these words and keep what they have. */
function failed(e) {
  console.error(String(e));
  // SQLITE_FULL: Cloudflare's storage is used up. Writes fail; reads and deletes go on working.
  if (String(e?.message).includes("SQLITE_FULL")) return json({ error: "wisp's server is full, so it cannot save anything new. Nothing on this device is lost. Try again later.", code: "server-full" }, 507);
  return json({ error: "wisp's server cannot do that just now. Nothing on this device is lost. Try again later." }, 503);
}

export default {
  async fetch(request, env) {
    const { pathname } = new URL(request.url);
    if (pathname === "/api/share" || pathname.startsWith("/api/share/")) return share(request, env).catch(failed);
    if (pathname === "/api/account" || pathname.startsWith("/api/account/")) return account(request, env).catch(failed);
    if (pathname.startsWith("/api/")) return Response.json({ error: "Not found" }, { status: 404 });
    return env.ASSETS.fetch(request);
  },
};
