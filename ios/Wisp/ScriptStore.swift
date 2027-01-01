import Foundation

let scriptMaxBytes = 2 * 1024 * 1024
let valuesMaxChars = 1024 * 1024

/// An installed script. `off` are the profiles it is switched off in.
struct UserScript: Equatable, Identifiable {
    let id: String
    var meta: ScriptMeta
    var source: String
    /// The @require files, joined, run before the script in its scope.
    var required: String
    var enabled: Bool
    var off: Set<String>
    /// Where it was installed from, or "" when pasted.
    var sourceUrl: String
    /// The @resource files, from `UserscriptJS.resources`; "" for none.
    var resources = ""
}

/// The userscripts, shared by every profile, in one folder: `index` (one line per script: id, enabled, the profiles it is off
/// in, where it came from), `<id>.user.js`, `<id>.req` and `<id>.res`. The same layout as Android's.
final class ScriptStore {
    private let root: URL
    private var scripts: [UserScript] = []
    /// Lines of the index whose script is there and could not be read: they stay in it.
    private var unread: [String] = []
    /// The index itself could not be read: it is not written over.
    private var closed = false
    private var tokens: [String: String] = [:] // per script, made this run, never written to disk

    struct Refused: LocalizedError {
        let errorDescription: String?
    }

    init(root: URL) {
        self.root = root
        do { _ = try readKept(file("index")) } catch { closed = true }
        for line in (read("index") ?? "").split(separator: "\n") {
            let p = line.split(separator: "\t", omittingEmptySubsequences: false).map(String.init)
            guard p.count == 4, p[0].range(of: "^[0-9a-f]{12}\\z", options: .regularExpression) != nil else { continue }
            do { _ = (try readKept(file("\(p[0]).user.js")), try readKept(file("\(p[0]).req")), try readKept(file("\(p[0]).res"))) } catch {
                unread.append(String(line))
                continue
            }
            guard let source = read("\(p[0]).user.js"), let meta = parseMetadata(source) else { continue }
            scripts.append(UserScript(id: p[0], meta: meta, source: source, required: read("\(p[0]).req") ?? "", enabled: p[1] != "0",
                                      off: Set(p[2].split(separator: ",").map(String.init).filter(validName)), sourceUrl: p[3],
                                      resources: read("\(p[0]).res") ?? ""))
        }
    }

    private func file(_ name: String) -> URL { root.appendingPathComponent(name) }
    private func read(_ name: String) -> String? { try? String(contentsOf: file(name), encoding: .utf8) }
    private func write(_ name: String, _ text: String) throws {
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try text.write(to: file(name), atomically: true, encoding: .utf8)
    }

    private func saveIndex() {
        if closed { return }
        let lines = scripts.map { s in
            [s.id, s.enabled ? "1" : "0", s.off.sorted().joined(separator: ","), s.sourceUrl.filter { !"\t\r\n".contains($0) }].joined(separator: "\t")
        } + unread.filter { line in !scripts.contains { line.hasPrefix($0.id) } }
        try? write("index", lines.joined(separator: "\n"))
    }

    func list() -> [UserScript] { scripts }
    func get(_ id: String) -> UserScript? { scripts.first { $0.id == id } }

    /// The scripts that run in `profile`.
    func active(for profile: String) -> [UserScript] { scripts.filter { $0.enabled && !$0.off.contains(profile) } }

    /// The one with the same @name and @namespace: installing over it is an update.
    func same(as meta: ScriptMeta) -> UserScript? { scripts.first { $0.meta.name == meta.name && $0.meta.namespace == meta.namespace } }

    func token(for id: String) -> String {
        if let t = tokens[id] { return t }
        var gen = SystemRandomNumberGenerator()
        let t = (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &gen)) }.joined()
        tokens[id] = t
        return t
    }

    /// The script a token belongs to, if it is still switched on for `profile`.
    func script(token: String, profile: String) -> UserScript? {
        guard let id = tokens.first(where: { $0.value == token })?.key else { return nil }
        return active(for: profile).first { $0.id == id }
    }

    /// Add a script, or replace the one with the same name and namespace (keeping its switches). Throws with the reason.
    @discardableResult
    func install(_ source: String, required: String, sourceUrl: String, resources: String = "") throws -> UserScript {
        guard let meta = parseMetadata(source) else { throw Refused(errorDescription: "There is no ==UserScript== block.") }
        guard source.utf8.count <= scriptMaxBytes else { throw Refused(errorDescription: "The script is over 2 MB.") }
        guard required.utf8.count <= 2 * scriptMaxBytes else { throw Refused(errorDescription: "The @require files are over 4 MB.") }
        guard resources.utf8.count <= 3 * scriptMaxBytes else { throw Refused(errorDescription: "The @resource files are over 4 MB.") }
        let old = same(as: meta)
        var gen = SystemRandomNumberGenerator()
        let id = old?.id ?? (0..<6).map { _ in String(format: "%02x", UInt8.random(in: 0...255, using: &gen)) }.joined()
        try write("\(id).user.js", source)
        if required.isEmpty { try? FileManager.default.removeItem(at: file("\(id).req")) } else { try write("\(id).req", required) }
        if resources.isEmpty { try? FileManager.default.removeItem(at: file("\(id).res")) } else { try write("\(id).res", resources) }
        let s = UserScript(id: id, meta: meta, source: source, required: required, enabled: old?.enabled ?? true, off: old?.off ?? [],
                           sourceUrl: sourceUrl.isEmpty ? old?.sourceUrl ?? "" : sourceUrl, resources: resources)
        if let i = scripts.firstIndex(where: { $0.id == id }) { scripts[i] = s } else { scripts.append(s) }
        saveIndex()
        return s
    }

    private func change(_ id: String, _ edit: (inout UserScript) -> Void) {
        guard let i = scripts.firstIndex(where: { $0.id == id }) else { return }
        edit(&scripts[i])
        saveIndex()
    }

    func setEnabled(_ id: String, _ on: Bool) { change(id) { $0.enabled = on } }
    func setOff(_ id: String, _ profile: String, _ off: Bool) {
        change(id) { if off { $0.off.insert(profile) } else { $0.off.remove(profile) } }
    }

    func remove(_ id: String) {
        guard get(id) != nil else { return }
        scripts.removeAll { $0.id == id }
        tokens[id] = nil
        for ext in ["user.js", "req", "res"] { try? FileManager.default.removeItem(at: file("\(id).\(ext)")) }
        saveIndex()
    }

    func renameProfile(_ old: String, _ new: String) {
        for s in scripts where s.off.contains(old) { change(s.id) { $0.off.remove(old); $0.off.insert(new) } }
    }

    func forgetProfile(_ name: String) {
        for s in scripts where s.off.contains(name) { setOff(s.id, name, false) }
    }
}

/// One script's saved values in one profile: keys with the JSON the script's own JSON.stringify made, at most
/// `valuesMaxChars` in all. Kept in the profile's folder, never in the page's storage.
struct ScriptValues {
    private let file: URL
    private(set) var all: [String: String] = [:]
    /// The file is there and could not be read: it is not written over.
    private var closed = false

    init(file: URL) {
        self.file = file
        do {
            if let data = try readKept(file) { all = (try? JSONDecoder().decode([String: String].self, from: data)) ?? [:] }
        } catch { closed = true }
    }

    /// False when the value would take the script over its limit.
    @discardableResult
    mutating func set(_ key: String, _ value: String) -> Bool {
        let used = all.reduce(0) { $1.key == key ? $0 : $0 + $1.key.utf16.count + $1.value.utf16.count }
        guard !closed, used + key.utf16.count + value.utf16.count <= valuesMaxChars else { return false }
        all[key] = value
        write()
        return true
    }

    mutating func delete(_ key: String) {
        if !closed, all.removeValue(forKey: key) != nil { write() }
    }

    /// Never makes a profile's folder: a deleted profile stays deleted.
    private func write() {
        let dir = file.deletingLastPathComponent()
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: dir.deletingLastPathComponent().path, isDirectory: &isDir), isDir.boolValue else { return }
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
        try? JSONEncoder().encode(all).write(to: file, options: .atomic)
    }
}
