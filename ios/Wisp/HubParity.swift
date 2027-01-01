import UIKit
import WebKit

private let trackingParts = #/(?i)utm_.*|fbclid|gclid|gbraid|wbraid|dclid|msclkid|yclid|twclid|ttclid|igshid|mc_eid|mc_cid|_hsenc|_hsmi|ref_src|ref_url|li_fat_id|vero_id/#

/// `url` without the query parts that only say where the click came from. Everything else, and the order, stays.
func stripTracking(_ url: String) -> String {
    let hash = url.firstIndex(of: "#") ?? url.endIndex
    guard let q = url[..<hash].firstIndex(of: "?") else { return url }
    let kept = url[url.index(after: q)..<hash].split(separator: "&")
        .filter { $0.prefix { $0 != "=" }.wholeMatch(of: trackingParts) == nil }
    return String(url[..<q]) + (kept.isEmpty ? "" : "?" + kept.joined(separator: "&")) + String(url[hash...])
}

/// The page's certificate is not one to trust: it is not loaded, and that is said.
func untrusted(_ error: NSError) -> Bool {
    error.domain == NSURLErrorDomain
        && [NSURLErrorServerCertificateHasBadDate, NSURLErrorServerCertificateUntrusted,
            NSURLErrorServerCertificateHasUnknownRoot, NSURLErrorServerCertificateNotYetValid].contains(error.code)
}

/// The spinner of a pull at the top of a page.
final class PullToRefresh: UIRefreshControl {
    var pulled: () -> Void = {}
    override init() {
        super.init()
        addTarget(self, action: #selector(go), for: .valueChanged)
    }
    required init?(coder: NSCoder) { nil }
    @objc private func go() { pulled() }
}

extension Hub {
    /// The page new profiles start on, nil for the search page. Like the search engine, it goes with the account.
    func setStartPage(_ url: String?) {
        profiles.setStartPage(url)
        account?.touchBookmarks()
        publish()
    }

    func setGoogle(_ on: Bool) {
        profiles.setSetting("google", on ? 1 : nil)
        account?.touchBookmarks()
        publish()
    }

    /// What belongs to no profile, as the account has it.
    func setShared(_ pages: [Page], home: String?, google: Bool) {
        profiles.setStartPage(home)
        profiles.setSetting("google", google ? 1 : nil)
        setBookmarks(pages)
    }

    func setPull(_ on: Bool) {
        profiles.setSetting("no_pull", on ? nil : 1)
        live.values.forEach { pullToRefresh($0.view) }
        publish()
    }

    func pullToRefresh(_ view: WKWebView) {
        guard profiles.setting("no_pull") == nil else { return view.scrollView.refreshControl = nil }
        let control = PullToRefresh()
        control.pulled = { [weak view, weak control] in
            guard let view, view.url != nil else { control?.endRefreshing(); return }
            view.reload()
        }
        view.scrollView.refreshControl = control
    }

    /// Sign a profile out of every site. It gets a new, empty data store, so nothing is left behind: no cookies, site
    /// storage, cache or workers. Its name, settings and last address stay.
    func clearData(_ name: String) {
        guard profiles.exists(name) else { return }
        let old = profiles.existingStoreID(name), wasAwake = live[name] != nil, wasActive = state.active == name
        if wasAwake { sleep(name, snapshot: false) }
        do {
            try profiles.newStoreID(name)
        } catch {
            return say("Could not clear \(name): \(error.localizedDescription)")
        }
        if let old {
            sessionCookies.forget(old)
            data.helper?.cut(old)
            removeStore(old, tries: 3)
        }
        profiles.setFlag(name, Profiles.waiting, false) // or the account's logins would come back at the next opening
        try? profiles.setUnplaced(name, [])
        profiles.saveHistory(name, [])
        try? FileManager.default.removeItem(at: profiles.snapshotURL(name))
        forgetImage(name)
        account?.touch(name)
        if wasActive { open(name) } else if wasAwake { openBehind(name) }
        say("Cleared \(name): it is signed out of every site.")
    }

    /// The page on screen, in another profile.
    func openPage(in name: String) {
        guard let from = state.active, from != name, let url = addressNow(from), let to = URL(string: url) else { return }
        open(name)
        if state.active == name { go(to.absoluteString) }
    }

    /// The awake profile before or after the one on screen, round and round, by name.
    func step(_ by: Int) {
        let awake = live.keys.sorted()
        guard awake.count > 1, let at = state.active.flatMap(awake.firstIndex) else { return }
        open(awake[((at + by) % awake.count + awake.count) % awake.count])
    }

    func forward() { state.active.flatMap { live[$0] }?.view.goForward() }

    func printPage() {
        guard let view = state.active.flatMap({ live[$0] })?.view else { return }
        let printer = UIPrintInteractionController.shared
        printer.printFormatter = view.viewPrintFormatter()
        printer.present(animated: true)
    }

    func openPrevious() {
        if let name = state.previous, profiles.exists(name) { open(name) }
    }
}

extension Hub {
    /// A site, not the proxy, asks for a name and a password in the browser's own box.
    func webView(_ webView: WKWebView, didReceive challenge: URLAuthenticationChallenge,
                 completionHandler: @escaping @MainActor (URLSession.AuthChallengeDisposition, URLCredential?) -> Void) {
        let space = challenge.protectionSpace
        let methods = [NSURLAuthenticationMethodHTTPBasic, NSURLAuthenticationMethodHTTPDigest, NSURLAuthenticationMethodNTLM]
        guard methods.contains(space.authenticationMethod), !space.isProxy() else { return completionHandler(.performDefaultHandling, nil) }
        // Refused, not left to the system: it would send a password it has kept, again and again.
        guard challenge.previousFailureCount < 3, isActive(webView) else { return completionHandler(.rejectProtectionSpace, nil) }
        let place = "\(space.host):\(space.port)" + (space.protocol == "https" ? "" : " (not encrypted)")
        Task {
            guard let (user, pass) = await (askLogin ?? { await self.loginBox($0) })(place) else {
                return completionHandler(.rejectProtectionSpace, nil)
            }
            completionHandler(.useCredential, URLCredential(user: user, password: pass, persistence: .forSession))
        }
    }

    private func loginBox(_ place: String) async -> (String, String)? {
        guard let top = topController() else { return nil }
        return await withCheckedContinuation { k in
            let alert = UIAlertController(title: "Sign in", message: place, preferredStyle: .alert)
            alert.addTextField { $0.placeholder = "User name"; $0.autocapitalizationType = .none; $0.autocorrectionType = .no }
            alert.addTextField { $0.placeholder = "Password"; $0.isSecureTextEntry = true }
            alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in k.resume(returning: nil) })
            alert.addAction(UIAlertAction(title: "Sign In", style: .default) { [weak alert] _ in
                k.resume(returning: (alert?.textFields?.first?.text ?? "", alert?.textFields?.last?.text ?? ""))
            })
            top.present(alert, animated: true)
        }
    }
}
