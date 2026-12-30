import SwiftUI

/// The menu's switch for the site on screen, with how many requests of the page were stopped under it.
struct AdsToggle: View {
    @EnvironmentObject var hub: Hub
    let profile: String

    var body: some View {
        if let blocked = hub.state.adsBlocked {
            Toggle(isOn: Binding(get: { blocked }, set: { hub.setAdsBlocked(profile, $0) })) {
                Text("Block Ads and Trackers")
                if let note = adsNote(blocked: blocked, stopped: hub.state.adsStopped) { Text(note) }
                Image(systemName: "hand.raised")
            }
        }
    }
}

/// Nothing under the switch when this iOS does not tell how many.
func adsNote(blocked: Bool, stopped: Int?) -> String? {
    if !blocked { return "Off on this site" }
    return stopped.map { "\($0) stopped on this page" }
}
