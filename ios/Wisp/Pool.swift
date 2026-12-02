/// One awake profile as the pool sees it. `used`: when it was last shown; lowest is least recently used.
struct Awake { let name: String; let used: Int; let pinned: Bool }

/// `maxLive` 0 means no cap. `floorKb` 0 turns the floor off. `freeKb` 0 means unknown (as on iPhone).
struct Limits { let maxLive: Int; let floorKb: Int; let freeKb: Int; let avgKb: Int }

/// Which profiles stay awake. Pure decisions, the same as desktop and Android.
enum Pool {
    /// Profiles to sleep now, least recently used first. Never `active`, never a pinned one.
    static func toSleep(_ awake: [Awake], active: String?, limits: Limits) -> [String] {
        let live = Set(awake.map(\.name)).count
        let need = max(max(live - cap(limits), 0), floorNeed(limits))
        var seen = Set<String>()
        let ordered = awake.enumerated()
            .filter { $0.element.name != active && !$0.element.pinned }
            .sorted { ($0.element.used, $0.offset) < ($1.element.used, $1.offset) } // stable, as in Rust
            .map(\.element)
            .filter { seen.insert($0.name).inserted }
        return ordered.prefix(need).map(\.name)
    }

    /// Wake order after a restart: pinned first (last-used order, then the other pins), then the rest.
    static func wakeOrder(_ lastAwake: [String], pinned: [String]) -> [String] {
        var seen = Set<String>()
        return (lastAwake.filter { pinned.contains($0) } + pinned + lastAwake.filter { !pinned.contains($0) })
            .filter { seen.insert($0).inserted }
    }

    /// Whether one more may be woken automatically. The newcomer counts at `avgKb`.
    static func canWake(_ limits: Limits, awakeNow: Int) -> Bool {
        if awakeNow >= cap(limits) { return false }
        return !floorKnown(limits) || max(limits.freeKb - limits.avgKb, 0) >= limits.floorKb
    }

    private static func cap(_ l: Limits) -> Int { l.maxLive <= 0 ? Int.max : l.maxLive }
    private static func floorKnown(_ l: Limits) -> Bool { l.floorKb > 0 && l.freeKb > 0 }
    private static func floorNeed(_ l: Limits) -> Int {
        if !floorKnown(l) || l.freeKb >= l.floorKb { return 0 }
        if l.avgKb == 0 { return 1 }
        return (l.floorKb - l.freeKb + l.avgKb - 1) / l.avgKb
    }
}
