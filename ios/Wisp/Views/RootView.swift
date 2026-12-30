import SwiftUI

struct RootView: View {
    @EnvironmentObject var hub: Hub
    @State private var switcher = false
    @State private var proxy: ProxyTarget?
    @State private var pages = false
    @State private var cookies: CookieTarget?

    var body: some View {
        let s = hub.state
        ZStack {
            BrowserView(openSwitcher: {
                hub.snapshotActive()
                switcher = true
            }, editProxy: { proxy = ProxyTarget(name: $0) }, openPages: { pages = true }, importCookies: { cookies = CookieTarget(name: $0) })
            if switcher || s.active == nil {
                SwitcherView(
                    onOpen: { name in
                        hub.open(name)
                        if hub.state.active == name { switcher = false } // a failed open keeps its message on screen
                    },
                    onClose: s.active == nil ? nil : { switcher = false },
                    onProxy: { proxy = $0 },
                    onCookies: { cookies = CookieTarget(name: $0) }
                )
                .transition(.opacity)
            }
        }
        .animation(.easeOut(duration: 0.18), value: switcher)
        .onAppear { hub.restore() }
        .sheet(item: $proxy) { target in
            ProxyView(target: target, onSaved: { if target.isNew { switcher = false } })
        }
        .sheet(isPresented: $pages) { PagesView() }
        .sheet(item: $cookies) { target in
            CookiesView(target: target, onDone: {
                hub.open(target.name) // show the profile the cookies went into
                if hub.state.active == target.name { switcher = false }
            })
        }
        .alert("Open another app?", isPresented: Binding(get: { s.leaving != nil }, set: { if !$0 { hub.stay() } })) {
            Button("Open") { hub.goOut() }
            Button("Cancel", role: .cancel) { hub.stay() }
        } message: {
            Text("This link leaves wisp. The other app uses the phone's own connection, not \(s.leaving?.profile ?? "this profile")'s proxy, and sees the whole link.")
        }
    }
}
