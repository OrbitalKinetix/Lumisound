@preconcurrency import AVFoundation
import AudioToolbox
import Foundation
import MediaPlayer
import UIKit

extension AudioPlayerManager {

    // MARK: - Spatial Audio routing

    /// Wires (or unwires) `AVAudioEnvironmentNode` into the signal path.
    /// When disabled — the default, and the only state existing users ever
    /// see unless they opt in — `limiter` connects straight to
    /// `mainMixerNode`, identical to the graph before this feature existed.
    /// When enabled, the final mix is routed through `spatialSourceMixer` (the
    /// HRTF-positionable source) and `environmentNode` (the binaural
    /// renderer + listener), anchored as a single source in front of the
    /// listener and head-tracked when compatible headphones are connected.
    func setSpatialAudioRouting(_ enabled: Bool, monoEnabled: Bool = false) {
        // Mono downmix only makes sense when spatial audio (which already
        // renders a single HRTF-positioned source) is off.
        let effectiveMono = monoEnabled && !enabled
        guard isEngineConfigured, enabled != isSpatialAudioRouted || effectiveMono != isMonoAudioRouted else { return }
        isSpatialAudioRouted = enabled
        isMonoAudioRouted = effectiveMono

        // This disconnects/reconnects nodes with a *different channel-count
        // format* (mono vs. stereo) than whatever was previously connected —
        // doing that while the engine is actively rendering is what crashed
        // the app when Mono Audio was toggled during playback. Stop first
        // and restart afterward so the topology change happens on a fully
        // stopped graph.
        let wasRunning = engine.isRunning
        if wasRunning { engine.stop() }

        engine.disconnectNodeOutput(limiter)
        engine.disconnectNodeOutput(spatialSourceMixer)
        engine.disconnectNodeOutput(environmentNode)

        if enabled {
            engine.connect(limiter, to: spatialSourceMixer, format: nil)
            // Force MONO on this specific connection so AVAudioEngine downmixes
            // the stereo bed at the boundary and the environment node treats it
            // as a single point source — genuinely HRTF-spatialized. Leaving
            // this connection stereo (format: nil) would instead pass it
            // through as an unspatialized ambient bed, i.e. do nothing audible.
            let monoFormat = AVAudioFormat(
                standardFormatWithSampleRate: spatialSourceMixer.outputFormat(forBus: 0).sampleRate,
                channels: 1
            )
            engine.connect(spatialSourceMixer, to: environmentNode, format: monoFormat)
            engine.connect(environmentNode, to: engine.mainMixerNode, format: nil)

            environmentNode.renderingAlgorithm = .HRTFHQ
            environmentNode.listenerPosition = AVAudio3DPoint(x: 0, y: 0, z: 0)
            environmentNode.listenerAngularOrientation = AVAudio3DAngularOrientation(yaw: 0, pitch: 0, roll: 0)
            // Anchor the whole mix directly in front of the listener — HRTF
            // rendering externalizes it ("outside your head") even without
            // head tracking; tracking (when available) then keeps it anchored
            // in place as the listener turns.
            spatialSourceMixer.destination(forMixer: environmentNode, bus: 0)?.position = AVAudio3DPoint(x: 0, y: 0, z: -1)

            if SpatialAudioService.shared.isHeadTrackingAvailable {
                SpatialAudioService.shared.onOrientationUpdate = { [weak self] orientation in
                    self?.environmentNode.listenerAngularOrientation = orientation
                }
                SpatialAudioService.shared.startTracking()
            }
        } else {
            SpatialAudioService.shared.stopTracking()
            SpatialAudioService.shared.onOrientationUpdate = nil
            // Mono Audio: connect through a single-channel format so
            // AVAudioEngine downmixes L+R at the boundary — both output
            // channels then carry the identical summed signal. `format: nil`
            // (the non-mono branch) is the original stereo passthrough,
            // unchanged from before this feature existed.
            let outputFormat: AVAudioFormat? = effectiveMono
                ? AVAudioFormat(
                    standardFormatWithSampleRate: engine.mainMixerNode.outputFormat(forBus: 0).sampleRate,
                    channels: 1
                )
                : nil
            engine.connect(limiter, to: engine.mainMixerNode, format: outputFormat)
        }

        if wasRunning { try? engine.start() }
    }

    /// Configures `limiter` as a fast brick-wall peak limiter: threshold just
    /// under 0 dBFS with a very high ratio, near-instant attack, and a short
    /// release. With this in place, raising `crossfadeMixer.outputVolume`
    /// above 1.0 (via `audioSettings.volume`, up to `AudioSettings.maxVolume`)
    /// makes playback louder without the output signal hard-clipping.
    ///
    /// BUGFIX (operator report: boosted/bass/effect playback sounding
    /// "scratchy"/harsh — same class of bug as the Discord bot fleet's
    /// bassboost clipping, see that fix's own measurements): threshold=-1 /
    /// headroom=1 puts this limiter's hard ceiling at threshold+headroom ≈ 0
    /// dBFS, i.e. effectively NO margin below full scale. Measured true peak
    /// on real YouTube-sourced tracks (trap/EDM/rock/acoustic, via
    /// ffmpeg/ebur128) runs 0.5–2.1 dB over nominal 0 dBFS from mastering
    /// alone, before anything here touches them. Stacking Bass Boost's own
    /// +8 dB 32 Hz shelf (EQPresets.bassBoost/AudioEffectsService.bassboost)
    /// with `applyOutputGain`'s up to +12 dB volume-boost makeup (equalizer.
    /// globalGain, AudioSettings.maxBoostDB) on top of that — maxing both at
    /// once on the measured trap track — pushed true peak to +2.1 dBFS even
    /// through the OLD ceiling. A limiter with ~0 dB of headroom has nothing
    /// left to absorb any of that overshoot with — it either lets it through
    /// (audible harshness/distortion) or has to slam the gain down hard and
    /// fast on every transient (audible pumping) — both read as "not
    /// premium." Measured sweep on that same worst-case combination: a hard
    /// ceiling of -4 dBFS (threshold -6, headroom 2) was the first value that
    /// brought true peak back under 0 dBFS (-0.8 dBFS); -1/-2/-3 dBFS
    /// ceilings all still measured over. This is the ceiling used below.
    /// Attack/release are unchanged (already fast enough to catch
    /// transients). Note this does mean maxing Bass Boost AND the volume
    /// slider simultaneously on an already-loud track now triggers more
    /// audible gain reduction than before — an intentional tradeoff: that
    /// combination cannot be both that loud and clean, and clean wins.
    func configureLimiter() {
        let unit = limiter.audioUnit
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_Threshold, kAudioUnitScope_Global, 0, -6.0, 0)    // dB — soft-knee region starts here, well below full scale
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_HeadRoom, kAudioUnitScope_Global, 0, 2.0, 0)      // dB — hard ceiling at threshold+headroom = -4 dBFS
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_AttackTime, kAudioUnitScope_Global, 0, 0.001, 0)  // seconds — fast enough to catch transients
        // BUGFIX (operator report: with Volume Boost + Bass Boost both pushed
        // up, "the volume isn't consistent — it dips and then climbs back up
        // to where it should be" on louder passages): this was 0.05s, which
        // is the textbook cause of audible limiter "pumping" — a release
        // fast enough to fully recover gain between individual loud
        // transients modulates the output at roughly the transient rate
        // (a handful of Hz on most music), which is perceived as exactly
        // this "dips, then climbs back to the real level" wobble rather than
        // a single clean, steady gain reduction. Slowing the release lets it
        // average over a whole loud passage instead of chasing every
        // transient, so gain reduction reads as "a bit quieter here" instead
        // of an audible dip-and-recover. Threshold/headroom (peak safety,
        // measured against real tracks — see this function's header
        // comment) are unchanged, so this cannot reintroduce clipping; only
        // how smoothly gain recovers once a loud passage ends.
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_ReleaseTime, kAudioUnitScope_Global, 0, 0.2, 0)   // seconds — slow enough to average over a passage instead of pumping per-transient
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_OverallGain, kAudioUnitScope_Global, 0, 0, 0)
        limiter.bypass = false
    }

    /// Configures `nightModeCompressor` as a gentle "evener" — engages much
    /// earlier and releases much slower than `limiter` (a peak-catching
    /// brick-wall limiter further down the chain), so quiet passages get
    /// pulled up and loud ones pulled down well before either would clip.
    /// A few dB of makeup gain compensates for the level compression removes,
    /// so Night Mode evens dynamics out rather than just making everything
    /// quieter. Always attached/connected (see `configureEngine`) — toggled
    /// purely via `.bypass` in `applyAudioSettings`, matching how EQ bands
    /// are bypassed rather than disconnected.
    func configureNightModeCompressor() {
        let unit = nightModeCompressor.audioUnit
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_Threshold, kAudioUnitScope_Global, 0, -24.0, 0)  // dB — engage well below peak level
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_HeadRoom, kAudioUnitScope_Global, 0, 10.0, 0)    // dB — soft knee, gradual compression above threshold
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_AttackTime, kAudioUnitScope_Global, 0, 0.01, 0)  // seconds
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_ReleaseTime, kAudioUnitScope_Global, 0, 0.2, 0)  // seconds — slower than the limiter, for smoother leveling
        AudioUnitSetParameter(unit, kDynamicsProcessorParam_OverallGain, kAudioUnitScope_Global, 0, 6.0, 0)  // dB makeup gain
        nightModeCompressor.bypass = true  // off by default — see applyAudioSettings
    }

    func configureEqualizer() {
        let frequencies: [Float] = [32, 64, 125, 250, 500, 1_000, 2_000, 4_000, 8_000, 16_000]
        // Use shelf filters for the frequency extremes so gain is applied to everything
        // below 32 Hz or above 16 kHz, not just a narrow peak at those frequencies.
        // All mid bands use parametric (bell/peak) filters.
        let filterTypes: [AVAudioUnitEQFilterType] = [
            .lowShelf,   // 32 Hz  — boosts/cuts all sub-bass below shelf point
            .parametric, // 64 Hz
            .parametric, // 125 Hz
            .parametric, // 250 Hz
            .parametric, // 500 Hz
            .parametric, // 1 kHz
            .parametric, // 2 kHz
            .parametric, // 4 kHz
            .parametric, // 8 kHz
            .highShelf   // 16 kHz — boosts/cuts all air-band above shelf point
        ]
        for (index, band) in equalizer.bands.enumerated() {
            band.filterType = filterTypes[index]
            band.frequency  = frequencies[index]
            band.bandwidth  = 1.0   // 1-octave bandwidth — musical, smooth boost/cut response
            band.gain       = 0
            band.bypass     = true
        }
    }

    /// Minimum gap between rebuild-and-retry attempts once one has already
    /// failed. `handleEngineConfigurationChange` is called from `timerTick`
    /// every 0.5s whenever `isPlaying && !engine.isRunning` — with no gate
    /// here, a persistent engine.start() failure (confirmed in production
    /// telemetry: error -10868/-10851, logged "121x in the last 60s" and
    /// "118x in the last 60s") retried this function's full teardown +
    /// configureEngine() + configureEqualizer() + start() sequence on
    /// EVERY tick for as long as the underlying condition lasted — once a
    /// minute at ~120 attempts, each doing real work on the main actor,
    /// which is exactly what multi-second main-thread hangs (10.28s, 4.97s,
    /// 4.87s) were measured back-to-back with in the same telemetry. This
    /// doesn't fix whatever makes the hardware/session refuse to start in
    /// the first place — it stops retrying a doomed operation in a tight
    /// loop, the same "don't hammer it" principle already applied to
    /// stream-load failures (OpusFallback) and stall recovery elsewhere in
    /// this type.
    private static let engineStartFailureCooldown: TimeInterval = 3.0

    func startEngineIfNeeded() {
        // Every play/resume path funnels through here — cancel any pending
        // idle-teardown grace-period timer (armed by `pause()`) right at the
        // choke point rather than in each individual caller.
        idleTeardownTimer?.invalidate()
        idleTeardownTimer = nil
        ensureLegacyGraph()
        guard !engine.isRunning else { return }
        if let lastFailure = lastEngineStartFailureAt,
           Date().timeIntervalSince(lastFailure) < Self.engineStartFailureCooldown {
            return
        }
        // Activate the audio session lazily, right before the engine starts —
        // not at launch — so the app only holds the audio system while actually
        // playing (see `configureAudioSession`).
        try? AVAudioSession.sharedInstance().setActive(true)
        do {
            try engine.start()
            errorMessage = nil
            lastEngineStartFailureAt = nil
        } catch {
            // Full teardown + rebuild, then reactivate the audio session before retry.
            // engine.reset() detaches all nodes and clears connections, so configureEngine()
            // can re-attach them cleanly without duplicates.
            appWarn("Audio engine start failed — rebuilding: \(error.localizedDescription)", category: "audio")
            engine.reset()
            isEngineConfigured = false
            // engine.reset() wipes all connections, including any spatial-audio
            // or mono-downmix routing — clear both tracking flags too so
            // configureEngine()'s default (unrouted) connection isn't skipped
            // by a stale "already routed" guard once applyAudioSettings()
            // re-runs below.
            isSpatialAudioRouted = false
            isMonoAudioRouted = false
            configureEngine()
            configureEqualizer()

            // The session activation result is no longer discarded.
            //
            // This was `try? ... setActive(true)`, which swallowed the one error
            // that explains the whole failure: `CannotInterruptOthers` (OSStatus
            // '!int'), raised when another app owns audio and ours is not in a
            // position to take it. The code then started the engine regardless,
            // which cannot work without an active session, and reported a
            // generic AudioUnit error — so the logs blamed the engine for a
            // session problem. Across all users the rebuild path was 74 attempts
            // and 74 failures with not one recovery, and the real reason was
            // invisible in every one of them.
            //
            // Bailing out here is not giving up: nothing about the engine has been
            // left broken (it is configured and merely not started), and the
            // existing retry paths — `timerTick`'s "playing but the engine stopped"
            // check and the interruption-ended handler — come back to it once the
            // session can actually be had. Retrying in a moment when it is
            // impossible only produced noise.
            do {
                try AVAudioSession.sharedInstance().setActive(true)
            } catch {
                errorMessage = error.localizedDescription
                lastEngineStartFailureAt = Date()
                appWarn("Audio engine rebuild: audio session would not activate (\(error.localizedDescription)) — leaving the engine stopped; it will be retried when the session is available", category: "audio")
                return
            }

            do {
                try engine.start()
                appLog("Audio engine recovered after rebuild", category: "audio")
                errorMessage = nil
                lastEngineStartFailureAt = nil
                // `configureEqualizer()` resets every band to gain=0/bypass=true —
                // without reapplying the user's EQ/effects settings here, an engine
                // rebuild (triggered by an interruption, route change, or hardware
                // config change) silently wipes the EQ until the user next touches
                // a slider. Reapply so it picks up exactly where it left off.
                applyAudioSettings()
            } catch {
                errorMessage = error.localizedDescription
                lastEngineStartFailureAt = Date()
                appError("Audio engine failed to recover: \(error.localizedDescription)", category: "audio")
            }
        }
    }

    /// Matches the audio session's preferred sample rate to the source file
    /// before the engine starts. This keeps CD-quality 44.1 kHz ALAC and
    /// genuinely hi-res FLAC/ALAC from being needlessly converted through a
    /// fixed 48 kHz intermediate. The graph uses `format: nil`, so the
    /// hardware still negotiates its supported rate (and may resample when
    /// the route cannot provide the source rate).
    func ensureSampleRate(matching fileSampleRate: Double) {
        let desired = fileSampleRate.rounded()
        guard desired > 0,
              abs(desired - lastRequestedSampleRate) > 0.5 else { return }
        let previous = lastRequestedSampleRate
        lastRequestedSampleRate = desired
        // "What the audio engine sees" telemetry — this guard above only
        // passes when the rate is actually changing, so every call that
        // reaches here is a real hardware renegotiation (a stop+restart,
        // below), not a no-op. Worth knowing about specifically because a
        // queue that keeps alternating between e.g. 44.1kHz (CD-ripped
        // FLAC/ALAC) and 48kHz (this app's YouTube-sourced AAC/Opus-
        // transcoded content) sources pays this cost at every such track
        // boundary, not just once per session.
        appLog("ensureSampleRate: \(previous)Hz -> \(desired)Hz", category: "audio")

        let session = AVAudioSession.sharedInstance()
        let wasRunning = engine.isRunning
        // Stop (not pause) — changing the session's preferred sample rate
        // needs the hardware I/O unit fully torn down first, the same way
        // startEngineIfNeeded()'s own rebuild path always stops before it
        // reconfigures anything.
        if wasRunning { engine.stop() }
        do {
            try session.setPreferredSampleRate(desired)
        } catch {
            appWarn("ensureSampleRate: setPreferredSampleRate(\(desired)) failed: \(error.localizedDescription)", category: "audio")
        }
        guard wasRunning else { return }
        try? session.setActive(true)
        do {
            try engine.start()
        } catch {
            // Same recovery path startEngineIfNeeded() falls back to — a
            // sample-rate change is exactly the kind of hardware
            // reconfiguration that can leave the engine needing a full
            // rebuild, not just a restart.
            appWarn("ensureSampleRate: engine restart failed after rate change — rebuilding: \(error.localizedDescription)", category: "audio")
            engine.reset()
            isEngineConfigured = false
            isSpatialAudioRouted = false
            isMonoAudioRouted = false
            configureEngine()
            configureEqualizer()
            try? session.setActive(true)
            try? engine.start()
            applyAudioSettings()
        }
    }
}
