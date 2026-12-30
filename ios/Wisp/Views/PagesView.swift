import SwiftUI

/// Title over address, as the suggestions and the full list both show a page.
struct PageRow: View {
    let page: Page

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).lineLimit(1).foregroundStyle(.primary)
            Text(page.url).font(.caption).lineLimit(1).truncationMode(.middle).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
    }

    private var title: String {
        if !page.title.isEmpty { return page.title }
        guard let host = URL(string: page.url)?.host() else { return page.url }
        return host.hasPrefix("www.") ? String(host.dropFirst(4)) : host
    }
}

/// Bookmarks and history that match what is typed, above the address bar. The X forgets a line.
struct SuggestionList: View {
    @EnvironmentObject var hub: Hub
    let typed: String
    let open: (String) -> Void

    var body: some View {
        let s = hub.state
        let found = suggestions(typed, bookmarks: s.bookmarks, history: s.history, here: s.active.flatMap { s.sites[$0] })
        if !found.marks.isEmpty || !found.past.isEmpty {
            let lines = VStack(spacing: 0) {
                ForEach(found.marks) { row($0, marked: true) }
                ForEach(found.past) { row($0, marked: false) }
            }
            // Every line when there is room; with the phone sideways, what fits above the keyboard, scrolling to the rest.
            ViewThatFits(in: .vertical) {
                lines
                ScrollView { lines }
            }
            .background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .padding(.horizontal, 8)
            .padding(.vertical, 4)
        }
    }

    private func row(_ page: Page, marked: Bool) -> some View {
        HStack(spacing: 8) {
            Button { open(page.url) } label: {
                HStack(spacing: 8) {
                    Image(systemName: marked ? "star.fill" : "clock").font(.footnote).foregroundStyle(.secondary)
                        .accessibilityLabel(marked ? "Bookmark" : "History")
                    PageRow(page: page)
                }
            }
            .buttonStyle(.plain)
            Button {
                if marked { hub.removeBookmark(page.url) } else { hub.removeHistory(page.url) }
            } label: {
                Image(systemName: "xmark").font(.footnote).foregroundStyle(.secondary).frame(width: 32, height: 44)
            }
            .accessibilityLabel(marked ? "Remove bookmark" : "Remove from history")
        }
        .padding(.leading, 12)
        .padding(.trailing, 4)
    }
}

/// Every bookmark, and every page the profile on screen remembers.
struct PagesView: View {
    @EnvironmentObject var hub: Hub
    @Environment(\.dismiss) private var dismiss
    @State private var past = false
    @State private var query = ""
    @State private var clearing = false

    var body: some View {
        let s = hub.state
        let active = s.active ?? ""
        let shown = matching(past ? s.history : s.bookmarks, query)
        NavigationStack {
            List {
                ForEach(shown) { page in
                    Button {
                        hub.go(page.url)
                        dismiss()
                    } label: { PageRow(page: page) }
                }
                .onDelete { offsets in
                    for i in offsets {
                        if past { hub.removeHistory(shown[i].url) } else { hub.removeBookmark(shown[i].url) }
                    }
                }
            }
            .listStyle(.plain)
            .overlay {
                if shown.isEmpty {
                    Text(!query.isEmpty ? "Nothing matches." : past ? "No pages yet." : "No bookmarks yet. Open a page and choose Add Bookmark in the menu.")
                        .foregroundStyle(.secondary)
                        .multilineTextAlignment(.center)
                        .padding()
                }
            }
            .safeAreaInset(edge: .top) {
                Picker("Show", selection: $past) {
                    Text("Bookmarks").tag(false)
                    Text("History of \(active)").tag(true)
                }
                .pickerStyle(.segmented)
                .padding(.horizontal)
                .padding(.vertical, 6)
                .background(.bar)
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: past ? "Search this history" : "Search bookmarks")
            .autocorrectionDisabled()
            .textInputAutocapitalization(.never)
            .navigationTitle(past ? "History" : "Bookmarks")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
                if past && !s.history.isEmpty {
                    ToolbarItem(placement: .bottomBar) { Button("Clear this history", role: .destructive) { clearing = true } }
                }
            }
            .confirmationDialog("Clear the history of \(active)?", isPresented: $clearing, titleVisibility: .visible) {
                Button("Clear", role: .destructive) { hub.clearHistory() }
            } message: {
                Text("wisp forgets the pages this profile visited. It stays signed in. This cannot be undone.")
            }
        }
        .onAppear { past = s.bookmarks.isEmpty }
    }
}
