import SwiftUI

/// A screen's quick menu: its top-bar actions as one group, centred at the
/// top of the screen (placed with `ToolbarItem(placement: .principal)`), so
/// the actions sit under the Dynamic Island instead of crowding the trailing
/// corner. iOS draws the one Liquid Glass capsule around the group.
struct QuickMenuBar<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        HStack(spacing: 22) {
            content()
        }
        .font(.system(size: 17, weight: .semibold))
        .tint(AppTheme.dynamicAccent)
        .padding(.horizontal, 6)
        .fixedSize()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("quickMenu")
    }
}
