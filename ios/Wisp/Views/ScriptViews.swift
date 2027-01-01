import SwiftUI

struct IdentityTarget: Identifiable {
    let profile: String
    var id: String { profile }
}

struct IdentityView: View {
    @EnvironmentObject private var hub: Hub
    @Environment(\.dismiss) private var dismiss
    let target: IdentityTarget
    @State private var identity = Identity()
    @State private var problem: String?

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    Picker("Browser", selection: $identity.browser) {
                        ForEach(Identity.browsers, id: \.self) { Text(Identity.label($0)).tag($0) }
                    }
                    Toggle("Turn off WebRTC", isOn: $identity.rtcOff)
                    Toggle("Follow proxy", isOn: $identity.followsProxy)
                } footer: {
                    Text("wisp uses WebKit with every browser setting. Follow proxy asks an address service for the proxy’s time zone, language and approximate location. The request uses this profile’s proxy.")
                }
                Section {
                    TextField("Language, like en-US", text: $identity.lang)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                        .accessibilityIdentifier("language")
                    if !identity.followsProxy {
                        TextField("Time zone, like Europe/Paris", text: $identity.zone)
                            .textInputAutocapitalization(.never)
                            .autocorrectionDisabled()
                            .accessibilityIdentifier("timeZone")
                    } else if let seen = hub.seenExit(target.profile) {
                        LabeledContent("Time zone now", value: seen.zone)
                    }
                } header: {
                    Text("What pages read")
                } footer: {
                    Text("Empty means the phone’s. The language sent with each request stays the phone’s.")
                }
                if let problem { Text(problem).foregroundStyle(.red) }
            }
            .navigationTitle("Identity for \(target.profile)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        identity.lang = identity.lang.trimmingCharacters(in: .whitespaces)
                        identity.zone = identity.zone.trimmingCharacters(in: .whitespaces)
                        problem = hub.setIdentity(target.profile, identity)
                        if problem == nil { dismiss() }
                    }
                }
            }
        }
        .onAppear { identity = hub.identity(of: target.profile) }
    }
}

struct ScriptListView: View {
    @EnvironmentObject private var hub: Hub
    @ObservedObject var scripts: Scripting
    /// Leaves the settings for Greasy Fork, in the profile on screen.
    var find: (() -> Void)?
    @State private var source = ""

    var body: some View {
        Form {
            Section("Installed") {
                if scripts.store.list().isEmpty { Text("No userscripts installed.") }
                ForEach(scripts.store.list()) { script in
                    NavigationLink(script.meta.name) { details(script.id) }
                }
            }
            Section("Install a userscript") {
                TextEditor(text: $source)
                    .font(.system(.body, design: .monospaced))
                    .frame(minHeight: 100)
                    .accessibilityLabel("Userscript source")
                Button("Review Script") {
                    scripts.offer(source, url: "", profile: hub.state.active)
                }
                .disabled(source.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                if let find, hub.state.active != nil { Button("Find scripts on Greasy Fork", action: find) }
            }
        }
        .navigationTitle("Userscripts")
        .modifier(ScriptReview(scripts: scripts))
    }

    @ViewBuilder private func details(_ id: String) -> some View {
        if let script = scripts.store.get(id) {
            Form {
                if !script.meta.description.isEmpty { Text(script.meta.description) }
                if !script.meta.version.isEmpty { LabeledContent("Version", value: script.meta.version) }
                Toggle("Enabled", isOn: Binding(get: { script.enabled }, set: { scripts.setEnabled(id, $0) }))
                Section("Profiles") {
                    ForEach(hub.state.all, id: \.self) { name in
                        Toggle(name, isOn: Binding(get: { !script.off.contains(name) }, set: { scripts.setOff(id, name, !$0) }))
                    }
                }
                NavigationLink("Source") {
                    ScrollView {
                        Text(script.source.count > 60_000 ? script.source.prefix(60_000) + "\n… (\(script.source.count - 60_000) more characters)" : script.source)
                            .font(.system(.caption, design: .monospaced))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding()
                    }
                    .navigationTitle("Source")
                }
                if scripts.updateURL(script) != nil {
                    Button("Check for Update") { Task { await scripts.update(id) } }.disabled(scripts.busy != nil)
                }
                Button("Delete Script", role: .destructive) { scripts.remove(id) }
            }
            .navigationTitle(script.meta.name)
        }
    }
}

struct ScriptReview: ViewModifier {
    @ObservedObject var scripts: Scripting
    var enabled = true

    /// Where and when it runs, what it can use and what is fetched for it.
    @ViewBuilder private func what(_ m: ScriptMeta) -> some View {
        Section {
            Text("Runs \(when(m.runAt))" + (m.noFrames ? ", in the top page only." : ", in the page and its frames."))
            if m.include.isEmpty { Text("It has no @match or @include, so it would run on no site.").foregroundStyle(.red) }
        }
        lines("Runs on", m.matches + m.includes)
        lines("Not on", m.excludes + m.excludeMatches)
        lines("Can use", m.grants.map(grant))
        lines("Also downloads (through the profile)", m.requires + m.resources.map(\.url))
        if m.grants.contains(where: { $0 == "GM_xmlhttpRequest" || $0 == "GM.xmlHttpRequest" }) {
            Section {
                Text("Cross-site requests (GM_xmlhttpRequest) use the page’s own network, so a profile’s proxy applies and the site’s CORS rules do too. Unlike Violentmonkey, a request the site forbids fails.")
            }
        }
    }

    @ViewBuilder private func lines(_ title: String, _ all: [String]) -> some View {
        if !all.isEmpty {
            Section(title) {
                ForEach(Array(all.prefix(12).enumerated()), id: \.offset) { Text($0.element).font(.system(.footnote, design: .monospaced)).lineLimit(2) }
                if all.count > 12 { Text("and \(all.count - 12) more") }
            }
        }
    }

    private func when(_ at: String) -> String {
        switch at {
        case "document-start": "as the page starts loading"
        case "document-body": "when the page body appears"
        case "document-idle": "after the page has loaded"
        default: "when the page’s HTML is ready"
        }
    }

    private func grant(_ g: String) -> String {
        switch g.replacingOccurrences(of: "GM.", with: "GM_") {
        case "GM_getValue", "GM_setValue", "GM_deleteValue", "GM_listValues": "\(g) (saved values, kept in this profile)"
        case "GM_xmlhttpRequest", "GM_xmlHttpRequest": "\(g) (the page’s own requests, with CORS limits)"
        case "GM_openInTab": "\(g) (opens in this profile)"
        case "unsafeWindow": "unsafeWindow (the page itself)"
        default: g
        }
    }

    func body(content: Content) -> some View {
        content.sheet(isPresented: Binding(get: { enabled && scripts.offer != nil },
                                             set: { if !$0 && enabled { scripts.cancel() } })) {
            NavigationStack {
                Form {
                    if let offer = scripts.offer {
                        Section(offer.meta.name) {
                            if let installed = offer.installed {
                                LabeledContent("Installed version", value: installed)
                            }
                            if !offer.meta.version.isEmpty { LabeledContent("Version", value: offer.meta.version) }
                            if !offer.meta.description.isEmpty { Text(offer.meta.description) }
                            Text("This script can read and change the pages it runs on, including signed-in pages. Install only scripts you trust.")
                        }
                        what(offer.meta)
                    }
                    if let busy = scripts.busy { ProgressView(busy) }
                }
                .navigationTitle("Install Userscript")
                .toolbar {
                    ToolbarItem(placement: .cancellationAction) { Button("Cancel") { scripts.cancel() } }
                    ToolbarItem(placement: .confirmationAction) {
                        Button("Install") { Task { await scripts.accept() } }.disabled(scripts.busy != nil)
                    }
                }
            }
        }
    }
}

struct ScriptSheets: ViewModifier {
    @ObservedObject var scripts: Scripting
    let review: Bool

    func body(content: Content) -> some View {
        content
            .sheet(item: $scripts.identityOf) { IdentityView(target: $0) }
            .modifier(ScriptReview(scripts: scripts, enabled: review))
    }
}
