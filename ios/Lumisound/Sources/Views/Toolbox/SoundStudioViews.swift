import AVFoundation
import SwiftUI
import UniformTypeIdentifiers

// Thin views over the Rust core (eqstudio.rs, boostplus.rs, lumisys.rs,
// engine/studio.rs). Every decision, range check and curve is computed in
// Rust; these only draw and forward taps.

/// Sends the EQ Studio and LumiBoost 2.0 state to the engine.
enum SoundPlus {
    /// EQ Studio's on/off as last sent: when it flips, the basic settings
    /// are re-applied so the core's sound rules can hold the Equalizer off
    /// (or let it back on). Two EQs never run together.
    @MainActor private static var studioWasOn: Bool?

    @MainActor static func apply() {
        guard let player = AudioPlayerManager.shared, player.isUsingRustEngine else { return }
        let on = studioCurrent().enabled
        if let was = studioWasOn, was != on {
            studioWasOn = on
            player.applyRustSettings()
            return  // applyRustSettings → SoundLabService.apply → back here with the new state
        }
        studioWasOn = on
        let route = AudioPlayerManager.boostRoute()
        AudioPlayerManager.rust.setStudio(settings: studioEffective(route: route))
        AudioPlayerManager.rust.setBoostShares(shares: boostRouteSettings(route: route).shares)
        let plan = chainPlan(lowLatency: UserDefaults.standard.bool(forKey: "lumi_low_latency"))
        try? AVAudioSession.sharedInstance().setPreferredIOBufferDuration(Double(plan.ioBufferFrames) / 48_000)
    }

    /// Every 5 s while the Rust engine is in use: hearing dose, the
    /// engine watchdog (stuck decoder → reopen at the same spot).
    @MainActor static func tick(_ p: AudioPlayerManager) {
        guard p.isPlaying else { _ = watchdogCheck(playing: false, position: p.position, health: AudioPlayerManager.rust.health()); return }
        let route = AudioPlayerManager.boostRoute()
        let volume = AVAudioSession.sharedInstance().outputVolume
        Task.detached(priority: .utility) { doseTick(seconds: 5, systemVolume: volume, route: route) }
        switch watchdogCheck(playing: true, position: p.position, health: AudioPlayerManager.rust.health()) {
        case .reloadTrack: p.seek(to: p.position)
        case .restartOutput: p.restartRustOutput(reason: "lumi_watchdog", force: false)
        case .none: break
        }
    }
}

// MARK: - EQ Studio

struct EQStudioView: View {
    @State private var s = studioCurrent()
    @State private var undo = studioUndoState()
    @State private var curve: [CurvePoint] = []
    @State private var importing = false
    @State private var pasted = ""
    @State private var pasteSheet = false
    @State private var message: String?
    @State private var blend: Float = 1
    @State private var autoBands: [StudioBand] = []
    @State private var ownBands: [StudioBand] = []

    var body: some View {
        LKPage(title: "EQ Studio", subtitle: "Up to 16 bands, mid/side, dynamic bands and a headroom guard.", icon: "slider.vertical.3", tint: .indigo) {
            LKCard {
                StudioCurve(points: curve).frame(height: 150)
                HStack {
                    Button { if let v = studioUndo() { load(v) } } label: { Label("Undo", systemImage: "arrow.uturn.backward") }.disabled(!undo.canUndo)
                    Spacer()
                    Button { if let v = studioRedo() { load(v) } } label: { Label("Redo", systemImage: "arrow.uturn.forward") }.disabled(!undo.canRedo)
                }
                .font(.footnote)
                .padding(.top, 6)
            }
            LKCard(footer: s.enabled ? "EQ Studio is your equalizer while it's on: the basic Equalizer (and Auto EQ) wait until you turn it off." : "Turn it on to use it instead of the basic Equalizer. Transient restore and the speaker guard are in LumiBoost 2.0.") {
                LKToggle(icon: "power", tint: .indigo, title: "EQ Studio", isOn: bind(\.enabled))
                LKDivider()
                LKToggle(icon: "speaker.wave.2", tint: .indigo, title: "Headroom guard", subtitle: "Turns the curve's biggest boost down up front, so it never clips", isOn: bind(\.autoHeadroom))
                LKDivider()
                LKToggle(icon: "ear", tint: .indigo, title: "Compare", subtitle: "Plays the original at the same loudness", isOn: bind(\.compare))
                LKDivider()
                LKControlRow(icon: "person.wave.2", tint: .indigo, title: "Vocal focus", value: String(format: "%+.1f dB", s.vocalDb)) {
                    Slider(value: bind(\.vocalDb), in: -6...6, step: 0.5) { editing in commit(merge: editing) }
                }
            }
            LKCard(title: "Bands (\(s.bands.count)/16)") {
                ForEach(s.bands.indices, id: \.self) { i in
                    StudioBandRow(band: Binding(get: { s.bands.indices.contains(i) ? s.bands[i] : Self.blankBand },
                                                set: { if s.bands.indices.contains(i) { s.bands[i] = $0; commit(merge: true) } }),
                                  onDone: { commit(merge: false) },
                                  onDelete: { if s.bands.indices.contains(i) { s.bands.remove(at: i); commit(merge: false) } })
                    if i < s.bands.count - 1 { LKDivider() }
                }
                if s.bands.count < 16 {
                    LKButtonRow(icon: "plus.circle", tint: .indigo, title: "Add a band") {
                        s.bands.append(StudioBand(enabled: true, kind: .peak, freq: 1000, gainDb: 0, q: 1, placement: .stereo, dynamic: false, thresholdDb: -24))
                        commit(merge: false)
                    }
                }
            }
            LKCard(title: "Target curve", footer: "Shapes the sound toward a reference. The slider blends it with your own bands.") {
                Menu {
                    ForEach([(TargetCurve.harmanOverEar, "Harman over-ear"), (.harmanInEar, "Harman in-ear"), (.warm, "Warm"), (.bright, "Bright"), (.flat, "Flat")], id: \.1) { t in
                        Button(t.1) {
                            ownBands = s.bands.filter { !autoBands.contains($0) }
                            autoBands = studioTargetBands(target: t.0, measured: [], maxBands: 8)
                            applyBlend()
                        }
                    }
                } label: { LKRow(icon: "scope", tint: .indigo, title: "Choose a target") }
                if !autoBands.isEmpty {
                    LKControlRow(icon: "circle.lefthalf.filled", tint: .indigo, title: "Blend", value: "\(Int(blend * 100))%") {
                        Slider(value: $blend, in: 0...1) { editing in if !editing { applyBlend() } }
                    }
                }
                LKLink(icon: "mic", tint: .indigo, title: "Measure with the mic", subtitle: "A sweep through your speaker or headphones") { SweepMeasureView() }
            }
            LKCard(title: "Presets") {
                ForEach(studioPresets(), id: \.id) { p in
                    Button { load(studioEdit(settings: p.settings, merge: false)) } label: {
                        LKRow(icon: p.id.hasPrefix("builtin:") ? "star" : "person", tint: .indigo, title: p.name, chevron: false)
                    }
                    .buttonStyle(LKRowLinkStyle())
                    .contextMenu { if !p.id.hasPrefix("builtin:") { Button("Delete", systemImage: "trash", role: .destructive) { studioPresetDelete(id: p.id) } } }
                }
                LKButtonRow(icon: "square.and.arrow.down", tint: .indigo, title: "Save as preset") { _ = studioPresetSave(name: "My EQ \(Date().formatted(date: .abbreviated, time: .shortened))", settings: s); message = "Saved" }
            }
            LKCard(title: "Share", footer: "Reads and writes EqualizerAPO / AutoEQ parametric files and Wavelet GraphicEQ.") {
                ShareLink(item: studioExportApo(settings: s), preview: SharePreview("EQ (EqualizerAPO)")) {
                    LKRow(icon: "square.and.arrow.up", tint: .indigo, title: "Export for other apps", chevron: false)
                }
                LKButtonRow(icon: "doc.badge.plus", tint: .indigo, title: "Import a file") { importing = true }
                LKButtonRow(icon: "doc.on.clipboard", tint: .indigo, title: "Paste text") { pasted = UIPasteboard.general.string ?? ""; pasteSheet = true }
                LKLink(icon: "globe", tint: .indigo, title: "Community presets") { EQGalleryView() }
            }
            if let message { LKNote(message, inset: 0) }
        }
        .onAppear { load(studioCurrent()) }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.plainText, .text, .json]) { r in
            guard case let .success(url) = r, url.startAccessingSecurityScopedResource() else { return }
            defer { url.stopAccessingSecurityScopedResource() }
            importText((try? String(contentsOf: url, encoding: .utf8)) ?? "")
        }
        .sheet(isPresented: $pasteSheet) {
            NavigationStack {
                TextEditor(text: $pasted).font(.system(.footnote, design: .monospaced)).padding()
                    .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Import") { pasteSheet = false; importText(pasted) } } }
            }
        }
    }

    private static let blankBand = StudioBand(enabled: false, kind: .peak, freq: 1000, gainDb: 0, q: 1, placement: .stereo, dynamic: false, thresholdDb: -24)

    private func bind<T>(_ k: WritableKeyPath<StudioSettings, T>) -> Binding<T> {
        Binding(get: { s[keyPath: k] }, set: { s[keyPath: k] = $0; if T.self == Bool.self { commit(merge: false) } else { preview() } })
    }

    private func importText(_ t: String) {
        guard let r = studioImport(text: t) else { message = "That file isn't an EQ this can read."; return }
        load(studioEdit(settings: r.settings, merge: false))
        message = "Imported (\(r.format))" + (r.skipped > 0 ? ", \(r.skipped) lines skipped" : "")
    }

    private func applyBlend() {
        s.bands = studioBlend(own: ownBands, autoBands: autoBands, amount: blend)
        commit(merge: false)
    }

    private func preview() {
        curve = studioResponse(settings: s, points: 96)
        AudioPlayerManager.rust.setStudio(settings: s)
    }

    private func commit(merge: Bool) {
        s = studioEdit(settings: s, merge: merge)
        undo = studioUndoState()
        curve = studioResponse(settings: s, points: 96)
        SoundPlus.apply()
    }

    private func load(_ v: StudioSettings) {
        s = v
        undo = studioUndoState()
        curve = studioResponse(settings: v, points: 96)
        SoundPlus.apply()
    }
}

struct StudioCurve: View {
    let points: [CurvePoint]
    var body: some View {
        Canvas { ctx, size in
            let y = { (db: Float) in size.height / 2 - CGFloat(db) / 15 * size.height / 2 }
            var grid = Path()
            grid.move(to: CGPoint(x: 0, y: y(0))); grid.addLine(to: CGPoint(x: size.width, y: y(0)))
            ctx.stroke(grid, with: .color(.secondary.opacity(0.3)), lineWidth: 1)
            guard points.count > 1 else { return }
            var p = Path()
            for (i, pt) in points.enumerated() {
                let c = CGPoint(x: size.width * CGFloat(i) / CGFloat(points.count - 1), y: y(max(-15, min(15, pt.db))))
                i == 0 ? p.move(to: c) : p.addLine(to: c)
            }
            ctx.stroke(p, with: .color(.indigo), lineWidth: 2)
        }
        .drawingGroup()
        .accessibilityLabel("EQ curve")
    }
}

struct StudioBandRow: View {
    @Binding var band: StudioBand
    let onDone: () -> Void
    let onDelete: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Menu(kindName(band.kind)) {
                    ForEach([StudioFilter.peak, .lowShelf, .highShelf, .lowPass, .highPass], id: \.self) { k in Button(kindName(k)) { band.kind = k; onDone() } }
                }
                Menu(placeName(band.placement)) {
                    ForEach([Placement.stereo, .mid, .side, .left, .right], id: \.self) { p in Button(placeName(p)) { band.placement = p; onDone() } }
                }
                Spacer()
                Text("\(Int(band.freq)) Hz · \(String(format: "%+.1f", band.gainDb)) dB").font(.caption.monospacedDigit()).foregroundStyle(.secondary)
                Button(role: .destructive, action: onDelete) { Image(systemName: "minus.circle") }
            }
            .font(.footnote)
            Slider(value: Binding(get: { log10(band.freq) }, set: { band.freq = pow(10, $0) }), in: Float(log10(16.0))...Float(log10(20000.0))) { e in if !e { onDone() } }
            if band.kind != .lowPass && band.kind != .highPass {
                Slider(value: $band.gainDb, in: -24...15, step: 0.5) { e in if !e { onDone() } }
            }
            Slider(value: $band.q, in: 0.1...10) { e in if !e { onDone() } }
            if band.kind == .peak || band.kind == .lowShelf || band.kind == .highShelf {
                Toggle("Only when loud (dynamic)", isOn: Binding(get: { band.dynamic }, set: { band.dynamic = $0; onDone() })).font(.footnote)
                if band.dynamic {
                    Slider(value: $band.thresholdDb, in: -60...0) { e in if !e { onDone() } }
                }
            }
        }
        .tint(.indigo)
        .padding(.vertical, 6)
    }

    private func kindName(_ k: StudioFilter) -> String {
        switch k { case .peak: "Peak"; case .lowShelf: "Low shelf"; case .highShelf: "High shelf"; case .lowPass: "Low pass"; case .highPass: "High pass" }
    }
    private func placeName(_ p: Placement) -> String {
        switch p { case .stereo: "Both"; case .mid: "Mid"; case .side: "Side"; case .left: "Left"; case .right: "Right" }
    }
}

/// Plays the core's sweep and records it with the mic; the core turns the
/// recording into a response and bands.
struct SweepMeasureView: View {
    @State private var busy = false
    @State private var result: [CurvePoint] = []
    @State private var error: String?
    private let rate: UInt32 = 48000
    private let secs: Float = 6

    var body: some View {
        LKPage(title: "Measure", subtitle: "Put the phone where your ears are. Quiet room, normal volume.", icon: "mic", tint: .indigo) {
            LKCard {
                StudioCurve(points: result).frame(height: 140)
                if let error { LKNote(error, inset: 0) }
            }
            LKPrimaryButton(title: busy ? "Listening…" : "Start", icon: "play", tint: .indigo, busy: busy) { Task { await run() } }
            if !result.isEmpty {
                LKPrimaryButton(title: "Correct toward Harman", icon: "wand.and.stars", tint: .indigo, prominent: false) {
                    var s = studioCurrent()
                    s.enabled = true
                    s.bands = Array((s.bands + studioTargetBands(target: .harmanOverEar, measured: result, maxBands: 8)).prefix(16))
                    _ = studioEdit(settings: s, merge: false)
                    SoundPlus.apply()
                }
            }
        }
    }

    @MainActor private func run() async {
        busy = true; error = nil
        defer { busy = false }
        guard await AVAudioApplication.requestRecordPermission() else { error = "Microphone access is off in Settings."; return }
        let sweep = studioSweep(rate: rate, secs: secs)
        let engine = AVAudioEngine()
        let player = AVAudioPlayerNode()
        let fmt = AVAudioFormat(standardFormatWithSampleRate: Double(rate), channels: 1)!
        guard let buf = AVAudioPCMBuffer(pcmFormat: fmt, frameCapacity: AVAudioFrameCount(sweep.count)) else { return }
        buf.frameLength = buf.frameCapacity
        sweep.withUnsafeBufferPointer { src in buf.floatChannelData![0].update(from: src.baseAddress!, count: sweep.count) }
        engine.attach(player)
        engine.connect(player, to: engine.mainMixerNode, format: fmt)
        let session = AVAudioSession.sharedInstance()
        let (prevCategory, prevMode, prevOptions) = (session.category, session.mode, session.categoryOptions)
        if AudioPlayerManager.shared?.isPlaying == true { AudioPlayerManager.shared?.togglePlayPause() }
        try? session.setCategory(.playAndRecord, mode: .measurement, options: [.defaultToSpeaker, .allowBluetoothA2DP])
        try? session.setActive(true)
        let input = engine.inputNode
        let inFmt = input.outputFormat(forBus: 0)
        let recording = MicRecording(capacity: Int(inFmt.sampleRate) * Int(secs + 2))
        input.installTap(onBus: 0, bufferSize: 4096, format: inFmt) { b, _ in
            guard let d = b.floatChannelData?[0] else { return }
            recording.append(UnsafeBufferPointer(start: d, count: Int(b.frameLength)))
        }
        do { try engine.start() } catch { self.error = "Couldn't start the measurement."; return }
        player.scheduleBuffer(buf, at: nil, options: [], completionHandler: nil)
        player.play()
        try? await Task.sleep(for: .seconds(Double(secs) + 1.2))
        input.removeTap(onBus: 0)
        engine.stop()
        try? session.setCategory(prevCategory, mode: prevMode, options: prevOptions)
        let samples = recording.take()
        let (inRate, span) = (UInt32(inFmt.sampleRate), secs)
        result = await Task.detached(priority: .userInitiated) { studioMeasureFinish(recorded: samples, rate: inRate, secs: span) }.value
        if result.isEmpty { error = "Nothing was heard — turn the volume up and try again." }
    }
}

/// Mic samples from the audio tap thread (locked; copied out once at the end).
private final class MicRecording: @unchecked Sendable {
    private var samples: [Float] = []
    private let lock = NSLock()
    init(capacity: Int) { samples.reserveCapacity(capacity) }
    func append(_ b: UnsafeBufferPointer<Float>) { lock.lock(); samples.append(contentsOf: b); lock.unlock() }
    func take() -> [Float] { lock.lock(); defer { lock.unlock() }; return samples }
}

// MARK: - LumiBoost 2.0

struct LumiBoost2View: View {
    @EnvironmentObject private var player: AudioPlayerManager
    @State private var route = AudioPlayerManager.boostRoute()
    @State private var rb = boostRouteSettings(route: AudioPlayerManager.boostRoute())
    @State private var dose = doseStatus()
    @State private var meter: [Float] = boostBandMeter()
    private let bandNames = ["Sub", "Bass", "Mids", "Presence", "Air"]

    var body: some View {
        LKPage(title: "LumiBoost 2.0", subtitle: "Louder where it helps, with your hearing kept safe.", icon: "speaker.wave.3", tint: .orange) {
            LKCard(title: "Hearing this week", footer: dose.advice) {
                LKStat(value: "\(Int(dose.week * 100))%", label: "of the weekly safe amount", icon: "ear", tint: dose.level == "ok" ? .green : (dose.level == "high" ? .orange : .red))
                if let db = dose.lastHourDb { LKRow(icon: "waveform", tint: .orange, title: "Last hour", value: String(format: "%.0f dB", db), chevron: false) }
            }
            LKCard(title: "This output: \(AudioPlayerManager.boostRouteName)", footer: route == .speaker ? "On the iPhone speaker a speaker guard pulls the lows back only when they'd rattle it." : nil) {
                // The same amount as the Now Playing LumiBoost slider (one
                // setting, not two): stored as volume above 100 %.
                LKControlRow(icon: "speaker.plus", tint: .orange, title: "Boost", value: amountDB > 0 ? String(format: "+%.1f dB", amountDB) : "Off") {
                    Slider(value: Binding(get: { amountDB }, set: { setAmount($0) }), in: 0...AudioSettings.maxBoostDB, step: 0.5) { e in if !e { save() } }
                        .disabled(!player.isUsingRustEngine)
                }
                ForEach(0..<5, id: \.self) { i in
                    LKControlRow(icon: "dial.medium", tint: .orange, title: bandNames[i], value: String(format: "%.0f%%  %.1f dB", rb.shares[i] * 100, meter[safe: i] ?? 0)) {
                        Slider(value: Binding(get: { rb.shares[i] }, set: { rb.shares[i] = $0 }), in: 0...1.5) { e in if !e { save() } }
                    }
                }
                LKControlRow(icon: "waveform.path", tint: .orange, title: "Transient restore", value: "\(Int(rb.transient * 100))%") {
                    Slider(value: $rb.transient, in: 0...1) { e in if !e { save() } }
                }
            }
            LKCard(title: "Presets") {
                ForEach(boostPresets(), id: \.id) { p in
                    Button {
                        setAmount(min(p.amountDb, doseBoostCap())); rb.shares = p.shares; rb.transient = p.transient; save()
                    } label: { LKRow(icon: "slider.horizontal.3", tint: .orange, title: p.name, value: String(format: "%.0f dB", p.amountDb), chevron: false) }
                    .buttonStyle(LKRowLinkStyle())
                }
            }
        }
        .task {
            // Per-band meter at 5 fps while visible (cheap: atomics).
            while !Task.isCancelled {
                meter = boostBandMeter()
                try? await Task.sleep(for: .milliseconds(200))
            }
        }
    }

    /// The boost as set (volume above 100 % is boost, as on Now Playing).
    private var amountDB: Float {
        let v = player.audioSettings.volume
        return v > 1 ? min(20 * log10(v), AudioSettings.maxBoostDB) : 0
    }

    private func setAmount(_ db: Float) {
        var a = player.audioSettings
        let stepped = (db * 2).rounded() / 2
        a.volume = stepped > 0 ? powf(10, stepped / 20) : 1
        player.audioSettings = a  // applyRustVolume: dose cap, follow-track, per-output memory
    }

    private func save() {
        rb.amountDb = amountDB
        rb = boostRouteSettingsSet(route: route, settings: rb)
        SoundPlus.apply()
        dose = doseStatus()
    }
}

// MARK: - Lumisound engine

struct LumiEngineView: View {
    @AppStorage("lumi_low_latency") private var lowLatency = false
    @State private var hud: [HudLine] = []
    @State private var profiles = soundProfiles()
    @State private var newName = ""
    @State private var verifying = false
    @State private var verifyNote: String?

    var body: some View {
        LKPage(title: "Lumisound Engine", subtitle: "What the engine is doing, tuned for this iPhone.", icon: "cpu", tint: .teal) {
            LKCard(title: "Live") {
                ForEach(hud, id: \.label) { l in
                    LKRow(icon: l.state == "ok" ? "checkmark.circle" : (l.state == "warn" ? "exclamationmark.triangle" : "xmark.octagon"),
                          tint: l.state == "ok" ? .green : (l.state == "warn" ? .orange : .red), title: l.label, value: l.value, chevron: false)
                }
            }
            LKCard(footer: chainPlan(lowLatency: lowLatency).note) {
                LKToggle(icon: "timer", tint: .teal, title: "Low latency", subtitle: "For playing along and video. Uses more battery.", isOn: $lowLatency)
                    .onChange(of: lowLatency) { SoundPlus.apply() }
            }
            LKCard(title: "Sound Profiles", footer: "A profile keeps Sound Lab, EQ Studio and this output's LumiBoost together, on every device you sign in to.") {
                ForEach(profiles, id: \.id) { p in
                    Button {
                        if soundProfileApply(id: p.id, route: AudioPlayerManager.boostRoute()) {
                            SoundLabService.shared.settings = soundLabSettings()
                            SoundPlus.apply()
                        }
                    } label: { LKRow(icon: "person.crop.circle.badge.checkmark", tint: .teal, title: p.name, chevron: false) }
                    .buttonStyle(LKRowLinkStyle())
                    .contextMenu { Button("Delete", systemImage: "trash", role: .destructive) { soundProfileDelete(id: p.id); profiles = soundProfiles() } }
                }
                LKField(placeholder: "Name (e.g. Gym, Late night)", text: $newName)
                LKButtonRow(icon: "plus", tint: .teal, title: "Save current sound") {
                    _ = soundProfileCapture(name: newName, route: AudioPlayerManager.boostRoute())
                    newName = ""; profiles = soundProfiles()
                }
            }
            LKCard(title: "Self-repair", footer: verifyNote ?? "Checks Lumisound Audio files against their checksums. Damaged ones are downloaded again.") {
                LKButtonRow(icon: "checkmark.shield", tint: .teal, title: "Check my downloads", busy: verifying) { Task { await verify() } }
            }
        }
        .task {
            while !Task.isCancelled {
                hud = engineHud(health: AudioPlayerManager.rust.health())
                try? await Task.sleep(for: .seconds(1))
            }
        }
    }

    @MainActor private func verify() async {
        verifying = true
        defer { verifying = false }
        let paths = (LibraryManager.shared?.importedSongs ?? []).compactMap { $0.url?.isFileURL == true ? $0.url?.path : nil }
        let r = await Task.detached(priority: .utility) { lmsVerify(paths: paths, maxFiles: 300) }.value
        if r.broken.isEmpty {
            verifyNote = "Checked \(r.checked) files — all good."
        } else {
            let queued = lmsRepair(paths: r.broken)
            DownloadCenterRunner.shared.start()
            verifyNote = "\(r.broken.count) damaged files found, \(queued) queued to download again."
        }
    }
}
