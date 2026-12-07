import SwiftUI

/// Your audio devices: every output Lumisound has played through, of any
/// brand, with what it does for each (core `devices.rs`). This only lists
/// the core's records and sends the listener's changes back.
struct OutputDevicesView: View {
    @ObservedObject private var lab = SoundLabService.shared
    @State private var devices: [OutputDevice] = outputDevices()

    var body: some View {
        LKPage(title: "Your Audio Devices", subtitle: "Earbuds, headphones, speakers and cars — each one remembered and tuned on its own.", icon: "hifispeaker.and.homepod") {
            if devices.isEmpty {
                LKCard {
                    LKNote("Play something through headphones, a speaker or your car and it shows up here.", inset: 0)
                }
            } else {
                LKCard(title: "Devices", footer: "Lumisound recognises the device by its Bluetooth name and remembers its LumiBoost level, headphone correction and delay. Device names stay on this iPhone; only the model is shared to help us support more devices.") {
                    ForEach(devices, id: \.key) { d in
                        LKLink(icon: d.kind.symbol, title: d.modelName.isEmpty ? d.name : d.modelName,
                               subtitle: subtitle(for: d),
                               value: d.key == lab.outputProfile?.device.key ? "Now" : nil) {
                            OutputDeviceDetailView(device: d) { devices = outputDevices() }
                        }
                    }
                }
            }
        }
        .onAppear {
            lab.refreshOutputDevice()
            devices = outputDevices()
        }
    }

    private func subtitle(for d: OutputDevice) -> String {
        var parts = [d.connection]
        if let b = d.brand, !d.modelName.localizedCaseInsensitiveContains(b) { parts.insert(b, at: 0) }
        if d.latencyMs >= 40 { parts.append("\(Int(d.latencyMs.rounded())) ms delay") }
        if let m = d.chosenModel ?? d.matchedModel, !m.isEmpty { parts.append("tuned as \(m)") }
        return parts.joined(separator: " · ")
    }
}

extension DeviceKind {
    /// SF Symbol for the kind of output.
    var symbol: String {
    switch self {
    case .earbuds: return "earbuds"
    case .headphones: return "headphones"
    case .speaker: return "hifispeaker"
    case .car: return "car"
    case .hearingAid: return "ear"
    case .tv: return "tv"
    case .wired: return "headphones"
    case .usbDac: return "cable.connector"
    case .builtIn: return "iphone"
    case .airPlay: return "airplayaudio"
    case .unknown: return "speaker.wave.2"
    }
    }
}

/// One device: its correction, delay and personalisation.
struct OutputDeviceDetailView: View {
    let device: OutputDevice
    var onEdited: () -> Void
    @ObservedObject private var lab = SoundLabService.shared
    @Environment(\.dismiss) private var dismiss
    @State private var models: [HeadphoneModel] = headphoneModels()
    @State private var chosen: String
    @State private var autoDelay: Bool
    @State private var delay: Int
    @State private var personalize: Bool

    init(device: OutputDevice, onEdited: @escaping () -> Void) {
        self.device = device
        self.onEdited = onEdited
        _chosen = State(initialValue: device.chosenModel.map { $0.isEmpty ? "none" : $0 } ?? "auto")
        _autoDelay = State(initialValue: device.delayOverrideMs == nil)
        _delay = State(initialValue: Int(device.delayOverrideMs ?? Int32(device.latencyMs.rounded())))
        _personalize = State(initialValue: device.personalize)
    }

    var body: some View {
        LKPage(title: device.modelName.isEmpty ? device.name : device.modelName, subtitle: [device.brand, device.connection].compactMap { $0 }.joined(separator: " · "), icon: device.kind.symbol) {
            LKCard(title: "About") {
                LKControlRow(icon: "dot.radiowaves.left.and.right", title: "Connection", value: device.connection) { EmptyView() }
                if device.latencyMs > 0 {
                    LKControlRow(icon: "timer", title: "Measured delay", value: "\(Int(device.latencyMs.rounded())) ms") { EmptyView() }
                }
                if device.sampleRate > 0 {
                    LKControlRow(icon: "waveform", title: "Sample rate", value: "\(Int(device.sampleRate / 1000)) kHz · \(device.channels) ch") { EmptyView() }
                }
                LKControlRow(icon: "number", title: "Connected", value: "\(device.connections) time\(device.connections == 1 ? "" : "s")") { EmptyView() }
                if let b = device.boostDb {
                    LKControlRow(icon: "speaker.wave.3", title: "LumiBoost here", value: String(format: "+%.1f dB", b)) { EmptyView() }
                }
            }
            LKCard(title: "Tuning", footer: "Correction curves from the AutoEq project (MIT): 140 models, most of them not Apple's.") {
                LKToggle(icon: "wand.and.stars", title: "Personalise this device", subtitle: "Its own boost, correction and lyrics timing.", isOn: $personalize)
                LKControlRow(icon: "headphones.circle", title: "Correction", value: modelLabel) {
                    Picker("Correction", selection: $chosen) {
                        Text(device.matchedModel.map { "Automatic (\($0))" } ?? "Automatic").tag("auto")
                        Text("None").tag("none")
                        ForEach(models, id: \.name) { m in Text(m.name).tag(m.name) }
                    }
                    .pickerStyle(.menu)
                }
                LKToggle(icon: "text.quote", title: "Lyrics follow the sound", subtitle: autoDelay ? "Automatic: \(Int(device.latencyMs.rounded())) ms, measured from this device." : "Your own timing.", isOn: $autoDelay)
                if !autoDelay {
                    LKControlRow(icon: "timer", title: "Lyrics delay", value: "\(delay) ms") {
                        Stepper("Lyrics delay", value: $delay, in: -500...1000, step: 10).labelsHidden()
                    }
                }
            }
            LKCard {
                LKButtonRow(icon: "trash", tint: AppTheme.error, title: "Forget this device", destructive: true) {
                    outputDeviceForget(key: device.key)
                    onEdited()
                    dismiss()
                }
            }
        }
        .onChange(of: chosen) { save() }
        .onChange(of: autoDelay) { save() }
        .onChange(of: delay) { save() }
        .onChange(of: personalize) { save() }
    }

    private var modelLabel: String {
        switch chosen {
        case "auto": return device.matchedModel ?? "Automatic"
        case "none": return "None"
        default: return chosen
        }
    }

    private func save() {
        let model: String? = chosen == "auto" ? nil : (chosen == "none" ? "" : chosen)
        guard let p = outputDeviceUpdate(key: device.key, chosenModel: model, resetModel: chosen == "auto",
                                         delayOverrideMs: autoDelay ? nil : Int32(delay), resetDelay: autoDelay,
                                         personalize: personalize, headphoneAuto: lab.settings.headphoneAuto) else { return }
        lab.outputDeviceEdited(p)
        onEdited()
    }
}
