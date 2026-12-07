import SwiftUI
import UIKit

struct SwitcherView: View {
    @EnvironmentObject var hub: Hub
    let onOpen: (String) -> Void
    let onClose: (() -> Void)?
    @State private var query = ""
    @State private var renaming: String?
    @State private var newName = ""
    @State private var deleting: String?
    @State private var network: NetworkTarget?

    var body: some View {
        let s = hub.state
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let hits = s.all.filter { q.isEmpty || $0.lowercased().contains(q) || site(s, $0).contains(q) }
        let awake = s.recent.filter { hits.contains($0) } // most recently used first, like a tab switcher
        let asleep = hits.filter { !s.live.contains($0) }
        let raw = query.trimmingCharacters(in: .whitespaces)

        VStack(spacing: 0) {
            HStack(alignment: .firstTextBaseline) {
                VStack(alignment: .leading, spacing: 2) {
                    Text(s.all.isEmpty ? "Welcome to wisp" : "Profiles").font(.largeTitle.bold())
                    Text("\(s.live.count) awake").font(.subheadline).foregroundStyle(.secondary)
                }
                Spacer()
                if s.live.count > 1 { Button("Sleep all") { hub.sleepAll() } }
                if let onClose {
                    Button(action: onClose) { Image(systemName: "xmark.circle.fill").font(.title2) }
                        .tint(.secondary)
                        .accessibilityLabel("Back to the page")
                }
            }
            .padding(.horizontal)
            .padding(.top, 8)

            if let m = s.message { Banner(text: m) { hub.dismissMessage() } }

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
                    if !raw.isEmpty && !s.all.contains(raw) {
                        if validName(raw) {
                            // Go, or this row, makes a profile with no proxy at once; Options opens the network form first.
                            HStack(spacing: 8) {
                                Button { query = ""; onOpen(raw) } label: {
                                    Label("Create “\(raw)”", systemImage: "plus").font(.body.weight(.semibold))
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                Button("Options") { network = .create(raw) }
                                    .buttonStyle(.bordered)
                                    .controlSize(.small)
                                    .accessibilityHint("Choose a proxy before creating \(raw)")
                            }
                            .padding(14)
                            .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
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
                }
                .padding(.horizontal)
                .padding(.bottom, 24)
            }
        }
        .background(Color(.systemGroupedBackground).ignoresSafeArea())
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
        .confirmationDialog("Delete \(deleting ?? "")?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), titleVisibility: .visible) {
            Button("Delete", role: .destructive) {
                if let d = deleting { hub.delete(d) }
                deleting = nil
            }
        } message: {
            Text("Its logins, cookies and saved data go with it. This cannot be undone.")
        }
        .sheet(item: $network) { target in
            NetworkSheet(target: target) { name in
                query = ""
                network = nil
                onOpen(name)
            }
            .environmentObject(hub)
        }
    }

    private func site(_ s: HubState, _ n: String) -> String {
        guard let u = s.sites[n], let host = URL(string: u)?.host() else { return "" }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }

    private func submit(_ s: HubState, awake: [String], asleep: [String]) {
        let raw = query.trimmingCharacters(in: .whitespaces)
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
                ProfileCard(name: n, onOpen: onOpen, onRename: { newName = n; renaming = n }, onNetwork: { network = .edit(n) }, onDelete: { deleting = n })
            }
        }
    }
}

struct ProfileCard: View {
    @EnvironmentObject var hub: Hub
    let name: String
    let onOpen: (String) -> Void
    let onRename: () -> Void
    let onNetwork: () -> Void
    let onDelete: () -> Void

    var body: some View {
        let s = hub.state
        let awake = s.live.contains(name)
        let site = s.sites[name].flatMap { URL(string: $0)?.host() }.map { $0.hasPrefix("www.") ? String($0.dropFirst(4)) : $0 } ?? ""
        Button { onOpen(name) } label: {
            VStack(spacing: 0) {
                preview(s)
                    .frame(height: 190)
                    .frame(maxWidth: .infinity)
                    .clipped()
                    .overlay(alignment: .topTrailing) { marks(s) }
                HStack(spacing: 8) {
                    Avatar(name: name, awake: awake, size: 26)
                    VStack(alignment: .leading, spacing: 1) {
                        Text(name).font(.subheadline.weight(name == s.active ? .bold : .medium)).lineLimit(1)
                        if awake && !site.isEmpty { Text(site).font(.caption).foregroundStyle(.secondary).lineLimit(1) }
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
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).stroke(name == s.active ? Color.accentColor : .clear, lineWidth: 2))
        }
        .buttonStyle(.plain)
        .overlay(alignment: .topLeading) {
            if awake {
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
            if awake { Button { hub.sleep(name) } label: { Label("Put to sleep", systemImage: "moon") } }
            Button(action: onNetwork) { Label(s.proxied[name] == nil ? "Network…" : "Network… (\(s.proxied[name] ?? ""))", systemImage: "network") }
            Button(action: onRename) { Label("Rename", systemImage: "pencil") }
            Button(role: .destructive, action: onDelete) { Label("Delete", systemImage: "trash") }
        }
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
        let tags = [s.pinned.contains(name) ? "PIN" : nil, s.lite.contains(name) ? "LITE" : nil, s.proxied[name] != nil ? "PROXY" : nil].compactMap { $0 }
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
