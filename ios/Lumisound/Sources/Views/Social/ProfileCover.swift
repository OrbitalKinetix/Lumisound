import SwiftUI

// MARK: - Profile "cover" (2026-12-21 redo)
//
// The 2026-11 stage put a centred avatar half under the navigation bar,
// with the bar's title drawn on top of it. The cover instead runs the banner
// up behind the status bar (the bar itself is transparent and untitled), puts
// the avatar on the banner's lower-left edge with the actions beside it, and
// lays the identity and bio out left-aligned underneath, like a page header.
// Below it the profile is one scroll of titled sections (Showcase,
// Listening, Wall) with a jump bar, instead of three tabs that hid two thirds
// of the page. Plain shapes only; nothing here runs a per-frame timeline.

enum ProfileSection: String, CaseIterable, Identifiable {
    case showcase = "Showcase"
    case listening = "Listening"
    case wall = "Wall"
    var id: String { rawValue }
    var icon: String {
        switch self {
        case .showcase: return "sparkles.rectangle.stack"
        case .listening: return "waveform"
        case .wall: return "bubble.left.and.text.bubble.right"
        }
    }
}

struct ProfileCover<Avatar: View, Actions: View>: View {
    let mainAccent: Color
    let subAccent: Color
    let bannerImage: UIImage?
    let avatarFrame: String
    let avatarDecoration: String
    let profileEffect: String
    let isOnline: Bool?
    @ViewBuilder let avatar: () -> Avatar
    @ViewBuilder let actions: () -> Actions

    static var bannerHeight: CGFloat { 250 }
    private let avatarSize: CGFloat = 96

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            banner
                .frame(height: Self.bannerHeight)
                .frame(maxWidth: .infinity)
                .clipped()
                .visualEffect { content, proxy in
                    let pull = max(0, proxy.frame(in: .scrollView).minY)
                    return content.scaleEffect(1 + pull / Self.bannerHeight, anchor: .bottom)
                }
            HStack(alignment: .bottom, spacing: 12) {
                avatarStack
                Spacer(minLength: 8)
                actions()
                    .padding(.bottom, 6)
            }
            .padding(.horizontal, 18)
            .padding(.top, -avatarSize * 0.55)
        }
    }

    private var banner: some View {
        ZStack {
            if let bannerImage {
                AnimatedImageView(image: bannerImage, contentMode: .scaleAspectFill)
            } else {
                LinearGradient(colors: [mainAccent, subAccent], startPoint: .topLeading, endPoint: .bottomTrailing)
            }
            ProfileEffectOverlay(style: ProfileEffectStyle.from(profileEffect), mainTint: mainAccent, subTint: subAccent)
            // Readable status bar on top, a soft fade into the page below.
            LinearGradient(colors: [.black.opacity(0.45), .clear], startPoint: .top, endPoint: .center)
            LinearGradient(colors: [.clear, AppTheme.background.opacity(0.65), AppTheme.background], startPoint: .center, endPoint: .bottom)
        }
    }

    private var avatarStack: some View {
        ZStack(alignment: .bottomTrailing) {
            ZStack {
                AvatarFrameOverlay(style: AvatarFrameStyle.from(avatarFrame), diameter: avatarSize, mainTint: mainAccent, subTint: subAccent)
                avatar()
                    .frame(width: avatarSize, height: avatarSize)
                    .clipShape(Circle())
                    .overlay(Circle().stroke(AppTheme.background, lineWidth: 5))
                    .shadowBehind(Circle(), opacity: 0.45, radius: 12, y: 6)
                AvatarDecorationOverlay(style: AvatarDecorationStyle.from(avatarDecoration), diameter: avatarSize, mainTint: mainAccent, subTint: subAccent)
            }
            if let isOnline {
                Circle()
                    .fill(isOnline ? AppTheme.success : AppTheme.textSecondary.opacity(0.6))
                    .frame(width: 20, height: 20)
                    .overlay(Circle().stroke(AppTheme.background, lineWidth: 4))
                    .offset(x: -2, y: -2)
                    .accessibilityLabel(isOnline ? "Online" : "Offline")
            }
        }
    }
}

/// Name, handle, status and bio, left-aligned under the cover.
struct ProfileIdentityHeader: View {
    let displayName: String
    let username: String
    let pronouns: String?
    let statusEmoji: String?
    let statusText: String?
    let discordVerified: Bool
    let discordUsername: String?
    let bio: Text?
    let tint: Color

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(displayName)
                    .font(.system(size: 30, weight: .heavy, design: .rounded))
                    .foregroundStyle(AppTheme.textPrimary)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
                if discordVerified {
                    Image(systemName: "checkmark.seal.fill")
                        .font(.system(size: 18, weight: .bold))
                        .foregroundStyle(Color(red: 0.345, green: 0.396, blue: 0.949))
                        .accessibilityLabel("Verified")
                }
            }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 6) { handleParts }
                VStack(alignment: .leading, spacing: 2) { handleParts }
            }
            .font(.subheadline)
            .foregroundStyle(AppTheme.textSecondary)
            .lineLimit(1)

            if let statusText, !statusText.isEmpty {
                HStack(spacing: 6) {
                    if let statusEmoji, !statusEmoji.isEmpty { Text(statusEmoji) } else { Circle().fill(tint).frame(width: 7, height: 7) }
                    Text(statusText).lineLimit(2)
                }
                .font(.subheadline.weight(.semibold))
                .foregroundStyle(AppTheme.textPrimary)
                .padding(.horizontal, 12)
                .padding(.vertical, 7)
                .background(Capsule().fill(tint.opacity(0.16)))
            }
            if let bio {
                bio
                    .font(.body)
                    .foregroundStyle(AppTheme.textPrimary.opacity(0.92))
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.top, 2)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 20)
    }

    @ViewBuilder private var handleParts: some View {
        Text("@\(username)")
        if let pronouns, !pronouns.isEmpty {
            Text("·")
            Text(pronouns)
        }
        if discordVerified, let discordUsername, !discordUsername.isEmpty {
            Text("·")
            Label(discordUsername, systemImage: "gamecontroller.fill").labelStyle(.titleAndIcon)
        }
    }
}

/// Compact stat tiles (two per row on narrow phones, four across otherwise).
struct ProfileStatTiles: View {
    let stats: [ProfileStat]
    let tint: Color

    var body: some View {
        if !stats.isEmpty {
            LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: 8), count: min(4, stats.count)), spacing: 8) {
                ForEach(stats) { stat in
                    VStack(spacing: 4) {
                        Image(systemName: stat.icon).font(.caption.weight(.bold)).foregroundStyle(tint)
                        Text(stat.value)
                            .font(.system(.headline, design: .rounded).weight(.heavy))
                            .foregroundStyle(AppTheme.textPrimary)
                            .monospacedDigit()
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                        Text(stat.label)
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(AppTheme.textSecondary)
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                    }
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 10)
                    .background(RoundedRectangle(cornerRadius: 16, style: .continuous).fill(Color.white.opacity(0.06)))
                    .accessibilityElement(children: .combine)
                }
            }
            .padding(.horizontal, 16)
        }
    }
}

/// The jump bar: taps scroll to a section; the last one jumped to is lit.
struct ProfileSectionJumpBar: View {
    let current: ProfileSection
    let tint: Color
    let onJump: (ProfileSection) -> Void

    var body: some View {
        HStack(spacing: 6) {
            ForEach(ProfileSection.allCases) { section in
                let on = section == current
                Button { onJump(section) } label: {
                    Label(section.rawValue, systemImage: section.icon)
                        .font(.subheadline.weight(.semibold))
                        .lineLimit(1)
                        .foregroundStyle(on ? Color.white : AppTheme.textSecondary)
                        .padding(.vertical, 9)
                        .frame(maxWidth: .infinity)
                        .background(Capsule().fill(on ? AnyShapeStyle(tint.gradient) : AnyShapeStyle(Color.clear)))
                        .contentShape(Capsule())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("profile.jump.\(section.rawValue.lowercased())")
                .accessibilityAddTraits(on ? .isSelected : [])
            }
        }
        .padding(4)
        .background(Capsule().fill(.ultraThinMaterial))
        .overlay(Capsule().stroke(Color.white.opacity(0.08), lineWidth: 1))
        .padding(.horizontal, 16)
        .padding(.vertical, 6)
        .animation(LumiMotion.fade(0.18), value: current)
    }
}

/// A section title on the profile page.
struct ProfileSectionTitle: View {
    let section: ProfileSection
    let tint: Color
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: section.icon).font(.subheadline.weight(.bold)).foregroundStyle(tint)
            Text(section.rawValue)
                .font(.system(.title3, design: .rounded).weight(.bold))
                .foregroundStyle(AppTheme.textPrimary)
            Rectangle().fill(AppTheme.textSecondary.opacity(0.18)).frame(height: 1)
        }
        .padding(.horizontal, 20)
        .padding(.top, 10)
        .accessibilityAddTraits(.isHeader)
    }
}
