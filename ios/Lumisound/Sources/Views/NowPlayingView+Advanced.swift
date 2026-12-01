import SwiftUI

/// Now Playing → Advanced: the Advanced Sound Options as one-tap shortcuts
/// for the song that's playing -- the same settings as Settings → Sound →
/// Advanced Sound Options (core `SoundLabSettings`), with the core's
/// `sound_rules` notes when one needs a basic setting first or is taking
/// over from one. The full page is one tap away.
struct NowPlayingAdvancedPanel: View {
    @ObservedObject private var lab = SoundLabService.shared
    @EnvironmentObject private var player: AudioPlayerManager

    private let columns = [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)]

    var body: some View {
        let basic = player.audioSettings.basicSound
        let rules = Dictionary(uniqueKeysWithValues: advancedRules(basic: basic, lab: lab.settings).map { ($0.key, $0) })
        let held = basicOverrides(basic: basic, lab: lab.settings)
        VStack(alignment: .leading, spacing: 14) {
            group("Quality") {
                tile("Lumi Pure", "sparkles", on: lab.settings.pure, note: lab.settings.pure ? "Effects paused" : nil) { lab.settings.pure.toggle() }
                tile("True peak", "waveform.path.ecg", on: lab.settings.truePeak) { lab.settings.truePeak.toggle() }
                tile("Contour", "speaker.wave.1", on: lab.settings.contour, note: "Fuller at low volume") { lab.settings.contour.toggle() }
                tile("Headphones", "headphones.circle", on: lab.settings.headphoneAuto, note: lab.activeHeadphone.map { "Correcting \($0)" }) { lab.settings.headphoneAuto.toggle() }
                tile("Hearing Tune", "ear", on: lab.settings.hearingTune, note: hearingProfile() == nil ? "Take the check first" : nil, enabled: hearingProfile() != nil || lab.settings.hearingTune) { lab.settings.hearingTune.toggle() }
            }
            group("Space") {
                tile("Surround", "hifispeaker.2", on: lab.settings.surround, note: lab.settings.surround ? "Over Spatial Audio" : nil) { lab.settings.surround.toggle() }
                tile("8D Pro", "arrow.triangle.2.circlepath", on: lab.settings.orbitBars > 0,
                     note: lab.settings.orbitBars > 0 ? "\(lab.settings.orbitBars) bars a lap · tap to change" : "Follows the tempo") {
                    // Off → 2 → 4 → 8 → off.
                    let next: [UInt32: UInt32] = [0: 2, 2: 4, 4: 8, 8: 0]
                    lab.settings.orbitBars = next[lab.settings.orbitBars] ?? 0
                }
                if lab.settings.orbitBars > 0 {
                    tile("Vocals circle", "music.mic", on: lab.settings.orbitFocus == .vocals) {
                        lab.settings.orbitFocus = lab.settings.orbitFocus == .vocals ? .full : .vocals
                    }
                    tile("Height", "arrow.up.and.down", on: lab.settings.orbitHeight) { lab.settings.orbitHeight.toggle() }
                }
            }
            group("EQ, haptics & queue") {
                tile("EQ learns", "slider.vertical.3", on: lab.settings.eqLearn, note: rules["eq_learn"]?.needsMessage.map { _ in "Needs Equalizer + Auto EQ" }) { lab.settings.eqLearn.toggle() }
                tile("Adaptive haptics", "waveform", on: lab.settings.hapticsAdaptive, note: rules["haptics_adaptive"]?.needsMessage.map { _ in "Needs Music Haptics" }) { lab.settings.hapticsAdaptive.toggle() }
                tile("Watch taps", "applewatch.radiowaves.left.and.right", on: lab.settings.watchTaps, note: rules["watch_taps"]?.needsMessage.map { _ in "Needs Music Haptics" }) { lab.settings.watchTaps.toggle() }
                tile("Auto-shuffle", "shuffle", on: lab.settings.autoShuffleMinutes > 0,
                     note: lab.settings.autoShuffleMinutes > 0 ? "Every \(lab.settings.autoShuffleMinutes) min · tap to change" : nil) {
                    let next: [UInt32: UInt32] = [0: 10, 10: 20, 20: 30, 30: 60, 60: 0]
                    lab.settings.autoShuffleMinutes = next[lab.settings.autoShuffleMinutes] ?? 0
                }
                tile("Smart offline", "arrow.down.circle", on: lab.settings.smartOffline) { lab.settings.smartOffline.toggle() }
            }
            if !held.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    ForEach(held, id: \.basic) { o in
                        Label(o.message, systemImage: "arrow.triangle.branch")
                    }
                }
                .font(.caption2)
                .foregroundStyle(AppTheme.textSecondary)
            }
            NavigationLink {
                SoundLabView()
            } label: {
                HStack {
                    Label("All Advanced Sound Options", systemImage: "waveform.badge.magnifyingglass")
                        .font(.subheadline.weight(.semibold))
                    Spacer()
                    Image(systemName: "chevron.right").font(.caption.weight(.bold))
                }
                .foregroundStyle(AppTheme.dynamicAccent)
                .padding(12)
                .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(AppTheme.surface.opacity(0.45)))
            }
            .buttonStyle(.plain)
        }
    }

    private func group<Content: View>(_ title: String, @ViewBuilder _ content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text(title.uppercased())
                .font(.system(size: 11, weight: .bold))
                .kerning(1.0)
                .foregroundStyle(AppTheme.textSecondary)
            LazyVGrid(columns: columns, spacing: 10) { content() }
        }
    }

    private func tile(_ title: String, _ icon: String, on: Bool, note: String? = nil, enabled: Bool = true, action: @escaping () -> Void) -> some View {
        Button {
            UISelectionFeedbackGenerator().selectionChanged()
            action()
        } label: {
            HStack(alignment: .top, spacing: 10) {
                Image(systemName: icon)
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(on ? .white : AppTheme.dynamicAccent)
                    .frame(width: 30, height: 30)
                    .background(Circle().fill(on ? AppTheme.dynamicAccent : AppTheme.dynamicAccent.opacity(0.14)))
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.footnote.weight(.semibold)).foregroundStyle(AppTheme.textPrimary).lineLimit(1)
                    Text(note ?? (on ? "On" : "Off"))
                        .font(.caption2)
                        .foregroundStyle(note != nil && note!.hasPrefix("Needs") ? AppTheme.warning : AppTheme.textSecondary)
                        .lineLimit(2)
                }
                Spacer(minLength: 0)
            }
            .padding(10)
            .frame(maxWidth: .infinity, minHeight: 58, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(AppTheme.surface.opacity(on ? 0.7 : 0.4)))
            .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(on ? AppTheme.dynamicAccent.opacity(0.6) : .clear, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .opacity(enabled ? 1 : 0.5)
        .accessibilityValue(on ? "On" : "Off")
    }
}
