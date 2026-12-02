import SwiftUI
import UIKit
import WebKit

struct HubState {
    var all: [String] = []
    var live: Set<String> = []
    var active: String?
    var previous: String?
    var sites: [String: String] = [:]
    var loading: Set<String> = []
    var pinned: Set<String> = []
    var lite: Set<String> = []
    var message: String?
    var snapshots = 0
}

/// Every awake profile's page. Each is a WKWebView with a WKWebsiteDataStore of its own (iOS 17), so
/// cookies, storage and cache never mix. Main actor only.
@MainActor
final class Hub: NSObject, ObservableObject {
    private final class Live {
        let view: WKWebView
        var used: Int
        var watch: [NSKeyValueObservation] = []
        init(view: WKWebView, used: Int) { self.view = view; self.used = used }
    }

    let profiles: Profiles
    @Published private(set) var state = HubState()

    private var live: [String: Live] = [:]
    private var owner: [ObjectIdentifier: String] = [:]   // web view -> profile, for delegate calls
    private var downloads: [ObjectIdentifier: String] = [:] // download -> file name
    private var active: String?
    private var previous: String?
    private var tick = 0
    private var message: String?
    private var snapshots = 0
    private var died = 0
    private var restored = false
    private var pinned: Set<String>
    private var lite: Set<String>
    private var hostsList: WKContentRuleList?
    private var liteList: WKContentRuleList?

    init(profiles: Profiles, hostsText: String) {
        self.profiles = profiles
        let all = profiles.names()
        pinned = Set(all.filter { profiles.flag($0, Profiles.pinned) })
        lite = Set(all.filter { profiles.flag($0, Profiles.lite) })
        super.init()
        compileRules(hostsText)
        NotificationCenter.default.addObserver(
            forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: .main
        ) { [weak self] _ in
            MainActor.assumeIsolated { self?.memoryWarning() }
        }
        publish()
    }

    // MARK: rules

    private func compileRules(_ hostsText: String) {
        guard let store = WKContentRuleListStore.default() else { return }
        store.compileContentRuleList(forIdentifier: "wisp-hosts", encodedContentRuleList: rulesJSON(hostsText: hostsText)) { [weak self] list, error in
            MainActor.assumeIsolated {
                guard let self, let list else {
                    if let error { print("wisp: ad blocking is off: \(error)") }
                    return
                }
                self.hostsList = list
                for l in self.live.values { l.view.configuration.userContentController.add(list) }
            }
        }
        store.compileContentRuleList(forIdentifier: "wisp-lite", encodedContentRuleList: liteRulesJSON()) { [weak self] list, error in
            MainActor.assumeIsolated {
                guard let self, let list else {
                    if let error { print("wisp: lite mode is off: \(error)") }
                    return
                }
                self.liteList = list
                for (n, l) in self.live where self.lite.contains(n) { l.view.configuration.userContentController.add(list) }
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
            return publish()
        }
        show(name)
        evict()
        publish()
    }

    private func wake(_ name: String) throws {
        if live[name] != nil { return }
        try profiles.create(name)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = WKWebsiteDataStore(forIdentifier: try profiles.storeID(name))
        config.allowsInlineMediaPlayback = true
        config.mediaTypesRequiringUserActionForPlayback = .all
        if let hostsList { config.userContentController.add(hostsList) }
        if lite.contains(name), let liteList { config.userContentController.add(liteList) }
        let view = WKWebView(frame: .zero, configuration: config)
        view.navigationDelegate = self
        view.uiDelegate = self
        view.allowsBackForwardNavigationGestures = true
        view.isFindInteractionEnabled = true
        let l = Live(view: view, used: 0)
        l.watch = [
            view.observe(\.url) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
            view.observe(\.isLoading) { [weak self] v, _ in MainActor.assumeIsolated { self?.changed(v) } },
        ]
        live[name] = l
        owner[ObjectIdentifier(view)] = name
        let url = URL(string: profiles.lastUrl(name) ?? home) ?? URL(string: home)!
        view.load(URLRequest(url: url))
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
    func sleep(_ name: String) {
        guard let l = live[name] else { return }
        if let u = l.view.url?.absoluteString { profiles.setLastUrl(name, u) }
        snapshot(name)
        drop(name)
        publish()
    }

    private func drop(_ name: String) {
        guard let l = live.removeValue(forKey: name) else { return }
        l.watch.forEach { $0.invalidate() }
        l.view.stopLoading()
        l.view.removeFromSuperview()
        owner.removeValue(forKey: ObjectIdentifier(l.view))
        if active == name { active = nil }
        saveAwake()
    }

    func sleepAll() {
        for n in live.keys where n != active && !pinned.contains(n) { sleep(n) }
    }

    func delete(_ name: String) {
        guard profiles.exists(name) else { return }
        let id = profiles.existingStoreID(name)
        drop(name)
        if previous == name { previous = nil }
        pinned.remove(name)
        lite.remove(name)
        profiles.delete(name)
        if let id { removeStore(id, tries: 3) }
        publish()
    }

    /// WebKit refuses while a just-closed page still holds the store: try again a little later.
    private func removeStore(_ id: UUID, tries: Int) {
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
        if wasAwake { sleep(old) } // its delegates know it by the old name
        guard profiles.rename(old, new) else {
            if wasActive { open(old) } else if wasAwake { try? wake(old) }
            message = "Could not rename \(old)."
            publish(); return false
        }
        for set in [\Hub.pinned, \Hub.lite] where self[keyPath: set].remove(old) != nil { self[keyPath: set].insert(new) }
        if previous == old { previous = new }
        if wasActive { open(new) } else if wasAwake { try? wake(new); publish() } else { publish() }
        return true
    }

    func setPinned(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.pinned, on)
        if on { pinned.insert(name) } else { pinned.remove(name); evict() }
        publish()
    }

    func setLite(_ name: String, _ on: Bool) {
        profiles.setFlag(name, Profiles.lite, on)
        if on { lite.insert(name) } else { lite.remove(name) }
        if let view = live[name]?.view, let liteList {
            if on { view.configuration.userContentController.add(liteList) } else { view.configuration.userContentController.remove(liteList) }
            view.reload()
        }
        publish()
    }

    // MARK: the page on screen

    private func current() -> WKWebView? { active.flatMap { live[$0]?.view } }

    func go(_ input: String) {
        guard let s = addressOf(input), let url = URL(string: s) else { return }
        current()?.load(URLRequest(url: url))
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

    func snapshotActive() { if let a = active { snapshot(a) } }

    private func snapshot(_ name: String) {
        guard let view = live[name]?.view, view.window != nil, view.bounds.width > 0 else { return }
        let config = WKSnapshotConfiguration()
        config.snapshotWidth = 320
        let file = profiles.snapshotURL(name)
        view.takeSnapshot(with: config) { [weak self] image, _ in
            MainActor.assumeIsolated {
                guard let self, let data = image?.jpegData(compressionQuality: 0.7) else { return }
                try? data.write(to: file, options: .atomic)
                self.snapshots += 1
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
        guard !restored else { return }
        restored = true
        let order = Pool.wakeOrder(profiles.lastAwake(), pinned: pinned.sorted())
        step(order[...])
    }

    private func step(_ rest: ArraySlice<String>) {
        guard let next = rest.first, Pool.canWake(limits(), awakeNow: live.count) else { return publish() }
        if profiles.exists(next) {
            try? wake(next)
            tick += 1
            live[next]?.used = tick
            publish()
        }
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.4) { [weak self] in
            MainActor.assumeIsolated { self?.step(rest.dropFirst()) }
        }
    }

    private func saveAwake() {
        profiles.saveAwake(live.sorted { $0.value.used > $1.value.used }.map(\.key))
    }

    private func changed(_ view: WKWebView) {
        if let name = owner[ObjectIdentifier(view)], let u = view.url?.absoluteString { profiles.setLastUrl(name, u) }
        publish()
    }

    func dismissMessage() { message = nil; publish() }

    func publish() {
        state = HubState(
            all: profiles.names(),
            live: Set(live.keys),
            active: active,
            previous: previous,
            sites: live.compactMapValues { $0.view.url?.absoluteString },
            loading: Set(live.filter { $0.value.view.isLoading }.keys),
            pinned: pinned,
            lite: lite,
            message: message,
            snapshots: snapshots
        )
    }
}

// MARK: - WebKit delegates

extension Hub: WKNavigationDelegate {
    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        if navigationAction.shouldPerformDownload { return .download }
        guard let url = navigationAction.request.url, let scheme = url.scheme?.lowercased() else { return .allow }
        if ["http", "https", "about", "data", "blob", "javascript", "file"].contains(scheme) { return .allow }
        // tel:, mailto:, app links: only for a tap in the page itself, never an ad frame's redirect.
        if navigationAction.navigationType == .linkActivated, navigationAction.targetFrame?.isMainFrame ?? true {
            _ = await UIApplication.shared.open(url)
        }
        return .cancel
    }

    func webView(_ webView: WKWebView, decidePolicyFor navigationResponse: WKNavigationResponse) async -> WKNavigationResponsePolicy {
        navigationResponse.canShowMIMEType ? .allow : .download
    }

    func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
        download.delegate = self
    }

    func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
        download.delegate = self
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
        downloads[ObjectIdentifier(download)] = url.lastPathComponent
        return url
    }

    func downloadDidFinish(_ download: WKDownload) {
        let name = downloads.removeValue(forKey: ObjectIdentifier(download)) ?? "the file"
        message = "Downloaded \(name) to Files › On My iPhone › wisp."
        publish()
    }

    func download(_ download: WKDownload, didFailWithError error: Error, resumeData: Data?) {
        let name = downloads.removeValue(forKey: ObjectIdentifier(download)) ?? "a file"
        message = "Could not download \(name)."
        publish()
    }
}
