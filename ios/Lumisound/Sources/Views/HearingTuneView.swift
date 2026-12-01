import AVFoundation
import SwiftUI

/// Hearing Tune: a two-minute check, seven tones per ear. The core runs the
/// staircase (`HearingTest`) and writes each tone (`hearingToneWav`); tones
/// play through a plain system player so nothing in the music chain colours
/// them, and the music queue is never touched.
struct HearingTuneView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var test: HearingTest?
    @State private var step: HearingStep?
    @State private var player: AVAudioPlayer?
    @State private var finished: HearingProfile?
    @State private var playing = false

    private var outputName: String {
        AVAudioSession.sharedInstance().currentRoute.outputs.first?.portName ?? "Headphones"
    }

    var body: some View {
        LKPage(title: "Hearing Tune", subtitle: "A quick check that tunes Lumisound to your ears.", icon: "ear.badge.waveform", tint: .teal) {
            if let finished {
                LKCard(title: "Done") {
                    LKNote("Your curve is saved and Hearing Tune is on. Lumisound gently lifts the tones you hear less (never more than +10 dB).", inset: 0)
                    resultRow("Left ear", finished.left)
                    resultRow("Right ear", finished.right)
                    LKPrimaryButton(title: "Finish", icon: "checkmark") { dismiss() }
                }
            } else if let step {
                LKCard(title: "Tone \(step.index) of \(step.total) · \(step.ear == 0 ? "left" : "right") ear") {
                    Text("\(Int(step.freq)) Hz")
                        .font(AppTheme.headlineFont(size: 34))
                        .foregroundStyle(AppTheme.textPrimary)
                        .frame(maxWidth: .infinity)
                    ProgressView(value: Double(step.index - 1), total: Double(step.total))
                    HStack(spacing: 12) {
                        LKPrimaryButton(title: "I heard it", icon: "ear", busy: playing) { answer(true) }
                        LKPrimaryButton(title: "Nothing", icon: "ear.trianglebadge.exclamationmark", prominent: false, busy: playing) { answer(false) }
                    }
                    LKPrimaryButton(title: "Play again", icon: "play.fill", prominent: false) { play() }
                }
            } else {
                LKCard(title: "Before you start") {
                    LKNote("Put on the headphones you listen with (\(outputName)), find a quiet spot, and set the volume to where you usually listen. Each tone plays in one ear; some are very quiet.", inset: 0)
                    LKPrimaryButton(title: "Start", icon: "play.fill") { start() }
                }
                if hearingProfile() != nil {
                    LKCard {
                        LKButtonRow(icon: "trash", tint: .red, title: "Forget my curve", destructive: true) {
                            hearingProfileClear()
                            SoundLabService.shared.settings.hearingTune = false
                        }
                    }
                }
            }
        }
        .onDisappear { player?.stop() }
    }

    private func resultRow(_ label: String, _ thresholds: [Float]) -> some View {
        let best = thresholds.min() ?? 0
        let worst = thresholds.map { $0 - best }.max() ?? 0
        return LKRow(icon: "ear", title: label, value: worst > 5 ? String(format: "up to +%.0f dB lift", min(worst * 0.4, 10)) : "no lift needed", chevron: false)
    }

    private func start() {
        let t = HearingTest(output: outputName)
        test = t
        step = t.current()
        play()
    }

    private func answer(_ heard: Bool) {
        guard let test else { return }
        test.answer(heard: heard)
        if let next = test.current() {
            step = next
            play()
        } else if let p = test.result() {
            finished = p
            step = nil
            SoundLabService.shared.settings.hearingTune = true
        }
    }

    private func play() {
        guard let step else { return }
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("hearing-tone.wav")
        guard hearingToneWav(freq: step.freq, levelDb: step.levelDb, ear: step.ear, path: url.path) else { return }
        player?.stop()
        player = try? AVAudioPlayer(contentsOf: url)
        player?.prepareToPlay()
        player?.play()
        playing = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.2) { playing = false }
    }
}
