import SwiftUI

/// The files pages saved. They are also in Files, under On My iPhone, wisp.
struct DownloadsView: View {
    @State private var files: [URL] = []

    var body: some View {
        List {
            ForEach(files, id: \.self) { file in
                ShareLink(item: file) { Label(file.lastPathComponent, systemImage: "doc") }
            }
            .onDelete { rows in
                rows.forEach { try? FileManager.default.removeItem(at: files[$0]) }
                load()
            }
        }
        .overlay { if files.isEmpty { Text("Nothing downloaded yet.").foregroundStyle(.secondary) } }
        .navigationTitle("Downloads")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear(perform: load)
    }

    private func load() {
        let folder = FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0]
        let found = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: [.contentModificationDateKey],
                                                                  options: .skipsHiddenFiles)) ?? []
        func date(_ u: URL) -> Date { (try? u.resourceValues(forKeys: [.contentModificationDateKey]))?.contentModificationDate ?? .distantPast }
        files = found.sorted { date($0) > date($1) }
    }
}
