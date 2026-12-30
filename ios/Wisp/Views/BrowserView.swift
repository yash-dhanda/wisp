import SwiftUI
import UIKit

/// Hosts the active profile's WKWebView. `updateUIView` runs on every Hub update and mounts the right one.
struct WebHost: UIViewRepresentable {
    @ObservedObject var hub: Hub
    func makeUIView(context: Context) -> UIView { UIView() }
    func updateUIView(_ view: UIView, context: Context) { hub.mount(into: view) }
}

struct BrowserView: View {
    @EnvironmentObject var hub: Hub
    let openSwitcher: () -> Void
    let editProxy: (String) -> Void
    let openPages: () -> Void
    let importCookies: (String) -> Void
    let shareProfile: (String) -> Void
    let openSettings: () -> Void
    let openData: (String) -> Void
    @State private var editing = false
    @State private var text = ""
    @State private var prefill = ""   // what the box held when it opened; only typing filters the suggestions
    @FocusState private var focused: Bool

    var body: some View {
        let s = hub.state
        let active = s.active
        VStack(spacing: 0) {
            WebHost(hub: hub)
            if let active, s.loading.contains(active) {
                Rectangle().fill(Color.accentColor).frame(height: 2)
            }
            if let m = s.message, active != nil {
                Banner(text: m) { hub.dismissMessage() }
            }
            if !editing { UpdateNotice(updates: hub.updates) }
            if editing, active != nil {
                SuggestionList(typed: text == prefill ? "" : text) { url in
                    hub.go(url)
                    editing = false
                }
                .layoutPriority(1) // offered the room before the page is, so it scrolls only when there is too little
            }
            HStack(spacing: 14) {
                Button { hub.back() } label: { Image(systemName: "chevron.backward") }
                    .disabled(active == nil)
                    .accessibilityLabel("Back")
                if editing {
                    TextField("Search or type address", text: $text)
                        .accessibilityIdentifier("addressField")
                        .focused($focused)
                        .keyboardType(.URL)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .submitLabel(.go)
                        .onSubmit { hub.go(text); editing = false }
                        .onAppear { focused = true }
                        .padding(.horizontal, 12)
                        .frame(height: 38)
                        .background(Color(.tertiarySystemFill), in: Capsule())
                    Button("Cancel") { editing = false }
                } else {
                    Button {
                        text = active.flatMap { s.sites[$0] } ?? ""
                        prefill = text
                        editing = true
                    } label: {
                        HStack(spacing: 8) {
                            if let active { Avatar(name: active, awake: true, size: 22) }
                            Text(label(s)).lineLimit(1).truncationMode(.middle)
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 10)
                        .frame(height: 38)
                        .background(Color(.tertiarySystemFill), in: Capsule())
                    }
                    .buttonStyle(.plain)
                    .disabled(active == nil)
                    .accessibilityIdentifier("address")
                }
                // The switcher button shows how many profiles are awake, like a browser's tab count.
                Button(action: openSwitcher) {
                    Text("\(s.live.count)")
                        .font(.footnote.bold())
                        .frame(minWidth: 24, minHeight: 24)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(lineWidth: 2))
                }
                .accessibilityLabel("\(s.live.count) profiles awake. Show profiles")
                Menu {
                    Button { hub.reload() } label: { Label("Reload", systemImage: "arrow.clockwise") }
                    Button { hub.find() } label: { Label("Find in Page", systemImage: "magnifyingglass") }
                    if let active {
                        let marked = s.bookmarks.contains { $0.url == s.sites[active] }
                        Button { hub.toggleBookmark() } label: {
                            Label(marked ? "Remove Bookmark" : "Add Bookmark", systemImage: marked ? "star.slash" : "star")
                        }
                        Button(action: openPages) { Label("Bookmarks and History", systemImage: "book") }
                        Button { hub.setPinned(active, !s.pinned.contains(active)) } label: {
                            Label(s.pinned.contains(active) ? "Unpin" : "Pin (never sleeps on its own)", systemImage: "pin")
                        }
                        Button { hub.setLite(active, !s.lite.contains(active)) } label: {
                            Label(s.lite.contains(active) ? "Lite mode: off" : "Lite mode: on (no images, video, fonts)", systemImage: "leaf")
                        }
                        AdsToggle(profile: active)
                        Button { editProxy(active) } label: { Label("Proxy for this profile…", systemImage: "network") }
                        Button { importCookies(active) } label: { Label("Import Cookies…", systemImage: "key") }
                        Button { shareProfile(active) } label: { Label("Share Profile…", systemImage: "square.and.arrow.up") }
                        Button { openData(active) } label: {
                            Label(s.counting ? "Data Used: \(formatBytes(s.dataSession[active] ?? 0))…" : "Data Used…", systemImage: "chart.bar")
                        }
                        Button(action: openSettings) { Label("Settings…", systemImage: "gearshape") }
                        Button(role: .destructive) { hub.sleep(active) } label: { Label("Put to sleep", systemImage: "moon") }
                    }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
                .disabled(active == nil)
                .accessibilityLabel("Menu")
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 8)
            .background(.bar)
        }
    }

    private func label(_ s: HubState) -> String {
        guard let active = s.active else { return "Choose a profile" }
        guard let site = s.sites[active], let host = URL(string: site)?.host() else { return active }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }
}
