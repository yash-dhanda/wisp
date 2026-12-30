import AVFoundation
import SwiftUI

@main
struct WispApp: App {
    @StateObject private var hub: Hub
    @StateObject private var sharing: Sharing

    init() {
        // Pages playing sound keep wisp running in the background (UIBackgroundModes: audio).
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let hosts = Bundle.main.url(forResource: "blocked_hosts", withExtension: "txt")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
        let hub = Hub(profiles: Profiles(root: support.appendingPathComponent("profiles", isDirectory: true)), hostsText: hosts,
                      adList: Bundle.main.url(forResource: "adlist", withExtension: "txt").map { AdList(file: $0) })
        let sharing = Sharing(hub: hub)
        #if DEBUG // the screen tests keep share links on a server of their own
        if let api = ProcessInfo.processInfo.environment["WISP_SHARE_API"].flatMap(URL.init(string:)) { sharing.api = api }
        #endif
        #if DEBUG // the unit tests run inside wisp, and the screen tests have a download site of their own
        let environment = ProcessInfo.processInfo.environment
        if let site = environment["WISP_UPDATE_SITE"].flatMap(URL.init(string:)) { hub.updates.site = site }
        if environment["XCTestConfigurationFilePath"] == nil { hub.updates.start() }
        #else
        hub.updates.start()
        #endif
        hub.takeShareLink = { sharing.offer($0, from: $1) }
        _hub = StateObject(wrappedValue: hub)
        _sharing = StateObject(wrappedValue: sharing)
    }

    var body: some Scene {
        WindowGroup { RootView().environmentObject(hub).environmentObject(sharing) }
    }
}
