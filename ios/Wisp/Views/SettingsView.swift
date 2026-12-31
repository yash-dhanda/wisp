import SwiftUI

/// What holds for every profile. Each part is in a file of its own.
struct SettingsView: View {
    @EnvironmentObject private var hub: Hub
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            Form {
                Button("Userscripts…") {
                    dismiss()
                    hub.scripting.showList = true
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
