import Foundation
import WebKit

/// What an account does to the profiles on this phone: reading one, putting one in place, taking one away. When, and
/// whether, is AccountKeeper's.
extension Hub {
    /// Whether a page may open at all.
    var mayOpen: Bool { !asksAccount || account?.phase == .open }

    /// Once, before any profile opens: what a stopped wisp left of profiles that came or went.
    func clearHalves() {
        let fm = FileManager.default
        let incoming = Profiles(root: profiles.root.appendingPathComponent(Profiles.incoming, isDirectory: true))
        incoming.names().forEach(ProxyStore(profiles: incoming).forget) // a proxy's password is not in the folder
        for item in (try? fm.contentsOfDirectory(atPath: profiles.root.path)) ?? [] where item == Profiles.incoming || item.hasPrefix(".gone-") {
            try? fm.removeItem(at: profiles.root.appendingPathComponent(item))
        }
    }

    /// Every page closes at once.
    func closeAll() { for name in Array(live.keys) { sleep(name, snapshot: false) } }

    // MARK: reading one

    /// A profile as it is now. `known` is what its record has. No page of any site is loaded, and the page on screen is left alone.
    func now(_ name: String, known: SharedProfile?, origins limit: Int = 400) async throws -> ProfileNow {
        guard profiles.exists(name) else { throw AccountTrouble("No profile named \(name).") }
        var p = SharedProfile(name: name)
        p.locked = proxies.isProxied(name)
        p.proxy = (try? proxies.load(name)) ?? ProxySpec()
        p.pinned = profiles.flag(name, Profiles.pinned)
        p.lite = profiles.flag(name, Profiles.lite)
        p.seed = try profiles.fingerprintSeed(name)
        p.history = historyNow(name)
        p.lastURL = addressNow(name) ?? profiles.lastUrl(name)
        let ads = profiles.adsOn(name)
        if profiles.flag(name, Profiles.waiting) { // never opened here: its logins are in the record alone
            p.cookies = known?.cookies ?? []
            p.storage = known?.storage ?? [:]
            return ProfileNow(profile: p, ads: ads)
        }
        let store = try await cookieStore(for: name)
        let time = Int64(Date().timeIntervalSince1970)
        p.cookies = (await store.httpCookieStore.allCookies().map(webCookie)
            .filter { validCookie($0) && ($0.expires == 0 || $0.expires > time) }) // all: a cut off list must not be called saved
        var asked: Set<String> = []
        let unplaced = profiles.unplaced(name)
        let origins = await originsToAsk(p, known, store, limit), locked = p.locked
        for (origin, items) in try await severalAtOnce(origins, { try await self.storage(of: $0, store: store, proxied: locked) }) {
            guard let items, !(items.isEmpty && unplaced.contains(origin)) else { continue }
            asked.insert(origin)
            if !items.isEmpty { p.storage[origin] = items }
        }
        return ProfileNow(profile: p, ads: ads, asked: asked)
    }

    /// An empty page takes a quarter of a second, and the background only gives 30 of them for all profiles.
    private func severalAtOnce<T>(_ origins: [String], _ work: @escaping @MainActor (String) async throws -> T) async throws -> [(String, T)] {
        try await withThrowingTaskGroup(of: (String, T).self) { group in
            var rest = origins[...], all: [(String, T)] = []
            func next() { if let o = rest.popFirst() { group.addTask { @MainActor in (o, try await work(o)) } } }
            for _ in 0..<8 { next() }
            while let one = try await group.next() {
                all.append(one)
                next()
            }
            return all
        }
    }

    /// Storage can only be asked for origin by origin: the pages visited, what the record has, and the sites that WebKit says
    /// hold any, by every host of theirs that a cookie names.
    private func originsToAsk(_ p: SharedProfile, _ known: SharedProfile?, _ store: WKWebsiteDataStore, _ limit: Int) async -> [String] {
        var all = ((p.lastURL.map { [$0] } ?? []) + p.history.map(\.url)).compactMap(originOf)
        all += (known?.storage.keys).map { $0.sorted() } ?? []
        let holding = await store.dataRecords(ofTypes: [WKWebsiteDataTypeLocalStorage]).map(\.displayName)
        let named = Set(p.cookies.map(\.domain)).sorted().filter { host in holding.contains { host == $0 || host.hasSuffix("." + $0) } }
        for site in holding + named {
            let numeric = site.last?.isNumber == true // an IP address: there is no www. of one
            all += (numeric ? ["https://\(site)"] : ["https://\(site)", "https://www.\(site)"]).filter(validOrigin)
        }
        var seen: Set<String> = []
        return Array(all.filter { seen.insert($0).inserted }.prefix(limit))
    }

    /// What `origin` keeps in localStorage, nil when it could not be asked.
    private func storage(of origin: String, store: WKWebsiteDataStore, proxied: Bool) async throws -> [String: String]? {
        guard let pairs = try? await inEmptyPage(of: origin, store: store, proxied: proxied, "return Object.entries(localStorage)") as? [[String]] else {
            try Task.checkCancellation()
            return nil
        }
        return Dictionary(pairs.compactMap { $0.count == 2 ? ($0[0], $0[1]) : nil }, uniquingKeysWith: { a, _ in a })
    }

    // MARK: putting one in place

    /// A profile from the account, new here or in place of the one that is here. It is made out of sight, lock first, and then
    /// there in one step. Its cookies and storage stay sealed in its folder until it is first opened. Returns its name here.
    @discardableResult
    func takeIn(_ got: ProfileRecord, _ file: RecordFile, lock: Bool = false, keeping: ProxySpec? = nil, step: (String) throws -> Void = { _ in }) throws -> String {
        let p = got.profile
        let made = Profiles(root: profiles.root.appendingPathComponent(Profiles.incoming, isDirectory: true))
        made.delete(p.name)
        try made.create(p.name)
        if p.locked || lock {
            made.setFlag(p.name, ProxyStore.lock, true)
            guard made.flag(p.name, ProxyStore.lock) else { throw ProxyProblem("Could not save the proxy.") }
        }
        let proxy = p.proxy.kind != .none ? p.proxy : keeping ?? p.proxy
        if proxy.kind != .none { try ProxyStore(profiles: made).save(p.name, proxy) }
        _ = try made.storeID(p.name) // a store of its own: what an older one here held does not mix with it
        if let seed = p.seed { try made.setFingerprintSeed(p.name, seed) }
        if let url = p.lastURL { made.setLastUrl(p.name, url) }
        made.setFlag(p.name, Profiles.pinned, p.pinned)
        made.setFlag(p.name, Profiles.lite, p.lite)
        made.saveHistory(p.name, p.history)
        try made.setAdsOn(p.name, got.ads)
        try made.setAccountID(p.name, file.id)
        try made.saveRecord(p.name, file)
        made.setFlag(p.name, Profiles.waiting, true)
        guard made.flag(p.name, Profiles.waiting) else { throw CocoaError(.fileWriteUnknown) }
        try step("made out of sight")

        let mine = profiles.named(file.id)
        var name = p.name
        if profiles.exists(name), name != mine {
            let free = freeName(name, taken: profiles.exists)
            // The one that the account has keeps its name, and one that only this phone knows gives way.
            if profiles.version(name) == 0 {
                guard rename(name, free) else { throw AccountTrouble("Could not rename \(name).") }
                try step("renamed the one that was here")
            } else { name = free }
        }
        let (awake, shown) = (mine.map { live[$0] != nil } ?? false, mine != nil && state.active == mine)
        // The text size is this phone's: the record is not written with it, so it must not undo it.
        try made.setTextSize(p.name, mine.map(profiles.textSize) ?? got.textSize)
        var off: [String] = []
        if let mine {
            off = keepLocal(of: mine, into: made.root.appendingPathComponent(p.name))
            made.setDataTotal(p.name, dataTotal(mine))
            remove(mine)
            try step("removed the older one")
        }
        try FileManager.default.moveItem(at: made.root.appendingPathComponent(p.name), to: profiles.root.appendingPathComponent(name))
        noticeNew(name)
        off.forEach { scripting.setOff($0, name, true) }
        if name == p.name { account?.untouch(name) } // it is as the account has it
        if shown { open(name) } else if awake { openBehind(name) }
        return name
    }

    // MARK: its logins, at first opening

    /// Put what the account sent into a new page's store, then `load`. Nothing of the profile loads before that, and nothing
    /// at all when it cannot be done.
    func fill(_ name: String, _ l: Live, then load: @escaping () -> Void) {
        guard profiles.flag(name, Profiles.waiting) else { return load() }
        l.filling = true
        Task {
            var problem: Error?
            do { try await settle(name) } catch { problem = error }
            l.filling = false
            guard live[name] === l else { return }
            guard let problem else { return load() }
            sleep(name, snapshot: false)
            say("Could not open \(name): \(problem.localizedDescription)")
        }
    }

    /// The same without a page, for whoever needs what is in the profile's store. Twice at the same time is once.
    func settle(_ name: String) async throws {
        guard profiles.flag(name, Profiles.waiting) else { return }
        let id = try profiles.storeID(name)
        if let running = settling[id] { return try await running.value }
        let work = Task {
            guard let file = profiles.record(name), let got = await account?.open(file) else {
                throw AccountTrouble("its logins are locked with the key of an account that is not logged in here.")
            }
            // The profile's own way out is on the store before anything touches it, or one that leads nowhere.
            let store = try await cookieStore(for: name)
            let locked = proxies.isProxied(name)
            let cookies = got.profile.cookies.compactMap(httpCookie)
            for cookie in cookies { await store.httpCookieStore.setCookie(cookie) }
            await sessionCookies.keep(store) // before it stops counting as waiting
            if cookies.contains(where: { !SessionCookies.endsWithTheSession($0) }) {
                // WebKit acknowledges the cookie before its persistent store writes it.
                try await Task.sleep(for: .seconds(1))
            }
            let sites = got.profile.storage.filter { !$0.value.isEmpty }
            let put = "for (const [k, v] of Object.entries(items)) { try { localStorage.setItem(k, v) } catch (e) {} } return 1"
            let done = try await severalAtOnce(sites.keys.sorted()) { origin in
                (try? await self.inEmptyPage(of: origin, store: store, proxied: locked, put, ["items": sites[origin]!])) != nil
            }
            let unplaced = Set(done.filter { !$0.1 }.map(\.0))
            // It may have another name by now.
            guard let now = profiles.names().first(where: { profiles.existingStoreID($0) == id }) else { return }
            try profiles.setUnplaced(now, unplaced)
            profiles.setFlag(now, Profiles.waiting, false)
        }
        settling[id] = work
        defer { settling[id] = nil }
        try await work.value
    }
}
