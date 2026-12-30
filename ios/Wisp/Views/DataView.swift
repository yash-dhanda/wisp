import SwiftUI

/// The profile whose data screen is up.
struct DataTarget: Identifiable {
    let name: String
    var id: String { name }
}

/// One switch for every profile, in the settings and where a profile's data is shown.
private struct CountSwitch: View {
    @EnvironmentObject var hub: Hub

    var body: some View {
        Toggle("Count data", isOn: Binding(get: { hub.state.counting }, set: { hub.setCounting($0) }))
            .accessibilityIdentifier("countData")
    }
}

struct DataSection: View {
    @EnvironmentObject var hub: Hub

    var body: some View {
        let s = hub.state
        Section {
            CountSwitch()
            if s.counting || s.dataAll > 0 {
                LabeledContent("All profiles", value: formatBytes(s.dataAll))
            }
        } header: {
            Text("Data")
        } footer: {
            Text("Counts how much data each profile uses. Pages then pass through wisp on this phone. Open pages load again when you switch this.")
        }
    }
}

/// What a profile's pages have moved: this run, every run, and the sites that took the most this run.
struct DataView: View {
    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    let name: String

    var body: some View {
        let s = hub.state
        let sites = hub.data.traffic.top(name)
        NavigationStack {
            List {
                if !s.counting {
                    Section {
                        CountSwitch()
                    } footer: {
                        Text("Counting is off, so nothing is being added. When it is on, every profile's pages pass through wisp on this phone. Open pages load again when you switch this.")
                    }
                }
                Section {
                    LabeledContent("This run", value: formatBytes(s.dataSession[name] ?? 0))
                    LabeledContent("Every run", value: formatBytes(hub.dataTotal(name)))
                    LabeledContent("All profiles, every run", value: formatBytes(s.dataAll))
                } footer: {
                    Text("Sent and received, secure sites encrypted, as a proxy would bill them. Downloads are counted. Video calls and pages on this phone itself are not.")
                }
                if !sites.isEmpty {
                    Section("Sites this run") {
                        ForEach(sites, id: \.site) { LabeledContent($0.site, value: formatBytes($0.bytes)) }
                    }
                }
            }
            .monospacedDigit()
            .navigationTitle("Data Used by \(name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        }
    }
}
