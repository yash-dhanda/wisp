import Foundation
import Network

/// Serves a small page on this device for any path: its title is "Page <path>". /signin and /signout set and drop a
/// cookie with no end date. /never is not answered.
final class PageServer {
    private let listener: NWListener
    private let lock = NSLock()
    private var last = ""
    private var firsts: [String: String] = [:]
    private var silent: [NWConnection] = []
    /// The Cookie header of the latest request, and of the first one for each path.
    var lastCookies: String {
        get { lock.withLock { last } }
        set { lock.withLock { last = newValue } }
    }
    var firstCookies: [String: String] { lock.withLock { firsts } }
    var base: String { "http://127.0.0.1:\(listener.port!.rawValue)/" }

    init() throws {
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { [weak self] c in
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                let request = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                let path = request.split(separator: " ").dropFirst().first.map(String.init) ?? "/"
                let cookies = request.components(separatedBy: "\r\n").first { $0.lowercased().hasPrefix("cookie:") }
                    .map { String($0.dropFirst(7)).trimmingCharacters(in: .whitespaces) } ?? ""
                if let self, !path.hasPrefix("/favicon"), !path.hasPrefix("/apple-touch") {
                    self.lock.withLock { self.last = cookies; if self.firsts[path] == nil { self.firsts[path] = cookies } }
                }
                if path == "/never" { // no answer, until the server goes
                    self?.lock.withLock { self?.silent.append(c) }
                    return
                }
                var body = "<!doctype html><title>Page \(path.dropFirst())</title><p>\(path)"
                if path == "/button" { body += "<button onclick=\"this.textContent = 'pressed'\">press me</button>" }
                var set = ""
                if path == "/signin" { set = "Set-Cookie: sid=screen; Path=/; HttpOnly\r\n" }
                if path == "/signout" { set = "Set-Cookie: sid=; Path=/; Max-Age=0\r\n" }
                let reply = "HTTP/1.1 200 OK\r\n\(set)Content-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(body.utf8.count)\r\n\r\n\(body)"
                c.send(content: Data(reply.utf8), completion: .contentProcessed { _ in c.cancel() })
            }
        }
        // Waited for, not awaited: an async UI test cannot report a failure without hanging.
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
    }

    deinit { listener.cancel() }
}
