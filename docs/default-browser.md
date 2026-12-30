# wisp as the iPhone's default browser

Only an app that Apple has given the `com.apple.developer.web-browser` entitlement can be chosen. It takes a paid developer
account and a request. Apple's rules: <https://developer.apple.com/documentation/xcode/preparing-your-app-to-be-the-default-browser>.

## Done in the app

- `http` and `https` are declared in `ios/project.yml`, and wisp opens a link another app hands it (`Hub.openLink`). With one
  profile it goes straight to the page. With none or several it goes there in the profile tapped next, and no profile asks for
  the address before that. While nobody is logged in the link waits. A proxied profile loads it through its proxy or not at all.
- It uses none of the permissions Apple turns a browser down for (a test checks this).

## The request (Yash sends it, signed in as the account holder)

Form: <https://developer.apple.com/contact/request/default-browser-entitlement/>

The form asks its own questions. These answers are ready to use where they fit:

- App name: wisp
- Bundle ID: `xyz.yashnas.wisp`
- Team ID: `7CH24JUX8M`
- What it is: a web browser for iPhone and iPad, built on the system's WKWebView. It keeps several profiles, each with its own
  cookies and site data, so one person can stay signed in to separate accounts side by side. Each profile can have its own
  proxy, and ads and trackers are blocked.
- Browser features: an address field that takes addresses and searches, back, forward and reload, bookmarks and history,
  downloads, find on page.
- Links: wisp goes to exactly the address it is given. With more than one profile the user taps the profile to open it in.

## What Apple may object to

- wisp asks for an account before it opens any page. Apple wants an address field on launch. Have a test account ready to give.
- With several profiles one tap comes between the link and the page. Apple says a browser goes straight to the address.
- wisp is not on the App Store.

## When Apple says yes

Add this to the `Wisp` target in `ios/project.yml`, then build with `-allowProvisioningUpdates`:

```yaml
    entitlements:
      path: Wisp/Wisp.entitlements
      properties:
        com.apple.developer.web-browser: true
```

Then on the iPhone: Settings > Apps > wisp > Default Browser App. Do not add the entitlement before Apple has granted it: the
app can then no longer be signed.
