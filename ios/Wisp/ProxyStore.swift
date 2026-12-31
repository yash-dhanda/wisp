import Foundation
import Security

/// Each profile's proxy on disk: `proxy.json` in the profile's folder (kind, host, port, user name), the password
/// in the Keychain under the profile's data store id (so a rename keeps it), and a `proxy_lock` flag. The lock is
/// there from the moment a proxy is saved until the user chooses None: a locked profile whose settings cannot be
/// read loads nothing, it never goes direct.
final class ProxyStore {
    static let lock = "proxy_lock"
    private static let service = "app.wisp.proxy"
    private let profiles: Profiles

    init(profiles: Profiles) { self.profiles = profiles }

    private struct Saved: Codable {
        var kind: ProxyKind
        var host: String
        var port: Int
        var user: String
        var hasPass: Bool
    }

    private func file(_ name: String) -> URL { profiles.root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("proxy.json") }

    /// Whether the user gave this profile a proxy and has not taken it off.
    func isProxied(_ name: String) -> Bool {
        profiles.exists(name) && (profiles.flag(name, Self.lock) || FileManager.default.fileExists(atPath: file(name).path))
    }

    /// The saved proxy, `ProxySpec()` for none. Throws when the profile is proxied but the proxy cannot be read back.
    func load(_ name: String) throws -> ProxySpec {
        guard isProxied(name) else { return ProxySpec() }
        let lost = ProxyProblem("its proxy settings cannot be read, so it loads nothing. Set the proxy again, or set it to None.")
        guard let data = try? Data(contentsOf: file(name)), let s = try? JSONDecoder().decode(Saved.self, from: data),
              case .success(var spec) = proxyForm(s.kind, s.host, String(s.port), s.user, ""), spec.kind != .none else { throw lost }
        if s.hasPass {
            guard let pass = password(name) else { throw lost }
            spec.pass = pass
        }
        return spec
    }

    /// Whether `held`, what a record has, loses nothing of the proxy that was saved here: what is saved can be read, or
    /// there is none, or only its password cannot be read and `held` is the same proxy.
    func kept(_ name: String, by held: ProxySpec?) -> Bool {
        guard FileManager.default.fileExists(atPath: file(name).path), (try? load(name)) == nil else { return true }
        guard let held, let data = try? Data(contentsOf: file(name)), let s = try? JSONDecoder().decode(Saved.self, from: data) else { return false }
        return (held.kind, held.host, held.port, held.user) == (s.kind, s.host, s.port, s.user)
    }

    func save(_ name: String, _ spec: ProxySpec) throws {
        guard profiles.exists(name) else { throw ProxyProblem("No profile named \(name).") }
        if spec.kind == .none {
            forgetPassword(name)
            if FileManager.default.fileExists(atPath: file(name).path) { try FileManager.default.removeItem(at: file(name)) }
            profiles.setFlag(name, Self.lock, false) // last: until here the profile still counts as proxied
            return
        }
        profiles.setFlag(name, Self.lock, true) // first: from here on the profile never goes direct
        guard profiles.flag(name, Self.lock) else { throw ProxyProblem("Could not save the proxy.") }
        forgetPassword(name)
        if !spec.pass.isEmpty {
            var item = try query(name)
            item[kSecValueData as String] = Data(spec.pass.utf8)
            item[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
            guard SecItemAdd(item as CFDictionary, nil) == errSecSuccess else { throw ProxyProblem("Could not save the proxy password.") }
        }
        let saved = Saved(kind: spec.kind, host: spec.host, port: spec.port, user: spec.user, hasPass: !spec.pass.isEmpty)
        try JSONEncoder().encode(saved).write(to: file(name), options: .atomic)
    }

    /// Before a profile is deleted: its password goes too.
    func forget(_ name: String) { forgetPassword(name) }

    func forgetPassword(_ name: String) {
        if let q = try? query(name) { SecItemDelete(q as CFDictionary) }
    }

    private func query(_ name: String) throws -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: Self.service,
         kSecAttrAccount as String: try profiles.storeID(name).uuidString]
    }

    private func password(_ name: String) -> String? {
        guard var q = try? query(name) else { return nil }
        q[kSecReturnData as String] = true
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let data = out as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }
}
