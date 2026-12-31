import WebKit

/// "Block Ads": for one site in one profile.
extension Hub {
    /// Stop ads and trackers on the site that `name` shows now, or let it have them (some sites do not work without).
    func setAdsBlocked(_ name: String, _ on: Bool) {
        guard let view = live[name]?.view, let site = addressNow(name).flatMap(adSite) else { return }
        var sites = profiles.adsOn(name)
        if on { sites.remove(site) } else { sites.insert(site) }
        do { try profiles.setAdsOn(name, sites) } catch { return say("Could not save: \(error.localizedDescription)") }
        account?.touch(name)
        ads.setAdsOn(view, sites)
        view.reload()
        publish()
    }

    /// For the page on screen: whether its ads are blocked (nil: there is no web page), and how many requests were stopped.
    func adsNow(_ name: String?) -> (blocked: Bool?, stopped: Int?) {
        guard let name, let view = live[name]?.view, let site = addressNow(name).flatMap(adSite) else { return (nil, nil) }
        return (!profiles.adsOn(name).contains(site), ads.stopped(view))
    }

    /// WebKit's private call for each request that a rule list acted on.
    @objc(_webView:contentRuleListWithIdentifier:performedAction:forURL:)
    func webView(_ webView: WKWebView, ruleList: String, did action: NSObject, to url: URL) {
        guard AdBlock.counts, action.value(forKey: "blockedLoad") as? Bool == true, ads.count(webView, ruleList, url) else { return }
        if let active = state.active, live[active]?.view === webView { ads.soon { [weak self] in self?.publish() } }
    }

    /// The page on its way will replace the one on screen: the lists for its site go on now, before its first request.
    /// Only here is the address the last one of a redirect, and a download or an empty answer never gets this far.
    func adsBeforePage(_ view: WKWebView, _ response: WKNavigationResponse) {
        if response.isForMainFrame, response.canShowMIMEType { ads.shows(view, response.response.url?.absoluteString) }
    }

    /// Back and forward can bring a page back from memory, where there is no answer to wait for.
    func adsBeforePage(_ view: WKWebView, _ action: WKNavigationAction) {
        if action.navigationType == .backForward, action.targetFrame?.isMainFrame == true { ads.shows(view, action.request.url?.absoluteString) }
    }

    /// A page is there, from the network or from the back-forward cache.
    func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
        ads.startsAgain(webView)
        ads.shows(webView, webView.url?.absoluteString)
        arrived(webView)
    }
}

extension Profiles {
    /// The sites this profile shows with their ads and trackers. Same `ads_on` file as Android, one site a line.
    func adsOn(_ name: String) -> Set<String> {
        guard let file = adsOnFile(name), let text = try? String(contentsOf: file, encoding: .utf8) else { return [] }
        return Set(text.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty })
    }

    func setAdsOn(_ name: String, _ sites: Set<String>) throws {
        guard let file = adsOnFile(name) else { throw Failure.badName }
        if sites.isEmpty {
            if FileManager.default.fileExists(atPath: file.path) { try FileManager.default.removeItem(at: file) }
        } else {
            try sites.sorted().joined(separator: "\n").write(to: file, atomically: true, encoding: .utf8)
        }
    }

    private func adsOnFile(_ name: String) -> URL? {
        validName(name) ? root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("ads_on") : nil
    }
}
