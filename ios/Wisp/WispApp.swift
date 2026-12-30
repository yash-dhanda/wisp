import AVFoundation
import SwiftUI

@main
struct WispApp: App {
    @StateObject private var hub: Hub
    @StateObject private var sharing: Sharing
    @StateObject private var account: AccountKeeper

    init() {
        // Pages playing sound keep wisp running in the background (UIBackgroundModes: audio).
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default)
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        let hosts = Bundle.main.url(forResource: "blocked_hosts", withExtension: "txt")
            .flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
        var folder = "profiles", vault = AccountVault(), accounts = AccountAPI()
        #if DEBUG // the screen tests have an account server and a place for profiles of their own
        let given = ProcessInfo.processInfo.environment
        if let api = given["WISP_ACCOUNT_API"].flatMap(URL.init(string:)) { accounts = AccountAPI(api) }
        if let own = given["WISP_HOME"], validName(own) { folder += "-" + own; vault.service += "." + own }
        #endif
        let hub = Hub(profiles: Profiles(root: support.appendingPathComponent(folder, isDirectory: true)), hostsText: hosts,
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
        let account = AccountKeeper(hub: hub, api: accounts, vault: vault)
        #if DEBUG // nothing may ask the real server from inside the unit tests
        if environment["XCTestConfigurationFilePath"] == nil { account.start() }
        #else
        account.start()
        #endif
        hub.takeShareLink = { sharing.offer($0, from: $1) }
        _hub = StateObject(wrappedValue: hub)
        _sharing = StateObject(wrappedValue: sharing)
        _account = StateObject(wrappedValue: account)
    }

    var body: some Scene {
        WindowGroup {
            AccountGate { RootView() }
                .onOpenURL { hub.openLink($0) } // here, so that a link is kept while the account's screens are up
                .environmentObject(hub).environmentObject(sharing).environmentObject(account)
        }
    }
}
