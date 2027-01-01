import SwiftUI
import UIKit

struct SwitcherView: View {
    @EnvironmentObject var hub: Hub
    let onOpen: (String) -> Void
    let onClose: (() -> Void)?
    let onProxy: (ProxyTarget) -> Void
    let onCookies: (String) -> Void
    let onShare: ([String]) -> Void
    let onAddShared: () -> Void
    let onSettings: () -> Void
    let onData: (String) -> Void
    @EnvironmentObject var sharing: Sharing
    /// Picking several profiles to share; nil when not picking.
    @State private var picked: Set<String>?
    @State private var query = ""
    @State private var renaming: String?
    @State private var newName = ""
    @State private var deleting: String?
    @State private var clearing: String?

    var body: some View {
        let s = hub.state
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let hits = s.all.filter { q.isEmpty || $0.lowercased().contains(q) || site(s, $0).contains(q) || s.titles[$0]?.lowercased().contains(q) == true }
        let awake = s.recent.filter { hits.contains($0) } // most recently used first, like a tab switcher
        let asleep = hits.filter { !s.live.contains($0) }
        let raw = query.trimmingCharacters(in: .whitespaces)

        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(s.all.isEmpty ? "Welcome to wisp" : picked.map { "\($0.count) chosen" } ?? "Profiles").font(.largeTitle.bold())
                    Text(picked == nil ? "\(s.live.count) awake" + (s.counting || s.dataAll > 0 ? " · data \(formatBytes(s.dataSession.values.reduce(0, +))) now, \(formatBytes(s.dataAll)) total" : "") : "Tap the profiles to share").font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if picked != nil {
                    Button("Cancel") { picked = nil }
                } else {
                    if s.live.count > 1 { Button("Sleep all") { hub.sleepAll() } }
                    if !s.all.isEmpty { Button("Select") { picked = [] }.padding(.leading, 8) }
                }
                if picked == nil, let onClose {
                    Button(action: onClose) { Image(systemName: "xmark.circle.fill").font(.title2) }
                        .tint(.secondary)
                        .accessibilityLabel("Back to the page")
                }
            }
            .padding(.horizontal)
            .padding(.top, 8)

            if let m = s.message { Banner(text: m) { hub.dismissMessage() } }
            UpdateNotice(updates: hub.updates, card: .secondarySystemGroupedBackground)

            TextField("Find or create profile", text: $query)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .submitLabel(.go)
                .onSubmit { submit(s, awake: awake, asleep: asleep) }
                .padding(.horizontal, 12)
                .frame(height: 40)
                .background(Color(.tertiarySystemFill), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
                .padding(.horizontal)
                .padding(.vertical, 8)

            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    if !parseLinks(raw).isEmpty {
                        Button("Open the shared profile link") { openLinks(raw) }
                            .font(.body.weight(.semibold))
                            .padding(.horizontal, 14)
                    } else if !raw.isEmpty && !s.all.contains(raw) {
                        if validName(raw) {
                            Button { query = ""; onOpen(raw) } label: {
                                Label("Create “\(raw)”", systemImage: "plus").font(.body.weight(.semibold))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(14)
                                    .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                            }
                            .buttonStyle(.plain)
                            Button("Create “\(raw)” with a proxy…") { onProxy(ProxyTarget(name: raw, isNew: true)); query = "" }
                                .font(.subheadline)
                                .padding(.horizontal, 14)
                        } else {
                            Text("Names use letters, digits, - and _ only, up to 64 characters.").font(.footnote).foregroundStyle(.secondary)
                        }
                    }
                    if !awake.isEmpty { section("Awake", awake) }
                    if !asleep.isEmpty { section("Asleep", asleep) }
                    if s.all.isEmpty && raw.isEmpty {
                        Text("A profile is a browser of its own: its own logins, cookies and history. Type a name above, like work or personal, and press Go.")
                            .foregroundStyle(.secondary)
                    }
                    if picked == nil && raw.isEmpty {
                        Button("Add a shared profile…", action: onAddShared)
                            .padding(.horizontal, 14)
                            .padding(.top, 6)
                        Button("Settings…", action: onSettings)
                            .padding(.horizontal, 14)
                            .padding(.top, 6)
                    }
                }
                .padding(.horizontal)
                .padding(.bottom, 24)
            }
        }
        .background(Color(.systemGroupedBackground).ignoresSafeArea())
        .safeAreaInset(edge: .bottom) {
            if let chosen = picked {
                Button {
                    onShare(s.all.filter(chosen.contains))
                    picked = nil
                } label: {
                    Text("Share \(chosen.count) \(chosen.count == 1 ? "Profile" : "Profiles")…").frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .controlSize(.large)
                .disabled(chosen.isEmpty)
                .padding(.horizontal)
                .padding(.vertical, 8)
                .background(.bar)
            }
        }
        .alert("Rename \(renaming ?? "")", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("New name", text: $newName)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            Button("Rename") {
                if let old = renaming { hub.rename(old, newName.trimmingCharacters(in: .whitespaces)) }
                renaming = nil
            }
            Button("Cancel", role: .cancel) { renaming = nil }
        }
        .confirmationDialog("Clear \(clearing ?? "")'s data?", isPresented: Binding(get: { clearing != nil }, set: { if !$0 { clearing = nil } }), titleVisibility: .visible) {
            Button("Clear Data", role: .destructive) {
                if let c = clearing { hub.clearData(c) }
                clearing = nil
            }
        } message: {
            Text("It is signed out of every site. Its name and settings stay. This cannot be undone.")
        }
        .confirmationDialog("Delete \(deleting ?? "")?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                if let d = deleting { hub.delete(d) }
                deleting = nil
            }
        } message: {
            Text("Its logins, cookies and saved data go with it. This cannot be undone.")
        }
    }

    private func site(_ s: HubState, _ n: String) -> String {
        guard let u = s.sites[n], let host = URL(string: u)?.host() else { return "" }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }

    private func openLinks(_ text: String) {
        if sharing.offer(text, from: nil) { query = "" }
    }

    private func submit(_ s: HubState, awake: [String], asleep: [String]) {
        let raw = query.trimmingCharacters(in: .whitespaces)
        if !parseLinks(raw).isEmpty { return openLinks(raw) }
        let target: String
        // Go opens a profile whose name matches; a new name makes a profile even when some page's site matches it.
        let q = raw.lowercased()
        if s.all.contains(raw) { target = raw }
        else if let n = (awake + asleep).first(where: { $0.lowercased().contains(q) }) { target = n }
        else if validName(raw) { target = raw }
        else if let a = awake.first ?? asleep.first { target = a }
        else { return }
        query = ""
        onOpen(target)
    }

    @ViewBuilder
    private func section(_ title: String, _ names: [String]) -> some View {
        (Text(title).font(.headline) + Text(" \(names.count)").foregroundColor(.secondary)).padding(.top, 6)
        LazyVGrid(columns: [GridItem(.adaptive(minimum: 150), spacing: 12)], spacing: 12) {
            ForEach(names, id: \.self) { n in
                ProfileCard(name: n, chosen: picked.map { $0.contains(n) }, onShare: { onShare([n]) },
                            onOpen: { name in
                                if picked == nil { onOpen(name) } else if picked?.remove(name) == nil { picked?.insert(name) }
                            }, onRename: { newName = n; renaming = n }, onDelete: { deleting = n }, onClear: { clearing = n },
                            onProxy: { onProxy(ProxyTarget(name: n)) }, onCookies: { onCookies(n) }, onData: { onData(n) })
            }
        }
    }
}

struct ProfileCard: View {
    @EnvironmentObject var hub: Hub
    let name: String
    /// While picking profiles: whether this one is picked.
    var chosen: Bool? = nil
    let onShare: () -> Void
    let onOpen: (String) -> Void
    let onRename: () -> Void
    let onDelete: () -> Void
    let onClear: () -> Void
    let onProxy: () -> Void
    let onCookies: () -> Void
    let onData: () -> Void
    @State private var exporting = false

    var body: some View {
        let s = hub.state
        let awake = s.live.contains(name)
        let site = s.sites[name].flatMap { URL(string: $0)?.host() }.map { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 } ?? ""
        Button { onOpen(name) } label: {
            VStack(spacing: 0) {
                Color.clear // gives the size: a picture taken sideways would widen the card
                    .frame(height: 190)
                    .overlay { preview(s).allowsHitTesting(false).accessibilityHidden(true) }
                    .clipped()
                    .overlay(alignment: .topTrailing) { marks(s) }
                HStack(spacing: 8) {
                    Avatar(name: name, awake: awake, size: 26)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(name).font(.subheadline.weight(name == s.active ? .bold : .medium)).lineLimit(1)
                        let page = s.titles[name] ?? site
                        if awake && !page.isEmpty { Text(page).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
                        if s.counting || s.dataAll > 0 {
                            let total = hub.dataTotal(name)
                            if total > 0 { Text("\(formatBytes(s.dataSession[name] ?? 0)) now · \(formatBytes(total)) total").font(.caption2).foregroundStyle(.secondary).lineLimit(1) }
                        }
                    }
                    Spacer(minLength: 0)
                    if awake {
                        Circle().fill(s.loading.contains(name) ? Color.orange : Color.green).frame(width: 8, height: 8)
                    }
                }
                .padding(10)
            }
            .background(Color(.secondarySystemGroupedBackground))
            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
            .contentShape(Rectangle()) // clipping hides what sticks out, but it would still take taps meant for the next card
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(name == s.active ? Color.accentColor : .clear, lineWidth: 2))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("card-\(name)")
        .accessibilityAddTraits(chosen == true ? .isSelected : [])
        .overlay(alignment: .topLeading) {
            if let chosen {
                Image(systemName: chosen ? "checkmark.circle.fill" : "circle")
                    .symbolRenderingMode(.palette)
                    .foregroundStyle(.white, chosen ? Color.accentColor : .black.opacity(0.55))
                    .font(.title2)
                    .padding(6)
                    .allowsHitTesting(false)
            } else if awake {
                Button { hub.sleep(name) } label: {
                    Image(systemName: "xmark.circle.fill")
                        .symbolRenderingMode(.palette)
                        .foregroundStyle(.white, .black.opacity(0.55))
                        .font(.title3)
                }
                .padding(6)
                .accessibilityLabel("Put \(name) to sleep")
            }
        }
        .contextMenu {
            Button { hub.setPinned(name, !s.pinned.contains(name)) } label: { Label(s.pinned.contains(name) ? "Unpin" : "Pin", systemImage: "pin") }
            Button { hub.setLite(name, !s.lite.contains(name)) } label: { Label(s.lite.contains(name) ? "Lite mode off" : "Lite mode on", systemImage: "leaf") }
            Button(action: onProxy) { Label("Proxy…", systemImage: "network") }
            Button(action: onCookies) { Label("Import Cookies…", systemImage: "key") }
            Button(action: onData) { Label("Data Used…", systemImage: "chart.bar") }
            Button(action: onShare) { Label("Share…", systemImage: "square.and.arrow.up") }
            Button { exporting = true } label: { Label("Export to a File…", systemImage: "arrow.down.doc") }
            if awake { Button { hub.sleep(name) } label: { Label("Put to sleep", systemImage: "moon") } }
            Button(action: onRename) { Label("Rename", systemImage: "pencil") }
            Button(role: .destructive, action: onClear) { Label("Clear Data", systemImage: "eraser") }
            Button(role: .destructive, action: onDelete) { Label("Delete", systemImage: "trash") }
        }
        .modifier(ExportProfile(name: name, asking: $exporting))
    }

    @ViewBuilder
    private func preview(_ s: HubState) -> some View {
        // `s.snapshots` changes whenever a snapshot is written, so this re-reads the file then.
        let _ = s.snapshots
        if let image = hub.image(for: name) {
            Image(uiImage: image).resizable().scaledToFill()
        } else {
            let c = Color(hex: avatarColour(name))
            LinearGradient(colors: [c.opacity(0.6), c.opacity(0.22)], startPoint: .top, endPoint: .bottom)
                .overlay(Text(initials(name)).font(.system(size: 34, weight: .bold)).foregroundStyle(.white))
        }
    }

    @ViewBuilder
    private func marks(_ s: HubState) -> some View {
        let proxy = s.proxied[name].map { $0 == "proxy lost" ? "PROXY LOST" : s.proxyDown.contains(name) ? "PROXY DOWN" : "PROXY" }
        let tags = [proxy, s.pinned.contains(name) ? "PIN" : nil, s.lite.contains(name) ? "LITE" : nil].compactMap { $0 }
        if !tags.isEmpty {
            Text(tags.joined(separator: " · "))
                .font(.caption2.bold())
                .foregroundStyle(.white)
                .padding(.horizontal, 6).padding(.vertical, 2)
                .background(.black.opacity(0.55), in: RoundedRectangle(cornerRadius: 4))
                .padding(6)
        }
    }
}
