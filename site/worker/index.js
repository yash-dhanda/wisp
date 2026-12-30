// browser.yashnas.xyz: static files from site/public, plus the profile-sharing store under /api/share
// and accounts under /api/account.
import { Share, share } from "./share.js";
import { Account, account } from "./account.js";
export { Share, Account };

export default {
  async fetch(request, env) {
    const { pathname } = new URL(request.url);
    if (pathname === "/api/share" || pathname.startsWith("/api/share/")) return share(request, env);
    if (pathname === "/api/account" || pathname.startsWith("/api/account/")) return account(request, env);
    if (pathname.startsWith("/api/")) return Response.json({ error: "Not found" }, { status: 404 });
    return env.ASSETS.fetch(request);
  },
};
