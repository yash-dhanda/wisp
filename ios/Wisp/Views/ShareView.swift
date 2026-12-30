import SwiftUI
import UIKit

/// Share one profile or several: what goes along, the warning, then a link each. Nothing leaves the phone before
/// "Make Link".
struct ShareView: View {
    @EnvironmentObject var sharing: Sharing
    @State private var choice = ShareChoice()
    @State private var trusted = false

    var body: some View {
        if let out = sharing.out {
            NavigationStack {
                Group {
                    // The links are a new list: it starts at the top, not where the choices were scrolled to.
                    if out.links.isEmpty && out.busy == nil { choose(out) } else { made(out).id("made") }
                }
                .navigationTitle(out.names.count == 1 ? "Share \(out.names[0])" : "Share \(out.names.count) Profiles")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { bar(out) }
            }
            // A link is not lost to a stray swipe.
            .interactiveDismissDisabled(out.busy != nil || out.links.contains { $0.link != nil })
        }
    }

    @ToolbarContentBuilder
    private func bar(_ out: Sharing.Out) -> some ToolbarContent {
        let one = out.names.count == 1
        let choosing = out.links.isEmpty && out.busy == nil
        if choosing || (out.busy != nil && !out.links.contains { $0.link != nil }) {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { sharing.close() } }
        }
        if choosing {
            ToolbarItem(placement: .confirmationAction) {
                Button(one ? "Make Link" : "Make Links") { sharing.make(choice) }.disabled(!trusted)
            }
        } else if out.busy == nil {
            ToolbarItem(placement: .confirmationAction) { Button("Done") { sharing.close() } }
        }
    }

    private func choose(_ out: Sharing.Out) -> some View {
        let one = out.names.count == 1
        let these = one ? "this link" : "one of these links"
        return Form {
            if choice.logins || !one {
                Section {
                    if choice.logins {
                        Label("Whoever opens \(these) is signed in to your accounts as you, without needing your password. They can read, post and change things there.", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(.red)
                    }
                    if !one { Text(out.names.joined(separator: ", ")).foregroundStyle(.secondary) }
                }
            }
            Section {
                Toggle(isOn: $choice.logins) { row("Logins", "Cookies and what sites saved") }
                Toggle(isOn: $choice.history) { row("History", "The last pages visited") }
                if sharing.hasProxy {
                    Toggle(isOn: $choice.proxy) { row("Proxy", choice.proxy ? "Its address, user name and password" : "Without it, their copy loads nothing until they set a proxy") }
                }
            }
            Section("The link works for") {
                Picker("The link works for", selection: $choice.hours) {
                    Text("1 hour").tag(1)
                    Text("1 day").tag(24)
                    Text("7 days").tag(168)
                }
                .pickerStyle(.segmented)
            }
            Section {
                Toggle("I trust the person who gets \(one ? "this link" : "these links")", isOn: $trusted)
                    .accessibilityIdentifier("trust")
            } footer: {
                Text((one ? "" : "One link for each profile. The server takes 5 new links a minute. ")
                    + "Encrypted on this iPhone. The server never gets the key, hands a profile out once, and deletes it then or when time is up. Bookmarks are not included. A few sites, like WhatsApp Web, will still ask them to sign in.")
            }
        }
    }

    private func made(_ out: Sharing.Out) -> some View {
        let links = out.links.compactMap { made in made.link.map { "\(made.profile): \($0)" } }
        return List {
            if let busy = out.busy {
                Section {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(busy)
                    }
                    if out.names.count > 1 { Button("Stop") { sharing.stop() } }
                }
            }
            ForEach(out.links) { made in
                Section(made.profile) {
                    if let link = made.link {
                        Text(link)
                            .font(.system(.footnote, design: .monospaced))
                            .lineLimit(3)
                            .textSelection(.enabled)
                            .accessibilityIdentifier("link-\(made.profile)")
                        if !made.summary.isEmpty { Text("In it: \(made.summary).").font(.footnote).foregroundStyle(.secondary) }
                        Button("Copy") { UIPasteboard.general.string = link }
                    }
                    if let problem = made.problem { Text(problem).foregroundStyle(.red) }
                    if made.link == nil && made.problem == nil { Text("Cancelled. Nobody can open it any more.") }
                }
            }
            if out.busy == nil && !links.isEmpty {
                Section {
                    if links.count > 1 { Button("Copy All") { UIPasteboard.general.string = links.joined(separator: "\n") } }
                    ShareLink("Send…", item: links.joined(separator: "\n"))
                    Button(links.count > 1 ? "Cancel Links" : "Cancel Link", role: .destructive) { sharing.cancelLinks() }
                } footer: {
                    Text("A link opens once. Anyone who has it can be the one to open it, so send it privately. You can cancel while this screen is up. After someone has opened one, only the sites themselves can end their access: sign out of all devices there, or change the password.")
                }
            }
        }
    }

    private func row(_ title: String, _ detail: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title)
            Text(detail).font(.footnote).foregroundStyle(.secondary)
        }
    }
}
