import AVFoundation
import SwiftUI

/// Sing mode: the song with its vocal turned down (real stem separation on
/// the bridge), your voice's pitch against the singer's melody.
/// The core mixes the stems (`singMix`), finds the melody (`vocalContour`)
/// and hears the microphone (`PitchTracker`); this view only plays the mix
/// and shows the numbers.
struct SingModeView: View {
    let song: Song
    @StateObject private var stems = StemSeparationService()
    @StateObject private var session = SingSession()

    var body: some View {
        LKPage(title: "Sing", subtitle: song.displayName, icon: "music.mic", tint: .pink) {
            switch stems.state {
            case .idle:
                LKCard {
                    LKNote("Lumisound separates the vocal from the music (a minute or two), then plays the song with the singer turned down while you sing.", inset: 0)
                    LKPrimaryButton(title: "Prepare this song", icon: "wand.and.stars") {
                        Task { await stems.separate(song: song) }
                    }
                }
            case .uploading, .separating:
                LKCard {
                    ProgressView(stems.state == .uploading ? "Uploading…" : "Separating the vocal…")
                        .frame(maxWidth: .infinity)
                }
            case .failed(let message):
                LKCard {
                    LKNote(message, inset: 0)
                    LKPrimaryButton(title: "Try again", icon: "arrow.clockwise") { stems.reset() }
                }
            case .done(let vocals, let instrumental):
                singing(vocals: vocals, instrumental: instrumental)
            }
        }
        .onDisappear { session.stop() }
    }

    @ViewBuilder
    private func singing(vocals: URL, instrumental: URL) -> some View {
        LKCard(title: "Guide vocal") {
            LKSegmented(options: [(Float(0), "Off"), (0.15, "Faint"), (0.35, "Soft"), (0.6, "Half")], selection: Binding(
                get: { session.vocalLevel },
                set: { session.setVocalLevel($0, vocals: vocals, instrumental: instrumental) }
            ))
        }
        LKCard(title: "Your pitch") {
            PitchMeter(cents: session.centsOff, singing: session.sungHz != nil, target: session.targetHz)
            HStack {
                LKPrimaryButton(title: session.isPlaying ? "Pause" : "Sing", icon: session.isPlaying ? "pause.fill" : "music.mic", busy: session.preparing) {
                    session.isPlaying ? session.pause() : session.start(vocals: vocals, instrumental: instrumental)
                }
            }
        }
    }
}

/// Needle: how many cents off the melody (green within ±30).
private struct PitchMeter: View {
    let cents: Float?
    let singing: Bool
    let target: Float

    var body: some View {
        VStack(spacing: 8) {
            GeometryReader { geo in
                let w = geo.size.width
                let x = CGFloat(min(max((cents ?? 0) / 200, -1), 1)) * w / 2 + w / 2
                ZStack(alignment: .leading) {
                    Capsule().fill(AppTheme.textSecondary.opacity(0.2)).frame(height: 10)
                    Capsule().fill(Color.green.opacity(0.35)).frame(width: w * 0.15, height: 10).offset(x: w * 0.425)
                    Circle()
                        .fill(abs(cents ?? 999) < 30 ? Color.green : Color.orange)
                        .frame(width: 22, height: 22)
                        .offset(x: x - 11)
                        .opacity(singing && cents != nil ? 1 : 0.2)
                }
            }
            .frame(height: 22)
            Text(label)
                .font(AppTheme.bodyFont(size: 14))
                .foregroundStyle(AppTheme.textSecondary)
        }
    }

    private var label: String {
        guard target > 0 else { return "The singer is quiet here" }
        guard singing, let c = cents, c.isFinite else { return "Sing along…" }
        if abs(c) < 30 { return "On pitch" }
        return c > 0 ? String(format: "%.0f cents sharp", c) : String(format: "%.0f cents flat", -c)
    }
}

/// Plays the mix and listens to the microphone.
@MainActor
final class SingSession: ObservableObject {
    @Published var vocalLevel: Float = 0.15
    @Published var isPlaying = false
    @Published var preparing = false
    @Published var sungHz: Float?
    @Published var centsOff: Float?
    @Published var targetHz: Float = 0

    private var player: AVAudioPlayer?
    private let mic = AVAudioEngine()
    private let tracker = PitchTracker()
    private var contour: [PitchPoint] = []
    private var mixedLevel: Float = -1
    private var timer: Timer?

    private var mixURL: URL { FileManager.default.temporaryDirectory.appendingPathComponent("sing-mix.wav") }

    func setVocalLevel(_ level: Float, vocals: URL, instrumental: URL) {
        vocalLevel = level
        guard isPlaying else { return }
        let at = player?.currentTime ?? 0
        prepare(vocals: vocals, instrumental: instrumental) { [weak self] in
            self?.player?.currentTime = at
            self?.player?.play()
        }
    }

    func start(vocals: URL, instrumental: URL) {
        prepare(vocals: vocals, instrumental: instrumental) { [weak self] in
            guard let self else { return }
            self.player?.play()
            self.isPlaying = true
            self.startMic()
        }
    }

    func pause() {
        player?.pause()
        isPlaying = false
        stopMic()
    }

    func stop() {
        pause()
        player = nil
        try? FileManager.default.removeItem(at: mixURL)
    }

    /// Mix (in the core, off the main thread) if the level changed, then load.
    private func prepare(vocals: URL, instrumental: URL, then: @escaping () -> Void) {
        let level = vocalLevel
        let out = mixURL
        if level == mixedLevel, player != nil {
            then()
            return
        }
        preparing = true
        player?.stop()
        Task.detached(priority: .userInitiated) {
            let ok = singMix(instrumentalPath: instrumental.path, vocalsPath: vocals.path, vocalGain: level, outPath: out.path)
            let melody = vocalContour(vocalsPath: vocals.path)
            await MainActor.run {
                self.preparing = false
                guard ok else { return }
                self.contour = melody
                self.mixedLevel = level
                self.player = try? AVAudioPlayer(contentsOf: out)
                self.player?.prepareToPlay()
                then()
            }
        }
    }

    private func startMic() {
        AVAudioApplication.requestRecordPermission { granted in
            guard granted else { return }
            Task { @MainActor in self.attachMic() }
        }
    }

    private func attachMic() {
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playAndRecord, mode: .default, options: [.defaultToSpeaker, .allowBluetoothA2DP])
        try? session.setActive(true)
        let input = mic.inputNode
        let format = input.outputFormat(forBus: 0)
        let rate = UInt32(format.sampleRate)
        let tracker = self.tracker
        input.removeTap(onBus: 0)
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in
            guard let ch = buffer.floatChannelData?[0] else { return }
            let samples = Array(UnsafeBufferPointer(start: ch, count: Int(buffer.frameLength)))
            let hz = tracker.push(samples: samples, rate: rate)
            Task { @MainActor in self.sungHz = hz }
        }
        try? mic.start()
        timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { _ in
            Task { @MainActor in self.updateMeter() }
        }
    }

    private func stopMic() {
        timer?.invalidate()
        timer = nil
        mic.inputNode.removeTap(onBus: 0)
        mic.stop()
        // Back to the app's playback session.
        AudioPlayerManager.shared?.configureAudioSession()
    }

    private func updateMeter() {
        let t = player?.currentTime ?? 0
        targetHz = contourAt(contour: contour, time: t)
        if let s = sungHz, targetHz > 0 {
            centsOff = pitchCentsOff(sungHz: s, targetHz: targetHz)
        } else {
            centsOff = nil
        }
    }
}
