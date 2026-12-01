import SwiftUI
import UIKit

extension NowPlayingView {

    // MARK: - Volume

    var volumeSection: some View {
        VStack(spacing: 4) {
            // Purely decorative ambient bars (a fake sine wave, not driven by
            // real audio analysis) — deliberately NOT reusing
            // AudioVisualizerService's live FFT tap here, since that tap is
            // shared/idempotent-guarded and already has other consumers (e.g.
            // the "Live Spectrum" artwork style); a second independent
            // start()/stop() caller could cut the tap out from under them.
            AmbientEqualizerBars(isPlaying: player.isPlaying)

            HStack(spacing: 10) {
                Image(systemName: "speaker.fill")
                    .font(.caption)
                    .foregroundStyle(AppTheme.textSecondary)
                // Volume is 0-100 % only; boost has its own control below
                // (LumiBoost 2.0). Lowering the volume ends any boost.
                Slider(value: Binding(get: { min(player.audioSettings.volume, 1) },
                                      set: { v in
                                          var a = player.audioSettings
                                          a.volume = v < 0.999 ? v : max(a.volume, 1)
                                          player.audioSettings = a
                                      }), in: 0...1)
                    .tint(AppTheme.dynamicAccent)
                Image(systemName: "speaker.wave.3.fill")
                    .font(.caption)
                    .foregroundStyle(AppTheme.textSecondary)
                // AirPlay / output-route picker (AirPlay speakers, Bluetooth, etc.).
                AirPlayRoutePicker(
                    tint: UIColor(AppTheme.textSecondary),
                    activeTint: UIColor(AppTheme.dynamicAccent)
                )
                .frame(width: 30, height: 30)
            }
            LumiBoost2Control(usesEngine: player.isUsingRustEngine)
        }
        .padding(.vertical, 2)
    }
}

// MARK: - LumiBoost 2.0

/// LumiBoost 2.0 on its own slider (Off ... +12 dB), wired to the engine's
/// 2.0 booster: the amount actually used on this track (Follow each track
/// evens out quiet and loud masters), the output profile it uses and keeps
/// its level for, and a live hold-back meter. The boost is still stored as
/// volume above 100 % (so every device and older build reads it the same),
/// which is why turning it up puts the volume at 100 %.
private struct LumiBoost2Control: View {
    let usesEngine: Bool
    @EnvironmentObject private var player: AudioPlayerManager
    @ObservedObject private var lab = SoundLabService.shared

    private var settingDB: Float {
        player.audioSettings.volume > 1 ? min(20 * log10(player.audioSettings.volume), AudioSettings.maxBoostDB) : 0
    }

    var body: some View {
        let db = settingDB
        VStack(spacing: 6) {
            HStack(spacing: 10) {
                Image(systemName: "bolt.fill")
                    .font(.caption)
                    .foregroundStyle(db > 0 ? AppTheme.dynamicAccent : AppTheme.textSecondary)
                    .frame(width: 16)
                Slider(value: Binding(get: { settingDB }, set: { v in
                    var a = player.audioSettings
                    let stepped = (v * 2).rounded() / 2
                    a.volume = stepped > 0 ? powf(10, stepped / 20) : 1
                    player.audioSettings = a
                }), in: 0...AudioSettings.maxBoostDB)
                .tint(AppTheme.dynamicAccent)
                .disabled(!usesEngine)
                Text(db > 0 ? String(format: "+%.1f dB", db) : "Off")
                    .font(.caption2.monospacedDigit().weight(.semibold))
                    .foregroundStyle(db > 0 ? AppTheme.dynamicAccent : AppTheme.textSecondary)
                    .frame(width: 58, alignment: .trailing)
            }
            .accessibilityElement(children: .combine)
            .accessibilityLabel("LumiBoost")
            .accessibilityValue(db > 0 ? String(format: "plus %.1f decibels", db) : "Off")
            if !usesEngine {
                Text("LumiBoost needs the Lumisound engine (Settings → Sound).")
                    .font(.caption2)
                    .foregroundStyle(AppTheme.textSecondary)
            } else if db > 0 {
                details(db)
                    .transition(.opacity.combined(with: .move(edge: .top)))
            }
        }
        .animation(LumiMotion.fade(0.2), value: db > 0)
    }

    @ViewBuilder
    private func details(_ db: Float) -> some View {
        let track = lab.trackBoost(settingDB: db, replayGainLinear: player.audioSettings.replayGainEnabled ? player.replayGainLinearGain : nil)
        VStack(spacing: 6) {
            HStack(spacing: 6) {
                Text("LumiBoost 2.0").font(.caption2.weight(.bold))
                Text("· \(AudioPlayerManager.boostRouteName)")
                if abs(track - db) > 0.05 {
                    Text(String(format: "· +%.1f dB on this track", track))
                }
                Spacer(minLength: 0)
            }
            .font(.caption2)
            .foregroundStyle(AppTheme.textSecondary)
            TimelineView(.periodic(from: .now, by: 0.2)) { _ in
                let hold = max(0, min(12, -AudioPlayerManager.rust.boostReduction()))
                HStack(spacing: 6) {
                    Text("Hold-back")
                        .font(.system(size: 9))
                        .foregroundStyle(AppTheme.textSecondary)
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Capsule().fill(AppTheme.textSecondary.opacity(0.15))
                            Capsule()
                                .fill(hold > 6 ? Color.orange : AppTheme.dynamicAccent)
                                .frame(width: geo.size.width * CGFloat(hold / 12))
                        }
                    }
                    .frame(height: 4)
                    Text(String(format: "%.1f dB", hold))
                        .font(.system(size: 9).monospacedDigit())
                        .foregroundStyle(AppTheme.textSecondary)
                        .frame(width: 40, alignment: .trailing)
                }
                .animation(.linear(duration: 0.18), value: hold)
            }
            .frame(height: 12)
            HStack(spacing: 8) {
                chip("Follow each track", on: lab.settings.boostTrackAware) { lab.settings.boostTrackAware.toggle() }
                chip("Per output", on: lab.settings.boostRouteMemory) { lab.settings.boostRouteMemory.toggle() }
                Spacer(minLength: 0)
            }
            if lab.settings.boostTrackAware, !player.audioSettings.replayGainEnabled {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.circle").foregroundStyle(AppTheme.warning)
                    Text("Follow each track reads ReplayGain loudness: turn on ReplayGain.")
                    Button("Turn on") {
                        var a = player.audioSettings
                        a.replayGainEnabled = true
                        player.audioSettings = a
                    }
                    .buttonStyle(.borderless)
                    .font(.caption2.weight(.semibold))
                    Spacer(minLength: 0)
                }
                .font(.caption2)
                .foregroundStyle(AppTheme.textSecondary)
            }
        }
        .padding(.horizontal, 4)
    }

    private func chip(_ title: String, on: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Label(title, systemImage: on ? "checkmark.circle.fill" : "circle")
                .font(.caption2.weight(.semibold))
                .padding(.horizontal, 10)
                .padding(.vertical, 5)
                .foregroundStyle(on ? AppTheme.dynamicAccent : AppTheme.textSecondary)
                .background(Capsule().fill(AppTheme.surface.opacity(0.6)))
        }
        .buttonStyle(.plain)
        .accessibilityValue(on ? "On" : "Off")
    }
}

// MARK: - AmbientEqualizerBars

/// A small row of animated bars behind the volume slider — purely decorative
/// (a fake sine wave keyed off wall-clock time), not real audio analysis.
/// See `volumeSection`'s comment for why this deliberately avoids
/// `AudioVisualizerService`'s shared FFT tap.
private struct AmbientEqualizerBars: View {
    let isPlaying: Bool
    private let barCount = 16

    var body: some View {
        // Capped at 30fps: decorative bars gain nothing from 120Hz ProMotion
        // redraws, which were costing CPU for the whole time Now Playing is open.
        TimelineView(.animation(minimumInterval: LumiMotion.frame, paused: !isPlaying)) { timeline in
            let t = timeline.date.timeIntervalSinceReferenceDate
            HStack(spacing: 3) {
                ForEach(0..<barCount, id: \.self) { i in
                    let phase = Double(i) * 0.45
                    let h = isPlaying ? (0.2 + 0.8 * (0.5 + 0.5 * sin(t * 3.2 + phase))) : 0.15
                    Capsule()
                        .fill(AppTheme.dynamicAccent.opacity(0.35))
                        .frame(height: 18 * CGFloat(h))
                }
            }
            .frame(height: 18, alignment: .center)
            .animation(LumiMotion.fade(0.2), value: isPlaying)
        }
    }
}
