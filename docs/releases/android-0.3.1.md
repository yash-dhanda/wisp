**Small faults fixed, found by testing on Android 8 to 16.**

**If you have 0.2.0 or older:** the Update button in the app downloads this version but does not open the installer. Get the file from browser.yashnas.xyz and open it over the old app. Your profiles and logins stay. From 0.3.0 the button works.

**Fixed**
- Deleting a profile with a proxy while its page was still loading could let that page's last requests go out without the proxy, with the phone's own address. All earlier versions did this when no other profile had a proxy. Now wisp refuses those requests.
- The clock and battery at the top could not be read after the phone changed between light and dark while wisp was open.
- A site's question, for example for the microphone, stayed on the screen after its page was gone. Now it goes with the page, and with a change of profile.
- On Android 10, the MENU key of a phone or keyboard could open an empty window that blocked every other key.
- A message such as "Could not look up the site" stayed over the pages that followed. Now the next page clears it.
- On Android 12, the CALL key of a phone or keyboard closed wisp.
