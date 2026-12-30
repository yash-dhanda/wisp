import Foundation
import Network

/// A stand-in for the download site: answers every request the same way and keeps what was asked.
final class UpdateServer {
    static func list(ios version: String) -> String {
        """
        {"macos": {"version": "0.3.1", "file": "wisp-macos-arm64.zip", "sha256": "\(String(repeating: "b", count: 64))"},
         "ios": {"file": "wisp-ios.ipa", "version": "\(version)", "date": "2026-12-30", "size": "1.0 MB", "bytes": 1000000,
                 "sha256": "\(String(repeating: "a", count: 64))"}}
        """
    }

    private let listener: NWListener
    private let lock = NSLock()
    private var seen: [String] = []
    private var status = 200, body = "", extra = ""

    var site: URL { URL(string: "http://127.0.0.1:\(listener.port!.rawValue)")! }
    /// Each request's head, as it came.
    var requests: [String] { lock.withLock { seen } }
    func answer(_ body: String, status: Int = 200, header: String = "") {
        lock.withLock { (self.body, self.status, extra) = (body, status, header.isEmpty ? "" : header + "\r\n") }
    }

    init(_ body: String = "") throws {
        self.body = body
        listener = try NWListener(using: .tcp)
        listener.newConnectionHandler = { [weak self] c in
            c.start(queue: .global())
            c.receive(minimumIncompleteLength: 1, maximumLength: 8192) { data, _, _, _ in
                guard let self, let data, !data.isEmpty else { return c.cancel() }
                let reply = self.lock.withLock {
                    self.seen.append(String(decoding: data, as: UTF8.self))
                    return "HTTP/1.1 \(self.status) X\r\n\(self.extra)Set-Cookie: id=1\r\nConnection: close\r\nContent-Length: \(self.body.utf8.count)\r\n\r\n\(self.body)"
                }
                c.send(content: Data(reply.utf8), completion: .contentProcessed { _ in c.cancel() })
            }
        }
        let ready = DispatchSemaphore(value: 0)
        listener.stateUpdateHandler = { if case .ready = $0 { ready.signal() } }
        listener.start(queue: .global())
        _ = ready.wait(timeout: .now() + 5)
    }

    deinit { listener.cancel() }
}
