# Website warning for Mac 0.3.1 (published 2026-12-31, master 87a9878)

What is on the website is in `site/page.html`; this was its draft.

---

**Mac users with a proxy: update to 0.3.2.**

In wisp 0.3.1 for Mac, a profile with a proxy could show sites your own network address:

- A web page could use WebRTC (the technology behind in-page video and voice calls) to send data that did not go
  through the proxy.
- If you added or changed a proxy while wisp was running, on a profile you had already used, wisp could go on using a
  connection it already had open, without the new proxy.

0.3.2 closes both. In it, profiles with a proxy cannot make WebRTC or WebTransport calls, and after you add or change a
proxy on a used profile you are asked to quit wisp and open it again. Profiles and sign-ins stay.

Until you update: quit wisp and open it again after adding or changing a proxy, and do not rely on a proxy profile to
hide your address from a page that uses calls. Profiles without a proxy are not affected.

[Download wisp 0.3.2 for Apple Silicon]
