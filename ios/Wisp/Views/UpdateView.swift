import SwiftUI

/// "wisp 0.2.0 is out", with a way to the download page. Dismissed, it stays away until the next start.
struct UpdateNotice: View {
    @ObservedObject var updates: UpdateCheck
    /// The profile list is as grey as the usual card, in light mode.
    var card: UIColor = .secondarySystemBackground

    var body: some View {
        if let version = updates.notice {
            HStack(spacing: 0) {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 0) {
                        words(version)
                        Spacer(minLength: 12)
                        get
                    }
                    VStack(alignment: .leading, spacing: 0) { // large text
                        words(version).padding(.top, 10)
                        get
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                Button { updates.dismiss() } label: {
                    Image(systemName: "xmark").frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
                }
                .accessibilityLabel("Dismiss")
            }
            .font(.footnote)
            .padding(.leading, 12)
            .background(Color(card), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .padding(.horizontal)
            .padding(.vertical, 4)
        }
    }

    private func words(_ version: String) -> some View { Text(UpdateAnswer.newer(version).text) }

    private var get: some View {
        Button { updates.get() } label: {
            Text("Get It").fontWeight(.semibold).frame(minWidth: 44, minHeight: 44).contentShape(Rectangle())
        }
        .accessibilityHint("Opens the download page in your browser")
    }
}

struct UpdateSection: View {
    @EnvironmentObject var hub: Hub
    var body: some View { UpdateRows(updates: hub.updates) }
}

private struct UpdateRows: View {
    @ObservedObject var updates: UpdateCheck
    @State private var checking = false
    @State private var answer: UpdateAnswer?

    var body: some View {
        Section {
            LabeledContent("Version", value: updates.installed)
            Toggle("Check for Updates", isOn: Binding(get: { updates.on }, set: { answer = nil; updates.setOn($0) }))
            if let release = updates.release {
                LabeledContent(UpdateAnswer.newer(release.version).text) {
                    Button("Get It") { updates.get() }.accessibilityHint("Opens the download page in your browser")
                }
            }
            Button(action: check) {
                HStack {
                    Text("Check Now")
                    Spacer()
                    if checking { ProgressView() }
                }
            }
            .disabled(!updates.on || checking)
            // A newer version has its row above.
            if let answer, answer != updates.release.map({ .newer($0.version) }) { Text(answer.text).foregroundStyle(.secondary) }
        } header: {
            Text("Updates")
        } footer: {
            Text("wisp asks browser.yashnas.xyz directly, not through a profile's proxy, and sends nothing about you.")
        }
    }

    private func check() {
        checking = true
        answer = nil
        Task {
            answer = await updates.check()
            checking = false
            if let answer { AccessibilityNotification.Announcement(answer.text).post() }
        }
    }
}
