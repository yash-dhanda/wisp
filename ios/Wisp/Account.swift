import CommonCrypto
import CryptoKit
import Compression
import Foundation
import Security

// The account that a phone's profiles belong to: its keys, what the server says, and where the secrets are kept.
// One contract for every platform: docs/superpowers/specs/2026-12-30-accounts-design.md.

struct AccountTrouble: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

// MARK: - Keys

enum AccountKeys {
    static let magic = Data("WSA1".utf8)
    static let dataKey = "wisp data key"
    static let rounds: UInt32 = 600_000

    /// The user name as every platform writes it.
    static func user(_ typed: String) -> String { typed.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() }

    static func validUser(_ user: String) -> Bool { user.range(of: "^[a-z0-9][a-z0-9._-]{2,31}\\z", options: .regularExpression) != nil }

    static func random(_ count: Int) -> Data { SymmetricKey(size: .init(bitCount: count * 8)).withUnsafeBytes { Data($0) } }

    /// Slow on purpose (about half a second): never on the main thread. See `LoginKeys.from`.
    static func root(user: String, password: String) -> Data {
        let pass = Array(password.precomposedStringWithCanonicalMapping.utf8), salt = Array(("wisp account 1:" + user).utf8)
        var out = [UInt8](repeating: 0, count: 32)
        let status = pass.withUnsafeBufferPointer { p in
            p.withMemoryRebound(to: CChar.self) {
                CCKeyDerivationPBKDF(CCPBKDFAlgorithm(kCCPBKDF2), $0.baseAddress, pass.count, salt, salt.count,
                                     CCPseudoRandomAlgorithm(kCCPRFHmacAlgSHA256), rounds, &out, out.count)
            }
        }
        precondition(status == kCCSuccess, "PBKDF2 failed") // only for sizes that are not these
        return Data(out)
    }

    static func derive(_ key: Data, _ info: String) -> Data {
        HKDF<SHA256>.deriveKey(inputKeyMaterial: SymmetricKey(data: key), info: Data(info.utf8), outputByteCount: 32).withUnsafeBytes { Data($0) }
    }

    /// "WSA1", the nonce, the ciphertext and its tag. `nonce` is for the tests alone.
    static func seal(_ key: Data, _ plain: Data, _ extra: String, nonce: Data? = nil) throws -> Data {
        let box = try AES.GCM.seal(plain, using: SymmetricKey(data: key), nonce: nonce.map { try AES.GCM.Nonce(data: $0) } ?? AES.GCM.Nonce(),
                                   authenticating: magic + Data(extra.utf8))
        return magic + Data(box.nonce) + box.ciphertext + box.tag
    }

    static func open(_ key: Data, _ sealed: Data, _ extra: String) throws -> Data {
        let d = Data(sealed) // indices from 0
        guard d.count >= 32, d.prefix(4) == magic else { throw AccountTrouble("That was not sealed by wisp.") }
        let box = try AES.GCM.SealedBox(nonce: AES.GCM.Nonce(data: d[4..<16]), ciphertext: d[16..<(d.count - 16)], tag: d.suffix(16))
        return try AES.GCM.open(box, using: SymmetricKey(data: key), authenticating: magic + Data(extra.utf8))
    }

    static func recordKey(_ data: Data, _ id: String) -> Data { derive(data, "wisp record " + id) }
}

/// The two keys that a password gives, or a recovery code: one to show the server, one that never leaves the phone.
struct LoginKeys: CustomStringConvertible, CustomDebugStringConvertible {
    let auth: Data
    let wrap: Data
    var description: String { "LoginKeys" }
    var debugDescription: String { description }

    init(root: Data) {
        auth = AccountKeys.derive(root, "wisp auth")
        wrap = AccountKeys.derive(root, "wisp wrap")
    }

    init(recovery: Data) {
        auth = AccountKeys.derive(recovery, "wisp recovery auth")
        wrap = AccountKeys.derive(recovery, "wisp recovery wrap")
    }

    static func from(user: String, password: String) async -> LoginKeys {
        await Task.detached(priority: .userInitiated) { LoginKeys(root: AccountKeys.root(user: user, password: password)) }.value
    }
}

/// 20 random bytes as 8 groups of 4 letters and digits, without the ones that look alike.
enum RecoveryCode {
    private static let letters = Array("0123456789ABCDEFGHJKMNPQRSTVWXYZ")

    static func text(_ code: Data) -> String {
        var out = "", bits = 0, held = 0
        for byte in code {
            held = held << 8 | Int(byte)
            bits += 8
            while bits >= 5 {
                bits -= 5
                out.append(letters[held >> bits & 31])
            }
            held &= (1 << bits) - 1
        }
        return stride(from: 0, to: out.count, by: 4).map { String(out.dropFirst($0).prefix(4)) }.joined(separator: "-")
    }

    /// Nil when it is not a whole code.
    static func read(_ typed: String) -> Data? {
        var out: [UInt8] = [], bits = 0, held = 0, count = 0
        for c in typed.uppercased() where !c.isWhitespace && !c.unicodeScalars.allSatisfy({ $0.properties.isDash }) {
            guard let five = letters.firstIndex(of: c == "I" || c == "L" ? "1" : c == "O" ? "0" : c) else { return nil }
            count += 1
            held = held << 5 | five
            bits += 5
            if bits >= 8 {
                bits -= 8
                out.append(UInt8(held >> bits & 255))
            }
            held &= (1 << bits) - 1
        }
        return count == 32 ? Data(out) : nil
    }
}

func base64url(_ d: Data) -> String {
    d.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
}

func fromBase64url(_ s: String) -> Data? {
    let t = s.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/")
    return Data(base64Encoded: t + String(repeating: "=", count: (4 - t.count % 4) % 4))
}

// MARK: - One sealed record

/// A record as the server has it, and as it is kept on this phone: sealed, with the id and version that open it.
struct RecordFile: Equatable, Sendable {
    /// The record of what belongs to no profile.
    static let common = "00000000000000000000000000000001"
    static let maxBytes = 6 * 1024 * 1024
    /// The most a record may hold once unpacked: without this a few kilobytes could be made to fill the phone's memory.
    static let unpackedMaxBytes = 32 * 1024 * 1024

    let id: String
    /// 0: never sent.
    let version: Int
    let sealed: Data

    static func validID(_ id: String) -> Bool { id.range(of: "^[0-9a-f]{32}\\z", options: .regularExpression) != nil }
    static func newID() -> String { AccountKeys.random(16).map { String(format: "%02x", $0) }.joined() }
    private static func extra(_ id: String, _ version: Int) -> String { "record \(id) \(version)" }

    init(id: String, version: Int, sealed: Data) {
        self.id = id
        self.version = version
        self.sealed = sealed
    }

    /// Packed (raw DEFLATE), then locked.
    init(id: String, version: Int, plain: Data, data: Data, nonce: Data? = nil) throws {
        guard plain.count <= Self.unpackedMaxBytes else { throw AccountFault.big("") }
        let packed = try (plain as NSData).compressed(using: .zlib) as Data
        self.init(id: id, version: version, sealed: try AccountKeys.seal(AccountKeys.recordKey(data, id), packed, Self.extra(id, version), nonce: nonce))
    }

    /// Throws for another key, another record, and another version.
    func open(_ data: Data) throws -> Data {
        try Self.unpack(try AccountKeys.open(AccountKeys.recordKey(data, id), sealed, Self.extra(id, version)))
    }

    /// Stops at the limit, a piece at a time: what a few kilobytes claim to hold is never all made.
    private static func unpack(_ packed: Data) throws -> Data {
        var out = Data()
        let filter = try OutputFilter(.decompress, using: .zlib) { piece in
            guard let piece else { return }
            guard out.count + piece.count <= unpackedMaxBytes else { throw AccountTrouble("That record is too big to open.") }
            out.append(piece)
        }
        try filter.write(packed)
        try filter.finalize()
        return out
    }

    /// On disk: a line with the id and the version, then the sealed bytes.
    var bytes: Data { Data("WSR1 \(id) \(version)\n".utf8) + sealed }

    init?(bytes: Data) {
        guard let end = bytes.prefix(80).firstIndex(of: 10), let head = Self.head(bytes[..<end]) else { return nil }
        self.init(id: head.id, version: head.version, sealed: Data(bytes[(end + 1)...]))
    }

    static func head(_ line: Data) -> (id: String, version: Int)? {
        let words = String(decoding: line, as: UTF8.self).split(separator: " ").map(String.init)
        guard words.count == 3, words[0] == "WSR1", validID(words[1]), let version = Int(words[2]), version >= 0 else { return nil }
        return (words[1], version)
    }
}

// MARK: - What the server says

enum DeviceState: String, Sendable { case active, replaced }

/// The other device, and when it took over, in ms since 1970.
struct OtherDevice: Codable, Equatable, Sendable {
    var device: String
    var at: Double?
}

struct Standing: Equatable, Sendable {
    var state: DeviceState
    var other: OtherDevice?
}

/// A line of `GET /records`.
struct RemoteRecord: Equatable, Sendable {
    var id: String
    var version: Int
    var gone = false
}

/// Every way a request can end that is not what was asked for. Only `Standing` ever says "replaced": no failure does.
enum AccountFault: LocalizedError, Equatable {
    /// No connection, or no answer in time.
    case offline
    /// An answer that is not from wisp's server, or was cut off.
    case unreadable
    /// 401: the server does not know this session.
    case loginAgain
    /// The user name, password or recovery code is not right.
    case wrong(String)
    case taken(String)
    /// 429
    case wait(String)
    /// 403: what was asked is for the active device alone.
    case notActive(DeviceState?)
    /// 409: the server has this version.
    case conflict(Int)
    /// 413: this record is too big, or the account is full.
    case big(String)
    case full(String)
    case refused(String)
    /// 404 for a record: it was deleted a moment ago.
    case gone

    var errorDescription: String? {
        switch self {
        case .offline: return "wisp could not reach its server. Check the connection and try again."
        case .unreadable: return "wisp could not read the server's answer. Try again later."
        case .loginAgain: return "Log in again."
        case .notActive: return "You logged in on another device."
        case .conflict: return "Another version was saved first."
        case .gone: return "It is not in the account any more."
        case .wrong(let words), .taken(let words), .wait(let words), .big(let words), .full(let words), .refused(let words): return words
        }
    }
}

/// The account server. Requests go straight from this phone, not through a profile's proxy: they belong to the phone, and
/// what is in them is sealed. No cookies, no cache, and no redirect is followed.
final class AccountAPI: NSObject, URLSessionTaskDelegate, Sendable {
    static let live = URL(string: "https://browser.yashnas.xyz/api/account")!

    struct Login: Sendable {
        var session: String
        var wrapped: Data
        var standing: Standing
    }

    let base: URL
    private let session: URLSession

    init(_ base: URL = live, timeout: TimeInterval = 30) {
        self.base = base
        let c = URLSessionConfiguration.ephemeral
        c.httpCookieStorage = nil
        c.httpShouldSetCookies = false
        c.urlCache = nil
        c.urlCredentialStorage = nil
        c.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
        c.timeoutIntervalForRequest = timeout
        c.timeoutIntervalForResource = timeout * 4
        c.httpAdditionalHeaders = ["User-Agent": "wisp"]
        session = URLSession(configuration: c)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest) async -> URLRequest? { nil }

    // MARK: without a session

    func new(user: String, keys: LoginKeys, recovery: LoginKeys, data: Data, device: String) async throws -> String {
        let m = try await ask("POST", "/new", body: [
            "user": user, "auth": base64url(keys.auth), "recovery_auth": base64url(recovery.auth), "device": device,
            "wrapped": base64url(try AccountKeys.seal(keys.wrap, data, AccountKeys.dataKey)),
            "wrapped_recovery": base64url(try AccountKeys.seal(recovery.wrap, data, AccountKeys.dataKey))], expect: 201)
        return try Self.token(m)
    }

    func login(user: String, keys: LoginKeys, device: String) async throws -> Login {
        try Self.login(try await ask("POST", "/login", body: ["user": user, "auth": base64url(keys.auth), "device": device]))
    }

    /// The account's data key, sealed for the recovery code.
    func openRecovery(user: String, recovery: LoginKeys) async throws -> Data {
        let m = try await ask("POST", "/recover/open", body: ["user": user, "recovery_auth": base64url(recovery.auth)])
        guard let wrapped = (m["wrapped_recovery"] as? String).flatMap(fromBase64url) else { throw AccountFault.unreadable }
        return wrapped
    }

    func recover(user: String, recovery: LoginKeys, keys: LoginKeys, data: Data, device: String) async throws -> Login {
        try Self.login(try await ask("POST", "/recover", body: [
            "user": user, "recovery_auth": base64url(recovery.auth), "auth": base64url(keys.auth), "device": device,
            "wrapped": base64url(try AccountKeys.seal(keys.wrap, data, AccountKeys.dataKey))]))
    }

    private static func token(_ m: [String: Any]) throws -> String {
        guard let s = m["session"] as? String, s.range(of: "^[A-Za-z0-9_-]{43}\\z", options: .regularExpression) != nil else { throw AccountFault.unreadable }
        return s
    }

    private static func login(_ m: [String: Any]) throws -> Login {
        guard let wrapped = (m["wrapped"] as? String).flatMap(fromBase64url) else { throw AccountFault.unreadable }
        return Login(session: try token(m), wrapped: wrapped, standing: try standing(m))
    }

    /// Strict: a profile may be removed for what this says.
    static func standing(_ m: [String: Any]) throws -> Standing {
        guard let word = m["state"] as? String, let state = DeviceState(rawValue: word) else { throw AccountFault.unreadable }
        let other = m["other"] as? [String: Any]
        let name = (other?["device"] as? String).map { String(String.UnicodeScalarView($0.unicodeScalars.filter { $0.properties.generalCategory != .control }).prefix(60)) }
        return Standing(state: state, other: name.map { OtherDevice(device: $0, at: (other?["at"] as? NSNumber)?.doubleValue) })
    }

    // MARK: with one

    /// Who is asking.
    struct Me: Sendable {
        let user: String
        let session: String
    }

    func state(_ me: Me) async throws -> Standing { try Self.standing(try await ask("GET", "/state", me)) }
    func release(_ me: Me) async throws { _ = try await ask("POST", "/release", me) }

    func password(_ me: Me, old: LoginKeys, new: LoginKeys, data: Data) async throws {
        _ = try await ask("POST", "/password", me, body: ["old_auth": base64url(old.auth), "auth": base64url(new.auth),
                                                          "wrapped": base64url(try AccountKeys.seal(new.wrap, data, AccountKeys.dataKey))])
    }

    func erase(_ me: Me, keys: LoginKeys) async throws { _ = try await ask("DELETE", "", me, body: ["auth": base64url(keys.auth)]) }

    /// JSON's true is a 1 to Foundation, and is no version.
    private static func wholeNumber(_ value: Any?) -> Int? {
        guard let n = value as? NSNumber, CFGetTypeID(n) != CFBooleanGetTypeID() else { return nil }
        return value as? Int
    }

    /// All of them or none: half a list would look like deleted profiles.
    func records(_ me: Me) async throws -> [RemoteRecord] {
        let m = try await ask("GET", "/records", me)
        guard let rows = m["records"] as? [[String: Any]] else { throw AccountFault.unreadable }
        return try rows.map { r in
            guard let id = r["id"] as? String, RecordFile.validID(id), let version = Self.wholeNumber(r["version"]), version > 0, let gone = r["gone"] as? Bool else { throw AccountFault.unreadable }
            return RemoteRecord(id: id, version: version, gone: gone)
        }
    }

    func get(_ me: Me, _ id: String) async throws -> RecordFile {
        let (data, response) = try await send(request("GET", "/records/" + id, me))
        guard response.statusCode == 200 else { throw response.statusCode == 404 ? .gone : Self.fault(response.statusCode, data) }
        guard let version = response.value(forHTTPHeaderField: "X-Wisp-Version").flatMap(Int.init), version > 0, data.prefix(4) == AccountKeys.magic else { throw AccountFault.unreadable }
        return RecordFile(id: id, version: version, sealed: data)
    }

    /// Saved is only what the server says it saved: status 200 and this version. A Wi-Fi's login page is a 200 too.
    func put(_ me: Me, _ file: RecordFile) async throws {
        var r = request("PUT", "/records/" + file.id, me)
        r.setValue(String(file.version), forHTTPHeaderField: "X-Wisp-Version")
        r.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        r.httpBody = file.sealed
        let m = try await answer(r, expect: 200)
        guard Self.wholeNumber(m["version"]) == file.version else { throw AccountFault.unreadable }
    }

    func delete(_ me: Me, _ id: String, version: Int) async throws {
        var r = request("DELETE", "/records/" + id, me)
        r.setValue(String(version), forHTTPHeaderField: "X-Wisp-Version")
        guard Self.wholeNumber(try await answer(r, expect: 200)["version"]) == version else { throw AccountFault.unreadable }
    }

    // MARK: one request

    private func request(_ method: String, _ path: String, _ me: Me?) -> URLRequest {
        var r = URLRequest(url: path.isEmpty ? base : URL(string: base.absoluteString + path)!)
        r.httpMethod = method
        if let me {
            r.setValue(me.user, forHTTPHeaderField: "X-Wisp-User")
            r.setValue("Bearer " + me.session, forHTTPHeaderField: "Authorization")
        }
        return r
    }

    private func ask(_ method: String, _ path: String, _ me: Me? = nil, body: [String: String]? = nil, expect: Int = 200) async throws -> [String: Any] {
        var r = request(method, path, me)
        if let body {
            r.httpBody = try JSONSerialization.data(withJSONObject: body)
            r.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        return try await answer(r, expect: expect)
    }

    private func send(_ r: URLRequest) async throws -> (Data, HTTPURLResponse) {
        do {
            let (data, response) = try await session.data(for: r, delegate: self)
            guard let response = response as? HTTPURLResponse else { throw AccountFault.unreadable }
            return (data, response)
        } catch let fault as AccountFault { throw fault } catch {
            try Task.checkCancellation()
            throw AccountFault.offline
        }
    }

    private func answer(_ r: URLRequest, expect: Int) async throws -> [String: Any] {
        let (data, response) = try await send(r)
        guard response.statusCode == expect else { throw Self.fault(response.statusCode, data) }
        guard let m = try? JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw AccountFault.unreadable }
        return m
    }

    /// Anything but the expected status. Never a reason to remove something from this phone.
    private static func fault(_ status: Int, _ data: Data) -> AccountFault {
        let m = try? JSONSerialization.jsonObject(with: data) as? [String: Any]
        let words = (m?["error"] as? String).map { String($0.prefix(200)) } ?? "The server answered \(status)."
        let code = m?["code"] as? String
        switch status {
        case 401: return .loginAgain
        case 403 where code == "wrong": return .wrong(words)
        case 403 where m?["state"] != nil: return .notActive((m?["state"] as? String).flatMap(DeviceState.init))
        case 409 where code == "taken": return .taken(words)
        case 409: return wholeNumber(m?["version"]).map { .conflict($0) } ?? .unreadable
        case 413: return code == "full" ? .full(words) : .big(words)
        case 429: return .wait(words)
        default: return .refused(words)
        }
    }
}

// MARK: - Where the secrets are

/// What a logged-in phone holds of its account. In the Keychain only, on this phone only, in no backup.
struct AccountSecrets: Codable, Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    /// Also in the profiles' folder. The Keychain outlives a deleted app; the folder does not, so an item of an earlier
    /// install does not match and logs nobody in.
    var install: String
    var user: String
    /// Nil: logged out, but records on this phone are still sealed with a key that is here.
    var session: String?
    var data: Data?
    /// Keys of an account that these profiles were in before, while something here is sealed with them.
    var old: [Data] = []
    /// Until the user said they saved it.
    var recovery: Data?

    var description: String { "AccountSecrets" }
    var debugDescription: String { description }
    var keys: [Data] { [data].compactMap { $0 } + old }
}

struct AccountVault {
    var service = "app.wisp.account"

    /// The Keychain would not say. Not the same as "nothing there": nobody is logged out for it.
    struct Closed: Error { let status: OSStatus }

    private var item: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: "account"]
    }

    func load() throws -> AccountSecrets? {
        var q = item
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        switch SecItemCopyMatching(q as CFDictionary, &out) {
        case errSecSuccess: return (out as? Data).flatMap { try? JSONDecoder().decode(AccountSecrets.self, from: $0) }
        case errSecItemNotFound: return nil
        case let status: throw Closed(status: status)
        }
    }

    func save(_ s: AccountSecrets) throws {
        let value: [String: Any] = [kSecValueData as String: try JSONEncoder().encode(s),
                                    kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly]
        var status = SecItemUpdate(item as CFDictionary, value as CFDictionary)
        if status == errSecItemNotFound { status = SecItemAdd(item.merging(value) { a, _ in a } as CFDictionary, nil) }
        guard status == errSecSuccess else { throw AccountTrouble("The iPhone's Keychain did not take the login. Try again.") }
    }

    func clear() throws {
        let status = SecItemDelete(item as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Closed(status: status) }
    }
}
