import Foundation
import Network

/// Serves a small page on this device for any path: its title is "Page <path>".
final class PageServer {
    private let listener: NWListener
    var base: String { "http://127.0.0.1:\(listener.port!.rawValue)/" }

    init() throws {
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { c in
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                let request = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                let path = request.split(separator: " ").dropFirst().first.map(String.init) ?? "/"
                let body = "<!doctype html><title>Page \(path.dropFirst())</title><p>\(path)"
                let reply = "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(body.utf8.count)\r\n\r\n\(body)"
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
