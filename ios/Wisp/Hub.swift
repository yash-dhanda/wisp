import SwiftUI
import UIKit
import WebKit

/// A link out of wisp that a proxied profile is asking about.
struct Leaving: Equatable {
    let profile: String
    let url: URL
}

struct HubState {
    var all: [String] = []
    var live: Set<String> = []
    /// Awake profiles, most recently used first.
    var recent: [String] = []
    var active: String?
    var previous: String?
    var sites: [String: String] = [:]
    var loading: Set<String> = []
    var pinned: Set<String> = []
    var lite: Set<String> = []
    var message: String?
    var snapshots = 0
    /// Proxied profiles: "socks5 host:port", or "proxy lost" when the settings cannot be read.
    var proxied: [String: String] = [:]
    var proxyDown: Set<String> = []
    var leaving: Leaving?
    var bookmarks: [Page] = []
    /// The pages the profile on screen visited, newest first.
    var history: [Page] = []
    /// Who looks names up for profiles without a proxy (see `dnsLabel`): a DNS over HTTPS address, nil for the
    /// phone, "" for a saved one that cannot be read.
    var dns: String?
    /// The page on screen: whether its ads are blocked (nil: no web page), and how many requests were stopped (nil: not known).
    var adsBlocked: Bool?
    var adsStopped: Int?
    /// Bytes moved in this run, by profile, and in every run by all of them. Counted only while `counting` is on.
    var dataSession: [String: Int] = [:]
    /// The titles of the awake profiles' pages.
    var titles: [String: String] = [:]
    var dataAll = 0
    var counting = false
    /// The console under the page on screen, or nil when it has none.
    var console: ConsoleLog?
    var startPage: String?
    var google = false
    var pull = true
    /// The script button: whether wisp has one, whether it can be used on the page on screen, whether it runs there.
    var scriptHave = false
    var scriptCan = false
    var scriptRuns = false
    /// The menu commands of the scripts of the page on screen.
    var commands: [ScriptCommand] = []
}

/// Every awake profile's page. Each is a WKWebView with a WKWebsiteDataStore of its own (iOS 17), so
/// cookies, storage and cache never mix. Main actor only.
@MainActor
final class Hub: NSObject, ObservableObject {
    final class Live {
        let view: WKWebView
        var used: Int
        var watch: [NSKeyValueObservation] = []
        var history: [Page] = []
        var seen: String?   // the address last put in history
        var filling = false // its logins from the account are on their way into its store: nothing may load yet
        var wanted: URL?    // the address asked for meanwhile
        var asked: URL?     // the address wisp or the user asked for, until a page comes: shown meanwhile
        var console: ConsoleLog?
        var commands: [ScriptCommand] = []
        /// Where the script button was tapped last, and whether the script runs there since.
        var pressed: (host: String, on: Bool)?
        var pressing = false    // it runs in the page that is there
        init(view: WKWebView, used: Int) { self.view = view; self.used = used }
    }

    let profiles: Profiles
    let proxies: ProxyStore
    let ads = AdBlock()
    let data: DataUse
    let scriptButton: ScriptButton
    /// The cookies that would be gone with a sleeping profile's store.
    let sessionCookies: SessionCookies
    var proxyChecks: [String: ProxyCheck] = [:]
    /// What `checkProxies` asks the network. The tests answer for it.
    var reaches: (ProxySpec) async -> Bool = { await testProxy($0).ok }
    var findExit: (ProxySpec) async -> ProxyExit? = { await ProxyExit.lookup($0) }
    private(set) lazy var scripting = Scripting(self)
    /// Who looks names up for profiles without a proxy; nil: the phone itself.
    var lookup: NameLookup? { didSet { reroute() } }
    /// Asks the user about share links: the text they came in, and the profile it was in. False when there are none.
    var takeShareLink: ((_ text: String, _ from: String?) -> Bool)?
    /// Asks the user for a site's name and password; the tests answer for them.
    var askLogin: ((_ place: String) async -> (String, String)?)?
    /// Whether a newer wisp is out. Asks nothing until WispApp starts it.
    private(set) lazy var updates = UpdateCheck(profiles: profiles)
    /// The account these profiles belong to. The app sets it; from then on no page opens unless someone is logged in.
    weak var account: AccountKeeper? { didSet { asksAccount = true } }
    private(set) var asksAccount = false
    /// Logins from the account being put into a store, by the store's id.
    var settling: [UUID: Task<Void, Error>] = [:]
    /// While the account's screens are up nobody looks at `state`.
    var hushed = false { didSet { if oldValue && !hushed { publish() } } }
    @Published private(set) var state = HubState()

    private(set) var live: [String: Live] = [:]
    private var owner: [ObjectIdentifier: String] = [:]   // web view -> profile, for delegate calls
    private struct Running { let download: WKDownload; var profile: String?; var file = "a file" }
    private var downloads: [ObjectIdentifier: Running] = [:]
    /// What each data store's network session was made with. A session keeps connections open and reuses them even
    /// after its proxy changes, so one made with another way out has to be gone before the profile loads again.
    struct Session { weak var store: WKWebsiteDataStore?; var way: Way }
    var sessions: [UUID: Session] = [:]
    /// Cookies waiting for a profile's page to be made, so that they are there for its first request.
    private var waiting: [String: [WebCookie]] = [:]
    private var proxied: [String: String] = [:]
    private var leaving: Leaving?
    private var bookmarks: [Page]
    private var active: String?
    private var previous: String?
    private var tick = 0
    var message: String?
    private var snapshots = 0
    private var died = 0
    private var restored = false
    private var restoring = false
    /// Snapshot images by profile, so cards do not decode a file on every render.
    private(set) var images: [String: UIImage] = [:]
    private var imageLoaded: Set<String> = []
    private var pinned: Set<String>
    private var lite: Set<String>
    private var liteList: WKContentRuleList?

    init(profiles: Profiles, hostsText: String, adList: AdList? = nil) {
        self.profiles = profiles
        proxies = ProxyStore(profiles: profiles)
        data = DataUse(profiles, proxies)
        scriptButton = ScriptButton(root: profiles.root)
        sessionCookies = SessionCookies(profiles)
        bookmarks = profiles.bookmarks()
        lookup = Hub.savedLookup(profiles) // before any page loads
        let all = profiles.names()
        pinned = Set(all.filter { profiles.flag($0, Profiles.pinned) })
        lite = Set(all.filter { profiles.flag($0, Profiles.lite) })
        super.init()
        compileRules(hostsText)
        if let adList { Task { [ads] in await ads.load(adList, besides: hostsText) } }
        all.forEach(relabel)
        NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.memoryWarning() }
        }
        startData()
        startCookies()
        publish()
    }

    // MARK: rules

    /// A rule list from the store if it is already compiled, else compile it. The identifier carries a
    /// hash of the JSON, so changed rules compile again and unchanged ones load at once.
    private func loadList(_ id: String, _ json: String, _ label: String, _ apply: @escaping (WKContentRuleList) -> Void) {
        guard let store = WKContentRuleListStore.default() else { return }
        var h: UInt64 = 14_695_981_039_346_656_037
        for b in json.utf8 { h = (h ^ UInt64(b)) &* 1_099_511_628_211 }
        let ident = id + "-" + String(h, radix: 16)
        store.lookUpContentRuleList(forIdentifier: ident) { found, _ in
            MainActor.assumeIsolated {
                if let found { return apply(found) }
                store.compileContentRuleList(forIdentifier: ident, encodedContentRuleList: json) { list, error in
                    MainActor.assumeIsolated {
                        if let list { apply(list) } else if let error { print("wisp: \(label) is off: \(error)") }
                    }
                }
            }
        }
    }

    private func compileRules(_ hostsText: String) {
        loadList("wisp-hosts", rulesJSON(hostsText: hostsText), "ad blocking") { [weak self] list in
            guard let self else { return }
            self.ads.add(list)
            for l in self.live.values where self.ads.blocks(l.view) { l.view.reload() }
        }
        loadList("wisp-lite", liteRulesJSON(), "lite mode") { [weak self] list in
            guard let self else { return }
            self.liteList = list
            for (n, l) in self.live where self.lite.contains(n) {
                l.view.configuration.userContentController.add(list)
                l.view.reload()
            }
        }
    }

    // MARK: opening, switching, sleeping

    func open(_ name: String) {
        guard validName(name) else {
            message = "Names use letters, digits, - and _ only."
            return publish()
        }
        do { try wake(name) } catch {
            message = "Could not open \(name): \(error.localizedDescription)"
            relabel(name)
            return publish()
        }
        show(name)
        evict()
        publish()
    }

    /// Awake again, behind the page on screen.
    func openBehind(_ name: String) {
        try? wake(name)
        publish()
    }

    private func wake(_ name: String) throws {
        if live[name] != nil { return }
        guard mayOpen else { throw AccountTrouble("log in to wisp first.") }
        try profiles.create(name)
        let way = try way(of: name) // throws for a proxied profile whose settings are lost: nothing loads
        let proxy = way.proxy
        let id = try profiles.storeID(name)
        if let s = sessions[id], s.store != nil, s.way != way {
            throw ProxyProblem("its old connections are still closing. Try again in a moment.")
        }
        let config = WKWebViewConfiguration()
        if proxy.kind != .none {
            guard turnOffDirectUDP(config.preferences) else {
                throw ProxyProblem("this iOS version does not let wisp turn off WebRTC and WebTransport, which go around a proxy, so it loads nothing.")
            }
            // Safe Browsing lookups are the system's own requests, outside the profile's proxy.
            config.preferences.isFraudulentWebsiteWarningEnabled = false
        }
        let store = WKWebsiteDataStore(forIdentifier: id)
        store.proxyConfigurations = configurations(way, name, id)
        config.websiteDataStore = store
        sessions[id] = Session(store: store, way: way)
        sessionCookies.watch(store, of: name) // after the proxy: the profile's way out is on the store before anything touches it
        config.allowsInlineMediaPlayback = true
        // AirPlay hands a video's address to another device, which would fetch it around the proxy.
        config.allowsAirPlayForMediaPlayback = proxy.kind == .none
        config.preferences.isElementFullscreenEnabled = true
        config.mediaTypesRequiringUserActionForPlayback = .all
        // Each profile gets its own core count, memory and rendering noise; the screen is left alone on iPhone.
        let seed = try profiles.fingerprintSeed(name), identity = identity(of: name)
        config.userContentController.addUserScript(Fingerprint.userScript(seed, desktop: false))
        try wear(identity, config, seed: seed)
        if identity.followsProxy, proxy.kind != .none {
            config.userContentController.addUserScript(ProxyExit.script(proxyCheck(name)?.exit, seen: seenExit(name), language: identity.lang))
        } else if !identity.lang.isEmpty || !identity.zone.isEmpty {
            config.userContentController.addUserScript(ProxyExit.script(language: identity.lang, zone: identity.zone))
        }
        if lite.contains(name), let liteList { config.userContentController.add(liteList) }
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = self
        view.uiDelegate = self
        view.customUserAgent = identity.userAgent
        scripting.install(into: view, profile: name)
        view.allowsBackForwardNavigationGestures = true
        view.allowsLinkPreview = proxy.kind == .none // a preview is a page load of its own
        view.isFindInteractionEnabled = true
        pullToRefresh(view)
        view.pageZoom = Double(profiles.textSize(name)) / 100
        let l = Live(view: view, used: 0)
        l.history = profiles.history(name)
        l.watch = [
            view.observe(\.url) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
            view.observe(\.isLoading) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
            view.observe(\.title) { [weak self] v, _ in MainActor.assumeIsolated { self?.titled(v) } },
        ]
        live[name] = l
        owner[ObjectIdentifier(view)] = name
        account?.touch(name)
        ads.watch(view, adsOn: profiles.adsOn(name), url: profiles.lastUrl(name))
        let start = profiles.lastUrl(name) ?? profiles.startPage() ?? (profiles.setting("google") == nil ? home : google)
        let url = URL(string: start) ?? URL(string: home)!
        let load: () -> Void = { [weak self] in
            guard let self else { return }
            guard let cookies = self.waiting.removeValue(forKey: name) else {
                self.load(l.wanted ?? url, in: l)
                return
            }
            self.put(cookies, into: store, of: name) { [weak self] in
                if self?.live[name] === l { self?.load(l.wanted ?? url, in: l) }
            }
        }
        afterCookies(name, l, store) { [weak self] in self?.fill(name, l, then: load) }
    }

    private func show(_ name: String) {
        if active != name {
            if let a = active { snapshot(a) }
            previous = active
            active = name
        }
        tick += 1
        live[name]?.used = tick
        message = nil
        saveAwake()
    }

    /// Sleep: the address and a snapshot are kept, the page is closed, the login stays.
    /// The page stays until its snapshot is taken (a closed page cannot be captured).
    func sleep(_ name: String, snapshot wanted: Bool = true) {
        guard let l = live[name] else { return }
        if let u = shownAddress(l) { profiles.setLastUrl(name, u) }
        let finish: () -> Void = { [weak self] in
            guard let self, self.live[name] === l else { return } // already dropped, or woken again
            self.drop(name)
            self.publish()
        }
        if wanted { snapshot(name, then: finish) } else { finish() }
    }

    private func drop(_ name: String) {
        guard let l = live.removeValue(forKey: name) else { return }
        l.watch.forEach { $0.invalidate() }
        l.view.stopLoading()
        l.view.removeFromSuperview()
        keepCookies(l.view.configuration.websiteDataStore) // the store goes with the page: held until they are written
        owner.removeValue(forKey: ObjectIdentifier(l.view))
        ads.forget(l.view)
        if active == name { active = nil }
        saveData()
        saveAwake()
        account?.slept(name)
    }

    func sleepAll() {
        for n in live.keys where n != active && !pinned.contains(n) { sleep(n) }
    }

    /// The user deletes it: the account hears of it too.
    func delete(_ name: String) {
        account?.deleting(name)
        remove(name)
    }

    /// It goes from this phone only.
    func remove(_ name: String) {
        guard profiles.exists(name) else { return }
        let id = profiles.existingStoreID(name)
        drop(name)
        images.removeValue(forKey: name)
        imageLoaded.remove(name)
        if previous == name { previous = nil }
        pinned.remove(name)
        lite.remove(name)
        stopDownloads(name)
        proxied.removeValue(forKey: name)
        if leaving?.profile == name { leaving = nil }
        waiting.removeValue(forKey: name)
        proxyChecks[name] = nil
        proxies.forget(name)
        forgetData(name)
        scripting.forget(name)
        if let id { sessionCookies.forget(id) }
        profiles.delete(name)
        if let id { removeStore(id, tries: 3) }
        publish()
    }

    /// WebKit refuses while a just-closed page still holds the store: try again a little later.
    func removeStore(_ id: UUID, tries: Int) {
        WKWebsiteDataStore.remove(forIdentifier: id) { [weak self] error in
            guard error != nil, tries > 1 else { return }
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) {
                MainActor.assumeIsolated { self?.removeStore(id, tries: tries - 1) }
            }
        }
    }

    @discardableResult
    func rename(_ old: String, _ new: String) -> Bool {
        guard profiles.exists(old) else {
            message = "No profile named \(old)."
            publish(); return false
        }
        guard validName(new), !profiles.exists(new) else {
            message = validName(new) ? "A profile named \(new) already exists." : "Names use letters, digits, - and _ only."
            publish(); return false
        }
        let wasAwake = live[old] != nil
        let wasActive = active == old
        if wasAwake { sleep(old, snapshot: false) } // its delegates know it by the old name
        guard profiles.rename(old, new) else {
            if wasActive { open(old) } else if wasAwake { try? wake(old) }
            message = "Could not rename \(old)."
            publish(); return false
        }
        if pinned.remove(old) != nil { pinned.insert(new) }
        if lite.remove(old) != nil { lite.insert(new) }
        if let img = images.removeValue(forKey: old) { images[new] = img }
        if imageLoaded.remove(old) != nil { imageLoaded.insert(new) }
        if previous == old { previous = new }
        if let cookies = waiting.removeValue(forKey: old) { waiting[new] = cookies } // pasted, and not in its store yet
        for (k, r) in downloads where r.profile == old { downloads[k]?.profile = new }
        proxyChecks[old] = nil
        proxied.removeValue(forKey: old)
        renameData(old, new)
        scripting.renamed(old, new)
        account?.renamed(old, new)
        relabel(new)
        if wasActive { open(new) } else if wasAwake { try? wake(new); publish() } else { publish() }
        return true
    }

    func setPinned(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.pinned, on)
        account?.touch(name)
        if on { pinned.insert(name) } else { pinned.remove(name); evict() }
        publish()
    }

    func setLite(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.lite, on)
        account?.touch(name)
        if on { lite.insert(name) } else { lite.remove(name) }
        if let view = live[name]?.view, let liteList {
            if on { view.configuration.userContentController.add(liteList) } else { view.configuration.userContentController.remove(liteList) }
            view.reload()
        }
        publish()
    }

    // MARK: bookmarks and history

    /// Save the page on screen, or take it off the list when it is there already.
    func toggleBookmark() {
        guard let view = current(), let url = address(view) else { return }
        if bookmarks.contains(where: { $0.url == url }) { return removeBookmark(url) }
        setBookmarks([Page(url: url, title: view.title ?? "")] + profiles.bookmarks())
        account?.touchBookmarks()
    }

    func removeBookmark(_ url: String) {
        setBookmarks(profiles.bookmarks().filter { $0.url != url })
        account?.touchBookmarks()
    }

    func setBookmarks(_ pages: [Page]) {
        bookmarks = pages
        profiles.saveBookmarks(pages)
        publish()
    }

    /// Forget one page of the history of the profile on screen.
    func removeHistory(_ url: String) { setHistory(active) { $0.filter { $0.url != url } } }

    /// Forget every page the profile on screen visited. Its logins stay.
    func clearHistory() { setHistory(active) { _ in [] } }

    private func setHistory(_ name: String?, _ change: ([Page]) -> [Page]) {
        guard let name, let l = live[name] else { return }
        let pages = change(l.history)
        guard pages != l.history else { return }
        l.history = pages
        profiles.saveHistory(name, pages)
        account?.touch(name)
        publish()
    }

    /// The web page a view shows. A page that did not load is not it: the back-forward list only has ones that did.
    private func address(_ view: WKWebView) -> String? {
        let url = view.backForwardList.currentItem?.url.absoluteString
        return url?.hasPrefix("http") == true ? url : nil
    }

    /// The same, or the address on its way if the user asked for it. The view's own `url` is also that of a page the
    /// page there asked for. One that never gets an answer would leave the page under another site's address.
    private func shownAddress(_ l: Live) -> String? {
        if let asked = l.asked, l.view.url == asked { return asked.absoluteString }
        return address(l.view)
    }

    /// A page has come and takes the place of the one before.
    func arrived(_ view: WKWebView) {
        guard let name = owner[ObjectIdentifier(view)], let l = live[name] else { return }
        l.asked = nil
        l.commands = []
        press(l, fresh: true)
        changed(view)
    }

    private func titled(_ view: WKWebView) {
        guard let url = address(view), let title = view.title else { return }
        setHistory(owner[ObjectIdentifier(view)]) { retitle($0, url, title) }
    }

    // MARK: for sharing

    func say(_ text: String) {
        message = text
        publish()
    }

    /// A profile's data store, for reading and writing what it holds, awake or not. A store that is new here gets
    /// the profile's proxy; one that is in use is left as it is.
    func dataStore(for name: String) throws -> WKWebsiteDataStore {
        if let view = live[name]?.view { return view.configuration.websiteDataStore }
        let id = try profiles.storeID(name)
        if let store = sessions[id]?.store { return store }
        let store = WKWebsiteDataStore(forIdentifier: id)
        store.proxyConfigurations = configurationsNow(name, id)
        sessionCookies.watch(store, of: name)
        sessionCookies.hold(store)
        return store
    }

    func historyNow(_ name: String) -> [Page] { live[name]?.history ?? profiles.history(name) }

    /// The web page an awake profile shows.
    func addressNow(_ name: String) -> String? { live[name].flatMap { address($0.view) } }

    /// A profile made outside this class: show its marks and settings.
    func noticeNew(_ name: String) {
        if profiles.flag(name, Profiles.pinned) { pinned.insert(name) }
        if profiles.flag(name, Profiles.lite) { lite.insert(name) }
        account?.touch(name)
        relabel(name)
        publish()
    }

    // MARK: cookies

    /// Put pasted cookies into a profile: from a cookie extension, a cookies.txt, or a plain "a=1; b=2" line for
    /// `site`. A sleeping profile is opened, with them in place before its first request. Returns why not.
    func importCookies(_ name: String, _ text: String, site: String) -> String? {
        guard profiles.exists(name) else { return "No profile named \(name)." }
        var at = site.trimmingCharacters(in: .whitespacesAndNewlines)
        if !at.contains("://") { at = "https://" + at }
        let host = URLComponents(string: at)?.host ?? ""
        let list = parseCookieText(text, site: host.contains(".") ? at : nil, now: Int64(Date().timeIntervalSince1970))
        guard !list.isEmpty else {
            return "wisp found no cookies in that. It reads the JSON a cookie extension exports, a cookies.txt file, or name=value pairs with the site filled in."
        }
        account?.touch(name)
        if let l = live[name], !l.filling {
            let view = l.view
            put(list, into: view.configuration.websiteDataStore, of: name) { view.reload() }
            return nil
        }
        waiting[name] = list
        open(name)
        if live[name] != nil { return nil }
        waiting.removeValue(forKey: name)
        return message
    }

    private func put(_ cookies: [WebCookie], into store: WKWebsiteDataStore, of name: String, then: @escaping () -> Void) {
        let made = cookies.compactMap(httpCookie)
        let done = { [weak self] in
            let n = "\(made.count) cookie\(made.count == 1 ? "" : "s")"
            self?.message = made.count == cookies.count ? "Added \(n) to \(name)." : "Added \(n) to \(name). WebKit refused the others."
            self?.keepCookies(store)
            then()
            self?.publish()
        }
        if made.isEmpty { return done() }
        Task {
            let had = await store.httpCookieStore.allCookies()
            for c in made {
                // WebKit keeps an HttpOnly cookie over a new one that is not, so that one goes first.
                for old in had where old.isHTTPOnly && !c.isHTTPOnly && SessionCookies.identity(old) == SessionCookies.identity(c) {
                    await store.httpCookieStore.deleteCookie(old)
                }
                await store.httpCookieStore.setCookie(c)
            }
            done()
        }
    }

    // MARK: proxy

    /// The profile's saved proxy, or nil when it cannot be read back.
    func proxy(of name: String) -> ProxySpec? { try? proxies.load(name) }

    /// Save `spec` as the profile's proxy and, if it is awake, open its page again with it. Returns why not.
    func setProxy(_ name: String, _ typed: ProxySpec) -> String? {
        let spec = withSavedPass(name, typed)
        if proxy(of: name) != spec {
            proxyChecks[name] = nil
            forgetExit(name)
        }
        do { try proxies.save(name, spec) } catch {
            relabel(name)
            // Half saved, it counts as proxied from now on: a page that went direct must not stay.
            if proxies.isProxied(name) { rewire(name) }
            publish()
            return error.localizedDescription
        }
        account?.touch(name)
        relabel(name)
        rewire(name)
        publish()
        return nil
    }

    /// A profile's way out has changed: end what still goes the old way and, if it is awake, open its page again.
    private func rewire(_ name: String) {
        stopDownloads(name)
        guard let id = profiles.existingStoreID(name) else { return }
        // The store gets the new way before the old page closes, so its parting requests use it too. So does the store of
        // a page that closed a moment ago and is not let go yet.
        (live[name]?.view.configuration.websiteDataStore ?? sessions[id]?.store)?.proxyConfigurations = configurationsNow(name, id)
        data.helper?.cut(id)
        guard live[name] != nil else { return }
        let wasActive = active == name
        sleep(name, snapshot: false)
        reopen(name, show: wasActive, tries: 100)
    }

    /// `spec` with the saved password filled in, when it was left empty for the same user name.
    func withSavedPass(_ name: String, _ spec: ProxySpec) -> ProxySpec {
        guard spec.kind != .none, spec.pass.isEmpty, !spec.user.isEmpty, let old = proxy(of: name), old.user == spec.user else { return spec }
        var s = spec
        s.pass = old.pass
        return s
    }

    /// A new profile with its proxy in place before its first page, so that page never goes direct.
    func createWith(_ name: String, _ spec: ProxySpec) -> String? {
        guard validName(name) else { return "Names use letters, digits, - and _ only." }
        guard !profiles.exists(name) else { return "A profile named \(name) already exists." }
        do {
            try profiles.create(name)
            try proxies.save(name, spec)
        } catch {
            proxies.forget(name)
            profiles.delete(name)
            return error.localizedDescription
        }
        relabel(name)
        open(name)
        return nil
    }

    /// Load a profile again once its old network session is gone.
    private func reopen(_ name: String, show wasActive: Bool, tries: Int) {
        guard profiles.exists(name), live[name] == nil else { return }
        if tries > 0, let id = profiles.existingStoreID(name), sessions[id]?.store != nil {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) { [weak self] in
                MainActor.assumeIsolated { self?.reopen(name, show: wasActive, tries: tries - 1) }
            }
            return
        }
        if wasActive, active == nil { open(name) } else { try? wake(name); publish() }
    }

    /// Someone else looks names up now: profiles without a proxy start over.
    func reroute() {
        data.callers.lookup = lookup
        for (id, s) in sessions where s.way.proxy.kind == .none { data.helper?.cut(id) } // ones that are closing too
        for name in live.keys where !proxies.isProxied(name) { rewire(name) }
    }

    /// Awake profiles whose way out is another one now start over.
    func rerouteChanged() {
        for name in live.keys {
            guard let id = profiles.existingStoreID(name) else { continue }
            if (try? way(of: name)) != sessions[id]?.way { rewire(name) }
        }
    }

    private func relabel(_ name: String) {
        proxied[name] = proxies.isProxied(name) ? ((try? proxies.load(name))?.label ?? "proxy lost") : nil
    }

    /// A download keeps the connection it started on.
    private func stopDownloads(_ name: String) {
        for (k, r) in downloads where r.profile == name {
            downloads.removeValue(forKey: k)
            r.download.cancel(nil)
            message = "Stopped downloading \(r.file)."
        }
    }

    // MARK: leaving wisp

    /// A link that only another app can open. A proxied profile asks first: the other app uses the normal connection.
    func leave(_ url: URL, from name: String?) {
        if let name, proxies.isProxied(name) {
            leaving = Leaving(profile: name, url: url)
            publish()
        } else {
            UIApplication.shared.open(url)
        }
    }

    func stay() { leaving = nil; publish() }

    func goOut() {
        if let url = leaving?.url { UIApplication.shared.open(url) }
        stay()
    }

    // MARK: the page on screen

    private func current() -> WKWebView? { active.flatMap { live[$0]?.view } }

    func go(_ input: String) {
        if !parseLinks(input).isEmpty, takeShareLink?(input, active) == true { return }
        guard let s = addressOf(input, google: profiles.setting("google") != nil), let url = URL(string: s) else { return }
        if let a = active, let l = live[a], l.filling { l.wanted = url; return }
        if let a = active { live[a]?.seen = nil } // asked for by hand: list it, even straight after forgetting it
        if let a = active, let l = live[a] { load(url, in: l) }
    }

    /// Go to `url` for wisp or the user, not for the page.
    private func load(_ url: URL, in l: Live) {
        l.view.load(URLRequest(url: url))
        l.asked = l.view.url
        changed(l.view)
    }
    func reload() { current()?.reload() }
    func back() { current()?.goBack() }
    func find() { current()?.findInteraction?.presentFindNavigator(showingReplace: false) }

    /// Put the active page, and only it, into `container`. Called by the browser screen on every update.
    func mount(into container: UIView) {
        let view = current()
        for sub in container.subviews where sub !== view { sub.removeFromSuperview() }
        if let view, view.superview !== container {
            view.removeFromSuperview()
            view.frame = container.bounds
            view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            container.addSubview(view)
        }
    }

    func forgetImage(_ name: String) {
        images.removeValue(forKey: name)
        imageLoaded.remove(name)
        snapshots += 1
    }

    func snapshotActive() { if let a = active { snapshot(a) } }

    func image(for name: String) -> UIImage? {
        if let img = images[name] { return img }
        if imageLoaded.insert(name).inserted, let img = UIImage(contentsOfFile: profiles.snapshotURL(name).path) {
            images[name] = img
        }
        return images[name]
    }

    /// Takes the picture, then runs `then` (at once when no picture is possible).
    private func snapshot(_ name: String, then: (() -> Void)? = nil) {
        guard let view = live[name]?.view, view.window != nil, view.bounds.width > 0, view.bounds.height > 0 else {
            then?()
            return
        }
        let config = WKSnapshotConfiguration()
        config.snapshotWidth = 320
        let file = profiles.snapshotURL(name)
        view.takeSnapshot(with: config) { [weak self] image, _ in
            MainActor.assumeIsolated {
                guard let self else { return }
                if let image, self.profiles.exists(name), let data = image.jpegData(compressionQuality: 0.7) {
                    try? data.write(to: file, options: .atomic)
                    self.images[name] = image
                    self.imageLoaded.insert(name)
                    self.snapshots += 1
                }
                then?()
                self.publish()
            }
        }
    }

    // MARK: memory

    private func limits() -> Limits {
        // iOS does not say how much RAM WebKit's processes may still take, so only the cap and the
        // system's memory warnings decide; no cap unless the user set one.
        Limits(maxLive: profiles.setting("max_live") ?? 0, floorKb: 0, freeKb: 0, avgKb: 0)
    }

    private func evict() {
        let awake = live.map { Awake(name: $0.key, used: $0.value.used, pinned: pinned.contains($0.key)) }
        for n in Pool.toSleep(awake, active: active, limits: limits()) { sleep(n) }
    }

    /// iOS asks for memory: put the least recently used half of the background profiles to sleep.
    private func memoryWarning() {
        let candidates = live.filter { $0.key != active && !pinned.contains($0.key) }.sorted { $0.value.used < $1.value.used }
        guard !candidates.isEmpty else { return }
        let n = max(1, (candidates.count + 1) / 2)
        candidates.prefix(n).forEach { sleep($0.key) }
        message = "iOS asked for memory: put \(n) profile\(n == 1 ? "" : "s") to sleep. Tap one to wake it."
        publish()
    }

    // MARK: start-up

    /// Wake the profiles that were awake last time, one at a time. Once per launch.
    func restore() {
        guard !restored, mayOpen else { return }
        restored = true
        let order = Pool.wakeOrder(profiles.lastAwake(), pinned: pinned.sorted())
        restoring = true
        tick = order.count
        // Back on the page that was on screen last time, before the rest wake up behind it.
        if active == nil, let last = profiles.lastAwake().first, profiles.exists(last) {
            try? wake(last)
            if live[last] != nil { show(last) }
        }
        step(order[...])
        Task { @MainActor [weak self] in
            // Stores no profile owns (deleted while a page held them, or left by a failed rename).
            guard let self else { return }
            // The completion-handler form: the iOS 27 SDK renames the async one, this exists in every SDK.
            let ids = await withCheckedContinuation { (k: CheckedContinuation<[UUID], Never>) in
                WKWebsiteDataStore.fetchAllDataStoreIdentifiers { k.resume(returning: $0) }
            }
            guard let keep = try? self.profiles.ownedStores() else { return } // not to be told now: next time
            for id in ids where !keep.contains(id) { try? await WKWebsiteDataStore.remove(forIdentifier: id) }
        }
    }

    private func step(_ rest: ArraySlice<String>) {
        guard let next = rest.first, Pool.canWake(limits(), awakeNow: live.count) else {
            restoring = false
            saveAwake()
            return publish()
        }
        if profiles.exists(next) {
            try? wake(next)
            // Earlier in the list means used more recently: it must stay awake longer than the ones after it.
            if let l = live[next], l.used == 0 { l.used = rest.count }
            publish()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
            MainActor.assumeIsolated { self?.step(rest.dropFirst()) }
        }
    }

    private func saveAwake() {
        if restoring { return } // a stop half way through waking last time's profiles would forget the rest
        profiles.saveAwake(live.sorted { $0.value.used > $1.value.used }.map(\.key))
    }

    private func changed(_ view: WKWebView) {
        if !view.isLoading { view.scrollView.refreshControl?.endRefreshing() }
        if let name = owner[ObjectIdentifier(view)] {
            if !view.isLoading { scripting.readCommands(name) } // also a page that came back from memory
            if let u = live[name].flatMap(shownAddress), u != profiles.lastUrl(name) { profiles.setLastUrl(name, u); account?.touch(name) }
            if !view.isLoading, let url = address(view), live[name]?.seen != url {
                live[name]?.seen = url
                setHistory(name) { visit($0, url, view.title ?? "") }
                scripting.pageShown(name, view)
            }
        }
        publish()
    }

    func dismissMessage() { message = nil; publish() }

    func publish() {
        if hushed { return }
        let (adsBlocked, adsStopped) = adsNow(active)
        state = HubState(
            all: profiles.names(),
            live: Set(live.keys),
            recent: live.sorted { $0.value.used > $1.value.used }.map(\.key),
            active: active,
            previous: previous,
            sites: live.compactMapValues(shownAddress),
            loading: Set(live.filter { $0.value.view.isLoading || $0.value.filling }.keys),
            pinned: pinned,
            lite: lite,
            message: message,
            snapshots: snapshots,
            proxied: proxied,
            proxyDown: Set(proxyChecks.keys.filter { proxyCheck($0)?.reachable == false }),
            leaving: leaving,
            bookmarks: bookmarks,
            history: active.flatMap { live[$0]?.history } ?? [],
            dns: dnsNow,
            adsBlocked: adsBlocked,
            adsStopped: adsStopped,
            dataSession: data.traffic.all(),
            titles: live.compactMapValues { $0.view.title.flatMap { $0.isEmpty ? nil : $0 } },
            dataAll: dataAll,
            counting: data.counting,
            console: active.flatMap { live[$0]?.console },
            startPage: profiles.startPage(),
            google: profiles.setting("google") != nil,
            pull: profiles.setting("no_pull") == nil,
            scriptHave: scriptButton.have,
            scriptCan: active.flatMap { live[$0] }.flatMap { pageHost($0.view) } != nil,
            scriptRuns: active.flatMap { live[$0]?.pressing } ?? false,
            commands: active.flatMap { live[$0]?.commands } ?? []
        )
    }
}

// MARK: - WebKit delegates

extension Hub: WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        if navigationAction.shouldPerformDownload { return .download }
        guard let url = navigationAction.request.url, let scheme = url.scheme?.lowercased() else { return .allow }
        let tapped = navigationAction.navigationType == .linkActivated && (navigationAction.targetFrame?.isMainFrame ?? true)
        let name = owner[ObjectIdentifier(webView)]
        if scheme == "http" || scheme == "https" {
            // A share link is for wisp to open, not a page to load.
            if navigationAction.targetFrame?.isMainFrame ?? true, url.host() == "browser.yashnas.xyz",
               takeShareLink?(url.absoluteString, name) == true { return .cancel }
            // A tapped link to another site can open that site's app, which would use the normal connection.
            // A load that wisp makes itself never opens an app.
            if tapped, let name, proxies.isProxied(name), url.host() != webView.url?.host() {
                webView.load(navigationAction.request)
                return .cancel
            }
            adsBeforePage(webView, navigationAction)
            return .allow
        }
        if ["about", "data", "blob", "javascript", "file"].contains(scheme) { return .allow }
        // tel:, mailto:, app links: only for a tap in the page itself, never an ad frame's redirect.
        if tapped { leave(url, from: name) }
        return .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        adsBeforePage(webView, navigationResponse)
        return navigationResponse.canShowMIMEType ? .allow : .download
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        track(download, from: webView)
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        track(download, from: webView)
    }

    private func track(_ download: WKDownload, from webView: WKWebView) {
        download.delegate = self
        downloads[ObjectIdentifier(download)] = Running(download: download, profile: owner[ObjectIdentifier(webView)])
    }

    /// A new load: an earlier "did not load" is no longer news.
    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        guard let name = owner[ObjectIdentifier(webView)], message?.hasPrefix("\(name): the page did not load") == true else { return }
        message = nil
        publish()
    }

    /// A proxied profile's page failed to load: say so. There is no other way out for it to try.
    func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
        webView.scrollView.refreshControl?.endRefreshing()
        ads.shows(webView, address(webView)) // the page that was there stays
        guard let name = owner[ObjectIdentifier(webView)] else { return }
        let e = error as NSError
        if e.code == NSURLErrorCancelled || e.domain == "WebKitErrorDomain" { return } // stopped, or became a download
        let known = helperFailure(name, e)
        if untrusted(e) {
            message = "\(name): the page did not load: its security certificate is not trusted."
        } else if proxies.isProxied(name) {
            message = "\(name): the page did not load through its proxy. wisp does not use the normal connection instead. \(known?.why ?? "Check the proxy, or the address (error \(e.code)).")"
        } else if let known, known.dns {
            message = "\(name): the page did not load. \(known.why)"
        } else { return }
        publish()
    }

    /// iOS killed or crashed this page's process: put the profile to sleep, never take the app down.
    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        guard let name = owner[ObjectIdentifier(webView)] else { return }
        drop(name)
        died += 1
        message = "iOS stopped \(died) page\(died == 1 ? "" : "s") to free memory. Tap a profile to reload it."
        let seen = died
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(3))
            if self?.died == seen { self?.died = 0 }
        }
        publish()
    }
}

extension Hub: WKUIDelegate {
    /// A profile is one page: links and scripts that ask for a new window load here instead.
    func webView(_ webView: WKWebView, createWebViewWith configuration: WKWebViewConfiguration,
                 for navigationAction: WKNavigationAction, windowFeatures: WKWindowFeatures) -> WKWebView? {
        if navigationAction.targetFrame == nil { webView.load(navigationAction.request) }
        return nil
    }

    /// Camera and microphone: iOS asks the user, and only for the profile on screen.
    func webView(_ webView: WKWebView, decideMediaCapturePermissionsFor origin: WKSecurityOrigin,
                 initiatedBy frame: WKFrameInfo, type: WKMediaCaptureType) async -> WKPermissionDecision {
        owner[ObjectIdentifier(webView)] == active ? .prompt : .deny
    }

    // JavaScript alert / confirm / prompt. In the WKUIDelegate conformance itself: Swift only exposes
    // optional protocol methods to WebKit (@objc) from the extension that declares the conformance.
    func webView(_ webView: WKWebView, runJavaScriptAlertPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo) async {
        guard isActive(webView) else { return }
        _ = await ask(frame, message, cancel: false, field: nil)
    }

    func webView(_ webView: WKWebView, runJavaScriptConfirmPanelWithMessage message: String,
                 initiatedByFrame frame: WKFrameInfo) async -> Bool {
        guard isActive(webView) else { return false }
        return await ask(frame, message, cancel: true, field: nil).0
    }

    func webView(_ webView: WKWebView, runJavaScriptTextInputPanelWithPrompt prompt: String,
                 defaultText: String?, initiatedByFrame frame: WKFrameInfo) async -> String? {
        guard isActive(webView) else { return nil }
        let r = await ask(frame, prompt, cancel: true, field: defaultText ?? "")
        return r.0 ? r.1 : nil
    }
}

extension Hub {
    func topController() -> UIViewController? {
        let scenes = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
        var top = scenes.lazy.compactMap { $0.keyWindow }.first?.rootViewController
        while let next = top?.presentedViewController { top = next }
        return top
    }

    func isActive(_ webView: WKWebView) -> Bool {
        guard let name = owner[ObjectIdentifier(webView)] else { return false }
        return name == active
    }

    /// One dialog, answered once: (ok, text typed). Anything that cannot be shown counts as cancel.
    private func ask(_ frame: WKFrameInfo, _ message: String, cancel: Bool, field: String?) async -> (Bool, String?) {
        guard let top = topController() else { return (false, nil) }
        return await withCheckedContinuation { (k: CheckedContinuation<(Bool, String?), Never>) in
            let alert = UIAlertController(title: frame.request.url?.host ?? "This page", message: message, preferredStyle: .alert)
            if let field { alert.addTextField { $0.text = field } }
            if cancel { alert.addAction(UIAlertAction(title: "Cancel", style: .cancel) { _ in k.resume(returning: (false, nil)) }) }
            alert.addAction(UIAlertAction(title: "OK", style: .default) { [weak alert] _ in
                k.resume(returning: (true, alert?.textFields?.first?.text ?? ""))
            })
            top.present(alert, animated: true)
        }
    }
}

extension Hub: WKDownloadDelegate {
    /// Downloads go to wisp's Documents folder, visible in Files › On My iPhone › wisp.
    func download(_ download: WKDownload, decideDestinationUsing response: URLResponse, suggestedFilename: String) async -> URL? {
        let dir = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let clean = (suggestedFilename as NSString).lastPathComponent
        let base = (clean as NSString).deletingPathExtension, ext = (clean as NSString).pathExtension
        var url = dir.appendingPathComponent(clean.isEmpty ? "download" : clean)
        var i = 1
        while FileManager.default.fileExists(atPath: url.path) {
            url = dir.appendingPathComponent("\(base) (\(i))" + (ext.isEmpty ? "" : ".\(ext)"))
            i += 1
        }
        guard downloads[ObjectIdentifier(download)] != nil else { return nil } // stopped in the meantime
        downloads[ObjectIdentifier(download)]?.file = url.lastPathComponent
        return url
    }

    func downloadDidFinish(_ download: WKDownload) {
        guard let name = downloads.removeValue(forKey: ObjectIdentifier(download))?.file else { return }
        message = "Downloaded \(name) to Files › On My iPhone › wisp."
        publish()
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        guard let name = downloads.removeValue(forKey: ObjectIdentifier(download))?.file else { return }
        message = "Could not download \(name)."
        publish()
    }
}
