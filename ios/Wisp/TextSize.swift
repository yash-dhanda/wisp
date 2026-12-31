import Foundation

/// The sizes the menu offers, in percent, in Android's order. The first is the default.
let textSizes = [100, 120, 150, 200, 80]

/// The same `zoom` file as Android: a percent from 50 to 300, and none for 100.
extension Profiles {
    private func zoomFile(_ name: String) -> URL { root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("zoom") }

    func textSize(_ name: String) -> Int {
        guard validName(name), let s = try? String(contentsOf: zoomFile(name), encoding: .utf8),
              let n = Int(s.trimmingCharacters(in: .whitespacesAndNewlines)), (50...300).contains(n) else { return 100 }
        return n
    }

    func setTextSize(_ name: String, _ percent: Int) throws {
        guard (50...300).contains(percent), exists(name) else { throw CocoaError(.fileWriteUnknown) }
        let f = zoomFile(name)
        if percent != 100 { return try Data(String(percent).utf8).write(to: f, options: .atomic) }
        if FileManager.default.fileExists(atPath: f.path) { try FileManager.default.removeItem(at: f) }
    }
}

/// It stays on this phone: the account record is not changed for it.
extension Hub {
    func setTextSize(_ name: String, _ percent: Int) {
        do { try profiles.setTextSize(name, percent) } catch { return say("Could not change the text size of \(name).") }
        // The whole page scales: WebKit on iOS has no setting for the text alone.
        live[name]?.view.pageZoom = Double(percent) / 100
        publish()
    }
}

extension ProfileRecord {
    /// What another wisp wrote there.
    var textSize: Int { (fields["zoom"] as? String).flatMap(Int.init).flatMap { (50...300).contains($0) ? $0 : nil } ?? 100 }
}
