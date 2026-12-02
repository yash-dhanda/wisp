import SwiftUI

struct RootView: View {
    @EnvironmentObject var hub: Hub
    @State private var switcher = false

    var body: some View {
        let s = hub.state
        ZStack {
            BrowserView(openSwitcher: {
                hub.snapshotActive()
                switcher = true
            })
            if switcher || s.active == nil {
                SwitcherView(
                    onOpen: { name in
                        hub.open(name)
                        if hub.state.active == name { switcher = false } // a failed open keeps its message on screen
                    },
                    onClose: s.active == nil ? nil : { switcher = false }
                )
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.18), value: switcher)
        .onAppear { hub.restore() }
    }
}
