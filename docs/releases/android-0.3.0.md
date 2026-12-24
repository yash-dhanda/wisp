**Logins are kept at once, far more ads are blocked, and a last gap around the proxy is closed.**

**If you have 0.2.0 or older:** the Update button in the app downloads this version but does not open the installer. Get the file from browser.yashnas.xyz and open it over the old app. Your profiles and logins stay. If you signed in somewhere just now, wait half a minute before you update: the old version saves a new login late. From this version on the button works.

**New**
- **Many more ads and trackers blocked:** the list grew from 66 hosts to about 92,000 (from github.com/StevenBlack/hosts). The menu shows how many were stopped on the page. If a site does not work without them, switch blocking off for that site only.
- **Choose your DNS:** under Settings, let Cloudflare, AdGuard, Google or a service of your own find the addresses of sites, encrypted, so your network does not see the names. This is for profiles without a proxy; with one, the proxy does it.
- **Bookmarks and history** have a screen of their own, with search.
- Sites that ask for a name and password in a box of the browser now work.
- Print a page, or save it as PDF.
- Make wisp the default browser, from Settings.

**Fixed**
- **A new login could be lost** when Android stopped wisp within half a minute of it. It is now saved about a second after the page loads, and when you leave wisp.
- **Gap around the proxy closed:** a page in a profile with a proxy could make the phone look up a site's name outside the proxy. Now it cannot. On a phone where wisp cannot stop this, a profile with a proxy loads nothing and says so.
- **The Update button** opens Android's installer.
- With data counting on for every profile, a site now loads when only one of its addresses works, and wisp says why when none does.

**Good to know:** video calls, downloads and hints in a page still use the phone's own DNS in profiles without a proxy. Chrome extensions cannot run in Android's web engine; userscripts are what works instead.
