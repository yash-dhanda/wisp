import CryptoKit
import Foundation

/// The account server (site/worker/account.js) in the test's own process, with the same rules, for what the real one never
/// does: odd answers, answers that get lost, and time that a test moves.
final class AccountServer: @unchecked Sendable {
    struct Session { var state: String; var device: String; var at: Double; var seen: Double; var order: Int }
    struct Record { var version: Int; var bytes: Data; var gone = false }
    struct Account {
        var auth: String, recovery: String, wrapped: String, wrappedRecovery: String
        var sessions: [String: Session] = [:]
        var records: [String: Record] = [:]
    }
    struct Reply { var status = 200; var body = Data(); var version: Int? }
    /// What to do with a request instead of answering it as the server would.
    enum Trick {
        case answer(Int, String)
        /// The connection breaks before it is read, or after it was done.
        case breakBefore, breakAfter
        /// No answer at all.
        case hang
        /// Half of the right answer, then the end.
        case half
        case redirect(String)
        /// The connection breaks now, and the request is done only when `arrive` is called: it comes late.
        case late
        /// This instead, byte for byte: an old answer, or another record's.
        case reply(Reply)
    }

    private var server: LocalServer!
    private let lock = NSLock()
    private var accounts: [String: Account] = [:]
    private var clock = 0.0, count = 0
    private var log: [String] = [], heads: [String] = []
    private var trick: (@Sendable (String) -> Trick?)?
    private var held: [() -> Void] = []

    var url: URL { URL(string: "http://127.0.0.1:\(server.port)/api/account")! }
    /// "PUT /records/<id>", in order.
    var asked: [String] { lock.withLock { log } }
    var headers: [String] { lock.withLock { heads } }
    func forget() { lock.withLock { log = []; heads = [] } }
    /// Called with "METHOD /path" for each request; nil answers as the server does.
    func play(_ t: (@Sendable (String) -> Trick?)?) { lock.withLock { trick = t } }
    func pass(_ seconds: Double) { lock.withLock { clock += seconds * 1000 } }
    func account(_ user: String) -> Account? { lock.withLock { accounts[user] } }
    /// The requests that were held back come in now.
    func arrive() { lock.withLock { held.forEach { $0() }; held = [] } }
    func change(_ user: String, _ work: (inout Account?) -> Void) { lock.withLock { work(&accounts[user]) } }

    init() throws {
        server = try LocalServer { [weak self] w in
            while let self {
                let head = try await w.head()
                guard head.hasSuffix("\r\n\r\n") else { return }
                let lines = head.components(separatedBy: "\r\n")
                var h: [String: String] = [:]
                for l in lines.dropFirst() { if let c = l.firstIndex(of: ":") { h[l[..<c].lowercased()] = l[l.index(after: c)...].trimmingCharacters(in: .whitespaces) } }
                let body = try await w.take(Int(h["content-length"] ?? "0") ?? 0)
                let first = lines[0].split(separator: " ").map(String.init)
                let path = String(first[1].dropFirst("/api/account".count))
                let what = first[0] + " " + path
                let trick = self.lock.withLock { self.log.append(what); self.heads.append(head); return self.trick }?(what)
                switch trick {
                case .breakBefore: return
                case .hang: try await Task.sleep(for: .seconds(60)); return
                case .answer(let status, let text): try await Self.send(w, Reply(status: status, body: Data(text.utf8)))
                case .redirect(let to): try await w.write("HTTP/1.1 302 Found\r\nLocation: \(to)\r\nContent-Length: 0\r\n\r\n")
                case .breakAfter: _ = self.lock.withLock { self.answer(first[0], path, h, body) }; return
                case .half:
                    let r = self.lock.withLock { self.answer(first[0], path, h, body) }
                    try await Self.send(w, Reply(status: r.status, body: r.body.prefix(r.body.count / 2), version: r.version))
                case .late:
                    self.lock.withLock { self.held.append { [unowned self] in _ = self.answer(first[0], path, h, body) } }
                    return
                case .reply(let r): try await Self.send(w, r)
                case nil: try await Self.send(w, self.lock.withLock { self.answer(first[0], path, h, body) })
                }
            }
        }
    }

    func stop() { server.stop() }

    private static func send(_ w: Wire, _ r: Reply) async throws {
        var head = "HTTP/1.1 \(r.status) X\r\nContent-Type: application/json\r\nContent-Length: \(r.body.count)\r\n"
        if let v = r.version { head += "X-Wisp-Version: \(v)\r\n" }
        try await w.write(Data((head + "\r\n").utf8) + r.body)
    }

    // MARK: the rules

    private func json(_ m: [String: Any], _ status: Int = 200) -> Reply { Reply(status: status, body: try! JSONSerialization.data(withJSONObject: m)) }
    private func no(_ status: Int, _ words: String, _ more: [String: Any] = [:]) -> Reply { json(more.merging(["error": words]) { a, _ in a }, status) }

    private func newToken() -> String {
        Data((0..<32).map { _ in UInt8.random(in: 0...255) }).base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
    }

    private func one(_ a: Account, _ state: String) -> String? { a.sessions.first { $0.value.state == state }?.key }

    private func promote(_ a: inout Account, _ id: String) {
        if let was = one(a, "active") { a.sessions[was]!.state = "replaced"; a.sessions[was]!.at = clock }
        a.sessions[id]!.state = "active"
        a.sessions[id]!.at = clock
    }

    /// A new password, by the old one or the recovery code: every session but `but` is out, and nothing more is saved by it.
    private func shutOut(_ a: inout Account, but: String = "") {
        for id in a.sessions.keys where id != but { a.sessions[id]!.state = "shut" }
    }

    private func settle(_ a: inout Account) {
        guard let w = one(a, "waiting") else { return }
        if a.sessions[w]!.at + 40_000 <= clock || one(a, "active") == nil { promote(&a, w) }
    }

    private func describe(_ a: Account, _ id: String) -> [String: Any] {
        var state = a.sessions[id]!.state
        if state == "shut" { state = "replaced" }
        let next = one(a, "waiting")
        if state == "active", next != nil { state = "handover" }
        let other = state == "handover" ? next : state == "active" ? nil : one(a, "active")
        return ["state": state, "other": other.map { ["device": a.sessions[$0]!.device, "at": a.sessions[$0]!.at] as [String: Any] } ?? NSNull()]
    }

    private func enter(_ a: inout Account, _ device: String) -> Reply {
        settle(&a)
        let token = newToken()
        count += 1
        if let w = one(a, "waiting") { a.sessions[w]!.state = "replaced" }
        var wait = false
        if let active = one(a, "active") {
            wait = a.sessions[active]!.seen > clock - 45_000
            if !wait { a.sessions[active]!.state = "replaced"; a.sessions[active]!.at = clock }
        }
        a.sessions[token] = Session(state: wait ? "waiting" : "active", device: device, at: clock, seen: clock, order: count)
        return json(describe(a, token).merging(["session": token, "wrapped": a.wrapped]) { x, _ in x })
    }

    private func answer(_ method: String, _ path: String, _ h: [String: String], _ body: Data) -> Reply {
        let m = (try? JSONSerialization.jsonObject(with: body) as? [String: String]) ?? [:]
        let wrong = no(403, "The username or password is not right.", ["code": "wrong"])
        if method == "POST", ["/new", "/login", "/recover/open", "/recover"].contains(path) {
            guard let user = m["user"] else { return no(400, "wisp could not read that request.") }
            if path == "/new" {
                if accounts[user] != nil { return no(409, "That username is taken.", ["code": "taken"]) }
                var a = Account(auth: m["auth"]!, recovery: m["recovery_auth"]!, wrapped: m["wrapped"]!, wrappedRecovery: m["wrapped_recovery"]!)
                let token = newToken()
                a.sessions[token] = Session(state: "active", device: m["device"]!, at: clock, seen: clock, order: 0)
                accounts[user] = a
                return json(["session": token], 201)
            }
            guard var a = accounts[user] else { return wrong }
            defer { accounts[user] = a }
            if path == "/login" { return a.auth == m["auth"] ? enter(&a, m["device"]!) : wrong }
            guard a.recovery == m["recovery_auth"] else { return no(403, "The username or recovery code is not right.", ["code": "wrong"]) }
            if path == "/recover/open" { return json(["wrapped_recovery": a.wrappedRecovery]) }
            a.auth = m["auth"]!
            a.wrapped = m["wrapped"]!
            shutOut(&a)
            return enter(&a, m["device"]!)
        }
        let user = h["x-wisp-user"] ?? "", token = String((h["authorization"] ?? "").dropFirst(7))
        guard var a = accounts[user] else { return no(401, "Log in again.") }
        settle(&a)
        guard a.sessions[token] != nil else { return no(401, "Log in again.") }
        a.sessions[token]!.seen = clock
        var erased = false
        defer { accounts[user] = erased ? nil : a }
        let state = describe(a, token)["state"] as! String
        let works = state == "active" || state == "handover"
        if method == "PUT", a.sessions[token]!.state == "shut" { return no(409, "The password was changed. Log in again to save this.", ["version": 0]) }
        switch (method, path) {
        case ("GET", "/state"): return json(describe(a, token))
        case ("POST", "/now") where state != "replaced":
            if state == "waiting" { promote(&a, token) }
            return json(describe(a, token))
        case ("POST", "/release"):
            if state == "handover" { promote(&a, one(a, "waiting")!) } else { a.sessions[token] = nil }
            return json([:])
        case ("DELETE", ""):
            guard works else { return no(403, "You logged in on another device.", ["state": state]) }
            guard a.auth == m["auth"] else { return wrong }
            erased = true
            return json([:])
        default: break
        }
        let id = path.hasPrefix("/records/") ? String(path.dropFirst(9)) : nil
        let version = Int(h["x-wisp-version"] ?? "") ?? 0
        if method == "PUT", let id, works || state == "replaced" {
            let old = a.records[id]
            if !works, old != nil { return no(403, "You logged in on another device.", ["state": "replaced"]) }
            if body.count > 6 * 1024 * 1024 { return no(413, "This profile is too big to sync (6 MB at most).", ["code": "big"]) }
            if version != (old?.version ?? 0) + 1 { return no(409, "Another version was saved first.", ["version": old?.version ?? 0]) }
            a.records[id] = Record(version: version, bytes: body)
            return json(["version": version])
        }
        guard works else { return no(403, "Not now.", describe(a, token)) }
        switch method {
        case "POST" where path == "/password":
            guard a.auth == m["old_auth"] else { return wrong }
            a.auth = m["auth"]!
            a.wrapped = m["wrapped"]!
            shutOut(&a, but: token)
            return json([:])
        case "GET" where path == "/records":
            return json(["records": a.records.sorted { $0.key < $1.key }.map { ["id": $0.key, "version": $0.value.version, "size": $0.value.bytes.count, "at": 0, "gone": $0.value.gone] as [String: Any] }])
        case "GET":
            guard let id, let r = a.records[id], !r.gone else { return no(404, "Not found") }
            return Reply(body: r.bytes, version: r.version)
        case "DELETE":
            guard let id, let r = a.records[id] else { return no(404, "Not found") }
            if r.gone { return json(["version": r.version]) }
            if version != r.version + 1 { return no(409, "Another version was saved first.", ["version": r.version]) }
            a.records[id] = Record(version: version, bytes: Data(), gone: true)
            return json(["version": version])
        default: return no(404, "Not found")
        }
    }
}
