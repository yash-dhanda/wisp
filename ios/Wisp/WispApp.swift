import AVFoundation
import SwiftUI

@main
struct WispApp: App {
    @StateObject private var hub: Hub

    init() {
        // Pages playing sound keep wisp running in the background (UIBackgroundModes: audio).
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let hosts = Bundle.main.url(forResource: "blocked_hosts", withExtension: "txt")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
        _hub = StateObject(wrappedValue: Hub(profiles: Profiles(root: support.appendingPathComponent("profiles", isDirectory: true)), hostsText: hosts))
    }

    var body: some Scene {
        WindowGroup { RootView().environmentObject(hub) }
    }
}
