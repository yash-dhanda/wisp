import Foundation
import Network
import UIKit

/// How a profile's pages leave: its proxy, and the helper's port when they go through the helper first.
struct Way: Equatable {
    var proxy: ProxySpec
    var helper: Int?
}

/// What the helper asks about the profiles, from its own threads.
final class Callers: @unchecked Sendable {
    struct Failure { let host: String, why: String, dns: Bool }
    private let profiles: Profiles, proxies: ProxyStore
    private let lock = NSLock()
    private var names: [UUID: String] = [:]
    private var failures: [String: Failure] = [:]
    private var lookedUpBy: NameLookup?
    private var on = false

    init(_ profiles: Profiles, _ proxies: ProxyStore) { self.profiles = profiles; self.proxies = proxies }

    var lookup: NameLookup? {
        get { lock.withLock { lookedUpBy } }
        set { lock.withLock { lookedUpBy = newValue } }
    }

    /// Profiles that go through the helper only for their lookups are not counted while counting is off.
    var counting: Bool {
        get { lock.withLock { on } }
        set { lock.withLock { on = newValue } }
    }

    func name(_ id: UUID) -> String? { lock.withLock { names[id] } }
    func know(_ id: UUID, _ name: String) { lock.withLock { names[id] = name } }
    func forget(_ id: UUID) { lock.withLock { _ = names.removeValue(forKey: id) } }

    /// Read from the disk for every connection. Whoever is not a profile, or has a proxy that cannot be read, gets nothing.
    func route(_ id: UUID) -> Route {
        guard let name = name(id), profiles.exists(name), profiles.existingStoreID(name) == id, let proxy = try? proxies.load(name) else { return .refuse }
        return proxy.kind == .none ? .straight(lookup) : .via(proxy)
    }

    func failed(_ id: UUID, _ host: String, _ why: String, dns: Bool) {
        guard let name = name(id) else { return }
        lock.withLock { failures[name] = Failure(host: host, why: why, dns: dns) }
    }

    /// Why the helper could not reach `host` for a profile, if that is what happened last. Told once.
    func takeFailure(_ name: String, _ host: String?) -> Failure? {
        lock.withLock {
            guard let host, let f = failures[name], f.host.lowercased() == host.lowercased() else { return nil }
            failures.removeValue(forKey: name)
            return f
        }
    }
}

/// What the hub keeps for the helper and the counter.
@MainActor
final class DataUse {
    static let countAll = "count_all", total = "data_total"
    let traffic = Traffic()
    let callers: Callers
    /// Made when the first profile needs it.
    var helper: Helper?
    /// The setting "Count data".
    var counting: Bool { didSet { callers.counting = counting } }
    /// Bytes of earlier runs: per profile, read when first needed, and of every profile there ever was.
    var before: [String: Int] = [:]
    var beforeAll: Int
    var saved: Int
    var ticking: Task<Void, Never>?

    init(_ profiles: Profiles, _ proxies: ProxyStore) {
        callers = Callers(profiles, proxies)
        counting = profiles.setting(Self.countAll) == 1
        beforeAll = max(0, profiles.setting(Self.total) ?? 0)
        saved = beforeAll
        callers.counting = counting
    }

    deinit { ticking?.cancel() }
}

extension Profiles {
    private func dataFile(_ name: String) -> URL { root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("data") }

    /// The bytes a profile has used in all runs. The same file as Android's; it goes with the profile.
    func dataTotal(_ name: String) -> Int {
        guard exists(name), let s = try? String(contentsOf: dataFile(name), encoding: .utf8) else { return 0 }
        return max(0, Int(s.trimmingCharacters(in: .whitespacesAndNewlines)) ?? 0)
    }

    func setDataTotal(_ name: String, _ bytes: Int) {
        if exists(name) { try? String(bytes).write(to: dataFile(name), atomically: true, encoding: .utf8) }
    }
}

/// Pages that go through wisp's helper on this phone: to be counted, or because wisp looks names up itself.
extension Hub {
    /// Once, when the hub is made.
    func startData() {
        for (name, work) in [(UIApplication.willEnterForegroundNotification, { (hub: Hub) in hub.checkHelper() }),
                             (UIApplication.didEnterBackgroundNotification, { (hub: Hub) in hub.saveData() })] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { if let self { work(self) } }
            }
        }
        if data.counting { startTicking() }
    }

    // MARK: the way out

    /// How `name` gets out now. Throws when its proxy cannot be read or the helper it needs cannot run: then it loads nothing.
    func way(of name: String) throws -> Way {
        let proxy = try proxies.load(name)
        guard data.counting || (proxy.kind == .none && lookup != nil) else { return Way(proxy: proxy, helper: nil) }
        data.callers.lookup = lookup // here, not only when it changes: the first one is set before anyone listens
        return Way(proxy: proxy, helper: try startHelper().port)
    }

    /// `way` as a data store wants it. A failing helper or proxy is a failure: nothing here falls back to a direct connection.
    func configurations(_ way: Way, _ name: String, _ id: UUID) -> [ProxyConfiguration] {
        guard way.helper != nil else { return proxyConfiguration(way.proxy).map { [$0] } ?? [] }
        data.callers.know(id, name)
        return [helperConfiguration(id)]
    }

    /// The same for a store that is in use. With no way out it gets a proxy that is not there.
    func configurationsNow(_ name: String, _ id: UUID) -> [ProxyConfiguration] {
        if let way = try? way(of: name) { return configurations(way, name, id) }
        return [proxyConfiguration(ProxySpec(kind: .http, host: "127.0.0.1", port: 9))!]
    }

    private func helperConfiguration(_ id: UUID) -> ProxyConfiguration {
        let helper = data.helper!
        return proxyConfiguration(ProxySpec(kind: .http, host: "127.0.0.1", port: helper.port, user: id.uuidString, pass: helper.token))!
    }

    private func startHelper() throws -> Helper {
        let callers = data.callers, traffic = data.traffic
        let helper = data.helper ?? Helper(
            route: { callers.route($0) },
            count: { id, host, n in if callers.counting, let name = callers.name(id) { traffic.add(name, host, n) } },
            failed: { callers.failed($0, $1, $2, dns: $3) })
        data.helper = helper
        let port = helper.port
        try helper.start()
        if port != 0, helper.port != port { // it had stopped, and its port is gone: every store that uses it has to know
            for (id, s) in sessions where s.way.helper != nil {
                s.store?.proxyConfigurations = [helperConfiguration(id)]
                sessions[id]?.way.helper = helper.port
            }
        }
        return helper
    }

    /// iOS can take a suspended app's socket away. Until the helper listens again pages fail, they never go direct.
    private func checkHelper() {
        guard let helper = data.helper else { return }
        Task { [weak self] in
            if await helper.answers() { return }
            helper.stop()
            _ = try? self?.startHelper()
        }
    }

    /// What the helper knows about a page that did not load.
    func helperFailure(_ name: String, _ error: NSError) -> Callers.Failure? {
        data.callers.takeFailure(name, (error.userInfo[NSURLErrorFailingURLErrorKey] as? URL)?.host())
    }

    // MARK: counting

    /// Count what every profile's pages move, or stop. Their pages go another way from then on, so awake ones open again.
    func setCounting(_ on: Bool) {
        guard on != data.counting else { return }
        profiles.setSetting(DataUse.countAll, on ? 1 : nil)
        if !on { saveData() }
        data.counting = on
        data.ticking?.cancel()
        if on { startTicking() }
        rerouteChanged()
        publish()
    }

    /// The screens hear of new bytes every two seconds at most, and the totals go to the disk every 30.
    private func startTicking() {
        data.ticking = Task { [weak self] in
            var n = 0
            while (try? await Task.sleep(for: .seconds(2))) != nil, !Task.isCancelled {
                guard let self else { return }
                if self.data.traffic.takeNews() { self.publish() }
                n += 1
                if n % 15 == 0 { self.saveData() }
            }
        }
    }

    /// Every run's bytes of a profile.
    func dataTotal(_ name: String) -> Int { usedBefore(name) + data.traffic.session(name) }

    /// Every run's bytes of every profile, deleted ones too.
    var dataAll: Int { data.beforeAll + data.traffic.sessionAll() }

    private func usedBefore(_ name: String) -> Int {
        if let n = data.before[name] { return n }
        let n = profiles.dataTotal(name)
        data.before[name] = n
        return n
    }

    func saveData() {
        let all = dataAll
        guard all != data.saved else { return }
        for (name, n) in data.traffic.all() { profiles.setDataTotal(name, usedBefore(name) + n) }
        profiles.setSetting(DataUse.total, all)
        data.saved = all
    }

    func renameData(_ old: String, _ new: String) {
        if let id = profiles.existingStoreID(new), data.callers.name(id) != nil { data.callers.know(id, new) }
        data.before[new] = data.before.removeValue(forKey: old)
        data.traffic.rename(old, new)
    }

    /// Before a profile is deleted: it goes, its bytes stay in the grand total.
    func forgetData(_ name: String) {
        if let id = profiles.existingStoreID(name) {
            data.callers.forget(id)
            data.helper?.cut(id)
        }
        data.beforeAll += data.traffic.session(name)
        data.traffic.forget(name)
        data.before.removeValue(forKey: name)
        saveData()
    }
}
