import Foundation

/// What is in `file`, nil when there is none. Throws when there is one that cannot be read now, which is never a reason
/// to make a new one in its place.
func readKept(_ file: URL) throws -> Data? {
    do { return try Data(contentsOf: file) } catch CocoaError.fileReadNoSuchFile { return nil }
}

/// The profiles on disk: one folder each under `root`, named by the profile. Same layout as desktop.
final class Profiles {
    static let pinned = "pinned"
    static let lite = "lite"

    let root: URL
    private let fm = FileManager.default

    init(root: URL) {
        self.root = root
        try? fm.createDirectory(at: root, withIntermediateDirectories: true)
    }

    enum Failure: LocalizedError {
        case badName
        var errorDescription: String? { "Names use letters, digits, - and _ only." }
    }

    private func dir(_ name: String) throws -> URL {
        guard validName(name) else { throw Failure.badName }
        return root.appendingPathComponent(name, isDirectory: true)
    }

    /// Flag and setting names are joined to paths too: letters, digits and _ only.
    private func validKey(_ k: String) -> Bool { k.range(of: "^[A-Za-z0-9_]{1,32}$", options: .regularExpression) != nil }

    func names() -> [String] {
        let items = (try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: [.isDirectoryKey])) ?? []
        return items
            .filter { (try? $0.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true && validName($0.lastPathComponent) }
            .map(\.lastPathComponent)
            .sorted()
    }

    func exists(_ name: String) -> Bool {
        var isDir: ObjCBool = false
        return validName(name) && fm.fileExists(atPath: root.appendingPathComponent(name).path, isDirectory: &isDir) && isDir.boolValue
    }

    func create(_ name: String) throws { try fm.createDirectory(at: dir(name), withIntermediateDirectories: true) }

    func rename(_ old: String, _ new: String) -> Bool {
        guard validName(old), validName(new), exists(old), !exists(new) else { return false }
        return (try? fm.moveItem(at: dir(old), to: dir(new))) != nil
    }

    /// Out of sight in one step, then file by file: wisp stopped half way never leaves half a profile.
    func delete(_ name: String) {
        guard let d = try? dir(name) else { return }
        let gone = root.appendingPathComponent(".gone-" + UUID().uuidString)
        try? fm.removeItem(at: (try? fm.moveItem(at: d, to: gone)) == nil ? d : gone)
    }

    /// The profile's WebKit data store id: made once (random) and kept in its folder as 16 bytes, so a
    /// rename keeps its logins. Same `store_id` file as the desktop macOS app.
    func storeID(_ name: String) throws -> UUID {
        let d = try dir(name)
        // With another id the profile would be signed out everywhere, and be backed up like that.
        if let id = Self.storeID(in: try readKept(d.appendingPathComponent("store_id"))) { return id }
        try fm.createDirectory(at: d, withIntermediateDirectories: true)
        let id = UUID()
        let data = withUnsafeBytes(of: id.uuid) { Data($0) }
        try data.write(to: d.appendingPathComponent("store_id"), options: .atomic)
        return id
    }

    /// A new, empty store for the profile; the old one is the caller's to remove.
    func newStoreID(_ name: String) throws {
        let id = UUID()
        try withUnsafeBytes(of: id.uuid) { Data($0) }.write(to: dir(name).appendingPathComponent("store_id"), options: .atomic)
    }

    /// The page new profiles start on (`.home`, as on Android), or nil.
    func startPage() -> String? {
        let s = (try? String(contentsOf: root.appendingPathComponent(".home"), encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines)
        return s?.hasPrefix("http") == true ? s : nil
    }

    func setStartPage(_ url: String?) {
        let f = root.appendingPathComponent(".home")
        if let url, url.hasPrefix("http") { try? url.write(to: f, atomically: true, encoding: .utf8) } else { try? fm.removeItem(at: f) }
    }

    /// The id if the profile has one; never makes one (deleting must not create files).
    func existingStoreID(_ name: String) -> UUID? {
        guard let d = try? dir(name) else { return nil }
        return Self.storeID(in: try? readKept(d.appendingPathComponent("store_id")))
    }

    private static func storeID(in data: Data?) -> UUID? {
        guard let data, data.count == 16 else { return nil }
        if data.allSatisfy({ $0 == 0 }) { return nil }
        return data.withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
    }

    /// The stores that belong to a profile. Any other may be removed, so it throws when one cannot be told.
    func ownedStores() throws -> Set<UUID> {
        var ids: Set<UUID> = []
        for name in try fm.contentsOfDirectory(atPath: root.path) where validName(name) {
            if let id = Self.storeID(in: try readKept(root.appendingPathComponent(name).appendingPathComponent("store_id"))) { ids.insert(id) }
        }
        return ids
    }

    /// The profile's look-alike seed: 16 random bytes made once and kept in its folder as `fp_seed` (the
    /// same file the desktop app uses), so a rename keeps it and deleting the profile removes it.
    func fingerprintSeed(_ name: String) throws -> [UInt8] {
        let d = try dir(name)
        let file = d.appendingPathComponent("fp_seed")
        if let data = try readKept(file), data.count == 16 { return [UInt8](data) }
        try fm.createDirectory(at: d, withIntermediateDirectories: true)
        var gen = SystemRandomNumberGenerator()
        let seed = (0..<16).map { _ in UInt8.random(in: 0...255, using: &gen) }
        try Data(seed).write(to: file, options: .atomic)
        return seed
    }

    /// The seed of a profile that was shared, so that its copy looks to sites as it did.
    func setFingerprintSeed(_ name: String, _ seed: [UInt8]) throws {
        try Data(seed).write(to: dir(name).appendingPathComponent("fp_seed"), options: .atomic)
    }

    func lastUrl(_ name: String) -> String? {
        guard let d = try? dir(name),
              let s = try? String(contentsOf: d.appendingPathComponent("last_url"), encoding: .utf8) else { return nil }
        let v = s.trimmingCharacters(in: .whitespacesAndNewlines)
        return v.hasPrefix("http://") || v.hasPrefix("https://") ? v : nil
    }

    func setLastUrl(_ name: String, _ url: String) {
        guard url.hasPrefix("http://") || url.hasPrefix("https://"), exists(name), let d = try? dir(name) else { return }
        try? url.write(to: d.appendingPathComponent("last_url"), atomically: true, encoding: .utf8)
    }

    func flag(_ name: String, _ flag: String) -> Bool {
        guard validKey(flag), let d = try? dir(name) else { return false }
        return fm.fileExists(atPath: d.appendingPathComponent(flag).path)
    }

    func setFlag(_ name: String, _ flag: String, _ on: Bool) {
        guard validKey(flag), exists(name), let d = try? dir(name) else { return }
        let f = d.appendingPathComponent(flag)
        if on { fm.createFile(atPath: f.path, contents: Data()) } else { try? fm.removeItem(at: f) }
    }

    func snapshotURL(_ name: String) -> URL {
        root.appendingPathComponent(validName(name) ? name : "_", isDirectory: true).appendingPathComponent("snapshot.jpg")
    }

    /// Profiles awake when wisp last stopped, most recently used first.
    func lastAwake() -> [String] {
        let s = (try? String(contentsOf: root.appendingPathComponent(".awake"), encoding: .utf8)) ?? ""
        return s.split(whereSeparator: \.isNewline).map { $0.trimmingCharacters(in: .whitespaces) }.filter(exists)
    }

    func saveAwake(_ names: [String]) {
        try? names.joined(separator: "\n").write(to: root.appendingPathComponent(".awake"), atomically: true, encoding: .utf8)
    }

    func setting(_ key: String) -> Int? {
        guard validKey(key) else { return nil }
        let s = try? String(contentsOf: root.appendingPathComponent(".\(key)"), encoding: .utf8)
        return s.flatMap { Int($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
    }

    func setSetting(_ key: String, _ value: Int?) {
        guard validKey(key) else { return }
        let f = root.appendingPathComponent(".\(key)")
        if let value { try? String(value).write(to: f, atomically: true, encoding: .utf8) } else { try? fm.removeItem(at: f) }
    }

    /// The DNS over HTTPS service for pages that go straight out, when the user chose one. Throws when one was saved
    /// that cannot be read or understood: that is not the same as none.
    func dns() throws -> String? {
        let f = root.appendingPathComponent(".dns")
        guard fm.fileExists(atPath: f.path) else { return nil }
        guard let url = dnsUrl(try String(contentsOf: f, encoding: .utf8)) else { throw CocoaError(.fileReadCorruptFile) }
        return url
    }

    func setDns(_ url: String?) throws {
        let f = root.appendingPathComponent(".dns")
        if let url { return try url.write(to: f, atomically: true, encoding: .utf8) }
        if fm.fileExists(atPath: f.path) { try fm.removeItem(at: f) }
    }
}
