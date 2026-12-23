// browser.yashnas.xyz: static files from site/public, plus the profile-sharing store under /api/share.
import { Share, share } from "./share.js";
export { Share };

export default {
  async fetch(request, env) {
    const { pathname } = new URL(request.url);
    if (pathname === "/api/share" || pathname.startsWith("/api/share/")) return share(request, env);
    if (pathname.startsWith("/api/")) return Response.json({ error: "Not found" }, { status: 404 });
    return env.ASSETS.fetch(request);
  },
};
