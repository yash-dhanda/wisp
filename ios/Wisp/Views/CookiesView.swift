import SwiftUI
import UniformTypeIdentifiers

/// The profile whose cookie screen is up.
struct CookieTarget: Identifiable {
    let name: String
    var id: String { name }
}

/// Put cookies from somewhere else into a profile. The same three kinds of text as desktop and Android.
struct CookiesView: View {
    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    let target: CookieTarget
    var onDone: () -> Void = {}

    @State private var text = ""
    @State private var site = ""
    @State private var problem: String?
    @State private var choosing = false

    /// A plain name=value list does not say which site it is for.
    private var plain: Bool {
        let t = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return !t.isEmpty && !t.hasPrefix("[") && !t.hasPrefix("{") && !t.contains("\t")
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextEditor(text: $text)
                        .font(.system(.footnote, design: .monospaced))
                        .frame(height: 140)
                        .accessibilityIdentifier("cookieText")
                    Button("Choose a File…") { choosing = true }
                } footer: {
                    Text("Paste cookies from an extension like Cookie-Editor (JSON), a cookies.txt file, or a plain name=value; list.")
                }
                if plain {
                    Section("Site these belong to") {
                        TextField("example.com", text: $site)
                            .keyboardType(.URL)
                            .accessibilityIdentifier("cookieSite")
                    }
                }
                if let problem { Text(problem).foregroundStyle(.red) }
                Section {} footer: {
                    Text("Cookies sign this profile in as whoever they came from. Cookies it already has with the same names are replaced.")
                }
            }
            .textInputAutocapitalization(.never)
            .autocorrectionDisabled()
            .navigationTitle("Cookies for \(target.name)")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Import") {
                        problem = hub.importCookies(target.name, text, site: site)
                        if problem == nil {
                            dismiss()
                            onDone()
                        }
                    }
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
            }
        }
        .onChange(of: text) { problem = nil }
        .onAppear {
            guard let now = hub.state.sites[target.name], let url = URL(string: now), let host = url.host() else { return }
            site = url.scheme == "http" ? "http://\(host)" : host
        }
        .fileImporter(isPresented: $choosing, allowedContentTypes: [.text, .json, .data]) { picked in
            guard case .success(let url) = picked else { return }
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            // A cookie file is small: more than this is some other file.
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize) ?? 0
            guard size <= 4_000_000, let read = try? String(contentsOf: url, encoding: .utf8) else {
                problem = "That file is not a cookie file."
                return
            }
            text = read
        }
    }
}
