import Foundation
import Security

/// Where secrets are kept, by account. The iPhone uses the Keychain; tests use a fake in memory.
protocol SecretStore {
    func get(account: String) -> String?
    func set(_ secret: String, account: String) throws
    func delete(account: String)
    /// Every account that has a secret here, for clearing out the ones no profile owns any more.
    func accounts() -> [String]
}

struct KeychainError: LocalizedError {
    let status: OSStatus
    var errorDescription: String? {
        let text = SecCopyErrorMessageString(status, nil) as String? ?? "error"
        return "The Keychain would not keep the password: \(text) (\(status))."
    }
}

/// Generic-password items, service `wisp`, one per profile with a proxy login. The account is the
/// profile's store id (not its name), so a rename keeps the password. Kept on this device only (no
/// iCloud Keychain, no move to another device by a backup), readable once the phone has been unlocked
/// since it started, so a page playing sound with the screen off can still reconnect.
struct Keychain: SecretStore {
    var service = "wisp"

    private func query(_ account: String? = nil) -> [String: Any] {
        var q: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service]
        if let account { q[kSecAttrAccount as String] = account }
        return q
    }

    func get(account: String) -> String? {
        var q = query(account)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &found) == errSecSuccess, let data = found as? Data else { return nil }
        return String(data: data, encoding: .utf8)
    }

    func set(_ secret: String, account: String) throws {
        let new: [String: Any] = [
            kSecValueData as String: Data(secret.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        var status = SecItemUpdate(query(account) as CFDictionary, new as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query(account).merging(new) { $1 } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw KeychainError(status: status) }
    }

    func delete(account: String) {
        SecItemDelete(query(account) as CFDictionary)
    }

    func accounts() -> [String] {
        var q = query()
        q[kSecReturnAttributes as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitAll
        var found: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &found) == errSecSuccess, let rows = found as? [[String: Any]] else { return [] }
        return rows.compactMap { $0[kSecAttrAccount as String] as? String }
    }
}
