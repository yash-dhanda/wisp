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
    let openDownloads: () -> Void
    let openScripts: () -> Void
    @State private var editing = false
    @State private var text = ""
    @State private var prefill = ""   // what the box held when it opened; only typing filters the suggestions
    @FocusState private var focused: Bool
    @State private var consoleHeight: CGFloat = 260

    var body: some View {
        let s = hub.state
        let active = s.active
        VStack(spacing: 0) {
            GeometryReader { room in
                VStack(spacing: 0) {
                    WebHost(hub: hub)
                    if let active, s.loading.contains(active) {
                        Rectangle().fill(Color.accentColor).frame(height: 2)
                    }
                    if let log = s.console, !editing {
                        ConsoleView(log: log, height: $consoleHeight, most: room.size.height - 100,
                                    run: hub.runInConsole, close: hub.closeConsole)
                            .id(ObjectIdentifier(log)) // the line being typed belongs to this page's console
                    }
                }
            }
            if let m = s.message, active != nil {
                Banner(text: m) { hub.dismissMessage() }
            }
            if let active, s.proxyDown.contains(active) {
                Text("Proxy down for \(active)").font(.footnote).foregroundStyle(.red)
                    .frame(maxWidth: .infinity).padding(6)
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
                if s.scriptHave {
                    Button { hub.pressScript() } label: {
                        Image(systemName: "cursorarrow.rays")
                            .frame(minWidth: 28, minHeight: 28)
                            .foregroundStyle(s.scriptRuns ? Color.white : s.scriptCan ? Color.accentColor : Color.secondary)
                            .background(s.scriptRuns ? Color.accentColor : .clear, in: RoundedRectangle(cornerRadius: 7))
                    }
                    .disabled(!s.scriptCan)
                    .accessibilityLabel("Page script")
                    .accessibilityValue(s.scriptRuns ? "Running" : "Off")
                }
                // The switcher button shows how many profiles are awake, like a browser's tab count. Held, it offers the one before.
                Menu {
                    if let previous = s.previous, s.all.contains(previous), previous != active {
                        Button { hub.openPrevious() } label: { Label("Back to \(previous)", systemImage: "arrow.uturn.backward") }
                    }
                    Button(action: openSwitcher) { Label("Show Profiles", systemImage: "square.on.square") }
                } label: {
                    Text("\(s.live.count)")
                        .font(.footnote.bold())
                        .frame(minWidth: 24, minHeight: 24)
                        .overlay(RoundedRectangle(cornerRadius: 6).stroke(lineWidth: 2))
                } primaryAction: {
                    openSwitcher()
                }
                .accessibilityLabel("\(s.live.count) profiles awake. Show profiles")
                Menu {
                    // Short enough to show every line at once on an iPhone 15: what is scrolled away is not found.
                    ControlGroup {
                        Button { hub.reload() } label: { Label("Reload", systemImage: "arrow.clockwise") }
                        Button { hub.find() } label: { Label("Find in Page", systemImage: "magnifyingglass") }
                        if let active {
                            let marked = s.bookmarks.contains { $0.url == s.sites[active] }
                            Button { hub.toggleBookmark() } label: {
                                Label(marked ? "Bookmarked" : "Bookmark", systemImage: marked ? "star.fill" : "star")
                            }
                        }
                    }
                    if let active {
                        Button(action: openPages) { Label("Bookmarks and History", systemImage: "book") }
                        Toggle(isOn: Binding(get: { s.pinned.contains(active) }, set: { hub.setPinned(active, $0) })) {
                            Label("Pin", systemImage: "pin")
                        }
                        Toggle(isOn: Binding(get: { s.lite.contains(active) }, set: { hub.setLite(active, $0) })) {
                            Label("Lite Mode", systemImage: "leaf")
                        }
                        AdsToggle(profile: active)
                        ControlGroup {
                            Button { editProxy(active) } label: { Label("Proxy…", systemImage: "network") }
                            Button { importCookies(active) } label: { Label("Cookies…", systemImage: "key") }
                            Button { shareProfile(active) } label: { Label("Share…", systemImage: "square.and.arrow.up") }
                        }
                        Button { openData(active) } label: {
                            Label(s.counting ? "Data Used: \(formatBytes(s.dataSession[active] ?? 0))…" : "Data Used…", systemImage: "chart.bar")
                        }
                        Menu("Page") {
                            Button { hub.forward() } label: { Label("Forward", systemImage: "chevron.forward") }
                            if let page = s.sites[active], let link = URL(string: stripTracking(page)) {
                                ShareLink(item: link) { Label("Share Link…", systemImage: "link") }
                            }
                            if s.all.count > 1 {
                                Menu("Open in Another Profile") {
                                    ForEach(s.all.filter { $0 != active }, id: \.self) { other in Button(other) { hub.openPage(in: other) } }
                                }
                            }
                            Button { hub.printPage() } label: { Label("Print or Save as PDF…", systemImage: "printer") }
                            if let page = s.sites[active] {
                                if page == s.startPage {
                                    Button("New Profiles Start on Search") { hub.setStartPage(nil) }
                                } else {
                                    Button("New Profiles Start on This Page") { hub.setStartPage(page) }
                                }
                            }
                            TextSizeMenu(profile: active)
                            Button("Identity…") { hub.scripting.identityOf = IdentityTarget(profile: active) }
                            // In here, not a level up: one more line there pushes Settings off the screen.
                            if !s.commands.isEmpty {
                                Menu("Script Commands") {
                                    ForEach(s.commands) { c in Button("\(c.text) (\(c.script))") { hub.scripting.runCommand(c.number) } }
                                }
                            }
                            // One row for the three, or Forward is scrolled out of sight.
                            ControlGroup {
                                if s.console == nil {
                                    Button { hub.openConsole() } label: { Label("Console", systemImage: "terminal") }
                                } else {
                                    Button { hub.closeConsole() } label: { Label("Close Console", systemImage: "terminal") }
                                }
                                Button(action: openDownloads) { Label("Downloads…", systemImage: "arrow.down.circle") }
                                Button(action: openScripts) { Label("Userscripts…", systemImage: "curlybraces") }
                            }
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
            // A swipe along the bar goes to the next or previous awake profile.
            .simultaneousGesture(DragGesture(minimumDistance: 50).onEnded { drag in
                guard !editing, abs(drag.translation.width) > 2 * abs(drag.translation.height) else { return }
                hub.step(drag.translation.width < 0 ? 1 : -1)
            })
        }
    }

    private func label(_ s: HubState) -> String {
        guard let active = s.active else { return "Choose a profile" }
        guard let site = s.sites[active], let host = URL(string: site)?.host() else { return active }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }
}
