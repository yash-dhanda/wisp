import Foundation
import Network

/// A stand-in for the share store (`site/worker/share.js`): holds sealed bytes, hands them out once.
final class ShareServer {
    private let listener: NWListener
    private let lock = NSLock()
    private var held: [String: (bytes: Data, revoke: String)] = [:]
    private var reserved: [String: String] = [:]
    private var finished: [String: String] = [:]
    private var made = 0, asked = 0, allow = Int.max, refuse = 0
    private var lifetimes: [String] = []

    var port: Int { Int(listener.port!.rawValue) }
    var count: Int { lock.withLock { held.count } }
    /// How many times a link was asked for, refused or not.
    var posts: Int { lock.withLock { asked } }
    var hours: [String] { lock.withLock { lifetimes } }
    /// Answer 429 to the next `n` requests for a link.
    func refuseNext(_ n: Int) { lock.withLock { refuse = n } }
    /// Make at most `n` links, then answer 429.
    func makeAtMost(_ n: Int) { lock.withLock { allow = n } }

    init() throws {
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { [weak self] c in
            c.start(queue: .global())
            self?.read(c, Data())
        }
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
    }

    deinit { listener.cancel() }

    private func read(_ c: NWConnection, _ so_far: Data) {
        c.receive(minimumIncompleteLength: 1, maximumLength: 1 << 20) { [weak self] data, _, ended, error in
            guard let self else { return c.cancel() }
            let all = so_far + (data ?? Data())
            if let end = all.range(of: Data("\r\n\r\n".utf8)) {
                let lines = String(decoding: all[..<end.lowerBound], as: UTF8.self).components(separatedBy: "\r\n")
                var headers: [String: String] = [:]
                for line in lines.dropFirst() {
                    let kv = line.split(separator: ":", maxSplits: 1)
                    if kv.count == 2 { headers[kv[0].lowercased()] = kv[1].trimmingCharacters(in: .whitespaces) }
                }
                let body = all[end.upperBound...]
                if body.count >= Int(headers["content-length"] ?? "0") ?? 0 {
                    let first = lines[0].split(separator: " ").map(String.init)
                    let (status, out, type) = self.answer(first[0], first[1], headers, Data(body))
                    var reply = Data("HTTP/1.1 \(status) X\r\nContent-Type: \(type)\r\nConnection: close\r\nContent-Length: \(out.count)\r\n\r\n".utf8)
                    reply.append(out)
                    return c.send(content: reply, completion: .contentProcessed { _ in c.cancel() })
                }
            }
            if ended || error != nil { return c.cancel() }
            self.read(c, all)
        }
    }

    private func answer(_ method: String, _ path: String, _ headers: [String: String], _ body: Data) -> (Int, Data, String) {
        func json(_ status: Int, _ o: [String: Any]) -> (Int, Data, String) { (status, (try? JSONSerialization.data(withJSONObject: o)) ?? Data(), "application/json") }
        let gone = json(404, ["error": "This link was already used, was cancelled, or has expired."])
        let parts = path.split(separator: "/").map(String.init) // api, share, id?, take?
        return lock.withLock {
            if method == "POST" && parts == ["api", "share"] {
                asked += 1
                if refuse > 0 || made >= allow {
                    refuse -= 1
                    return json(429, ["error": "Too many links at once. Wait a minute."])
                }
                made += 1
                lifetimes.append(headers["x-wisp-hours"] ?? "")
                let id = String(format: "id%020d", made), revoke = "revoke\(made)"
                held[id] = (body, revoke)
                return json(201, ["id": id, "revoke": revoke, "expires": Int(Date().timeIntervalSince1970 * 1000) + 3_600_000])
            }
            guard parts.count >= 3 else { return gone }
            let id = parts[2], token = headers["x-wisp-claim"] ?? ""
            if method == "POST", parts.last == "finish", finished[id] == token { return json(200, ["taken": true]) }
            guard let share = held[id] else { return gone }
            if method == "POST", parts.last == "reserve" {
                guard reserved[id] == nil || reserved[id] == token else { return json(409, ["error": "Someone is adding this profile."]) }
                reserved[id] = token
                return (200, share.bytes, "application/octet-stream")
            }
            if method == "POST", parts.last == "release" {
                if reserved[id] == token { reserved[id] = nil }
                return json(200, ["released": true])
            }
            if method == "POST", parts.last == "finish", reserved[id] == token {
                finished[id] = token
                reserved[id] = nil
                held[id] = nil
                return json(200, ["taken": true])
            }
            if method == "POST" && parts.last == "take" {
                guard reserved[id] == nil else { return json(409, ["error": "Someone is adding this profile."]) }
                held[id] = nil
                return (200, share.bytes, "application/octet-stream")
            }
            if method == "DELETE" && headers["x-wisp-revoke"] == share.revoke {
                held[parts[2]] = nil
                return json(200, ["cancelled": true])
            }
            return gone
        }
    }
}
