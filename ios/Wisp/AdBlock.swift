import CryptoKit
import WebKit

/// The big ad list: a file with one host a line.
@MainActor
struct AdList {
    var file: URL
    /// WebKit compiles a list inside wisp, and its memory grows with the list: 92,000 hosts at once took 230 MB,
    /// four parts one after another 75 MB, in the same time. (Its limit is 150,000 rules a list.)
    var hostsPerPart = 25_000
    var store = WKContentRuleListStore.default()
}

/// Which pages the ad lists are on. WebKit cannot switch a list off for one site by itself, so a page has all of them
/// or none, by the site it shows. Lite mode's list is not one of them. Main actor only.
@MainActor
final class AdBlock {
    private struct Shown {
        let control: WKUserContentController
        var adsOn: Set<String>
        var site: String?
        var lists: Set<String> = []
        /// The addresses that were stopped, as hashes: WebKit can tell twice of one script, when it looked ahead in the page.
        var stopped: Set<Int> = []
    }
    private var pages: [ObjectIdentifier: Shown] = [:]
    /// The compiled lists by identifier: the short one, and the parts of the big one as they get ready.
    private var lists: [String: WKContentRuleList] = [:]
    private var telling = false

    /// WebKit tells what its lists did only through a private call. Without it wisp shows no number.
    static let counts = NSClassFromString("_WKContentRuleListAction")?.instancesRespond(to: Selector(("blockedLoad"))) == true

    // MARK: pages

    /// A new page, before its first load. `adsOn`: the sites its profile shows with their ads.
    func watch(_ view: WKWebView, adsOn: Set<String>, url: String?) {
        pages[ObjectIdentifier(view)] = Shown(control: view.configuration.userContentController, adsOn: adsOn)
        shows(view, url)
    }

    func forget(_ view: WKWebView) { pages.removeValue(forKey: ObjectIdentifier(view)) }

    /// The page shows, or is about to show, `url`: its lists are the ones for that site from here on.
    func shows(_ view: WKWebView, _ url: String?) {
        let id = ObjectIdentifier(view)
        pages[id]?.site = url.flatMap(adSite)
        sync(id)
    }

    /// The page starts anew, so its count does too.
    func startsAgain(_ view: WKWebView) { pages[ObjectIdentifier(view)]?.stopped = [] }

    func setAdsOn(_ view: WKWebView, _ sites: Set<String>) {
        let id = ObjectIdentifier(view)
        pages[id]?.adsOn = sites
        sync(id)
    }

    func blocks(_ view: WKWebView) -> Bool { pages[ObjectIdentifier(view)].map(blocks) ?? true }

    private func blocks(_ page: Shown) -> Bool { page.site.map { !page.adsOn.contains($0) } ?? true }

    private func sync(_ id: ObjectIdentifier) {
        guard var page = pages[id] else { return }
        let want = blocks(page) ? lists : [:]
        for name in page.lists where want[name] == nil {
            if let list = lists[name] { page.control.remove(list) }
            page.lists.remove(name)
        }
        for (name, list) in want where page.lists.insert(name).inserted { page.control.add(list) }
        pages[id] = page
    }

    // MARK: the count

    func stopped(_ view: WKWebView) -> Int? { Self.counts ? pages[ObjectIdentifier(view)]?.stopped.count : nil }

    /// A list stopped a request of this page for `url`. False when that is not news, or not one of the ad lists.
    func count(_ view: WKWebView, _ list: String, _ url: URL) -> Bool {
        let id = ObjectIdentifier(view)
        guard pages[id]?.lists.contains(list) == true else { return false }
        return pages[id]?.stopped.insert(url.hashValue).inserted == true
    }

    /// Runs `tell` in a second, once for all the calls until then: a page can stop hundreds of requests at once.
    func soon(_ tell: @escaping @MainActor () -> Void) {
        if telling { return }
        telling = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
            MainActor.assumeIsolated {
                self?.telling = false
                tell()
            }
        }
    }

    // MARK: lists

    /// A list is ready: every page that blocks ads has it from now on, without loading again.
    func add(_ list: WKContentRuleList) {
        lists[list.identifier] = list
        pages.keys.forEach(sync)
    }

    /// The big list, from the store or compiled part after part. Parts that are done stay in the store, so a start that
    /// was cut short goes on where it stopped. The work is off the main thread, WebKit's own too.
    func load(_ big: AdList, besides shortText: String) async {
        guard let store = big.store else { return }
        let file = big.file, size = big.hostsPerPart
        let read = await Task.detached(priority: .utility) { () -> (key: String, hosts: [String])? in
            guard let data = try? Data(contentsOf: file) else { return nil }
            var hash = SHA256()
            hash.update(data: data)
            hash.update(data: Data("\(shortText) rules 1, \(size) a part".utf8)) // a new number when adRulesJSON changes
            return (hash.finalize().prefix(8).map { String(format: "%02x", $0) }.joined(), adHosts(String(decoding: data, as: UTF8.self)))
        }.value
        guard let read else { return print("wisp: the big ad list is missing") }
        let parts = stride(from: 0, to: read.hosts.count, by: size).map { from in
            (id: "\(adListPrefix)\(read.key)-\(from / size)", hosts: read.hosts[from..<min(from + size, read.hosts.count)])
        }
        var missing: [(id: String, hosts: ArraySlice<String>)] = []
        for part in parts {
            if let list = await store.find(part.id) { add(list) } else { missing.append(part) }
        }
        let short = Set(adHosts(shortText))
        for part in missing {
            let json = await Task.detached(priority: .utility) { adRulesJSON(part.hosts, besides: short) }.value
            if let list = await store.compile(part.id, json) { add(list) } else { print("wisp: a part of the big ad list is off") }
        }
        // What an earlier version of either list left behind.
        let current = Set(parts.map(\.id)), shorts = lists.keys.filter { $0.hasPrefix("wisp-hosts-") }
        for id in await store.identifiers() {
            let old = id.hasPrefix(adListPrefix) ? !current.contains(id) : id.hasPrefix("wisp-hosts-") && !shorts.isEmpty && !shorts.contains(id)
            if old { await store.remove(id) }
        }
    }
}

private let adListPrefix = "wisp-ads-"

/// The site whose switch holds for a page at `url`; nil when it is not a web page.
func adSite(_ url: String) -> String? {
    guard url.hasPrefix("http"), let host = hostOf(url), !host.isEmpty else { return nil }
    return siteOf(host)
}

// The completion-handler forms: they are the same in every SDK, the async ones are not.
private extension WKContentRuleListStore {
    func find(_ id: String) async -> WKContentRuleList? {
        await withCheckedContinuation { k in lookUpContentRuleList(forIdentifier: id) { list, _ in k.resume(returning: list) } }
    }

    func compile(_ id: String, _ json: String) async -> WKContentRuleList? {
        await withCheckedContinuation { k in
            compileContentRuleList(forIdentifier: id, encodedContentRuleList: json) { list, _ in k.resume(returning: list) }
        }
    }

    func remove(_ id: String) async {
        await withCheckedContinuation { k in removeContentRuleList(forIdentifier: id) { _ in k.resume() } }
    }

    func identifiers() async -> [String] {
        await withCheckedContinuation { k in getAvailableContentRuleListIdentifiers { k.resume(returning: $0 ?? []) } }
    }
}
