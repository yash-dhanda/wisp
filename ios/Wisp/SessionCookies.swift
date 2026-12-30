import Foundation
import Security
import WebKit

/// Cookies with no end date live only as long as their data store, and wisp lets a store go when its profile sleeps.
/// So wisp keeps a copy of them, sealed, in the profile's folder, and puts it back into the next store before that is
/// used. The others WebKit writes to disk itself, but only if the store is not let go too soon (`linger`).
///
/// The copy is what the store holds, written again whenever that changes, so a cookie that is removed or replaced goes
/// from it too. Nothing is written from a store before the copy is back in it: until then the copy is all there is.
@MainActor
final class SessionCookies {
    static let service = "app.wisp.cookies"
    /// WebKit writes a cookie that has an end date to disk a moment after the page that had it closes, and drops what it
    /// has not written when the store goes. So a store is held this long after its page closes or its cookies change.
    /// A tenth of a second was enough in the Simulator. A profile whose proxy changes waits this long to open again.
    private static let linger = Duration.seconds(1)

    /// A store that wisp has in hand, and what is known of its copy.
    private final class Watched: NSObject, WKHTTPCookieStoreObserver {
        weak var store: WKWebsiteDataStore?
        /// Set while the copy is on its way back into the store.
        var coming: Task<Void, Never>?
        /// Reads of the store, in the order asked for: an older one never writes over a newer one.
        var asked = 0, written = 0
        var onDisk: [NSDictionary]?
        var busy = false, again = false
        var changed: ((Watched) -> Void)?

        init(_ store: WKWebsiteDataStore) { self.store = store }
        func cookiesDidChange(in cookieStore: WKHTTPCookieStore) { changed?(self) }
    }

    private let profiles: Profiles
    private var watched: [UUID: Watched] = [:]
    /// The profile a store id was last seen with.
    private var names: [UUID: String] = [:]
    private var key: Data?
    /// Tests turn this off, to be as when WebKit tells of a change only after the store is gone, or never.
    var listening = true

    init(_ profiles: Profiles) { self.profiles = profiles }

    /// Once for each store, after its proxy is on it: put the copy back, and write it again from then on.
    func watch(_ store: WKWebsiteDataStore, of name: String) {
        guard let id = store.identifier else { return }
        names[id] = name
        guard watched[id]?.store !== store else { return }
        let w = Watched(store)
        watched[id] = w
        let copy = read(id)
        if !copy.isEmpty {
            w.coming = Task {
                await putBack(copy, into: store)
                w.coming = nil
            }
        }
        w.changed = { [weak self] in self?.changed($0) }
        store.httpCookieStore.add(w)
    }

    /// Nil once the store has its cookies, or when there were none to put back.
    func coming(_ store: WKWebsiteDataStore) -> Task<Void, Never>? {
        store.identifier.flatMap { watched[$0] }?.coming
    }

    /// Write down what `store` holds now. The caller's hold on it keeps it until this is done.
    func keep(_ store: WKWebsiteDataStore) async {
        guard let id = store.identifier, let w = watched[id], w.store === store else { return }
        Task {
            try? await Task.sleep(for: Self.linger)
            withExtendedLifetime(store) {}
        }
        await w.coming?.value
        w.asked += 1
        let turn = w.asked
        let all = await store.httpCookieStore.allCookies()
        guard watched[id] === w, turn > w.written else { return }
        w.written = turn
        let rows = all.filter(Self.endsWithTheSession)
            .sorted { Self.identity($0).lexicographicallyPrecedes(Self.identity($1)) }
            .map(Self.row)
        let now = rows.map { $0 as NSDictionary }
        // No file for a profile that is gone meanwhile: writing would bring its folder back.
        guard now != w.onDisk, let file = file(id) else { return }
        do {
            try write(rows, to: file, of: id)
            w.onDisk = now
        } catch {
            // An old copy could bring back a cookie that is gone: better to have none.
            try? FileManager.default.removeItem(at: file)
            w.onDisk = nil
        }
    }

    /// A store without a page is let go as soon as whoever asked for it is done, and WebKit tells of a change only
    /// after that. So it is held a moment, and what it holds then is written down.
    func hold(_ store: WKWebsiteDataStore) {
        Task {
            try? await Task.sleep(for: .seconds(1))
            await keep(store)
        }
    }

    /// The profile is going: nothing of its store is written after this.
    func forget(_ id: UUID) {
        names[id] = nil
        if let w = watched.removeValue(forKey: id) { w.store?.httpCookieStore.remove(w) }
    }

    private func changed(_ w: Watched) {
        guard listening else { return }
        if w.busy { w.again = true; return }
        guard let store = w.store else { return }
        w.busy = true
        Task {
            repeat {
                w.again = false
                await keep(store)
            } while w.again
            w.busy = false
        }
    }

    private func putBack(_ copy: [HTTPCookie], into store: WKWebsiteDataStore) async {
        let had = await store.httpCookieStore.allCookies()
        // While another profile is awake WebKit keeps them in memory after their store is gone. Then they were never
        // lost, and what is there is as new as it gets: the copy could only bring back one that was removed.
        if had.contains(where: Self.endsWithTheSession) { return }
        // One with an end date that the store has is newer than the copy too: WebKit kept it.
        let here = Set(had.map(Self.identity))
        for cookie in copy where !here.contains(Self.identity(cookie)) { await store.httpCookieStore.setCookie(cookie) }
    }

    /// The ones WebKit does not write down.
    static func endsWithTheSession(_ c: HTTPCookie) -> Bool { c.isSessionOnly || c.expiresDate == nil }

    /// What makes two cookies the same one.
    static func identity(_ c: HTTPCookie) -> [String] { [c.domain.lowercased(), c.path, c.name] }

    // MARK: the copy on disk

    /// Everything WebKit says about a cookie, as a property list takes it.
    private static func row(_ c: HTTPCookie) -> [String: Any] {
        var row: [String: Any] = [:]
        for (key, value) in c.properties ?? [:] { row[key.rawValue] = (value as? URL)?.absoluteString ?? value }
        return row
    }

    /// A folder of the profile's own, so that it is found, renamed and deleted with the profile.
    private func file(_ id: UUID) -> URL? {
        if let name = names[id], profiles.existingStoreID(name) == id { return profiles.sessionCookieFile(name) }
        // Renamed, or gone.
        guard let name = profiles.names().first(where: { profiles.existingStoreID($0) == id }) else { return nil }
        names[id] = name
        return profiles.sessionCookieFile(name)
    }

    /// Sealed to the store it came from: it opens for no other.
    private static func extra(_ id: UUID) -> String { "cookies " + id.uuidString }

    /// Empty when there is no copy, or none that can be read: then the profile opens without it.
    private func read(_ id: UUID) -> [HTTPCookie] {
        guard let file = file(id), let sealed = try? Data(contentsOf: file), let key = try? sealingKey(),
              let plain = try? AccountKeys.open(key, sealed, Self.extra(id)),
              let rows = try? PropertyListSerialization.propertyList(from: plain, format: nil) as? [[String: Any]] else { return [] }
        return rows.compactMap { row in
            HTTPCookie(properties: Dictionary(uniqueKeysWithValues: row.map { (HTTPCookiePropertyKey($0.key), $0.value) }))
        }
    }

    private func write(_ rows: [[String: Any]], to file: URL, of id: UUID) throws {
        if rows.isEmpty {
            if FileManager.default.fileExists(atPath: file.path) { try FileManager.default.removeItem(at: file) }
            return
        }
        let plain = try PropertyListSerialization.data(fromPropertyList: rows, format: .binary, options: 0)
        let sealed = try AccountKeys.seal(try sealingKey(), plain, Self.extra(id))
        var folder = file.deletingLastPathComponent()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var values = URLResourceValues()
        values.isExcludedFromBackup = true // on the folder, so that a file written anew is out of backups too
        try folder.setResourceValues(values)
        // In one step: wisp stopped half way leaves the whole copy that was there.
        try sealed.write(to: file, options: [.atomic, .completeFileProtectionUntilFirstUserAuthentication])
    }

    /// The key the copies are sealed with: in the Keychain, on this phone only, like wisp's other secrets.
    private func sealingKey() throws -> Data {
        if let key { return key }
        let item: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Self.service,
                                   kSecAttrAccount as String: "key"]
        var query = item
        query[kSecReturnData as String] = true
        var out: CFTypeRef?
        var status = SecItemCopyMatching(query as CFDictionary, &out)
        if status == errSecItemNotFound { // only then: a Keychain that does not answer must not get a new key
            var new = item
            new[kSecValueData as String] = AccountKeys.random(32)
            new[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            status = SecItemAdd(new as CFDictionary, nil)
            if status == errSecSuccess || status == errSecDuplicateItem { status = SecItemCopyMatching(query as CFDictionary, &out) }
        }
        guard status == errSecSuccess, let data = out as? Data, data.count == 32 else {
            throw AccountTrouble("The iPhone's Keychain did not give wisp's key.")
        }
        key = data
        return data
    }
}

extension Profiles {
    func sessionCookieFile(_ name: String) -> URL {
        root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("private", isDirectory: true)
            .appendingPathComponent("session_cookies")
    }
}
