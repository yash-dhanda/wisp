import SwiftUI

extension Color {
    init(hex: UInt32) {
        self.init(red: Double((hex >> 16) & 0xFF) / 255, green: Double((hex >> 8) & 0xFF) / 255, blue: Double(hex & 0xFF) / 255)
    }
}

/// A profile's colour and initials, as on desktop and Android. Asleep profiles go grey.
struct Avatar: View {
    let name: String
    let awake: Bool
    var size: CGFloat = 28

    var body: some View {
        Text(initials(name))
            .font(.system(size: size * 0.4, weight: .semibold))
            .foregroundStyle(awake ? Color.white : Color.secondary)
            .frame(width: size, height: size)
            .background(Circle().fill(awake ? Color(hex: avatarColour(name)) : Color(.tertiarySystemFill)))
            .accessibilityHidden(true)
    }
}

struct Banner: View {
    let text: String
    let onDismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Text(text).font(.footnote).frame(maxWidth: .infinity, alignment: .leading)
            Button(action: onDismiss) { Image(systemName: "xmark") }
                .accessibilityLabel("Dismiss")
        }
        .padding(12)
        .background(Color(.secondarySystemBackground), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .padding(.horizontal)
        .padding(.vertical, 4)
    }
}
