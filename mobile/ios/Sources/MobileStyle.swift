import SwiftUI

enum MobileStyle {
    static let accent = Color.blue
    static let canvas = Color(uiColor: .systemGroupedBackground)
    static let panel = Color(uiColor: .secondarySystemGroupedBackground)
    static let border = Color(uiColor: .separator).opacity(0.28)
    static let radius: CGFloat = 16
}

struct MobileIcon: View {
    let systemName: String
    var color: Color = MobileStyle.accent

    var body: some View {
        Image(systemName: systemName)
            .font(.system(size: 16, weight: .semibold))
            .foregroundStyle(color)
            .frame(width: 36, height: 36)
            .background(color.opacity(0.12), in: RoundedRectangle(cornerRadius: 10))
            .accessibilityHidden(true)
    }
}

struct MobileCard<Content: View>: View {
    private let content: Content

    init(@ViewBuilder content: () -> Content) { self.content = content() }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) { content }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(16)
            .background(MobileStyle.panel, in: RoundedRectangle(cornerRadius: MobileStyle.radius))
            .overlay {
                RoundedRectangle(cornerRadius: MobileStyle.radius)
                    .strokeBorder(MobileStyle.border, lineWidth: 0.5)
            }
    }
}
