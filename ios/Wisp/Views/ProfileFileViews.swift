import SwiftUI
import UniformTypeIdentifiers

private struct ZipDocument: FileDocument {
    static let readableContentTypes: [UTType] = [.zip]
    let data: Data
    init(data: Data) { self.data = data }
    init(configuration: ReadConfiguration) throws { data = configuration.file.regularFileContents ?? Data() }
    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper { FileWrapper(regularFileWithContents: data) }
}

/// Saves a profile to a file, after saying what will be in it.
struct ExportProfile: ViewModifier {
    @EnvironmentObject var hub: Hub
    let name: String
    @Binding var asking: Bool
    @State private var file: ZipDocument?
    @State private var saving = false
    @State private var working = false

    func body(content: Content) -> some View {
        content
            .alert("Export \(name) to a file?", isPresented: $asking) {
                Button("Settings Only") { export(logins: false) }
                Button("Include Logins") { export(logins: true) }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text("The file contains history and settings. Include Logins also saves cookies and site storage in the file. Anyone with that file can use the saved logins. Keep it private.")
            }
            .fileExporter(isPresented: $saving, document: file, contentType: .zip, defaultFilename: "wisp-\(name).zip") { result in
                switch result {
                case .success: hub.say("Saved \(name) as a file.")
                case .failure(let error): hub.say("Could not save \(name): \(error.localizedDescription)")
                }
                file = nil
            }
    }
    private func export(logins: Bool) {
        guard !working else { return }
        working = true
        Task {
            defer { working = false }
            do {
                let bytes = logins ? try await hub.exportFileWithLogins(name) : try hub.exportFile(name)
                file = ZipDocument(data: bytes)
                saving = true
            } catch { hub.say("Could not save \(name): \(error.localizedDescription)") }
        }
    }

}

/// A profile from a file, on the screen that adds a shared one.
struct ImportFileSection: View {
    @EnvironmentObject var hub: Hub
    let done: () -> Void
    @State private var choosing = false
    @State private var problem: String?
    @State private var pending: Data?
    @State private var confirm = false

    var body: some View {
        Section {
            Button("Choose a File…") { problem = nil; choosing = true }
                .fileImporter(isPresented: $choosing, allowedContentTypes: [.zip]) { picked in
                    guard case .success(let url) = picked else { return }
                    let scoped = url.startAccessingSecurityScopedResource()
                    defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                    do {
                        // A profile file is small: more than this is some other file, and is not read.
                        let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
                        guard size <= ProfileFile.entriesMax * ProfileFile.entryMax else { throw ProfileFile.Bad() }
                        let data = try Data(contentsOf: url)
                        if try ProfileFile.entries(data).keys.contains(where: { $0.hasPrefix("logins.") }) {
                            pending = data
                            confirm = true
                        } else {
                            try hub.importFile(data)
                            done()
                        }
                    } catch { problem = "Could not import: \(error.localizedDescription)" }
                }
                .alert("Import saved logins?", isPresented: $confirm) {
                    Button("Import") {
                        guard let data = pending else { return }
                        pending = nil
                        Task {
                            do { _ = try await hub.importFileWithLogins(data); done() }
                            catch { problem = "Could not import: \(error.localizedDescription)" }
                        }
                    }
                    Button("Cancel", role: .cancel) { pending = nil }
                } message: {
                    Text("This profile may sign you in as someone else. Open files only from people you trust.")
                }
            if let problem { Text(problem).foregroundStyle(.red) }
        } footer: {
            Text("Choose a file saved with Export to a File.")
        }
    }
}
