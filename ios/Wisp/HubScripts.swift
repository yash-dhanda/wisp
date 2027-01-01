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

/// A command a script of the page put in wisp's menu, by GM_registerMenuCommand.
struct ScriptCommand: Equatable, Identifiable {
    let number: Int
    let script: String
    let text: String
    var id: Int { number }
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
    /// The identity editor when the page menu asks for it.
    @Published var identityOf: IdentityTarget?
    /// The bridge of each page that has scripts, named at random.
    private let bridges = NSMapTable<WKUserContentController, NSString>.weakToStrongObjects()
    /// Only wisp and the scripts can list and run the menu commands.
    private let menuKey = UUID().uuidString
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
            let js = UserscriptJS.script(s, token: store.token(for: s.id), bridge: bridge!, values: values(profile, s.id).all, menuKey: menuKey)
            content.addUserScript(WKUserScript(source: js, injectionTime: .atDocumentStart, forMainFrameOnly: s.meta.noFrames))
        }
    }

    func bridgeName(_ view: WKWebView) -> String? { bridges.object(forKey: view.configuration.userContentController) as String? }

    // MARK: their menu commands

    /// Ask a profile's page which commands its scripts have.
    func readCommands(_ profile: String) {
        guard let live = hub.live[profile] else { return }
        guard let bridge = bridgeName(live.view) else { return show([], in: live) }
        live.view.callAsyncJavaScript("const m = window[n]; return m ? m(k, 'list') : ''", arguments: ["n": bridge + "m", "k": menuKey],
                                      in: nil, in: .page) { [weak self, weak live] result in
            MainActor.assumeIsolated {
                guard let self, let live else { return }
                let rows = ((try? result.get()) as? String).flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [[Any]] } ?? []
                self.show(rows.prefix(50).compactMap { r in
                    guard r.count == 3, let n = r[0] as? Int, let script = r[1] as? String, let text = r[2] as? String else { return nil }
                    return ScriptCommand(number: n, script: script, text: text)
                }, in: live)
            }
        }
    }

    private func show(_ commands: [ScriptCommand], in live: Hub.Live) {
        guard live.commands != commands else { return }
        live.commands = commands
        hub.publish()
    }

    func runCommand(_ number: Int) {
        guard let live = hub.state.active.flatMap({ hub.live[$0] }), let bridge = bridgeName(live.view) else { return }
        live.view.callAsyncJavaScript("window[n]?.(k, 'run', i)", arguments: ["n": bridge + "m", "k": menuKey, "i": number],
                                      in: nil, in: .page, completionHandler: nil)
    }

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
    func add(_ source: String, required: String, sourceUrl: String, resources: String = "") throws -> UserScript {
        let s = try store.install(source, required: required, sourceUrl: sourceUrl, resources: resources)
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
            let text: String?
            do {
                text = try await view.callAsyncJavaScript(read, arguments: ["max": scriptMaxBytes], in: nil, contentWorld: .defaultClient) as? String
            } catch {
                // A page sent sandboxed, as GitHub sends its raw files, lets nothing read it: asked for again, the way the profile goes out.
                guard view.url?.absoluteString == url, let address = URL(string: url) else { return }
                text = try? await fetch(address, through: profile)
            }
            guard let text, view.url?.absoluteString == url, profile == hub.state.active else { return }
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

    /// The user said yes. @require and @resource files are fetched first, through the profile the script came from; one that fails stops it.
    func accept() async {
        guard let o = offer, busy == nil else { return }
        turn += 1
        let mine = turn
        do {
            var parts: [String] = []
            var files: [(name: String, type: String, data: Data)] = []
            if !o.meta.requires.isEmpty || !o.meta.resources.isEmpty {
                let profile = o.profile == nil ? hub.state.active : hub.profiles.names().first {
                    o.store != nil && hub.profiles.existingStoreID($0) == o.store
                }
                guard let profile else {
                    throw ScriptStore.Refused(errorDescription: "Open a profile first, it fetches the files the script needs.")
                }
                busy = "Fetching the files it needs through \(profile)…"
                let base = URL(string: o.sourceUrl).flatMap { $0.scheme?.hasPrefix("http") == true ? $0 : nil }
                func address(_ ref: String, _ what: String) throws -> URL {
                    guard let url = URL(string: ref, relativeTo: base)?.absoluteURL, url.scheme == "http" || url.scheme == "https" else {
                        throw ScriptStore.Refused(errorDescription: "\(what) is not a web address.")
                    }
                    return url
                }
                for ref in o.meta.requires {
                    let url = try address(ref, "@require \(ref)")
                    do { parts.append(try await fetch(url, through: profile)) } catch {
                        throw ScriptStore.Refused(errorDescription: "@require \(url.absoluteString) failed: \(error.localizedDescription)")
                    }
                    guard mine == turn else { return }
                }
                var left = 2 * scriptMaxBytes
                for r in o.meta.resources {
                    let url = try address(r.url, "@resource \(r.name)")
                    do {
                        let got = try await bytes(url, through: profile, most: left, script: false)
                        left -= got.data.count
                        let type = got.type.filter { $0.isLetter || $0.isNumber || "/+.-".contains($0) }
                        files.append((r.name, type.isEmpty ? "application/octet-stream" : type, got.data))
                    } catch {
                        throw ScriptStore.Refused(errorDescription: "@resource \(url.absoluteString) failed: \(error.localizedDescription)")
                    }
                    guard mine == turn else { return }
                }
            }
            let s = try add(o.text, required: parts.joined(separator: "\n;\n"), sourceUrl: o.sourceUrl, resources: UserscriptJS.resources(files))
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

    private func fetch(_ url: URL, through profile: String) async throws -> String {
        String(decoding: try await bytes(url, through: profile, most: scriptMaxBytes, script: true).data, as: UTF8.self)
    }

    /// What is at `url`, asked for by a page of the profile that shows nothing and runs nothing: it takes the profile's
    /// way out (its proxy, or wisp's helper) and never one of the app's own.
    private func bytes(_ url: URL, through profile: String, most: Int, script: Bool) async throws -> (data: Data, type: String) {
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
        let loader = FileLoader(most: most, script: script)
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
        case "menu":
            if message.frameInfo.isMainFrame { readCommands(profile) }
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

/// Takes one address as a file. A `script` may not be a web page.
@MainActor
private final class FileLoader: NSObject, WKNavigationDelegate, WKDownloadDelegate {
    private let most: Int
    private let script: Bool
    private var type = ""
    private var done: CheckedContinuation<(data: Data, type: String), Error>?
    private let file = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-script-\(UUID().uuidString)")
    private var download: WKDownload?

    init(most: Int, script: Bool) { (self.most, self.script) = (most, script) }

    private var tooBig: String { script ? "it is over 2 MB" : "the @resource files are over 4 MB" }

    func load(_ url: URL, in view: WKWebView) async throws -> (data: Data, type: String) {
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

    private func end(_ result: Result<(data: Data, type: String), Error>) {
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
        } else if script, response.mimeType?.range(of: "html|xml|svg", options: .regularExpression) != nil {
            fail("the address is a web page, not a script")
        } else if response.expectedContentLength > most {
            fail(tooBig)
        } else {
            type = response.mimeType ?? ""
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
        guard let data = try? Data(contentsOf: file), data.count <= most else { return fail(tooBig) }
        end(.success((data, type)))
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) { end(.failure(error)) }
    func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) { end(.failure(error)) }
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        if (error as NSError).domain != "WebKitErrorDomain" { end(.failure(error)) } // not "it became a download"
    }
}
