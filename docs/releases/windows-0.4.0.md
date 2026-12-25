**A proxy for every profile, sharing, scripts, far more ads blocked, and a look of its own for each profile.**

**New**
- **A proxy for each profile**, HTTP or SOCKS5, with or without a login. If it fails, pages stop loading and wisp says why. It never falls back to your own connection: only you can turn the proxy off, in the profile's network settings.
- **Share a whole profile** by a link, with its logins, its page and, if you want, its proxy. Whoever opens it is signed in to the same accounts as you, so wisp warns you first. The link is encrypted on your computer, opens once, and can be cancelled.
- **Import cookies** from a cookie extension, a cookies.txt file, or plain name=value pairs.
- **Choose your DNS:** at the bottom of the sidebar, let Cloudflare, AdGuard, Google or a service of your own find the addresses of sites, encrypted, so your network does not see the names. It is used from the next start of wisp, and for profiles without a proxy; with one, the proxy does it.
- **Userscripts**, with installs from Greasy Fork. wisp shows what a script can use before you agree.
- **Each profile looks like its own device** to websites, and stays the same every time.
- **Many more ads and trackers blocked:** the list grew from 66 hosts to about 92,000 (from github.com/StevenBlack/hosts). The shield next to Reload shows how many were stopped on the page. If a site does not work without them, click it to let that site have them.
- Pull or scroll down at the top of a page to refresh it, and a notice when there is a newer version.

**Better**
- Changing or removing a proxy keeps the profile signed in.
- A profile that is closed and opened again at once keeps its logins.
- Pages in the background keep running at full speed when the computer is busy.

**Good to know:** while other programs keep every processor busy, opening a profile can still take some seconds.

**Install:** extract the zip and run `wisp.exe`. It needs no other file next to it. The file is not signed, so Windows may say "Windows protected your PC": choose **More info**, then **Run anyway**. **To update**, close wisp and put the new `wisp.exe` over the old one. Your profiles stay.
