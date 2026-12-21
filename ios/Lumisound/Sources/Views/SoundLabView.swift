import SwiftUI

/// Advanced Sound Options (formerly Sound Lab): the 2026-11-30 playback
/// upgrades, shown as their own section at the end of Settings → Sound.
/// The settings are a core record (`SoundLabSettings`); how they fit with
/// the basic settings -- which basic one an option needs first, which one
/// it takes over while on -- is the core's `sound_rules`. This only lays
/// the controls out and shows those notes.
struct AdvancedSoundOptions: View {
    @ObservedObject private var lab = SoundLabService.shared
    @EnvironmentObject private var player: AudioPlayerManager
    @State private var models: [HeadphoneModel] = headphoneModels()

    private func bind<T>(_ key: WritableKeyPath<SoundLabSettings, T>) -> Binding<T> {
        Binding(get: { lab.settings[keyPath: key] }, set: { lab.settings[keyPath: key] = $0 })
    }

    /// A toggle that tells the core when it was turned on without its basic setting.
    private func gated(_ key: WritableKeyPath<SoundLabSettings, Bool>, rule: String) -> Binding<Bool> {
        Binding(get: { lab.settings[keyPath: key] }, set: { on in
            lab.settings[keyPath: key] = on
            if on, let r = rules[rule], !r.needs.isEmpty { lab.noteBlocked(r) }
        })
    }

    private var rules: [String: AdvancedRule] {
        Dictionary(uniqueKeysWithValues: advancedRules(basic: player.audioSettings.basicSound, lab: lab.settings).map { ($0.key, $0) })
    }

    var body: some View {
        let r = rules
        VStack(spacing: 16) {
            VStack(alignment: .leading, spacing: 6) {
                Label("Advanced Sound Options", systemImage: "waveform.badge.magnifyingglass")
                    .font(.title3.weight(.bold))
                    .foregroundStyle(AppTheme.textPrimary)
                Text("Quality, correction and space by the Lumisound engine. While one of these is on it takes priority over the basic setting above that does the same job.")
                    .font(.footnote)
                    .foregroundStyle(AppTheme.textSecondary)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, 6)
            .padding(.top, 12)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isHeader)
            LKCard(title: "Quality") {
                LKToggle(icon: "sparkles", title: "Lumi Pure", subtitle: "No effects at all (EQ, Bass Boost, Reverb, Night Mode, 8D and Spatial pause), and wired/USB outputs play at the file's own sample rate.", isOn: bind(\.pure))
                LKToggle(icon: "waveform.path.ecg", title: "True-peak limiter", subtitle: "Catches the peaks between samples, and leaves 1 dB of room on Bluetooth/AirPlay so their re-encode doesn't distort.", isOn: bind(\.truePeak))
                LKToggle(icon: "speaker.wave.1", title: "Loudness contour", subtitle: "Gives back the bass and treble your ears lose when the volume is low.", isOn: bind(\.contour))
            }
            // LumiBoost 2.0 lives here only (it used to be in the Toolbox as
            // well): the full screen holds the amount, band shares, presets
            // and hearing dose; this card keeps the two switches.
            LKCard(title: "LumiBoost 2.0") {
                LKLink(icon: "speaker.wave.3", title: "LumiBoost 2.0", subtitle: "Amount, band shares, presets and hearing dose for \(AudioPlayerManager.boostRouteName.lowercased())") {
                    LumiBoost2View()
                }
                LKToggle(icon: "chart.bar.xaxis", title: "Follow each track", subtitle: "Quiet masters get a little more boost, loud ones less, so a playlist stays even.", isOn: gated(\.boostTrackAware, rule: "boost_track_aware"))
                needs(r["boost_track_aware"], active: lab.settings.boostTrackAware)
                LKToggle(icon: "headphones", title: "Remember per output", subtitle: "Every pair of earbuds, speaker and car keeps its own boost.", isOn: bind(\.boostRouteMemory))
            }
            LKCard(title: "Your headphones", footer: "Correction curves from the AutoEq project (MIT), measured by oratory1990, crinacle, Rtings and others.") {
                LKToggle(icon: "wand.and.stars", title: "Detect my headphones", subtitle: lab.activeHeadphone.map { "Now correcting: \($0)" } ?? "Matches the connected headphones by name.", isOn: bind(\.headphoneAuto))
                LKControlRow(icon: "headphones.circle", title: "Model", value: lab.settings.headphoneModel ?? "Automatic") {
                    Picker("Model", selection: Binding(get: { lab.settings.headphoneModel ?? "" }, set: { lab.settings.headphoneModel = $0.isEmpty ? nil : $0 })) {
                        Text("Automatic").tag("")
                        ForEach(models, id: \.name) { m in
                            Text(m.name).tag(m.name)
                        }
                    }
                    .pickerStyle(.menu)
                }
                LKLink(icon: "hifispeaker.and.homepod", title: "Your audio devices", subtitle: lab.outputProfile.map { "Now: \($0.summary)" } ?? "Each pair of earbuds, speaker and car, tuned on its own.") {
                    OutputDevicesView()
                }
                LKToggle(icon: "ear", title: "Hearing Tune", subtitle: hearingProfile() == nil ? "Take the 2-minute check first (below)." : "Your personal curve, per ear.", isOn: bind(\.hearingTune))
                    .disabled(hearingProfile() == nil && !lab.settings.hearingTune)
                LKLink(icon: "ear.badge.waveform", title: "Take the Hearing Tune check", subtitle: "Seven tones per ear; tell us when you hear them.") {
                    HearingTuneView()
                }
            }
            LKCard(title: "Space") {
                LKToggle(icon: "hifispeaker.2", title: "Spatial Surround", subtitle: "Five virtual speakers around you: vocals in the centre, the room behind you. Takes over from Spatial Audio and Mono while on.", isOn: bind(\.surround))
                LKControlRow(icon: "arrow.triangle.2.circlepath", title: "8D Pro", value: lab.settings.orbitBars == 0 ? "Off" : "\(lab.settings.orbitBars) bars per lap") {
                    LKSegmented(options: [(UInt32(0), "Off"), (2, "2 bars"), (4, "4 bars"), (8, "8 bars")], selection: bind(\.orbitBars))
                }
                if lab.settings.orbitBars > 0 {
                    LKNote("8D Pro follows the song's tempo and replaces 8D Audio while it's on.")
                    LKControlRow(icon: "music.mic", title: "What circles") {
                        LKSegmented(options: [(OrbitFocusSetting.full, "Everything"), (.vocals, "Just the vocals")], selection: bind(\.orbitFocus))
                    }
                    LKToggle(icon: "arrow.up.and.down", title: "Height", subtitle: "The sound rises and dips as it circles.", isOn: bind(\.orbitHeight))
                }
                LKControlRow(icon: "person.crop.circle", title: "Your ears") {
                    LKSegmented(options: earPresets().map { ($0.headRadiusCm, $0.label) }, selection: Binding(
                        get: { lab.settings.headRadiusCm },
                        set: { r in
                            if let p = earPresets().first(where: { $0.headRadiusCm == r }) {
                                lab.settings.headRadiusCm = p.headRadiusCm
                                lab.settings.pinnaHz = p.pinnaHz
                            }
                        }
                    ))
                }
            }
            // EQ Studio replaces the basic Equalizer while it's on (the core's
            // sound rules hold the basic one off), so two EQs never stack.
            LKCard(title: "EQ & haptics") {
                LKLink(icon: "slider.vertical.3", title: "EQ Studio", subtitle: studioSubtitle, value: studioCurrent().enabled ? "On" : "Off") {
                    EQStudioView()
                }
                LKToggle(icon: "slider.vertical.3", title: "Auto EQ learns from you", subtitle: eqTasteCount() == 0 ? "Nudge the EQ after an automatic pick and it learns." : "Learned from \(eqTasteCount()) track\(eqTasteCount() == 1 ? "" : "s").", isOn: gated(\.eqLearn, rule: "eq_learn"))
                needs(r["eq_learn"], active: lab.settings.eqLearn)
                LKToggle(icon: "waveform", title: "Adaptive haptics", subtitle: "Stronger on energetic songs; gentler on low battery or when the phone is warm.", isOn: gated(\.hapticsAdaptive, rule: "haptics_adaptive"))
                needs(r["haptics_adaptive"], active: lab.settings.hapticsAdaptive)
                LKToggle(icon: "applewatch.radiowaves.left.and.right", title: "Tap the beat on Apple Watch", subtitle: "The strongest beats, on your wrist.", isOn: gated(\.watchTaps, rule: "watch_taps"))
                needs(r["watch_taps"], active: lab.settings.watchTaps)
            }
            LKCard(title: "Engine") {
                LKLink(icon: "cpu", title: "Lumisound Engine", subtitle: "Live status, low latency, Sound Profiles and self-repair") {
                    LumiEngineView()
                }
            }
            LKCard(title: "Queue & offline") {
                LKControlRow(icon: "shuffle", title: "Auto-shuffle", value: lab.settings.autoShuffleMinutes == 0 ? "Off" : "Every \(lab.settings.autoShuffleMinutes) min") {
                    LKSegmented(options: [(UInt32(0), "Off"), (10, "10 min"), (20, "20 min"), (30, "30 min"), (60, "1 h")], selection: bind(\.autoShuffleMinutes))
                }
                if lab.settings.autoShuffleMinutes > 0 {
                    LKControlRow(icon: "wave.3.right", title: "Style") {
                        LKSegmented(options: [(ReshuffleMode.random, "Random"), (.flow, "Energy flow"), (.discovery, "Discovery")], selection: bind(\.autoShuffleMode))
                    }
                }
                LKToggle(icon: "arrow.down.circle", title: "Smart offline", subtitle: "On Wi-Fi, keeps the songs you usually play at this time of day ready offline.", isOn: bind(\.smartOffline))
            }
        }
        .onAppear { lab.apply() }
    }

    private var studioSubtitle: String {
        studioCurrent().enabled
            ? "Up to 16 bands. Takes over from the Equalizer while it's on."
            : "Up to 16 bands, mid/side, dynamic bands, import and share"
    }

    /// "Turn on Equalizer and Auto EQ first" with a button that does it --
    /// shown under an option that's on but waiting for its basic setting,
    /// or (dimmer) under one that's off, so nobody finds out the hard way.
    @ViewBuilder
    private func needs(_ rule: AdvancedRule?, active: Bool) -> some View {
        if let rule, let message = rule.needsMessage {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: active ? "exclamationmark.circle.fill" : "info.circle")
                    .foregroundStyle(active ? AppTheme.warning : AppTheme.textSecondary)
                Text(active ? "Waiting: \(message)" : "Needs: \(message)")
                    .font(.footnote)
                    .foregroundStyle(active ? AppTheme.textPrimary : AppTheme.textSecondary)
                Spacer(minLength: 0)
                Button("Turn on") { enable(rule.needs) }
                    .font(.footnote.weight(.semibold))
                    .buttonStyle(.borderless)
            }
            .padding(.leading, 42)
            .padding(.vertical, 4)
        }
    }

    /// Turns on the basic settings an option needs.
    private func enable(_ keys: [String]) {
        var a = player.audioSettings
        for k in keys {
            switch k {
            case "equalizer": a.equalizerEnabled = true
            case "auto_eq": a.equalizerEnabled = true; a.autoEQEnabled = true
            case "replay_gain": a.replayGainEnabled = true
            case "music_haptics": a.musicHapticsEnabled = true
            default: break
            }
        }
        player.audioSettings = a
        lab.apply()
    }
}

/// The options on their own page (deep links, Now Playing's Advanced tab).
struct SoundLabView: View {
    var body: some View {
        LKPage(title: "Advanced Sound Options", subtitle: "Quality, correction and space — all done by the Lumisound engine.", icon: "waveform.badge.magnifyingglass") {
            AdvancedSoundOptions()
        }
    }
}

/// Under a basic setting an advanced option has taken over: says which.
struct BasicOverrideNote: View {
    let key: String
    @ObservedObject private var lab = SoundLabService.shared
    @EnvironmentObject private var player: AudioPlayerManager

    var body: some View {
        if let o = basicOverrides(basic: player.audioSettings.basicSound, lab: lab.settings).first(where: { $0.basic == key }) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "arrow.triangle.branch").foregroundStyle(AppTheme.accent)
                Text(o.message).font(.footnote).foregroundStyle(AppTheme.textSecondary)
            }
            .padding(.leading, 42)
            .padding(.vertical, 2)
        }
    }
}

extension View {
    /// Greys out a basic setting while an advanced option is in charge of it.
    func heldByAdvanced(_ key: String, player: AudioPlayerManager) -> some View {
        let held = basicOverrides(basic: player.audioSettings.basicSound, lab: SoundLabService.shared.settings).contains { $0.basic == key }
        return disabled(held).opacity(held ? 0.55 : 1)
    }
}
