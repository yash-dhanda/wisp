import SwiftUI

/// What holds for every profile. Each part is in a file of its own.
struct SettingsView: View {
    @EnvironmentObject private var hub: Hub
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                NavigationLink("Userscripts…") { ScriptListView(scripts: hub.scripting, find: {
                    hub.go("https://greasyfork.org")
                    dismiss()
                }) }
                ScriptButtonSection(button: hub.scriptButton)
                Section {
                    NavigationLink("Downloads…") { DownloadsView() }
                    Toggle("Search with Google", isOn: Binding(get: { hub.state.google }, set: { hub.setGoogle($0) }))
                    Toggle("Pull down to refresh", isOn: Binding(get: { hub.state.pull }, set: { hub.setPull($0) }))
                } header: {
                    Text("Browsing")
                } footer: {
                    Text("Search is DuckDuckGo unless Google is chosen.")
                }

                AccountSection()
                DnsSection()
                DataSection()
                UpdateSection()
            }
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}
