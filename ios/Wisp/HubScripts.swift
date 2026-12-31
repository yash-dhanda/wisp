import SwiftUI
import WebKit

/// A script waiting for the user's yes: what the install sheet shows.
struct ScriptOffer {
    let meta: ScriptMeta
    let text: String
    let sourceUrl: String
    let profile: String?
    let store: UUID?
    /// The version this would replace.
    let installed: String?
}

/// The userscripts in the hub: putting them into pages, what they save, and installing them. A script has no network of its
/// own here: in a page its requests are the page's, and what wisp fetches for it goes through a profile's own data store.
@MainActor
final class Scripting: NSObject, ObservableObject {
    private unowned let hub: Hub
    let store: ScriptStore
    @Published private(set) var offer: ScriptOffer?
    /// What is being fetched, or nil.
    @Published private(set) var busy: String?
    /// The screens of this file and of the identity, when the menu asks for them.
    @Published var showList = false
    @Published var identityOf: IdentityTarget?
    /// The bridge of each page that has scripts, named at random.
    private let bridges = NSMapTable<WKUserContentController, NSString>.weakToStrongObjects()
    private var refreshing: Set<String> = []
    private var turn = 0

    init(_ hub: Hub) {
        self.hub = hub
        store = ScriptStore(root: hub.profiles.root.appendingPathComponent(".scripts", isDirectory: true))
    }

    // MARK: in the pages

    /// (Re)install the userscripts of `profile` in its page. Applies from the next page that loads.
    func install(into view: WKWebView, profile: String) {
        let content = view.configuration.userContentController
        let others = content.userScripts.filter { !$0.source.hasPrefix(UserscriptJS.mark) }
        content.removeAllUserScripts()
        others.forEach(content.addUserScript)
        let list = store.active(for: profile).filter { !$0.meta.include.isEmpty }
        var bridge = bridges.object(forKey: content) as String?
        if list.isEmpty {
            if let bridge { content.removeScriptMessageHandler(forName: bridge, contentWorld: .page) }
            return bridges.removeObject(forKey: content)
        }
        if bridge == nil {
            let name = "w" + UUID().uuidString.filter { $0 != "-" }.prefix(14)
            content.add(self, contentWorld: .page, name: name)
            bridges.setObject(name as NSString, forKey: content)
            bridge = name
        }
        for s in list {
            let js = UserscriptJS.script(s, token: store.token(for: s.id), bridge: bridge!, values: values(profile, s.id).all)
            content.addUserScript(WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: s.meta.noFrames))
        }
    }

    func bridgeName(_ view: WKWebView) -> String? { bridges.object(forKey: view.configuration.userContentController) as String? }

    /// The scripts or their switches changed: awake pages get the new set for their next load.
    private func changed() {
        for (name, l) in hub.live { install(into: l.view, profile: name) }
        objectWillChange.send()
    }

    /// A value changed: the page's next load starts from it. Once for many values saved at once.
    private func later(_ profile: String) {
        guard refreshing.insert(profile).inserted else { return }
        DispatchQueue.main.async { [weak self] in
            MainActor.assumeIsolated {
                guard let self else { return }
                self.refreshing.remove(profile)
                if let l = self.hub.live[profile] { self.install(into: l.view, profile: profile) }
            }
        }
    }

    func values(_ profile: String, _ id: String) -> ScriptValues {
        ScriptValues(file: hub.profiles.root.appendingPathComponent("\(profile)/scriptvalues/\(id).json"))
    }

    // MARK: the list

    @discardableResult
    func add(_ source: String, required: String, sourceUrl: String) throws -> UserScript {
        let s = try store.install(source, required: required, sourceUrl: sourceUrl)
        changed()
        return s
    }

    func setEnabled(_ id: String, _ on: Bool) {
        store.setEnabled(id, on)
        changed()
    }

    func setOff(_ id: String, _ profile: String, _ off: Bool) {
        store.setOff(id, profile, off)
        changed()
    }

    func remove(_ id: String) {
        guard let name = store.get(id)?.meta.name else { return }
        store.remove(id)
        changed()
        for profile in hub.profiles.names() {
            try? FileManager.default.removeItem(at: hub.profiles.root.appendingPathComponent("\(profile)/scriptvalues/\(id).json"))
        }
        hub.say("Deleted \(name).")
    }

    func renamed(_ old: String, _ new: String) { store.renameProfile(old, new) }
    func forget(_ profile: String) { store.forgetProfile(profile) }

    // MARK: installing

    /// A page finished: when it is a .user.js on screen, offer to install it.
    func pageShown(_ profile: String, _ view: WKWebView) {
        guard profile == hub.state.active, let url = view.url?.absoluteString, isUserscriptURL(url) else { return }
        // Asked again from the cache: fetch always reads UTF-8, the shown page may not.
        let read = """
            if (/html|xml|svg/i.test(document.contentType)) return null;
            const t = await (await fetch(location.href, {cache: 'force-cache'})).text();
            return t.length > max ? null : t;
            """
        Task {
            guard let text = try? await view.callAsyncJavaScript(read, arguments: ["max": scriptMaxBytes], in: nil, contentWorld: .defaultClient) as? String,
                  view.url?.absoluteString == url else { return }
            offer(text, url: url, profile: profile, quiet: true)
        }
    }

    /// Show the install sheet for `text`. `quiet`: say nothing when it is not a script.
    func offer(_ text: String, url: String, profile: String?, quiet: Bool = false) {
        guard busy == nil, offer == nil else { return }
        guard let meta = parseMetadata(text) else {
            if !quiet { hub.say("That is not a userscript: it has no // ==UserScript== block.") }
            return
        }
        guard text.utf8.count <= scriptMaxBytes else { return hub.say("That script is over 2 MB, so wisp will not install it.") }
        let old = store.same(as: meta)
        offer = ScriptOffer(meta: meta, text: text, sourceUrl: url, profile: profile, store: profile.flatMap(hub.profiles.existingStoreID),
                            installed: old.map { $0.meta.version.isEmpty ? "(no version)" : $0.meta.version })
    }

    func cancel() {
        turn += 1
        offer = nil
        busy = nil
    }

    /// The user said yes. @require files are fetched first, through the profile the script came from; one that fails stops it.
    func accept() async {
        guard let o = offer, busy == nil else { return }
        turn += 1
        let mine = turn
        do {
            var parts: [String] = []
            if !o.meta.requires.isEmpty {
                let profile = o.profile == nil ? hub.state.active : hub.profiles.names().first {
                    o.store != nil && hub.profiles.existingStoreID($0) == o.store
                }
                guard let profile else {
                    throw ScriptStore.Refused(errorDescription: "Open a profile first, it fetches the @require files.")
                }
                busy = "Fetching the @require files through \(profile)…"
                for ref in o.meta.requires {
                    let base = URL(string: o.sourceUrl).flatMap { $0.scheme?.hasPrefix("http") == true ? $0 : nil }
                    guard let url = URL(string: ref, relativeTo: base)?.absoluteURL, url.scheme == "http" || url.scheme == "https" else {
                        throw ScriptStore.Refused(errorDescription: "@require \(ref) is not a web address.")
                    }
                    do { parts.append(try await fetch(url, through: profile)) } catch {
                        throw ScriptStore.Refused(errorDescription: "@require \(url.absoluteString) failed: \(error.localizedDescription)")
                    }
                    guard mine == turn else { return }
                }
            }
            let s = try add(o.text, required: parts.joined(separator: "\n;\n"), sourceUrl: o.sourceUrl)
            hub.say("Installed \(s.meta.name).")
        } catch {
            guard mine == turn else { return }
            hub.say("Not installed: \(error.localizedDescription)")
        }
        offer = nil
        busy = nil
    }

    /// The address a script is fetched from for an update, or nil.
    func updateURL(_ s: UserScript) -> URL? {
        [s.meta.downloadUrl, s.sourceUrl, s.meta.updateUrl].first { $0.hasPrefix("http://") || $0.hasPrefix("https://") }.flatMap(URL.init(string:))
    }

    /// Fetch a script's newer text through the profile on screen and show the install sheet for it.
    func update(_ id: String) async {
        guard let s = store.get(id), busy == nil else { return }
        guard let url = updateURL(s) else { return hub.say("\(s.meta.name) has no address to update from.") }
        guard let profile = hub.state.active else { return hub.say("Open a profile first: the update is fetched through it.") }
        turn += 1
        let mine = turn
        busy = "Fetching \(s.meta.name) through \(profile)…"
        do {
            let text = try await fetch(url, through: profile)
            guard mine == turn else { return }
            busy = nil
            if parseMetadata(text) == nil { return hub.say("Could not update \(s.meta.name): \(url.absoluteString) is not a userscript.") }
            if let end = text.range(of: "==/UserScript=="), text[end.upperBound...].allSatisfy(\.isWhitespace) {
                return hub.say("Could not update \(s.meta.name): \(url.absoluteString) holds only the header, not the script.")
            }
            if text == s.source { return hub.say("\(s.meta.name) is already the newest (\(s.meta.version.isEmpty ? "no version" : s.meta.version)).") }
            offer(text, url: url.absoluteString, profile: profile)
        } catch {
            guard mine == turn else { return }
            busy = nil
            hub.say("Could not update \(s.meta.name): \(error.localizedDescription).")
        }
    }

    /// The text at `url`, asked for by a page of the profile that shows nothing and runs nothing: it takes the profile's
    /// way out (its proxy, or wisp's helper) and never one of the app's own.
    private func fetch(_ url: URL, through profile: String) async throws -> String {
        guard hub.mayOpen, hub.profiles.exists(profile) else { throw ScriptStore.Refused(errorDescription: "the profile cannot be opened") }
        let config = WKWebViewConfiguration()
        config.websiteDataStore = try await hub.cookieStore(for: profile)
        if hub.proxies.isProxied(profile) {
            guard turnOffDirectUDP(config.preferences) else { throw ScriptStore.Refused(errorDescription: "this iOS version cannot keep it on the proxy") }
            config.preferences.isFraudulentWebsiteWarningEnabled = false
        }
        config.defaultWebpagePreferences.allowsContentJavaScript = false
        let view = WKWebView(frame: .zero, configuration: config)
        view.customUserAgent = hub.identity(of: profile).userAgent
        let loader = TextLoader()
        view.navigationDelegate = loader
        defer { view.stopLoading() }
        return try await loader.load(url, in: view)
    }
}

extension Scripting: WKScriptMessageHandler {
    /// A script of a page saves or opens something. Any frame can call, so each call must carry the script's token.
    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let m = message.body as? [String: Any], let token = m["t"] as? String, let op = m["op"] as? String, let key = m["k"] as? String,
              let (profile, live) = hub.live.first(where: { $0.value.view === message.webView }),
              let script = store.script(token: token, profile: profile) else { return }
        switch op {
        case "set":
            guard let value = m["v"] as? String else { return }
            var v = values(profile, script.id)
            if v.set(key, value) { later(profile) }
        case "del":
            var v = values(profile, script.id)
            v.delete(key)
            later(profile)
        case "open": // a profile has one page, so it opens there; web addresses only
            if let url = URL(string: key), url.scheme == "http" || url.scheme == "https" { live.view.load(URLRequest(url: url)) }
        default:
            break
        }
    }
}

/// Takes one address as a file and reads it as UTF-8 text.
@MainActor
private final class TextLoader: NSObject, WKNavigationDelegate, WKDownloadDelegate {
    private var done: CheckedContinuation<String, Error>?
    private let file = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-script-\(UUID().uuidString)")
    private var download: WKDownload?

    func load(_ url: URL, in view: WKWebView) async throws -> String {
        defer { try? FileManager.default.removeItem(at: file) }
        return try await withCheckedThrowingContinuation { k in
            done = k
            view.load(URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData))
            DispatchQueue.main.asyncAfter(deadline: .now() + 30) { [weak self] in
                MainActor.assumeIsolated {
                    self?.download?.cancel(nil)
                    self?.fail("it took longer than 30 seconds")
                }
            }
        }
    }

    private func end(_ result: Result<String, Error>) {
        done?.resume(with: result)
        done = nil
    }

    private func fail(_ why: String) { end(.failure(ScriptStore.Refused(errorDescription: why))) }

    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        let scheme = navigationAction.request.url?.scheme
        if scheme == "http" || scheme == "https" { return .allow }
        fail("it redirected to something that is not a web address")
        return .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        let response = navigationResponse.response
        if let status = (response as? HTTPURLResponse)?.statusCode, status >= 400 {
            fail("the server answered \(status)")
        } else if response.mimeType?.range(of: "html|xml|svg", options: .regularExpression) != nil {
            fail("the address is a web page, not a script")
        } else if response.expectedContentLength > scriptMaxBytes {
            fail("it is over 2 MB")
        } else {
            return .download
        }
        return .cancel
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        self.download = download
        download.delegate = self
    }

    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? { file }

    func downloadDidFinish(_ download: WKDownload) {
        guard let data = try? Data(contentsOf: file), data.count <= scriptMaxBytes else { return fail("it is over 2 MB") }
        end(.success(String(decoding: data, as: UTF8.self)))
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) { end(.failure(error)) }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { end(.failure(error)) }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if (error as NSError).domain != "WebKitErrorDomain" { end(.failure(error)) } // not "it became a download"
    }
}
