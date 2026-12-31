import CryptoKit
import Foundation

/// A whole profile in one sealed file, to hand to someone else: cookies, site storage, history, device look and
/// proxy. Whoever opens it is signed in as the sender, so it only ever leaves the phone encrypted, and only when
/// the user asks. Same format as desktop (`src/share.rs`) and Android (`Share.kt`).
///
/// Sealed: "WSP1", 12 random bytes (the nonce), then AES-256-GCM of the JSON with "WSP1" as extra data. The key
/// is new for every share and exists only in the link after `#`, a part no browser sends to a server.
///
/// Everything read here was written by someone else: each part is checked, and what does not fit is dropped.
struct SharedProfile: Equatable, CustomStringConvertible, CustomDebugStringConvertible {
    static let linkStart = "https://browser.yashnas.xyz/p/#"
    /// The largest sealed profile the server takes.
    static let maxBytes = 6 * 1024 * 1024
    private static let magic = Data("WSP1".utf8)

    var name: String
    var cookies: [WebCookie] = []
    /// Site storage (localStorage) by origin, like "https://example.com".
    var storage: [String: [String: String]] = [:]
    var history: [Page] = []
    var lastURL: String?
    var pinned = false
    var lite = false
    var seed: [UInt8]?
    var proxy = ProxySpec()
    /// The sender's profile never goes direct, so the copy must not either, even if its proxy did not come along.
    var locked = false

    /// Never what is in it.
    var description: String { "SharedProfile(\(name), \(cookies.count) cookies)" }
    var debugDescription: String { description }

    /// The sites it signs you in to, for the receiver to read before saying yes: domains with a cookie, most cookies
    /// first, then those that only keep something in site storage, where many sites put the login.
    func sites() -> [String] {
        var count: [String: Int] = [:]
        func bare(_ host: String) -> String { host.hasPrefix("www.") ? String(host.dropFirst(4)) : host }
        for c in cookies { count[bare(c.domain), default: 0] += 1 }
        for (origin, items) in storage where !items.isEmpty {
            if let host = URLComponents(string: origin)?.host { count[bare(host), default: 0] += 0 }
        }
        return count.sorted { ($1.value, $0.key) < ($0.value, $1.key) }.map(\.key)
    }

    private struct Unreadable: Error {}

    init(name: String, cookies: [WebCookie] = [], storage: [String: [String: String]] = [:], history: [Page] = [], lastURL: String? = nil,
         pinned: Bool = false, lite: Bool = false, seed: [UInt8]? = nil, proxy: ProxySpec = ProxySpec(), locked: Bool = false) {
        self.name = name
        self.cookies = cookies
        self.storage = storage
        self.history = history
        self.lastURL = lastURL
        self.pinned = pinned
        self.lite = lite
        self.seed = seed
        self.proxy = proxy
        self.locked = locked
    }

    init(json data: Data) throws {
        guard let m = try JSONSerialization.jsonObject(with: data) as? [String: Any] else { throw Unreadable() }
        try self.init(fields: m)
    }

    /// Also what an account's record holds (see `ProfileRecord`).
    init(fields m: [String: Any]) throws {
        guard m["wisp"] as? String == "1" else { throw Unreadable() }
        func words(_ a: Any?) -> [String]? { (a as? [Any])?.map { $0 as? String ?? "" } }
        func rows(_ key: String) -> [[String]] { (m[key] as? [Any] ?? []).compactMap(words) }
        let flags = (m["flags"] as? String ?? "").split(separator: " ").map(String.init)
        var proxy = ProxySpec()
        if let f = words(m["proxy"]), f.count == 5, let kind = ProxyKind(rawValue: f[0]), kind != .none,
           case .success(let spec) = proxyForm(kind, f[1], f[2], f[3], f[4]) { proxy = spec }
        // One that this wisp cannot read is still a proxy: the profile must not go direct for it.
        let unread = proxy.kind == .none && !(m["proxy"] == nil || m["proxy"] is NSNull || words(m["proxy"])?.first == "none")
        var storage: [String: [String: String]] = [:]
        for site in m["storage"] as? [Any] ?? [] {
            guard let s = site as? [Any], let origin = s.first as? String, validOrigin(origin), s.count > 1 else { continue }
            var items: [String: String] = [:]
            for e in s[1] as? [Any] ?? [] {
                if let kv = e as? [Any], kv.count == 2, let k = kv[0] as? String, let v = kv[1] as? String { items[k] = v }
            }
            storage[origin] = items
        }
        let last = m["last_url"] as? String ?? ""
        let seed = m["seed"] as? String ?? ""
        self.init(
            name: (m["name"] as? String).flatMap { validName($0) ? $0 : nil } ?? "shared",
            cookies: Array(rows("cookies").compactMap(Self.cookie).prefix(cookiesMax)),
            storage: storage,
            history: Array(rows("history").filter { $0.count == 2 && $0[0].hasPrefix("http") }.map { Page(url: $0[0], title: $0[1]) }.prefix(200)),
            lastURL: (last.hasPrefix("http://") || last.hasPrefix("https://")) && last.count <= 8192 ? last : nil,
            pinned: flags.contains("pinned"),
            lite: flags.contains("lite"),
            seed: seed.range(of: "^[0-9a-f]{32}\\z", options: .regularExpression) == nil ? nil : stride(from: 0, to: 32, by: 2).map {
                UInt8(seed.dropFirst($0).prefix(2), radix: 16)!
            },
            proxy: proxy,
            locked: proxy.kind != .none || unread || flags.contains("lock"))
    }

    /// One row of "cookies", nil when it does not fit.
    static func cookie(_ f: [String]) -> WebCookie? {
        guard f.count == 6 else { return nil }
        let on = f[5].contains
        let c = WebCookie(name: f[0], value: f[1], domain: f[2], hostOnly: on("o"), path: f[3], expires: max(Int64(f[4]) ?? 0, 0),
                          secure: on("s"), httpOnly: on("h"), sameSite: on("l") ? "lax" : on("t") ? "strict" : on("n") ? "none" : "")
        return validCookie(c) ? c : nil
    }

    func json() throws -> Data { try JSONSerialization.data(withJSONObject: fields()) }

    func fields() -> [String: Any] {
        var m: [String: Any] = ["wisp": "1", "name": name, "from": "ios"]
        m["flags"] = [pinned ? "pinned" : nil, lite ? "lite" : nil, locked ? "lock" : nil].compactMap { $0 }.joined(separator: " ")
        if let lastURL { m["last_url"] = lastURL }
        if let seed { m["seed"] = seed.map { String(format: "%02x", $0) }.joined() }
        if proxy.kind != .none { m["proxy"] = [proxy.kind.rawValue, proxy.host, String(proxy.port), proxy.user, proxy.pass] }
        m["history"] = history.map { [$0.url, $0.title] }
        m["cookies"] = cookies.map { c in
            let flags = (c.secure ? "s" : "") + (c.httpOnly ? "h" : "") + (c.hostOnly ? "o" : "")
                + (["lax": "l", "strict": "t", "none": "n"][c.sameSite] ?? "")
            return [c.name, c.value, c.domain, c.path, String(c.expires), flags]
        }
        m["storage"] = storage.sorted { $0.key < $1.key }.map { [$0.key, $0.value.sorted { $0.key < $1.key }.map { [$0.key, $0.value] }] as [Any] }
        return m
    }

    func seal(key: Data) throws -> Data {
        let box = try AES.GCM.seal(json(), using: SymmetricKey(data: key), authenticating: Self.magic)
        return Self.magic + Data(box.nonce) + box.ciphertext + box.tag
    }

    /// The error is for the user to read.
    static func open(_ sealed: Data, key: Data) throws -> SharedProfile {
        guard (32...maxBytes).contains(sealed.count), sealed.prefix(4) == magic else { throw ShareProblem("That is not a shared wisp profile.") }
        let data = Data(sealed) // indices from 0
        let plain: Data
        do {
            let box = try AES.GCM.SealedBox(nonce: AES.GCM.Nonce(data: data[4..<16]), ciphertext: data[16..<(data.count - 16)], tag: data.suffix(16))
            plain = try AES.GCM.open(box, using: SymmetricKey(data: key), authenticating: magic)
        } catch {
            throw ShareProblem("The link is incomplete or was changed, so the profile cannot be opened. Ask for a new link.")
        }
        do {
            var profile = try SharedProfile(json: plain)
            if profile.storage.count > 500 {
                profile.storage = profile.storage.filter { !$0.value.isEmpty }
                let sites = profile.storage.keys.sorted().prefix(500)
                profile.storage = Dictionary(uniqueKeysWithValues: sites.map { ($0, profile.storage[$0]!) })
            }
            return profile
        } catch {
            throw ShareProblem("This profile was made by a wisp this version cannot read. Update wisp.")
        }
    }
}

/// Why a profile could not be shared or taken in.
struct ShareProblem: LocalizedError, Equatable {
    let message: String
    var errorDescription: String? { message }
    init(_ message: String) { self.message = message }
}

/// `http(s)://host[:port]`, all lowercase, nothing after it.
func validOrigin(_ s: String) -> Bool {
    s.range(of: "^https?://[a-z0-9._-]{1,253}(:[0-9]{1,5})?\\z", options: .regularExpression) != nil
}

/// The origin of a web page's address.
func originOf(_ url: String) -> String? {
    guard let u = URLComponents(string: url), let scheme = u.scheme?.lowercased(), let host = u.host?.lowercased() else { return nil }
    let origin = "\(scheme)://\(host)" + (u.port.map { ":\($0)" } ?? "")
    return validOrigin(origin) ? origin : nil
}

/// A share link taken apart: where the sealed profile waits, and the key that opens it.
struct ShareLinkParts: Equatable {
    let id: String
    let key: Data
}

func newShareKey() -> Data { SymmetricKey(size: .bits256).withUnsafeBytes { Data($0) } }

func shareLink(id: String, key: Data) -> String {
    let word = key.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    return SharedProfile.linkStart + id + "." + word
}

/// Every share link in `text`, each once, in the order they come.
func parseLinks(_ text: String) -> [ShareLinkParts] {
    let link = #/https://browser\.yashnas\.xyz/p/?#([A-Za-z0-9_-]{22})\.([A-Za-z0-9_-]{43})(?![A-Za-z0-9_-])/#
    var out: [ShareLinkParts] = []
    for m in text.matches(of: link) {
        let word = m.2.replacingOccurrences(of: "-", with: "+").replacingOccurrences(of: "_", with: "/") + "="
        guard let key = Data(base64Encoded: word), key.count == 32 else { continue }
        let parts = ShareLinkParts(id: String(m.1), key: key)
        if !out.contains(where: { $0.id == parts.id }) { out.append(parts) }
    }
    return out
}
