import SwiftUI
import UIKit

/// Shared profiles coming in: paste the links, then for each one ask, fetch, show what is inside, and only then
/// add it.
struct IncomingView: View {
    @EnvironmentObject var sharing: Sharing
    let done: () -> Void
    @State private var text = ""
    @State private var bad = false

    var body: some View {
        NavigationStack {
            if let incoming = sharing.incoming { one(incoming) } else { paste }
        }
        .interactiveDismissDisabled(sharing.incoming?.got != nil || sharing.incoming?.busy == true)
    }

    private var paste: some View {
        Form {
            Section {
                TextEditor(text: $text)
                    .font(.system(.footnote, design: .monospaced))
                    .frame(height: 110)
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("shareText")
                PasteButton(payloadType: String.self) { strings in
                    DispatchQueue.main.async { text = strings.joined(separator: "\n") }
                }
            } footer: {
                Text("Paste the share link someone sent you, or several at once.")
            }
            if bad { Text("There is no whole wisp share link in that. Copy all of it, the part after # too.").foregroundStyle(.red) }
            ImportFileSection(done: done)
        }
        .onChange(of: text) { bad = false }
        .navigationTitle("Add a Shared Profile")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { done() } }
            ToolbarItem(placement: .confirmationAction) {
                Button("Open") { bad = !sharing.offer(text, from: nil) }
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
    }

    private func one(_ i: Sharing.In) -> some View {
        Form {
            if i.total > 1 { Text("Link \(i.number) of \(i.total)").foregroundStyle(.secondary) }
            if let got = i.got {
                inside(got)
            } else if i.problem == nil {
                Section {
                    Text("Someone sent you a wisp profile. You see what is in it before anything is added.")
                } footer: {
                    Text("Opening the link uses it up for everyone else.")
                }
            }
            if let problem = i.problem { Text(problem).foregroundStyle(.red) }
            Section {
                if i.busy {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text(i.got == nil ? "Opening..." : "Adding...")
                    }
                } else if i.got != nil {
                    Button(i.added == nil ? "Add Profile" : "Try Again") { sharing.accept() }
                    Button(i.added == nil ? "Close" : "Done") { skip() }
                } else {
                    Button(i.problem == nil ? "Open the Link" : "Try Again") { sharing.fetch() }
                    Button("Not Now", role: .cancel) { skip() }
                }
            } footer: {
                if i.got != nil && i.added == nil { Text("Close and this link cannot be used again.") }
            }
        }
        .navigationTitle(i.got.map { "Add \($0.name)?" } ?? (i.problem == nil ? "Open a Shared Profile?" : "Could Not Open It"))
        .navigationBarTitleDisplayMode(.inline)
    }

    private func skip() {
        sharing.skip()
        if sharing.incoming == nil { done() }
    }

    @ViewBuilder
    private func inside(_ got: SharedProfile) -> some View {
        let sites = got.sites()
        Section {
            if sites.isEmpty {
                Text("It has no logins in it.")
            } else {
                Label("You will be signed in as the person who sent this. They can see what you do in these accounts, so do not enter your own passwords or cards there.", systemImage: "exclamationmark.triangle.fill")
                    .foregroundStyle(.red)
                Text("\(got.cookies.count) \(got.cookies.count == 1 ? "cookie" : "cookies"), \(sites.count) \(sites.count == 1 ? "site" : "sites"): "
                    + sites.prefix(8).joined(separator: ", ") + (sites.count > 8 ? " and \(sites.count - 8) more" : ""))
            }
            if !got.history.isEmpty { Text("\(got.history.count) \(got.history.count == 1 ? "page" : "pages") of history") }
            if got.proxy.kind != .none {
                Text("Its pages go through the sender's proxy, \(got.proxy.host). Whoever runs it sees which sites you open.")
            } else if got.locked {
                Text("It used a proxy that is not included. It loads nothing until you set one, or choose None.")
            }
        } footer: {
            Text("It becomes a profile of its own and cannot reach your other profiles.")
        }
    }
}
