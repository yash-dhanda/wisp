import SwiftUI

/// What the script button does, in the words of every wisp.
let scriptButtonWarning = "It does nothing until you click it or add a website. Where it runs, it presses the first button every 2 seconds, also Buy, Send or Delete."

/// The part of Settings for the script button: whether there is one, and the websites where its script always runs.
struct ScriptButtonSection: View {
    @EnvironmentObject private var hub: Hub
    @ObservedObject var button: ScriptButton
    @State private var link = ""
    @State private var problem: String?

    var body: some View {
        Section {
            Toggle("Have the script button", isOn: Binding(get: { button.have }, set: { hub.setScriptButton($0) })).tint(.blue)
        } header: {
            Text("Script Button")
        } footer: {
            Text(scriptButtonWarning)
        }
        if button.have {
            Section {
                ForEach(button.sites, id: \.self) { site in
                    HStack {
                        Text(site)
                        Spacer()
                        Button { hub.removeScriptSite(site) } label: { Image(systemName: "xmark.circle.fill").frame(minWidth: 44, minHeight: 32) }
                            .buttonStyle(.borderless)
                            .foregroundStyle(.secondary)
                            .accessibilityLabel("Remove \(site)")
                    }
                }
                TextField("Paste a link", text: $link)
                    .keyboardType(.URL)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .submitLabel(.done)
                    .onSubmit(add)
                Button("Add", action: add).disabled(link.isEmpty)
                if let problem { Text(problem).foregroundStyle(.red) }
            } header: {
                Text("Always run on these websites")
            } footer: {
                Text("In every profile. Kept on this iPhone.")
            }
        }
    }

    private func add() {
        guard !link.isEmpty else { return }
        problem = hub.addScriptSite(link)
        if problem == nil { link = "" }
    }
}
