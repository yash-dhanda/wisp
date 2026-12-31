import Foundation

/// The small files of a profile that go into a file as they are, those that Android has.
private let settingFiles = ["zoom", "ua", "lang", "tz", "tz_auto", "rtc", "geo"]

/// Whether what a file says for a setting is something a wisp would have written: the checks of Android's Look.kt.
private func fits(_ setting: String, _ v: String) -> Bool {
    func matches(_ pattern: String) -> Bool { v.range(of: "^(?:\(pattern))\\z", options: .regularExpression) != nil }
    func zone() -> Bool { matches("[A-Za-z_]+(/[A-Za-z0-9_+-]+){0,2}") && TimeZone(identifier: v) != nil }
    switch setting {
    case "zoom": return Int(v).map { (50...300).contains($0) && $0 != 100 } == true
    case "ua": return ["chrome", "windows", "linux"].contains(v)
    case "lang": return matches("[a-z]{2,3}(-[A-Za-z]{2,4})?")
    case "tz": return v == "auto" || zone()
    case "tz_auto": return zone()
    case "rtc": return v == "off"
    case "geo":
        let at = v.split(separator: ",").compactMap { Double($0) }
        return matches("-?[0-9]{1,2}(\\.[0-9]{1,6})?,-?[0-9]{1,3}(\\.[0-9]{1,6})?") && at.count == 2 && abs(at[0]) <= 90 && abs(at[1]) <= 180
    default: return false
    }
}

extension Hub {
    func exportFile(_ name: String) throws -> Data {
        ProfileFile.zip(try fileEntries(name))
    }

    func exportFileWithLogins(_ name: String) async throws -> Data {
        let shared = try await pack(name, ShareChoice(history: false, proxy: false))
        let logins = try shared.json()
        guard logins.count <= SharedProfile.maxBytes else { throw ShareProblem("This profile holds more than 6 MB of logins.") }
        let chunks = stride(from: 0, to: logins.count, by: ProfileFile.entryMax).enumerated().map { number, start in
            ("logins.\(number)", Data(logins[start..<min(start + ProfileFile.entryMax, logins.count)]))
        }
        return ProfileFile.zip(try fileEntries(name) + chunks)
    }

    private func fileEntries(_ name: String) throws -> [(String, Data)] {
        guard profiles.exists(name) else { throw ProxyProblem("No profile named \(name).") }
        let folder = profiles.root.appendingPathComponent(name, isDirectory: true)
        var out = [("name", Data(name.utf8)), ("fp_seed", Data(try profiles.fingerprintSeed(name)))]
        func add(_ entry: String, _ text: String) { out.append((entry, Data(text.utf8))) }
        if let url = addressNow(name) ?? profiles.lastUrl(name) { add("last_url", url) }
        var history = ""
        for page in historyNow(name) { // newest first: what does not fit is the oldest
            let line = (history.isEmpty ? "" : "\n") + page.url + "\t" + page.title.split(whereSeparator: \.isWhitespace).joined(separator: " ")
            guard history.utf8.count + line.utf8.count <= ProfileFile.entryMax else { break }
            history += line
        }
        if !history.isEmpty { add("history", history) }
        for f in settingFiles {
            if let data = try? Data(contentsOf: folder.appendingPathComponent(f)), data.count <= 64 { out.append((f, data)) }
        }
        for flag in [Profiles.pinned, Profiles.lite] where profiles.flag(name, flag) { add(flag, "") }
        if proxies.isProxied(name) {
            add(ProxyStore.lock, "")
            if let p = try? proxies.load(name), p.kind != .none { add("proxy", [p.kind.rawValue, p.host, String(p.port), p.user].joined(separator: "\t")) }
        }
        return out
    }

    func importFileWithLogins(_ file: Data) async throws -> String {
        let entries = try ProfileFile.entries(file)
        let parts = entries.keys.filter { $0.hasPrefix("logins.") }
        guard !parts.isEmpty else { return try importFile(file) }
        guard parts.count <= 6 else { throw ProfileFile.Bad() }
        var json = Data()
        for index in 0..<parts.count {
            guard let part = entries["logins.\(index)"] else { throw ProfileFile.Bad() }
            json.append(part)
        }
        let logins = try SharedProfile(json: json)
        let name = try importSettings(entries, locked: logins.locked)
        do {
            try await placeLogins(logins, in: name)
        } catch {
            remove(name)
            throw error
        }
        noticeNew(name)
        say("Imported \(name) with its logins.")
        return name
    }

    /// Make a profile from a file written by `exportFile` or by Android, with nothing loaded. Returns its name.
    @discardableResult
    func importFile(_ file: Data) throws -> String {
        let got = try ProfileFile.entries(file)
        let name = try importSettings(got)
        noticeNew(name)
        let proxyNote = proxy(of: name).map { $0.kind != .none } == true ? " Its proxy needs the password again (Proxy)." : ""
        say("Imported as \(name). It starts signed out." + proxyNote)
        return name
    }

    private func importSettings(_ got: [String: Data], locked: Bool = false) throws -> String {
        guard mayOpen else { throw AccountTrouble("log in to wisp first.") }
        guard got["fp_seed"] != nil || got["name"] != nil else { throw ProfileFile.Bad() }
        func text(_ entry: String) -> String {
            got[entry].map { String(decoding: $0, as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines) } ?? ""
        }
        let name = freeName(validName(text("name")) ? text("name") : "imported", taken: profiles.exists)
        var proxy = ProxySpec()
        let f = (got["proxy"].map { String(decoding: $0, as: UTF8.self) } ?? "").split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
        if f.count == 4, let kind = ProxyKind(rawValue: f[0]), kind != .none, case .success(let spec) = proxyForm(kind, f[1], f[2], f[3], "") { proxy = spec }
        do {
            try profiles.create(name)
            // First: a profile that never went direct must not start to, even when its proxy cannot be set here.
            if locked || got[ProxyStore.lock] != nil || got["proxy"] != nil {
                profiles.setFlag(name, ProxyStore.lock, true)
                guard profiles.flag(name, ProxyStore.lock) else { throw ProxyProblem("Could not save the proxy.") }
            }
            if let seed = got["fp_seed"], seed.count == 16 { try profiles.setFingerprintSeed(name, [UInt8](seed)) }
            let folder = profiles.root.appendingPathComponent(name, isDirectory: true)
            if let history = got["history"] {
                try history.write(to: folder.appendingPathComponent("history"), options: .atomic)
                profiles.saveHistory(name, Array(profiles.history(name).prefix(200))) // through the parser, which drops bad lines
            }
            profiles.setLastUrl(name, text("last_url"))
            for s in settingFiles where fits(s, text(s)) { try Data(text(s).utf8).write(to: folder.appendingPathComponent(s), options: .atomic) }
            for flag in [Profiles.pinned, Profiles.lite] where got[flag] != nil { profiles.setFlag(name, flag, true) }
        } catch {
            remove(name)
            throw error
        }
        if proxy.kind != .none {
            do {
                try proxies.save(name, proxy)
            } catch {
                remove(name)
                throw error
            }
        }
        return name
    }
}
