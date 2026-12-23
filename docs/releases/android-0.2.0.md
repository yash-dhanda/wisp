**Share a whole profile, import cookies, and a new menu. If you use proxies, please update: this version closes a leak.**

**New**
- **Share this profile** makes a link with the profile's logins, its page and, if you want, its proxy. Whoever opens it is signed in to the same accounts as you, so wisp warns you first and makes no link until you confirm. The link is encrypted on your phone, opens once, and runs out after 1 hour, 1 day or 7 days. You can cancel it.
- **Import cookies** signs a profile in with cookies from another browser: the JSON a cookie extension exports, a cookies.txt file, or plain name=value pairs.
- **A new menu**, sorted into this profile, this page and wisp, with quick buttons at the top and the settings on a page of their own.

**Better**
- Downloads go through the profile's proxy too, or not at all.
- When you change a profile's proxy, connections through the old one end at once.
- **Leak closed:** in a profile with a proxy, a page could still use WebRTC through an empty frame inside it, and see your real address. Every earlier version has this. Now wisp takes that kind of connection (UDP) away from the whole app before a profile with a proxy opens.
- **What that costs:** once a profile with a proxy has been open, video calls work in no profile, until wisp starts again without opening one.
- A link that opens another app asks first when it comes from a profile with a proxy, since the other app does not use that proxy.
- A page in a profile with a proxy cannot reach your phone's own local addresses around it.
- Inner frames of a page now see the same device look as the page itself.
- Websites follow your phone's light or dark setting. Before, they were always told dark.

**Known limit:** with a proxy, a page can still make the phone look up a site's name outside the proxy. The page does not learn your address from that, but whoever answers the lookup sees the name. Earlier versions do this too. A fix is being worked on.

**To update**, open the new file over the old app. Your profiles and logins stay.
