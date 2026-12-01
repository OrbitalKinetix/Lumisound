import SwiftUI

/// Sound Lab: every 2026-11-30 playback upgrade in one place. The settings
/// are a core record (`SoundLabSettings`); this only binds controls to it.
struct SoundLabView: View {
    @ObservedObject private var lab = SoundLabService.shared
    @State private var models: [HeadphoneModel] = headphoneModels()

    private func bind<T>(_ key: WritableKeyPath<SoundLabSettings, T>) -> Binding<T> {
        Binding(get: { lab.settings[keyPath: key] }, set: { lab.settings[keyPath: key] = $0 })
    }

    var body: some View {
        LKPage(title: "Sound Lab", subtitle: "Quality, correction and space — all done by the Lumisound engine.", icon: "waveform.badge.magnifyingglass") {
            LKCard(title: "Quality") {
                LKToggle(icon: "sparkles", title: "Lumi Pure", subtitle: "No effects at all, and wired/USB outputs play at the file's own sample rate.", isOn: bind(\.pure))
                LKToggle(icon: "waveform.path.ecg", title: "True-peak limiter", subtitle: "Catches the peaks between samples, and leaves 1 dB of room on Bluetooth/AirPlay so their re-encode doesn't distort.", isOn: bind(\.truePeak))
                LKToggle(icon: "speaker.wave.1", title: "Loudness contour", subtitle: "Gives back the bass and treble your ears lose when the volume is low.", isOn: bind(\.contour))
            }
            LKCard(title: "LumiBoost") {
                LKToggle(icon: "chart.bar.xaxis", title: "Follow each track", subtitle: "Quiet masters get a little more boost, loud ones less, so a playlist stays even.", isOn: bind(\.boostTrackAware))
                LKToggle(icon: "headphones", title: "Remember per output", subtitle: "Headphones, speaker, Bluetooth and the car each keep their own boost.", isOn: bind(\.boostRouteMemory))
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
                LKToggle(icon: "ear", title: "Hearing Tune", subtitle: hearingProfile() == nil ? "Take the 2-minute check first." : "Your personal curve, per ear.", isOn: bind(\.hearingTune))
                LKLink(icon: "ear.badge.waveform", title: "Take the Hearing Tune check", subtitle: "Seven tones per ear; tell us when you hear them.") {
                    HearingTuneView()
                }
            }
            LKCard(title: "Space") {
                LKToggle(icon: "hifispeaker.2", title: "Spatial Surround", subtitle: "Five virtual speakers around you: vocals in the centre, the room behind you.", isOn: bind(\.surround))
                LKControlRow(icon: "arrow.triangle.2.circlepath", title: "8D Pro", value: lab.settings.orbitBars == 0 ? "Off" : "\(lab.settings.orbitBars) bars per lap") {
                    LKSegmented(options: [(UInt32(0), "Off"), (2, "2 bars"), (4, "4 bars"), (8, "8 bars")], selection: bind(\.orbitBars))
                }
                if lab.settings.orbitBars > 0 {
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
            LKCard(title: "EQ & haptics") {
                LKToggle(icon: "slider.vertical.3", title: "Auto EQ learns from you", subtitle: eqTasteCount() == 0 ? "Nudge the EQ after an automatic pick and it learns." : "Learned from \(eqTasteCount()) track\(eqTasteCount() == 1 ? "" : "s").", isOn: bind(\.eqLearn))
                LKToggle(icon: "waveform", title: "Adaptive haptics", subtitle: "Stronger on energetic songs; gentler on low battery or when the phone is warm.", isOn: bind(\.hapticsAdaptive))
                LKToggle(icon: "applewatch.radiowaves.left.and.right", title: "Tap the beat on Apple Watch", subtitle: "The strongest beats, on your wrist.", isOn: bind(\.watchTaps))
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
}
