import Foundation

/// The profiles on disk: one folder each under `root`, named by the profile. Same layout as desktop.
final class Profiles {
    static let pinned = "pinned"
    static let lite = "lite"

    static let networkFileName = "network"

    let root: URL
    /// Proxy passwords. The Keychain on the phone; a fake in tests.
    let secrets: SecretStore
    private let fm = FileManager.default

    init(root: URL, secrets: SecretStore = Keychain()) {
        self.root = root
        self.secrets = secrets
        try? fm.createDirectory(at: root, withIntermediateDirectories: true)
    }

    enum Failure: LocalizedError {
        case badName
        case missing(String)
        case exists(String)
        var errorDescription: String? {
            switch self {
            case .badName: "Names use letters, digits, - and _ only."
            case .missing(let n): "No profile named \(n)."
            case .exists(let n): "A profile named \(n) already exists."
            }
        }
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

    func delete(_ name: String) {
        if let id = existingStoreID(name) { secrets.delete(account: id.uuidString) } // the id is in the folder: first
        if let d = try? dir(name) { try? fm.removeItem(at: d) }
    }

    /// The profile's WebKit data store id: made once (random) and kept in its folder as 16 bytes, so a
    /// rename keeps its logins. Same `store_id` file as the desktop macOS app.
    func storeID(_ name: String) throws -> UUID {
        if let id = existingStoreID(name) { return id }
        let d = try dir(name)
        try fm.createDirectory(at: d, withIntermediateDirectories: true)
        let id = UUID()
        let data = withUnsafeBytes(of: id.uuid) { Data($0) }
        try data.write(to: d.appendingPathComponent("store_id"), options: .atomic)
        return id
    }

    /// The id if the profile has one; never makes one (deleting must not create files).
    func existingStoreID(_ name: String) -> UUID? {
        guard let d = try? dir(name),
              let data = try? Data(contentsOf: d.appendingPathComponent("store_id")),
              data.count == 16 else { return nil }
        if data.allSatisfy({ $0 == 0 }) { return nil }
        return data.withUnsafeBytes { UUID(uuid: $0.loadUnaligned(as: uuid_t.self)) }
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

    // MARK: network

    /// The saved proxy without its password: reads the profile's `network` file only. No file means no
    /// proxy; a file that is there but cannot be read or is not valid throws.
    func networkFile(_ name: String) throws -> ProxySettings {
        let f = try dir(name).appendingPathComponent(Profiles.networkFileName)
        guard fm.fileExists(atPath: f.path) else { return .none }
        return try ProxySettings.parse(fileText: String(contentsOf: f, encoding: .utf8))
    }

    /// The saved proxy with its password from the Keychain (the account is the profile's store id).
    /// Throws for a damaged file instead of answering "no proxy": the caller must not load the profile.
    func network(_ name: String) throws -> ProxySettings {
        var p = try networkFile(name)
        if p.isOn, !p.user.isEmpty, let id = existingStoreID(name) { p.pass = secrets.get(account: id.uuidString) ?? "" }
        return p
    }

    /// Saves the proxy: the password to the Keychain first, then the file. A failure leaves a profile that
    /// cannot log in to its proxy, never one that bypasses it. With no proxy both are removed.
    func setNetwork(_ name: String, _ settings: ProxySettings) throws {
        let p = try settings.validated()
        guard exists(name) else { throw Failure.missing(name) }
        let file = try dir(name).appendingPathComponent(Profiles.networkFileName)
        guard p.isOn else {
            if let id = existingStoreID(name) { secrets.delete(account: id.uuidString) }
            if fm.fileExists(atPath: file.path) { try fm.removeItem(at: file) }
            return
        }
        let account = try storeID(name).uuidString
        if p.user.isEmpty || p.pass.isEmpty { secrets.delete(account: account) } else { try secrets.set(p.pass, account: account) }
        try p.fileText.write(to: file, atomically: true, encoding: .utf8)
    }

    /// What a card says about the proxy: "socks5 host:1080"; nil without one. Reads the file only, so
    /// listing profiles never touches the Keychain.
    func networkLabel(_ name: String) -> String? {
        do { return try networkFile(name).summary } catch { return "settings not valid" }
    }

    /// Passwords no profile owns (the app was deleted and installed again: the Keychain outlives it).
    /// Does nothing unless every profile's store id could be read, so a locked or unreadable folder
    /// never costs a profile its password.
    func forgetStrayPasswords() {
        guard let items = try? fm.contentsOfDirectory(at: root, includingPropertiesForKeys: nil) else { return }
        var keep = Set<String>()
        for item in items where validName(item.lastPathComponent) {
            guard fm.fileExists(atPath: item.appendingPathComponent("store_id").path) else { continue }
            guard let id = existingStoreID(item.lastPathComponent) else { return }
            keep.insert(id.uuidString)
        }
        for account in secrets.accounts() where !keep.contains(account) { secrets.delete(account: account) }
    }
}
