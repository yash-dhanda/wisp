import Foundation

/// Bytes as people read them: "840 KB", "12.3 MB", "1.40 GB". Decimal units, like a proxy provider's bill.
func formatBytes(_ n: Int) -> String {
    switch n {
    case ..<1_000: "\(n) B"
    case ..<1_000_000: "\(n / 1_000) KB"
    case ..<1_000_000_000: String(format: "%.1f MB", Double(n) / 1e6)
    default: String(format: "%.2f GB", Double(n) / 1e9)
    }
}

/// Bytes that went through wisp's helper, per profile and per site, since the app started. Both directions, as sent
/// on the wire: secure sites are counted encrypted, as a proxy would bill them. Any thread.
final class Traffic: @unchecked Sendable {
    private static let maxSites = 500 // a page can make up hosts without end
    private struct Count { var bytes = 0; var sites: [String: Int] = [:] }
    private let lock = NSLock()
    private var counts: [String: Count] = [:]
    private var news = false

    func add(_ profile: String, _ host: String, _ n: Int) {
        guard n > 0 else { return }
        var name = host.lowercased()[...]
        while name.hasSuffix(".") { name = name.dropLast() }
        let site = siteOf(String(name))
        lock.withLock {
            var c = counts.removeValue(forKey: profile) ?? Count() // taken out, so its sites are not copied
            c.bytes += n
            if c.sites.count < Self.maxSites || c.sites[site] != nil { c.sites[site, default: 0] += n }
            counts[profile] = c
            news = true
        }
    }

    func session(_ profile: String) -> Int { lock.withLock { counts[profile]?.bytes ?? 0 } }
    func sessionAll() -> Int { lock.withLock { counts.values.reduce(0) { $0 + $1.bytes } } }
    func all() -> [String: Int] { lock.withLock { counts.mapValues(\.bytes) } }

    /// This run's biggest sites for a profile, largest first.
    func top(_ profile: String, _ limit: Int = 20) -> [(site: String, bytes: Int)] {
        lock.withLock { counts[profile]?.sites ?? [:] }
            .sorted { $0.value == $1.value ? $0.key < $1.key : $0.value > $1.value }
            .prefix(limit).map { ($0.key, $0.value) }
    }

    /// A profile was renamed: its counts follow.
    func rename(_ old: String, _ new: String) { lock.withLock { counts[new] = counts.removeValue(forKey: old) } }
    func forget(_ profile: String) { lock.withLock { _ = counts.removeValue(forKey: profile) } }

    /// Whether anything was counted since this was last asked.
    func takeNews() -> Bool { lock.withLock { defer { news = false }; return news } }
}
