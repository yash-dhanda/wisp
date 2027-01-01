import UIKit
import WebKit
import XCTest
@testable import Wisp

/// Userscripts and browser identity in real pages. The site is asked for by this Mac's name, so that a connection
/// around the proxy would arrive, and be told apart by its port.
@MainActor
final class HubScriptTests: XCTestCase {
    private var root: URL!
    private var hub: Hub!
    private var box: UIView!
    private var server: LocalServer!
    private var proxy: FakeProxy!
    /// Each request the site got: the port it came from, its path and its User-Agent.
    private let got = Shared<[(port: Int, path: String, agent: String)]>([])
    private let files = Shared<[String: (type: String, body: String)]>([:])

    private var site: String { "http://\(ProcessInfo.processInfo.hostName):\(server.port)" }
    private var spec: ProxySpec { ProxySpec(kind: .socks5, host: "127.0.0.1", port: proxy.port, user: "u", pass: "pw") }
    private var paths: [String] { got.value.map(\.path) }
    /// Ports the site heard from that are not the proxy's.
    private var direct: [String] { got.value.filter { !proxy.ports.contains($0.port) }.map(\.path) }

    override func setUp() async throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-scripthub-\(UUID().uuidString)")
        hub = Hub(profiles: Profiles(root: root), hostsText: "")
        box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        let window = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first
        try XCTUnwrap(window).addSubview(box)
        proxy = try FakeProxy()
        server = try LocalServer(everyAddress: true) { [got, files] w in
            while true {
                let head = try await w.head()
                guard !head.isEmpty else { return }
                let path = String(head.split(separator: " ").dropFirst().first ?? "/")
                let agent = head.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("user-agent:") }?.dropFirst(11) ?? ""
                got.change { $0.append((Wire.port(w.c.endpoint), path, String(agent))) }
                let page = "<!doctype html><title>Page</title><body><p>hello" + (path == "/frame" ? "" : "<iframe src='/frame'></iframe>")
                let file = files.value[String(path.prefix(while: { $0 != "?" }))] ?? ("text/html", page)
                // As GitHub sends its raw files.
                let csp = path.hasPrefix("/raw/") ? "Content-Security-Policy: default-src 'none'; sandbox\r\n" : ""
                try await w.write("HTTP/1.1 200 OK\r\n\(csp)Content-Type: \(file.type)\r\nCache-Control: no-store\r\nContent-Length: \(file.body.utf8.count)\r\n\r\n\(file.body)")
            }
        }
    }

    override func tearDown() async throws {
        for n in hub.profiles.names() { hub.delete(n) }
        box.removeFromSuperview()
        LocalServer.stopAll()
        try? FileManager.default.removeItem(at: root)
    }

    // MARK: helpers

    private func until(_ what: String, seconds: Double = 20, _ done: () async -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end {
            if await done() { return }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTFail("waited too long for \(what); the site got \(paths)")
    }

    private func script(_ lines: [String], _ body: String) -> String {
        "// ==UserScript==\n" + lines.map { "// \($0)\n" }.joined() + "// ==/UserScript==\n" + body
    }

    @discardableResult
    private func install(_ source: String, required: String = "") throws -> UserScript {
        try hub.scripting.add(source, required: required, sourceUrl: "")
    }

    private func page() throws -> WKWebView {
        hub.mount(into: box)
        return try XCTUnwrap(box.subviews.first as? WKWebView)
    }

    private func open(_ name: String, proxied: Bool, path: String = "/") throws {
        try hub.profiles.create(name)
        hub.profiles.setLastUrl(name, site + path)
        if proxied { XCTAssertNil(hub.setProxy(name, spec)) }
        hub.open(name)
        hub.mount(into: box)
    }

    private func js(_ expression: String) async -> String {
        guard let view = try? page() else { return "" }
        return (try? await view.evaluateJavaScript("String(\(expression))") as? String) ?? ""
    }

    private func attribute(_ name: String) async -> String { await js("document.documentElement.getAttribute('\(name)')") }

    // MARK: running

    func testScriptsRunWhereAndWhenTheySay() async throws {
        let note = "var d=document.documentElement;function note(n){d.setAttribute(n,(d.getAttribute(n)||'')+'|'+document.readyState+':'+!!document.body)}"
        try install(script(["@name start", "@match *://*/*", "@run-at document-start"], note + "note('data-start')"))
        try install(script(["@name end", "@match *://*/*"], note + "note('data-end')"))
        try install(script(["@name idle", "@match *://*/*", "@run-at document-idle"], note + "note('data-idle')"))
        try install(script(["@name other", "@match https://elsewhere.example/*", "@run-at document-start"], "document.documentElement.setAttribute('data-other','ran')"))
        try install(script(["@name ex", "@match *://*/*", "@exclude-match *://*/skip*", "@run-at document-start"], "document.documentElement.setAttribute('data-ex','ran')"))
        try open("work", proxied: false, path: "/skip")
        try await until("the scripts") { await self.attribute("data-idle") != "null" }
        let start = await attribute("data-start"), end = await attribute("data-end")
        XCTAssertEqual(start, "|loading:false")
        XCTAssertTrue(end == "|interactive:true" || end == "|complete:true", end)
        let other = await attribute("data-other"), ex = await attribute("data-ex")
        XCTAssertEqual(other, "null")
        XCTAssertEqual(ex, "null")
    }

    func testFramesGetScriptsUnlessNoframes() async throws {
        try install(script(["@name every", "@match *://*/*"], "new Image().src='/ran-every?top='+(window===window.top)"))
        try install(script(["@name top", "@match *://*/*", "@noframes"], "new Image().src='/ran-top?top='+(window===window.top)"))
        try open("work", proxied: false)
        try await until("the frame's script") { self.paths.contains("/ran-every?top=false") && self.paths.contains("/ran-top?top=true") }
        try await Task.sleep(for: .seconds(1))
        XCTAssertFalse(paths.contains("/ran-top?top=false"))
    }

    func testAScriptSwitchedOffInAProfileDoesNotRunThere() async throws {
        let s = try install(script(["@name a", "@match *://*/*"], "document.documentElement.setAttribute('data-a','ran')"))
        hub.scripting.setOff(s.id, "work", true)
        try open("work", proxied: false)
        try await until("the page") { await self.js("document.readyState") == "complete" }
        try await Task.sleep(for: .milliseconds(500))
        let off = await attribute("data-a")
        XCTAssertEqual(off, "null")
        hub.scripting.setOff(s.id, "work", false)
        hub.reload() // applies from the next page that loads
        try await until("the script") { await self.attribute("data-a") == "ran" }
    }

    func testValuesStayInTheProfileThatSavedThem() async throws {
        try install(script(["@name count", "@match *://*/*", "@grant GM_getValue", "@grant GM_setValue"],
                           "if(window===top){var n=GM_getValue('n',0)+1;GM_setValue('n',n);document.documentElement.setAttribute('data-n',n)}"))
        try open("work", proxied: false)
        try await until("the first run") { await self.attribute("data-n") == "1" }
        hub.reload()
        try await until("the second run") { await self.attribute("data-n") == "2" }
        hub.sleep("work", snapshot: false)
        hub.open("work")
        try await until("after sleep") { await self.attribute("data-n") == "3" }
        try open("home", proxied: false)
        try await until("another profile") { await self.attribute("data-n") == "1" }
        XCTAssertTrue(hub.rename("work", "job"))
        hub.open("job")
        try await until("after a rename") { await self.attribute("data-n") == "4" }
        hub.delete("job")
        try open("job", proxied: false)
        try await until("a new profile of the same name") { await self.attribute("data-n") == "1" }
    }

    /// A page cannot read or write a script's values: it has no token.
    func testAPageCannotWriteAScriptsValues() async throws {
        let s = try install(script(["@name v", "@match *://*/*", "@grant GM_setValue"], "if(window===top)GM_setValue('mine',1)"))
        try open("work", proxied: false)
        try await until("the value") { self.hub.scripting.values("work", s.id).all["mine"] == "1" }
        let name = try XCTUnwrap(hub.scripting.bridgeName(try page()))
        _ = await js("window.webkit.messageHandlers['\(name)'].postMessage({t:'guess',op:'set',k:'mine',v:'2'})")
        _ = await js("window.webkit.messageHandlers['\(name)'].postMessage({t:'guess',op:'open',k:'\(site)/opened'})")
        try await Task.sleep(for: .seconds(1))
        XCTAssertEqual(hub.scripting.values("work", s.id).all["mine"], "1")
        XCTAssertFalse(paths.contains("/opened"))
    }

    // MARK: the proxy

    /// Everything a script asks for, by fetch, GM_xmlhttpRequest, a picture or GM_openInTab, goes through the profile's proxy.
    func testAScriptsRequestsGoThroughTheProxy() async throws {
        try install(script(["@name net", "@match *://*/", "@noframes", "@grant GM_xmlhttpRequest", "@grant GM_openInTab"], """
            fetch('\(site)/by-fetch');
            new Image().src='\(site)/by-img';
            GM_xmlhttpRequest({url:'\(site)/by-gm', onload:function(){ setTimeout(function(){GM_openInTab('\(site)/by-tab')},300) }});
            """), required: "fetch('/by-require')")
        try open("work", proxied: true)
        try await until("the requests") { ["/by-fetch", "/by-img", "/by-gm", "/by-tab", "/by-require"].allSatisfy(self.paths.contains) }
        XCTAssertEqual(direct, [], "around the proxy")
        XCTAssertFalse(proxy.asked.isEmpty)
    }

    func testWithoutAProxyTheSameRequestsAreSeenGoingDirect() async throws {
        try install(script(["@name net", "@match *://*/", "@noframes"], "fetch('\(site)/by-fetch')"))
        try open("work", proxied: false)
        try await until("the request") { self.paths.contains("/by-fetch") }
        XCTAssertTrue(direct.contains("/by-fetch"), "the detector sees a direct request")
    }

    // MARK: installing

    private var offered: String {
        script(["@name Offered", "@version 2", "@match *://*/*", "@require /lib.js"], "document.documentElement.setAttribute('data-lib', window.fromLib || lib)")
    }

    func testAUserJsPageIsOfferedAndItsRequireFetchedThroughTheProxy() async throws {
        files.change {
            $0["/x.user.js"] = ("text/javascript; charset=utf-8", self.offered)
            $0["/lib.js"] = ("application/javascript", "var lib = 'héllo';")
        }
        try open("work", proxied: true, path: "/x.user.js")
        try await until("the offer") { self.hub.scripting.offer != nil }
        XCTAssertEqual(hub.scripting.offer?.meta.name, "Offered")
        XCTAssertTrue(hub.scripting.store.list().isEmpty, "nothing is installed before Install")
        await hub.scripting.accept()
        XCTAssertEqual(hub.scripting.store.list().map(\.meta.name), ["Offered"], hub.state.message ?? "")
        XCTAssertEqual(hub.scripting.store.list().first?.required, "var lib = 'héllo';")
        XCTAssertTrue(paths.contains("/lib.js"))
        XCTAssertEqual(direct, [], "around the proxy")
    }

    func testASandboxedUserJsIsStillOffered() async throws {
        let source = script(["@name Raw", "@match *://*/*"], "1")
        files.change { $0["/raw/r.user.js"] = ("text/plain", source) }
        try open("work", proxied: true, path: "/raw/r.user.js")
        try await until("the offer") { self.hub.scripting.offer != nil }
        XCTAssertEqual(hub.scripting.offer?.text, source)
        XCTAssertEqual(direct, [])
    }

    func testResourcesAreFetchedThroughTheProxyAndTheScriptReadsThem() async throws {
        files.change {
            $0["/style.css"] = ("text/css", "p{color:red}")
            $0["/icon.svg"] = ("image/svg+xml", "<svg/>")
        }
        try open("work", proxied: true)
        let source = script(["@name R", "@match *://*/*", "@grant GM_getResourceText", "@grant GM.getResourceUrl",
                             "@resource css /style.css", "@resource icon \(site)/icon.svg"], """
            var d = document.documentElement; d.setAttribute('data-css', GM_getResourceText('css'));
            GM.getResourceUrl('icon').then(function(u){ d.setAttribute('data-icon', u); });
            """)
        hub.scripting.offer(source, url: site + "/r.user.js", profile: "work")
        await hub.scripting.accept()
        XCTAssertEqual(ScriptStore(root: root.appendingPathComponent(".scripts")).list().first?.resources.isEmpty, false)
        hub.reload()
        try await until("the resources") { await self.attribute("data-icon") != "null" }
        let css = await attribute("data-css"), icon = await attribute("data-icon")
        XCTAssertEqual(css, "p{color:red}")
        XCTAssertEqual(icon, "data:image/svg+xml;base64,PHN2Zy8+")
        XCTAssertEqual(direct, [])
    }

    func testMenuCommandsAreListedRunAndTakenAway() async throws {
        try install(script(["@name M", "@match *://*/*", "@noframes", "@grant GM_registerMenuCommand", "@grant GM_unregisterMenuCommand"], """
            var id = GM_registerMenuCommand('Paint', function(){ document.documentElement.setAttribute('data-painted', 'yes'); GM_unregisterMenuCommand(id); });
            """))
        try open("work", proxied: false)
        try await until("the command") { !self.hub.state.commands.isEmpty }
        XCTAssertEqual(hub.state.commands.map { [$0.script, $0.text] }, [["M", "Paint"]])
        let guessed = await js("Object.keys(window).filter(function(k){return /^w[0-9A-F]+m$/.test(k)}).length")
        XCTAssertEqual(guessed, "0") // not listed for the page
        hub.scripting.runCommand(hub.state.commands.first?.number ?? 0)
        try await until("it ran") { await self.attribute("data-painted") == "yes" }
        try await until("it went") { self.hub.state.commands.isEmpty }
    }

    func testADeadProxyStopsTheInstallAndNothingGoesDirect() async throws {
        files.change { $0["/lib.js"] = ("text/javascript", "var lib = 1;") }
        var dead = spec
        dead.port = 9
        XCTAssertNil(hub.createWith("work", dead))
        hub.scripting.offer(offered, url: site + "/x.user.js", profile: "work")
        await hub.scripting.accept()
        XCTAssertTrue(hub.scripting.store.list().isEmpty)
        XCTAssertTrue(hub.state.message?.hasPrefix("Not installed") == true, hub.state.message ?? "")
        XCTAssertEqual(paths, [])
    }

    func testAnUpdateIsFetchedThroughTheProxyAndOffered() async throws {
        let v1 = script(["@name U", "@version 1", "@match *://*/*"], "var a=1;")
        files.change { $0["/u.user.js"] = ("text/javascript", v1.replacingOccurrences(of: "@version 1", with: "@version 2")) }
        let s = try hub.scripting.add(v1, required: "", sourceUrl: site + "/u.user.js")
        try open("work", proxied: true, path: "/start")
        await hub.scripting.update(s.id)
        XCTAssertEqual(hub.scripting.offer?.meta.version, "2", hub.state.message ?? "")
        XCTAssertEqual(hub.scripting.offer?.installed, "1")
        XCTAssertEqual(direct, [])
    }

    func testAWebPageIsNotReadAsAScript() async throws {
        try open("work", proxied: false, path: "/start")
        let s = try hub.scripting.add(script(["@name W", "@match *://*/*"], "1"), required: "", sourceUrl: site + "/page.user.js")
        await hub.scripting.update(s.id)
        XCTAssertNil(hub.scripting.offer)
        XCTAssertTrue(hub.state.message?.contains("web page") == true, hub.state.message ?? "")
    }

    // MARK: browser identity

    private let probe = "[navigator.userAgent, navigator.platform, navigator.maxTouchPoints, 'ontouchstart' in window, devicePixelRatio, navigator.vendor, typeof RTCPeerConnection, navigator.plugins.length].join('|')"

    func testAProfileCanSayItIsAnotherBrowser() async throws {
        try open("work", proxied: false)
        try open("home", proxied: false)
        XCTAssertNil(hub.setIdentity("work", Identity(browser: "windows", rtcOff: false)))
        hub.open("work")
        hub.reload()
        try await until("the new identity") { await self.js("navigator.platform") == "Win32" }
        let seen = await js(probe).components(separatedBy: "|")
        XCTAssertTrue(seen[0].contains("Windows NT 10.0") && seen[0].contains("Chrome/"), seen[0])
        XCTAssertEqual(Array(seen[1...]), ["Win32", "0", "false", "1", "Google Inc.", "function", "5"])
        XCTAssertTrue(got.value.contains { $0.agent.contains("Windows NT 10.0") }, "the header says the same")
        hub.open("home")
        try await until("the other profile's page") { await self.js("navigator.platform") == "iPhone" }
        let other = await js("navigator.platform")
        XCTAssertEqual(other, "iPhone")
        XCTAssertEqual(hub.identity(of: "work").browser, "windows")
        XCTAssertNil(hub.setIdentity("work", Identity()))
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("work/ua").path))
    }

    func testWebRTCCanBeSwitchedOffWithoutAProxy() async throws {
        try open("work", proxied: false)
        XCTAssertNil(hub.setIdentity("work", Identity(browser: "chrome", rtcOff: true)))
        try await until("the page again") { await self.js("navigator.userAgent").contains("CriOS/") }
        let rtc = await js("typeof RTCPeerConnection")
        XCTAssertEqual(rtc, "undefined")
    }

    func testAChosenLanguageAndTimeZoneAreWhatPagesRead() async throws {
        try open("work", proxied: false)
        XCTAssertNotNil(hub.setIdentity("work", Identity(lang: "English")))
        XCTAssertNotNil(hub.setIdentity("work", Identity(zone: "Moon/Base")))
        XCTAssertNil(hub.setIdentity("work", Identity(lang: "fr-FR", zone: "Asia/Kolkata")))
        let read = "[navigator.language, Intl.DateTimeFormat().resolvedOptions().timeZone, new Date(0).getTimezoneOffset()].join('|')"
        try await until("the language and zone") { await self.js(read) == "fr-FR|Asia/Kolkata|-330" }
        XCTAssertEqual(hub.identity(of: "work"), Identity(lang: "fr-FR", zone: "Asia/Kolkata"))
    }

    func testAnUnknownBrowserIsRefusedAndIdentityFollowsTheProfile() throws {
        try hub.profiles.create("work")
        XCTAssertNotNil(hub.setIdentity("work", Identity(browser: "netscape", rtcOff: false)))
        XCTAssertNil(hub.setIdentity("work", Identity(browser: "linux", rtcOff: true)))
        XCTAssertTrue(hub.rename("work", "job"))
        XCTAssertEqual(hub.identity(of: "job"), Identity(browser: "linux", rtcOff: true))
        // A newer copy from the account takes the profile's place: what is set on this phone alone stays.
        let s = try install(script(["@name a", "@match *://*/*"], "1"))
        hub.scripting.setOff(s.id, "job", true)
        var values = hub.scripting.values("job", s.id)
        XCTAssertTrue(values.set("k", "1"))
        var p = SharedProfile(name: "job")
        p.seed = [UInt8](repeating: 1, count: 16)
        let record = try ProfileRecord(json: try p.json())
        let file = RecordFile(id: String(repeating: "a", count: 32), version: 2, sealed: Data(count: 40))
        try hub.profiles.setAccountID("job", file.id)
        XCTAssertEqual(try hub.takeIn(record, file), "job")
        XCTAssertEqual(hub.identity(of: "job"), Identity(browser: "linux", rtcOff: true))
        XCTAssertEqual(hub.scripting.store.get(s.id)?.off, ["job"])
        XCTAssertEqual(hub.scripting.values("job", s.id).all, ["k": "1"])
    }
}
