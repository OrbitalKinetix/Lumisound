import SwiftUI

// MARK: - Home hero + quick actions (2026-12-21 revamp)
//
// The top of Home used to be three separate pieces: a greeting over a
// blurred banner, a "Paused" card that only showed while paused, and a
// sideways-scrolling row of action chips (with Customize as a lone toolbar
// button). They are now one hero card and a 2×2 grid of actions, so the
// whole "what now?" area fits on screen without sideways scrolling.

struct HubHero: View {
    let displayName: String?
    let songsPlayedToday: Int
    var customGreeting: String = ""
    var accent: Color = AppTheme.dynamicAccent
    let onCustomize: () -> Void

    @EnvironmentObject private var player: AudioPlayerManager
    /// `ContentView`'s tab selection; 1 is Now Playing.
    @AppStorage("selected_tab") private var selectedAppTab = 0

    private var greeting: String {
        switch Calendar.current.component(.hour, from: Date()) {
        case 5..<12:  return "Good morning"
        case 12..<17: return "Good afternoon"
        case 17..<22: return "Good evening"
        default:      return "Good night"
        }
    }

    private var subtitle: String {
        guard songsPlayedToday > 0 else { return "Ready to listen?" }
        return "\(songsPlayedToday) song\(songsPlayedToday == 1 ? "" : "s") played today"
    }

    private var title: String {
        let custom = customGreeting.trimmingCharacters(in: .whitespacesAndNewlines)
        if !custom.isEmpty { return custom }
        return displayName.map { "\(greeting),\n\($0)" } ?? greeting
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: 6) {
                    Text(Date().formatted(.dateTime.weekday(.wide).month(.abbreviated).day()).uppercased())
                        .font(.caption.weight(.heavy))
                        .kerning(1.1)
                        .foregroundStyle(accent)
                    Text(title)
                        .font(.system(size: 30, weight: .heavy, design: .rounded))
                        .foregroundStyle(AppTheme.textPrimary)
                        .lineLimit(3)
                        .minimumScaleFactor(0.7)
                    if customGreeting.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        Text(subtitle)
                            .font(.subheadline.weight(.medium))
                            .foregroundStyle(AppTheme.textSecondary)
                    }
                }
                Spacer(minLength: 8)
                Button(action: onCustomize) {
                    Image(systemName: "slider.horizontal.3")
                        .font(.system(size: 15, weight: .bold))
                        .foregroundStyle(AppTheme.textPrimary)
                        .frame(width: 38, height: 38)
                        .background(Circle().fill(Color.white.opacity(0.10)))
                }
                .buttonStyle(PressableButtonStyle())
                .accessibilityLabel("Customize Home")
                .accessibilityIdentifier("home.customize")
            }

            if let song = player.currentSong {
                nowStrip(song)
            }
        }
        .padding(18)
        .background {
            HeroArtworkBackdrop(song: player.currentSong, height: 260)
        }
        .clipShape(RoundedRectangle(cornerRadius: 28, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 28, style: .continuous).stroke(Color.white.opacity(0.07), lineWidth: 1))
        .padding(.horizontal, 16)
        .animation(LumiMotion.fade(0.25), value: player.currentSong?.id)
    }

    /// What's playing or paused: the strip opens Now Playing, the button
    /// plays or pauses in place.
    private func nowStrip(_ song: Song) -> some View {
        HStack(spacing: 12) {
            Button {
                selectedAppTab = 1
            } label: {
                HStack(spacing: 12) {
                    ArtworkThumbnail(song: song, size: 50)
                        .clipShape(RoundedRectangle(cornerRadius: 10, style: .continuous))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(player.isPlaying ? "NOW PLAYING" : "PAUSED")
                            .font(.caption2.weight(.heavy))
                            .kerning(0.8)
                            .foregroundStyle(accent)
                        Text(song.displayName)
                            .font(.subheadline.weight(.semibold))
                            .foregroundStyle(AppTheme.textPrimary)
                            .lineLimit(1)
                        Text(song.artistName)
                            .font(.caption)
                            .foregroundStyle(AppTheme.textSecondary)
                            .lineLimit(1)
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens Now Playing")
            .accessibilityIdentifier("home.nowStrip")

            Button {
                player.togglePlayPause()
            } label: {
                Image(systemName: player.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: 17, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 44, height: 44)
                    .background(accent.gradient, in: Circle())
            }
            .buttonStyle(PressableButtonStyle())
            .accessibilityLabel(player.isPlaying ? "Pause" : "Resume \(song.displayName)")
            .accessibilityIdentifier("home.playPause")
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(.ultraThinMaterial))
    }
}

/// Shuffle All, Surprise Me, Hum to Search and Name That Tune as a 2×2 grid.
struct HubQuickActionsGrid: View {
    let hasLibrary: Bool
    let songCount: Int
    var accent: Color = AppTheme.dynamicAccent
    let onShuffleAll: () -> Void
    let onSurpriseMe: () -> Void
    let onHumToSearch: () -> Void
    let onNameThatTune: () -> Void

    private let columns = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]

    var body: some View {
        LazyVGrid(columns: columns, spacing: 10) {
            tile("Shuffle All", "\(songCount.formatted(.number.notation(.compactName))) songs", "shuffle", enabled: hasLibrary, id: "home.shuffleAll", action: onShuffleAll)
            tile("Surprise Me", "From songs you've missed", "sparkles", enabled: hasLibrary, id: "home.surprise", action: onSurpriseMe)
            tile("Hum to Search", "Find it by humming", "waveform", enabled: hasLibrary, id: "home.hum", action: onHumToSearch)
            tile("Name That Tune", "A quick music game", "music.quarternote.3", enabled: true, id: "home.nameThatTune", action: onNameThatTune)
        }
        .padding(.horizontal, 16)
    }

    private func tile(_ title: String, _ subtitle: String, _ icon: String, enabled: Bool, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .bold))
                    .foregroundStyle(.white)
                    .frame(width: 36, height: 36)
                    .background(accent.gradient, in: RoundedRectangle(cornerRadius: 11, style: .continuous))
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.subheadline.weight(.bold))
                        .foregroundStyle(AppTheme.textPrimary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                    Text(subtitle)
                        .font(.caption2)
                        .foregroundStyle(AppTheme.textSecondary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.8)
                }
                Spacer(minLength: 0)
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .cellSurface(in: RoundedRectangle(cornerRadius: 16, style: .continuous), fallback: AppTheme.surface.opacity(0.6))
        }
        .buttonStyle(PressableButtonStyle())
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.4)
        .accessibilityIdentifier(id)
    }
}
