import Foundation
import WebKit

/// What goes along when a profile is shared.
struct ShareChoice: Equatable {
    var logins = true
    var history = true
    var proxy = true
    var hours = 24
}

private let storageMax = 4_000_000 // characters of site storage in one share

/// Taking a profile's contents out to be shared, and putting a received copy in. No page of any site is loaded.
extension Hub {
    func pack(_ name: String, _ choice: ShareChoice) async throws -> SharedProfile {
        guard profiles.exists(name) else { throw ShareProblem("No profile named \(name).") }
        var p = SharedProfile(name: name)
        p.locked = proxies.isProxied(name)
        if choice.proxy && p.locked { p.proxy = (try? proxies.load(name)) ?? ProxySpec() }
        p.pinned = profiles.flag(name, Profiles.pinned)
        p.lite = profiles.flag(name, Profiles.lite)
        p.seed = try profiles.fingerprintSeed(name)
        let history = historyNow(name)
        let lastURL = addressNow(name) ?? profiles.lastUrl(name)
        if choice.history {
            p.history = history
            p.lastURL = lastURL
        }
        guard choice.logins else { return p }
        if profiles.flag(name, Profiles.waiting) { // never opened here: its logins are in its record alone
            guard let file = profiles.record(name), let record = await account?.open(file) else {
                throw ShareProblem("Its logins are locked with the key of an account that is not logged in here.")
            }
            p.cookies = record.profile.cookies
            var room = storageMax
            for (origin, items) in record.profile.storage {
                let size = items.reduce(0) { $0 + $1.key.count + $1.value.count }
                if size <= room { p.storage[origin] = items; room -= size }
            }
            return p
        }

        let store = try await cookieStore(for: name)
        let now = Int64(Date().timeIntervalSince1970)
        p.cookies = Array(await store.httpCookieStore.allCookies().map(webCookie)
            .filter { validCookie($0) && ($0.expires == 0 || $0.expires > now) }.prefix(cookiesMax))

        // Storage is read origin by origin: the pages visited, and the sites WebKit says it holds storage for.
        var origins = ((lastURL.map { [$0] } ?? []) + history.map(\.url)).compactMap(originOf)
        for record in await store.dataRecords(ofTypes: [WKWebsiteDataTypeLocalStorage]) {
            let site = record.displayName
            let numeric = site.last?.isNumber == true // an IP address: there is no www. of one
            origins += (numeric ? ["https://\(site)"] : ["https://\(site)", "https://www.\(site)"]).filter(validOrigin)
        }
        var seen: Set<String> = []
        var found: [(origin: String, items: [String: String], size: Int)] = []
        for origin in origins where seen.insert(origin).inserted && seen.count <= 100 {
            guard let pairs = try await inEmptyPage(of: origin, store: store, proxied: p.locked, "return Object.entries(localStorage)") as? [[String]] else { continue }
            let items = Dictionary(pairs.compactMap { $0.count == 2 ? ($0[0], $0[1]) : nil }, uniquingKeysWith: { a, _ in a })
            if !items.isEmpty { found.append((origin, items, items.reduce(0) { $0 + $1.key.count + $1.value.count })) }
        }
        var room = storageMax
        for site in found.sorted(by: { $0.size < $1.size }) where room >= site.size {
            room -= site.size
            p.storage[site.origin] = site.items
        }
        return p
    }

    /// Make a profile from one that was shared, with its logins in place and nothing loaded. Returns its name.
    /// The lock is on before the proxy is saved: if that fails, the profile loads nothing instead of going direct.
    func adopt(_ got: SharedProfile) async throws -> String {
        guard mayOpen else { throw AccountTrouble("log in to wisp first.") }
        var name = got.name
        var n = 2
        while profiles.exists(name) {
            name = "\(got.name.prefix(60))-\(n)"
            n += 1
        }
        try profiles.create(name)
        do {
            if got.locked { profiles.setFlag(name, ProxyStore.lock, true) }
            if let seed = got.seed { try profiles.setFingerprintSeed(name, seed) }
            if let url = got.lastURL { profiles.setLastUrl(name, url) }
            profiles.setFlag(name, Profiles.pinned, got.pinned)
            profiles.setFlag(name, Profiles.lite, got.lite)
            profiles.saveHistory(name, got.history)
            if got.proxy.kind != .none { try proxies.save(name, got.proxy) }
            try await placeLogins(got, in: name, allowUnavailableStorage: true)
        } catch {
            remove(name)
            throw error
        }
        noticeNew(name)
        account?.touch(name) // all of it is here now
        return name
    }

    /// Restore logins on the profile's data store before making it available.
    func placeLogins(_ got: SharedProfile, in name: String, allowUnavailableStorage: Bool = false) async throws {
        guard !got.cookies.isEmpty || !got.storage.isEmpty else { return }
        let store = try await cookieStore(for: name)
        for cookie in got.cookies.compactMap(httpCookie) { await store.httpCookieStore.setCookie(cookie) }
        await sessionCookies.keep(store)
        for (origin, items) in got.storage {
            let stored = try await inEmptyPage(of: origin, store: store, proxied: proxies.isProxied(name),
                "for (const [k, v] of Object.entries(items)) { localStorage.setItem(k, v) } return true", ["items": items])
            guard allowUnavailableStorage || stored as? Bool == true else { throw ShareProblem("The browser could not restore site storage.") }
        }
    }

    /// Run `js` as `origin` would, in an empty page of our own: nothing is asked of the site.
    func inEmptyPage(of origin: String, store: WKWebsiteDataStore, proxied: Bool, _ js: String, _ arguments: [String: Any] = [:]) async throws -> Any? {
        let config = WKWebViewConfiguration()
        config.websiteDataStore = store
        if proxied && !turnOffDirectUDP(config.preferences) { return nil }
        let view = WKWebView(frame: .zero, configuration: config)
        let loaded = Loaded()
        view.navigationDelegate = loaded
        let came = await withCheckedContinuation { done in
            loaded.done = done
            view.loadHTMLString("<!doctype html>", baseURL: URL(string: origin + "/"))
            // Some addresses, like https://www.127.0.0.1, WebKit neither loads nor says it cannot.
            DispatchQueue.main.asyncAfter(deadline: .now() + 5) { MainActor.assumeIsolated { loaded.end(false) } }
        }
        guard came else { return nil }
        return try await view.callAsyncJavaScript(js, arguments: arguments, in: nil, contentWorld: .defaultClient)
    }
}

@MainActor
private final class Loaded: NSObject, WKNavigationDelegate {
    var done: CheckedContinuation<Bool, Never>?
    func end(_ came: Bool) {
        done?.resume(returning: came)
        done = nil
    }
    func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) { end(true) }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { end(false) }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) { end(false) }
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { end(false) }
}
