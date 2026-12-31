import SwiftUI

/// What holds for every profile. Each part is in a file of its own.
struct SettingsView: View {
    @EnvironmentObject private var hub: Hub
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                NavigationLink("Userscripts…") { ScriptListView(scripts: hub.scripting) }
                ScriptButtonSection(button: hub.scriptButton)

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
