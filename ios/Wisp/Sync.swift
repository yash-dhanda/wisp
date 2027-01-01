import CryptoKit
import Foundation

// What the account keeps of a profile, what this phone remembers about it, and what a sync decides. No network here:
// the sync itself is in HubAccount.swift.

// MARK: - Records

private func words(_ a: Any?) -> [String]? {
    guard let a = a as? [Any] else { return nil }
    let s = a.compactMap { $0 as? String }
    return s.count == a.count ? s : nil
}

/// The same content gives the same mark, whatever order it came in and whoever wrote it.
private func markOf(_ fields: [String: Any]) -> String {
    func text(_ a: Any) -> String {
        (try? JSONSerialization.data(withJSONObject: a, options: [.sortedKeys, .fragmentsAllowed])).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
    var m = fields
    m["from"] = nil
    if let flags = m["flags"] as? String { m["flags"] = flags.split(separator: " ").sorted().joined(separator: " ") }
    if let cookies = m["cookies"] as? [Any] { m["cookies"] = cookies.map(text).sorted() }
    if let storage = m["storage"] as? [Any] {
        m["storage"] = storage.compactMap { site -> String? in
            guard let s = site as? [Any], s.count == 2, let items = s[1] as? [Any] else { return text(site) }
            return items.isEmpty ? nil : text([s[0], items.map(text).sorted()])
        }.sorted()
    }
    for key in ["cookies", "storage", "history"] where (m[key] as? [Any])?.isEmpty == true { m[key] = nil }
    if (m["flags"] as? String)?.isEmpty == true { m["flags"] = nil }
    return SHA256.hash(data: Data(text(m).utf8)).map { String(format: "%02x", $0) }.joined()
}

/// A profile as this phone has it now.
struct ProfileNow: @unchecked Sendable {
    var profile: SharedProfile
    /// The sites it shows with their ads.
    var ads: Set<String> = []
    /// The origins whose storage was read. What others hold is not known, so the record keeps what it had.
    var asked: Set<String> = []
}

/// A profile as its record holds it: the JSON of a shared profile, whole, with everything that another wisp put there and
/// this one does not know.
private func rowsFit(_ value: Any?, _ count: Int) -> Bool {
    guard let value else { return true }
    guard let rows = value as? [[String]] else { return false }
    return rows.allSatisfy { $0.count == count }
}

private func storageFits(_ value: Any?) -> Bool {
    guard let value else { return true }
    guard let sites = value as? [[Any]] else { return false }
    return sites.allSatisfy { $0.count == 2 && $0[0] is String && rowsFit($0[1], 2) }
}

struct ProfileRecord: @unchecked Sendable {
    private(set) var fields: [String: Any]
    let profile: SharedProfile

    init(json: Data) throws {
        guard json.count <= RecordFile.unpackedMaxBytes, let m = try JSONSerialization.jsonObject(with: json) as? [String: Any],
              m["name"] is String, (m["flags"] == nil || m["flags"] is String),
              rowsFit(m["cookies"], 6), rowsFit(m["history"], 2), storageFits(m["storage"]) else {
            throw AccountTrouble("That is not a profile.")
        }
        try self.init(m)
    }

    private init(_ fields: [String: Any]) throws {
        self.fields = fields
        profile = try SharedProfile(fields: fields)
    }

    /// One the account never had.
    init(new now: ProfileNow) throws {
        try self.init(["wisp": "1"])
        self = with(now)
    }

    var ads: Set<String> { Set((fields["ads_on"] as? String ?? "").split(whereSeparator: \.isNewline).map(String.init)) }
    var mark: String { markOf(fields) }
    func json() throws -> Data { try JSONSerialization.data(withJSONObject: fields) }

    /// This record with what changed on this phone. What did not change stays as it was written, and so does what this wisp
    /// cannot read: only the user's own change replaces it.
    func with(_ now: ProfileNow) -> ProfileRecord {
        var p = now.profile
        // WebKit does not say SameSite=None. The record may know, and without it a site's login can break elsewhere.
        let none = Set(profile.cookies.filter { $0.sameSite == "none" }.map { [$0.name, $0.domain, $0.path] })
        p.cookies = p.cookies.map { c in
            var c = c
            if c.sameSite.isEmpty && none.contains([c.name, c.domain, c.path]) { c.sameSite = "none" }
            return c
        }
        p.storage = p.storage.filter { !$0.value.isEmpty }.merging(profile.storage.filter { !now.asked.contains($0.key) }) { new, _ in new }
        let new = p.fields()
        var m = fields
        m["name"] = p.name
        m["from"] = "ios"
        if p.lastURL != profile.lastURL { m["last_url"] = p.lastURL }
        if p.seed != profile.seed, p.seed != nil, profile.seed != nil || m["seed"] == nil { m["seed"] = new["seed"] }
        if p.history != profile.history || m["history"] == nil { m["history"] = new["history"] }

        if p.proxy.kind != .none {
            if p.proxy != profile.proxy { m["proxy"] = new["proxy"] }
        } else if !p.locked { m["proxy"] = nil } // else there is one that cannot be read here

        var flags = (m["flags"] as? String ?? "").split(separator: " ").map(String.init)
        for (word, on, was) in [("pinned", p.pinned, profile.pinned), ("lite", p.lite, profile.lite), ("lock", p.locked, profile.locked)] where on != was {
            flags.removeAll { $0 == word }
            if on { flags.append(word) }
        }
        m["flags"] = flags.joined(separator: " ")

        func key(_ c: WebCookie) -> String { [c.domain, c.path, c.name].joined(separator: "\n") }
        if p.cookies.sorted(by: { key($0) < key($1) }) != profile.cookies.sorted(by: { key($0) < key($1) }) || m["cookies"] == nil {
            m["cookies"] = (new["cookies"] as? [Any] ?? []) + (m["cookies"] as? [Any] ?? []).filter { words($0).flatMap(SharedProfile.cookie) == nil }
        }
        if p.storage != profile.storage.filter({ !$0.value.isEmpty }) || m["storage"] == nil {
            m["storage"] = (new["storage"] as? [Any] ?? []) + (m["storage"] as? [Any] ?? []).filter { (($0 as? [Any])?.first as? String).map(validOrigin) != true }
        }
        if now.ads != ads { m["ads_on"] = now.ads.isEmpty ? nil : now.ads.sorted().joined(separator: "\n") }
        return (try? ProfileRecord(m)) ?? self
    }
}

/// What belongs to no profile: the bookmarks, the page new profiles start on (`home`) and the search engine (`search`),
/// as Android writes them.
struct CommonRecord: @unchecked Sendable {
    private(set) var fields: [String: Any] = ["wisp": "1"]
    private static func page(_ row: Any) -> Page? { words(row).flatMap { $0.count == 2 && $0[0].hasPrefix("http") ? Page(url: $0[0], title: $0[1]) : nil } }

    init() {}
    init(json: Data) throws {
        guard json.count <= RecordFile.unpackedMaxBytes, let m = try JSONSerialization.jsonObject(with: json) as? [String: Any],
              m["wisp"] as? String == "1", rowsFit(m["bookmarks"], 2) else { throw AccountTrouble("That is not wisp's.") }
        fields = m
    }

    var bookmarks: [Page] { (fields["bookmarks"] as? [Any] ?? []).compactMap(Self.page) }
    /// nil: new profiles start on search.
    var home: String? { (fields["home"] as? String).flatMap { $0.hasPrefix("http") ? $0 : nil } }
    /// `google` or `duckduckgo`; nil when no wisp has written it.
    var search: String? { fields["search"] as? String }
    var mark: String { markOf(fields) }
    func json() throws -> Data { try JSONSerialization.data(withJSONObject: fields) }

    func with(_ pages: [Page], home: String?, google: Bool) -> CommonRecord {
        var new = self
        if pages != bookmarks {
            new.fields["bookmarks"] = pages.map { [$0.url, $0.title] } + (fields["bookmarks"] as? [Any] ?? []).filter { Self.page($0) == nil }
        }
        if home != self.home { new.fields["home"] = home }
        // Left out, it means DuckDuckGo: nothing to write then.
        if google != (search == "google") { new.fields["search"] = google ? "google" : "duckduckgo" }
        return new
    }
}

// MARK: - Decisions

enum Pull: Equatable {
    case nothing, fetch
    /// It was deleted on another device.
    case remove
    /// The server has an older one than this phone has seen: nothing of it is taken.
    case older
}

/// `here`: the version of the profile on this phone, nil when there is none. `deleted`: the version the user deleted here.
func whatToPull(_ remote: RemoteRecord, here: Int?, deleted: Int?) -> Pull {
    let seen = here ?? deleted ?? 0
    if remote.version > seen { return !remote.gone ? .fetch : here != nil ? .remove : .nothing }
    return remote.version < seen && here != nil ? .older : .nothing
}

/// The version to send a profile as, nil when it is not this phone's turn. One the server does not list was never sent to this
/// account, or the server lost it: it is sent, never removed here.
func versionToSend(here: Int, _ remote: RemoteRecord?) -> Int? {
    guard let remote else { return 1 }
    return remote.version == here ? here + 1 : nil
}

/// Whether a profile may be removed from a phone that was replaced: only when the server took all of it. A 409 is not that.
func mayGo(version: Int, unsent: Bool, tooBig: Bool) -> Bool { version > 0 && !unsent && !tooBig }

/// Seconds until the next try after so many failures in a row.
func pauseAfter(_ failures: Int, beat: Double) -> Double { min(300, beat * pow(2, Double(min(max(failures - 1, 0), 10)))) }

/// `name`, or with a number when that is taken.
func freeName(_ name: String, taken: (String) -> Bool) -> String {
    var free = name, n = 2
    while taken(free) {
        free = "\(name.prefix(58))-\(n)"
        n += 1
    }
    return free
}

// MARK: - On disk

/// A profile that could not be synced, and why.
struct Unsynced: Codable, Equatable, Identifiable {
    var name: String
    var why: String
    var id: String { name }
}

/// What this phone knows of its account, next to the profiles. Nothing secret.
struct AccountNote: Codable, Equatable {
    /// See `AccountSecrets.install`.
    var install = ""
    var user = ""
    /// The account's profiles are here: from now on wisp opens without asking the server.
    var ready = false
    /// The user logged out and said yes to all that goes. Finished at the next start if wisp was stopped half way.
    var leaving = false
    /// Another device took over.
    var moved: OtherDevice?
    /// What this phone still has because the account does not, and why.
    var kept: [Unsynced] = []
    /// Logged in, and the records here are not looked through yet: some may be of another data key.
    var sorting = false
    var synced: Date?
    /// Records of profiles the user deleted here, and their versions, until the server knows.
    var deleted: [String: Int] = [:]
    /// The bookmarks, the start page or the search engine changed since the last backup.
    var marks = false
}

/// In a profile's folder: `account_id`, the name of its record, which a rename keeps. `account_record`: the version that this
/// phone and the server agree on, sealed as the server has it. `account_sending`: one on its way, so that an answer that got
/// lost is recognised. And the flags below.
extension Profiles {
    /// Its cookies and site storage are still in `account_record`. They go to WebKit when it is first opened.
    static let waiting = "account_waiting"
    /// It has changes that the server did not take yet.
    static let used = "account_used"
    /// It was awake at the last sync, so it may have changed after that, but nothing says so.
    static let awake = "account_awake"
    /// It is too big to send.
    static let big = "account_big"
    /// Where a profile from the account is made, out of sight, so that there is never half of one.
    static let incoming = ".incoming"

    private func file(_ name: String, _ file: String) -> URL { root.appendingPathComponent(name, isDirectory: true).appendingPathComponent(file) }
    private var noteFile: URL { root.appendingPathComponent(".account") }
    private func commonFile(_ sending: Bool) -> URL { root.appendingPathComponent(sending ? ".account_common_sending" : ".account_common") }

    func note() -> AccountNote? { (try? Data(contentsOf: noteFile)).flatMap { try? JSONDecoder().decode(AccountNote.self, from: $0) } }
    func saveNote(_ note: AccountNote) throws { try JSONEncoder().encode(note).write(to: noteFile, options: .atomic) }

    func accountID(_ name: String) -> String? {
        guard exists(name), let id = try? String(contentsOf: file(name, "account_id"), encoding: .utf8), RecordFile.validID(id) else { return nil }
        return id
    }

    /// Its id, made now if it has none. On the disk before anything of the profile is sent.
    func needAccountID(_ name: String) throws -> String {
        if let id = accountID(name) { return id }
        guard exists(name) else { throw Failure.badName }
        let id = RecordFile.newID()
        try setAccountID(name, id)
        return id
    }

    func setAccountID(_ name: String, _ id: String?) throws {
        let f = file(name, "account_id")
        if let id { return try Data(id.utf8).write(to: f, options: .atomic) }
        try remove(f)
    }

    /// The profile whose record is `id`.
    func named(_ id: String) -> String? { names().first { accountID($0) == id } }

    private func remove(_ f: URL) throws {
        if FileManager.default.fileExists(atPath: f.path) { try FileManager.default.removeItem(at: f) }
    }

    private func recordFile(_ name: String?, sending: Bool) -> URL {
        name.map { file($0, sending ? "account_sending" : "account_record") } ?? commonFile(sending)
    }

    /// `name` nil: the record of what belongs to no profile.
    func record(_ name: String?, sending: Bool = false) -> RecordFile? {
        (try? Data(contentsOf: recordFile(name, sending: sending))).flatMap(RecordFile.init(bytes:))
    }

    func saveRecord(_ name: String?, _ record: RecordFile, sending: Bool = false) throws {
        try record.bytes.write(to: recordFile(name, sending: sending), options: .atomic)
    }

    func dropRecord(_ name: String?, sending: Bool = false) throws { try remove(recordFile(name, sending: sending)) }

    /// The server took what was on its way. One step on the disk.
    func sent(_ name: String?) throws {
        let from = recordFile(name, sending: true), to = recordFile(name, sending: false)
        guard Darwin.rename(from.path, to.path) == 0 else { throw CocoaError(.fileWriteUnknown) }
    }

    /// The version of a profile that the server is known to have, 0 for none. Reads the first line only.
    func version(_ name: String?, sending: Bool = false) -> Int {
        guard let h = try? FileHandle(forReadingFrom: recordFile(name, sending: sending)) else { return 0 }
        defer { try? h.close() }
        guard let start = try? h.read(upToCount: 80), let end = start.firstIndex(of: 10), let head = RecordFile.head(start[..<end]),
              head.id == (name.map(accountID) ?? RecordFile.common) else { return 0 }
        return head.version
    }

    /// Origins whose storage WebKit did not take. That it holds nothing of theirs says nothing about the record then.
    func unplaced(_ name: String) -> Set<String> {
        Set(((try? String(contentsOf: file(name, "account_unplaced"), encoding: .utf8)) ?? "").split(separator: "\n").map(String.init))
    }

    func setUnplaced(_ name: String, _ origins: Set<String>) throws {
        let f = file(name, "account_unplaced")
        if origins.isEmpty { try remove(f) } else { try origins.sorted().joined(separator: "\n").write(to: f, atomically: true, encoding: .utf8) }
    }

    /// Every bit of the account but the last record, which has what only other wisps know.
    func forgetAccount(_ name: String) throws {
        try setAccountID(name, nil)
        try dropRecord(name, sending: true)
        for flag in [Self.used, Self.awake, Self.big] { setFlag(name, flag, false) }
    }
}
