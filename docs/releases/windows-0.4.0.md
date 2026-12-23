**A proxy for every profile, sharing, scripts, and a look of its own for each profile.**

**New**
- **A proxy for each profile**, HTTP or SOCKS5, with or without a login. If it fails, pages stop loading and wisp says why. It never falls back to your own connection: only you can turn the proxy off, in the profile's network settings.
- **Share a whole profile** by a link, with its logins, its page and, if you want, its proxy. Whoever opens it is signed in to the same accounts as you, so wisp warns you first. The link is encrypted on your computer, opens once, and can be cancelled.
- **Import cookies** from a cookie extension, a cookies.txt file, or plain name=value pairs.
- **Userscripts**, with installs from Greasy Fork. wisp shows what a script can use before you agree.
- **Each profile looks like its own device** to websites, and stays the same every time.
- Pull or scroll down at the top of a page to refresh it, and a notice when there is a newer version.

**Better**
- Changing or removing a proxy keeps the profile signed in.
- A profile that is closed and opened again at once keeps its logins.

**Install:** extract the zip and run `wisp.exe`. Keep `WebView2Loader.dll` in the same folder. The file is not signed, so Windows may say "Windows protected your PC": choose **More info**, then **Run anyway**. **To update**, close wisp and put the new files over the old ones. Your profiles stay.
