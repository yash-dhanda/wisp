import SwiftUI

/// The page menu's text size for the profile on screen.
struct TextSizeMenu: View {
    @EnvironmentObject var hub: Hub
    let profile: String

    var body: some View {
        let size = hub.profiles.textSize(profile)
        Picker(selection: Binding(get: { size }, set: { hub.setTextSize(profile, $0) })) {
            ForEach(textSizes.sorted(), id: \.self) { Text("\($0)%").tag($0) }
        } label: {
            Label("Text Size: \(size)%", systemImage: "textformat.size")
        }
        .pickerStyle(.menu)
    }
}
