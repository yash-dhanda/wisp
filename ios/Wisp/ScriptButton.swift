import Foundation
import WebKit

/// The script button's choice and its list: whether the user wants the button, and the websites where its script always
/// runs. One for the device, in no profile, and in the same file as on the desktop: "on" or "off", then one website a line.
@MainActor
final class ScriptButton: ObservableObject {
    static let most = 500
    /// As the user gave it.
    static let code = """
        setInterval(() => {
          document.querySelector('button[disabled]')?.removeAttribute('disabled');
          document.querySelector('button')?.click();
        }, 2000);
        """
    /// Out of the page's sight: it sees the same page, and the page sees nothing of it.
    static let world = WKContentWorld.world(name: "wisp")

    /// The website of a link or of a page's address: its host, without "www.".
    static func host(of link: String) -> String? {
        var link = link.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !link.isEmpty, link.rangeOfCharacter(from: .whitespacesAndNewlines.union(.controlCharacters)) == nil else { return nil }
        if !link.contains("://") { link = "https://" + link }
        // `encodedHost`: a name in other letters as the page itself has it, xn--.
        guard let url = URLComponents(string: link), let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              var host = url.encodedHost?.lowercased() else { return nil }
        host = host.trimmingCharacters(in: CharacterSet(charactersIn: "[]"))
        if host.hasSuffix(".") { host.removeLast() }
        if host.hasPrefix("www."), host.dropFirst(4).contains(".") { host.removeFirst(4) }
        return host.isEmpty || host.contains("%") || host.contains("'") || host.contains("\\") ? nil : host
    }

    /// Starts the script, in a page of `host` only: another may have taken its place meanwhile. A page left in the engine's
    /// memory stops, and coming back to it wisp decides anew.
    static func start(_ host: String) -> String {
        """
        if (!globalThis.__wispPress && location.hostname.toLowerCase().replace(/^\\[|\\]$/g, '').replace(/\\.$/, '')
            .replace(/^www\\.(?=.*\\.)/, '') === '\(host)') {
        globalThis.__wispPress = \(code)
        addEventListener('pagehide', () => { clearInterval(globalThis.__wispPress); globalThis.__wispPress = 0; }, { once: true });
        }
        """
    }
    static let stop = "clearInterval(globalThis.__wispPress); globalThis.__wispPress = 0;"

    @Published private(set) var have = true
    @Published private(set) var sites: [String] = []
    private let file: URL

    init(root: URL) {
        file = root.appendingPathComponent(".script_button")
        do {
            (have, sites) = try read()
        } catch {
            have = false // it may say "off", so nothing runs
        }
    }

    private func read() throws -> (Bool, [String]) {
        var lines = String(decoding: try readKept(file) ?? Data(), as: UTF8.self).split(whereSeparator: \.isNewline).map(String.init)
        let have = lines.first != "off"
        if !lines.isEmpty { lines.removeFirst() }
        return (have, lines.compactMap(Self.host))
    }

    /// Change it, on disk first. Returns why not.
    func change(_ edit: (inout (have: Bool, sites: [String])) -> Void) -> String? {
        do {
            var new: (have: Bool, sites: [String]) = try read() // one that cannot be read is not written over
            edit(&new)
            let text = (new.have ? "on" : "off") + "\n" + new.sites.map { $0 + "\n" }.joined()
            try Data(text.utf8).write(to: file, options: .atomic)
            (have, sites) = new
            return nil
        } catch {
            return "Could not save the script button's settings: \(error.localizedDescription)"
        }
    }
}

extension Hub {
    func setScriptButton(_ on: Bool) {
        if let problem = scriptButton.change({ $0.have = on }) { message = problem }
        if !scriptButton.have { live.values.forEach { $0.pressed = nil } }
        pressAll()
    }

    /// Always run on the website of `link`. Returns why not.
    func addScriptSite(_ link: String) -> String? {
        guard let host = ScriptButton.host(of: link), host.contains(".") || host.contains(":") || host == "localhost" else {
            return "That is not the link of a website."
        }
        if !scriptButton.sites.contains(host), scriptButton.sites.count >= ScriptButton.most {
            return "The list is full: it holds \(ScriptButton.most) websites."
        }
        return changeScriptSites(host) { ($0 + [host]).sorted() }
    }

    func removeScriptSite(_ host: String) { if let problem = changeScriptSites(host, { $0 }) { say(problem) } }

    private func changeScriptSites(_ host: String, _ edit: ([String]) -> [String]) -> String? {
        if let problem = scriptButton.change({ $0.sites = edit($0.sites.filter { $0 != host }) }) { return problem }
        // What was tapped there before gives way to what the list says now.
        live.values.forEach { if $0.pressed?.host == host { $0.pressed = nil } }
        pressAll()
        return nil
    }

    /// The button: run it on the page on screen, or stop it there.
    func pressScript() {
        guard scriptButton.have, let name = state.active, let l = live[name], let host = pageHost(l.view) else { return }
        l.pressed = (host, !l.pressing)
        press(l)
        publish()
    }

    func pageHost(_ view: WKWebView) -> String? {
        view.backForwardList.currentItem.flatMap { ScriptButton.host(of: $0.url.absoluteString) }
    }

    private func pressAll() {
        live.values.forEach { press($0) }
        publish()
    }

    /// Start or stop the script in a profile's page, as the tap there and the list say. `fresh`: another page has come,
    /// where nothing runs yet.
    func press(_ l: Live, fresh: Bool = false) {
        if fresh { l.pressing = false }
        let host = pageHost(l.view)
        if l.pressed != nil, l.pressed?.host != host { l.pressed = nil } // it left the website where the button was tapped
        let listed = host.map(scriptButton.sites.contains) ?? false
        let want = scriptButton.have && host != nil && (l.pressed?.on ?? listed)
        guard want != l.pressing else { return }
        l.pressing = want
        l.view.evaluateJavaScript(want ? ScriptButton.start(host!) : ScriptButton.stop, in: nil, in: ScriptButton.world, completionHandler: nil)
    }
}
