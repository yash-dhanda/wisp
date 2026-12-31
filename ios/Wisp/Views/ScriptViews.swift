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
                if let problem { Text(problem).foregroundStyle(.red) }
            }
            .navigationTitle("Identity for \(target.profile)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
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
    @Environment(\.dismiss) private var dismiss
    @ObservedObject var scripts: Scripting
    @State private var source = ""

    var body: some View {
        NavigationStack {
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
                }
            }
            .navigationTitle("Userscripts")
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
            .modifier(ScriptReview(scripts: scripts))
        }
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

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: $scripts.showList) { ScriptListView(scripts: scripts) }
            .sheet(item: $scripts.identityOf) { IdentityView(target: $0) }
            .modifier(ScriptReview(scripts: scripts, enabled: !scripts.showList))
    }
}
