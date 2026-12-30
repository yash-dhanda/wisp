import UIKit
import WebKit
import XCTest
@testable import Wisp

/// What the helper costs, measured in a real page. Run with TEST_RUNNER_WISP_MEASURE=1; prints, and checks little.
@MainActor
final class HelperSpeedTests: XCTestCase {
    func testAPageThroughTheHelperAndWithout() async throws {
        try XCTSkipUnless(ProcessInfo.processInfo.environment["WISP_MEASURE"] != nil, "set TEST_RUNNER_WISP_MEASURE=1")
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("wisp-speed-\(UUID().uuidString)")
        let hub = Hub(profiles: Profiles(root: root), hostsText: "")
        let box = UIView(frame: CGRect(x: 0, y: 0, width: 390, height: 700))
        try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }.first).addSubview(box)
        let bulk = Data(count: 50_000_000)
        let site = try LocalServer { w in
            let path = try await w.head().split(separator: " ")[1]
            let body = path == "/bulk" ? bulk : Data("<title>t</title>".utf8)
            try await w.write(Data("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nConnection: close\r\nContent-Length: \(body.count)\r\n\r\n".utf8) + body, end: true)
            _ = try await w.all()
        }
        defer {
            for n in hub.profiles.names() { hub.delete(n) }
            hub.data.helper?.stop()
            LocalServer.stopAll()
            box.removeFromSuperview()
            try? FileManager.default.removeItem(at: root)
        }
        for round in 1...3 {
            for counting in [false, true] {
                hub.setCounting(counting)
                let name = "p\(round)\(counting)"
                try hub.profiles.create(name)
                hub.profiles.setLastUrl(name, "http://localhost:\(site.port)/")
                hub.open(name)
                hub.mount(into: box)
                try await Task.sleep(for: .seconds(2))
                let view = try XCTUnwrap(box.subviews.first as? WKWebView)
                let js = """
                    let t = performance.now();
                    const size = (await (await fetch('/bulk')).arrayBuffer()).byteLength;
                    const bulk = performance.now() - t, each = [];
                    for (let i = 0; i < 100; i++) { t = performance.now(); await (await fetch('/small?' + i)).text(); each.push(performance.now() - t); }
                    each.sort((a, b) => a - b);
                    return [size, bulk, each[50], each[90]];
                    """
                let answer = try await view.callAsyncJavaScript(js, contentWorld: .page)
                let r = try XCTUnwrap(answer as? [Double])
                XCTAssertEqual(r[0], 50_000_000)
                print("MEASURE \(counting ? "helper" : "direct") 50 MB in \(Int(r[1])) ms (\(Int(50_000 / r[1])) MB/s); a new connection and a small answer: median \(r[2]) ms, 90% \(r[3]) ms")
                if counting { XCTAssertGreaterThan(hub.data.traffic.session(name), 50_000_000) }
                hub.delete(name)
            }
        }
    }
}
