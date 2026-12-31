import Foundation

/// A bookmarked or visited page.
struct Page: Equatable, Identifiable {
    let url: String
    var title: String
    var id: String { url }
}

private func isWebPage(_ url: String) -> Bool { url.hasPrefix("http://") || url.hasPrefix("https://") }

/// History with `url` visited just now: newest first, each address once, the last 200.
func visit(_ pages: [Page], _ url: String, _ title: String) -> [Page] {
    guard isWebPage(url) else { return pages }
    return Array(([Page(url: url, title: title)] + pages.filter { $0.url != url }).prefix(200))
}

/// The title of a page already listed. Never adds one, so a forgotten page stays forgotten.
func retitle(_ pages: [Page], _ url: String, _ title: String) -> [Page] {
    guard !title.isEmpty else { return pages }
    return pages.map { $0.url == url ? Page(url: url, title: title) : $0 }
}

/// The pages that contain `typed` in their address or title; all of them when nothing is typed.
func matching(_ pages: [Page], _ typed: String) -> [Page] {
    let q = typed.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
    return q.isEmpty ? pages : pages.filter { $0.url.lowercased().contains(q) || $0.title.lowercased().contains(q) }
}

/// What shows under the address bar: up to 3 bookmarks, then this profile's history, 6 lines in all.
/// The page on screen is in the box already.
func suggestions(_ typed: String, bookmarks: [Page], history: [Page], here: String?) -> (marks: [Page], past: [Page]) {
    let marks = Array(matching(bookmarks, typed).prefix(3))
    let saved = Set(marks.map(\.url))
    let past = matching(history, typed).filter { !saved.contains($0.url) && $0.url != here }
    return (marks, Array(past.prefix(6 - marks.count)))
}

/// Bookmarks are one list for every profile; history is in the profile's folder and goes with it.
/// Same files as Android: one page per line, the address, a tab, the title.
extension Profiles {
    private var bookmarksFile: URL { root.appendingPathComponent(".bookmarks") }
    private func historyFile(_ name: String) -> URL { root.appendingPathComponent(name, isDirectory: true).appendingPathComponent("history") }

    private func readPages(_ file: URL) -> [Page] {
        var seen: Set<String> = []
        return ((try? String(contentsOf: file, encoding: .utf8)) ?? "").split(whereSeparator: \.isNewline).compactMap { line in
            let parts = line.split(separator: "\t", maxSplits: 1, omittingEmptySubsequences: false).map { $0.trimmingCharacters(in: .whitespaces) }
            guard let url = parts.first, isWebPage(url), seen.insert(url).inserted else { return nil }
            return Page(url: url, title: parts.count > 1 ? parts[1] : "")
        }
    }

    private func writePages(_ file: URL, _ pages: [Page]) {
        let lines = pages.map { $0.url + "\t" + $0.title.split(whereSeparator: \.isWhitespace).joined(separator: " ") }
        // A list that is there and cannot be read now is longer than `pages`.
        do { _ = try readKept(file) } catch { return }
        try? lines.joined(separator: "\n").write(to: file, atomically: true, encoding: .utf8)
    }

    func bookmarks() -> [Page] { readPages(bookmarksFile) }
    func saveBookmarks(_ pages: [Page]) { writePages(bookmarksFile, pages) }
    func history(_ name: String) -> [Page] { exists(name) ? readPages(historyFile(name)) : [] }
    func saveHistory(_ name: String, _ pages: [Page]) { if exists(name) { writePages(historyFile(name), pages) } }
}
