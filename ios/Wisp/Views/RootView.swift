import SwiftUI

struct RootView: View {
    @EnvironmentObject var hub: Hub
    @EnvironmentObject var sharing: Sharing
    @State private var adding = false
    @State private var switcher = false
    @State private var proxy: ProxyTarget?
    @State private var pages = false
    @State private var settings = false
    @State private var downloads = false
    @State private var scripts = false
    @State private var cookies: CookieTarget?
    @State private var data: DataTarget?

    var body: some View {
        let s = hub.state
        ZStack {
            BrowserView(openSwitcher: {
                hub.snapshotActive()
                switcher = true
            }, editProxy: { proxy = ProxyTarget(name: $0) }, openPages: { pages = true }, importCookies: { cookies = CookieTarget(name: $0) },
               shareProfile: { sharing.start([$0]) }, openSettings: { settings = true }, openData: { data = DataTarget(name: $0) },
               openDownloads: { downloads = true }, openScripts: { scripts = true })
            if switcher || s.active == nil {
                SwitcherView(
                    onOpen: { name in
                        hub.open(name)
                        if hub.state.active == name { switcher = false } // a failed open keeps its message on screen
                    },
                    onClose: s.active == nil ? nil : { switcher = false },
                    onProxy: { proxy = $0 },
                    onCookies: { cookies = CookieTarget(name: $0) },
                    onShare: { sharing.start($0) },
                    onAddShared: { adding = true },
                    onSettings: { settings = true },
                    onData: { data = DataTarget(name: $0) }
                )
                .transition(.opacity)
            }
        }
        .modifier(ScriptSheets(scripts: hub.scripting, review: !settings && !scripts))
        .task { await hub.monitorProxies() }
        .animation(.easeOut(duration: 0.18), value: switcher)
        .onAppear { hub.restore() }
        .sheet(item: $proxy) { target in
            ProxyView(target: target, onSaved: { if target.isNew { switcher = false } })
        }
        .sheet(isPresented: $pages) { PagesView() }
        .sheet(isPresented: $settings) { SettingsView() }
        .sheet(isPresented: $downloads) {
            NavigationStack {
                DownloadsView().toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { downloads = false } } }
            }
        }
        .sheet(isPresented: $scripts) {
            NavigationStack {
                ScriptListView(scripts: hub.scripting, find: {
                    hub.go("https://greasyfork.org")
                    scripts = false
                }).toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { scripts = false } } }
            }
        }
        .sheet(item: $data) { DataView(name: $0.name) }
        .sheet(item: $cookies) { target in
            CookiesView(target: target, onDone: {
                hub.open(target.name) // show the profile the cookies went into
                if hub.state.active == target.name { switcher = false }
            })
        }
        .sheet(isPresented: Binding(get: { sharing.out != nil }, set: { if !$0 { sharing.close() } })) { ShareView() }
        .sheet(isPresented: Binding(get: { adding || sharing.incoming != nil }, set: { if !$0 { closeIncoming() } })) {
            IncomingView(done: closeIncoming)
        }
        .onChange(of: sharing.incoming == nil) { _, gone in if gone { adding = false } } // the last one was added
        .alert("Open another app?", isPresented: Binding(get: { s.leaving != nil }, set: { if !$0 { hub.stay() } })) {
            Button("Open") { hub.goOut() }
            Button("Cancel", role: .cancel) { hub.stay() }
        } message: {
            Text("This link leaves wisp. The other app uses the phone's own connection, not \(s.leaving?.profile ?? "this profile")'s proxy, and sees the whole link.")
        }
    }

    private func closeIncoming() {
        adding = false
        sharing.dismiss()
    }
}
