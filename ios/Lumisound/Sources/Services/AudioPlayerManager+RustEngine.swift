import AVFoundation
import Foundation
import UIKit

/// Bridges Rust engine callbacks (any thread) onto the main actor.
final class RustEngineRelay: EngineListener, @unchecked Sendable {
    weak var player: AudioPlayerManager?

    func onTrackEnded(id: UInt64) {
        Task { @MainActor [weak self] in self?.player?.rustTrackEnded(id: id) }
    }

    func onTrackStarted(id: UInt64) {
        Task { @MainActor [weak self] in self?.player?.rustTrackStarted(id: id) }
    }

    func onTrackFailed(id: UInt64) {
        Task { @MainActor [weak self] in self?.player?.rustTrackFailed(id: id) }
    }
}

/// Playback through the Rust audio engine (rust/core/src/engine): decoding
/// (locked `.lms` files in place), gapless hand-over, crossfades, speed/pitch,
/// EQ, reverb, 8D/tremolo/vibrato, spatial, mono, night mode and volume all
/// run in Rust; this file only maps the player's state onto it. The engine is
/// on by default; the system engine is used only when the listener turns it
/// off in Settings, or for a file the core genuinely can't open (reported as
/// `engine_fallback`). Engine-exclusive tracks never use the system engine.
extension AudioPlayerManager {
    static let rustRelay = RustEngineRelay()
    static let rust = AudioEngine(listener: rustRelay)
    static let rustEngineKey = "rust_audio_engine"

    var isUsingRustEngine: Bool { rustDeckID != nil }

    /// Always on: the engine decodes every format the app imports (see
    /// rust/media tests/format_matrix.rs), so the Settings switch is gone.
    /// The system engine remains only as the automatic fallback for a file
    /// the core can't open (reported as `engine_fallback`). A stored "off"
    /// from the old switch is ignored.
    static var rustEngineEnabled: Bool { true }

    /// Listen Together's tempo nudge (× the listener's own speed, pitch
    /// kept): a follower a few tenths of a second off the host plays a
    /// little faster or slower until it's back in step. 1 = no nudge.
    /// Never saved: it isn't the listener's speed setting.
    static var togetherRate: Double = 1

    func setTogetherRate(_ rate: Double) {
        let r = min(1.1, max(0.9, rate))
        guard abs(r - Self.togetherRate) > 1e-6 else { return }
        Self.togetherRate = r
        guard isUsingRustEngine else { return }
        applyRustSettings()
    }

    func rustEligible(for url: URL) -> Bool {
        // Engine-exclusive tracks always use the Lumisound engine, whatever
        // the Settings toggle says.
        let exclusive = currentSong.map { EngineExclusiveService.shared.isExclusive($0) } ?? false
        guard (Self.rustEngineEnabled && !rustBypassOnce) || exclusive else { return false }
        // Effects map onto settings + a modulation (8D, tremolo, vibrato),
        // all of which the engine does.
        // The core decodes locked `.lms` files in place — no unlocked copy.
        let ok = CoreAudio.canDecode(path: url.path)
        if !ok { reportEngineFallback(reason: "unsupported_format", url: url) }
        return ok
    }

    private func ensureRustOutput() -> Bool {
        if rustOutputStarted { return true }
        // Starting the output from the background (resume from the lock
        // screen / headphones after the output was released while paused)
        // fails with a CoreAudio error unless the session is (re)claimed
        // first — every "output_start_failed" in telemetry was backgrounded.
        // Re-assert the playback category, activate, and retry a few times
        // with a short pause before giving up.
        let session = AVAudioSession.sharedInstance()
        var lastError: Error?
        for attempt in 0..<4 {
            if attempt > 0 {
                configureAudioSession()
                usleep(UInt32(40_000 * attempt))
            }
            do {
                try session.setActive(true)
            } catch {
                lastError = error
            }
            do {
                try Self.rust.startOutput()
                rustOutputStarted = true
                startEngineTelemetry()
                startEngineGuard()
                if attempt > 0 {
                    appLog("Rust audio output started on attempt \(attempt + 1)", category: "audio")
                    RemoteLogger.log(category: "audio_engine", event: "output_start_retried", level: "info",
                                     message: "attempt \(attempt + 1)",
                                     detail: ["background": UIApplication.shared.applicationState != .active])
                }
                return true
            } catch {
                lastError = error
            }
        }
        let message = lastError?.localizedDescription ?? "unknown"
        appWarn("Rust audio output failed to start: \(message)", category: "audio")
        reportEngineFallback(reason: "output_start_failed", url: currentSong?.url, error: message)
        return false
    }

    /// Takes over the current track; false = caller uses the AVAudioEngine path.
    func scheduleWithRustEngine(url: URL, startTime requested: TimeInterval) -> Bool {
        // Locked tracks play straight from the `.lms` file (unmasked on the
        // fly by the core): no whole-file unlock before a cold start.
        let playable = url
        // Lumi Pure: the file's own sample rate on wired outputs.
        SoundLabService.shared.preparePureRate(for: url)
        // From the top: open where the music starts (Skip Silent Intros).
        let startTime = requested > 0 ? requested : SilenceTrimService.openingOffset(for: url)
        // One backend at a time.
        primaryNode.stop()
        secondaryNode.stop()
        if engine.isRunning { engine.stop() }
        // Only open the audio output when playback actually starts (`rustPlay`).
        // Preparing a track while paused — notably restoring the last track
        // when iOS relaunches the app in the background — used to start it
        // here, where iOS refuses (no active session in the background):
        // the track was handed to the system engine and played there later.
        // The engine loads and decodes without a running output.
        if isPlaying { guard ensureRustOutput() else { return false } }
        // Opened at its ReplayGain when that is already known, so it starts at
        // its level (the gain used to land a second in: an audible drop).
        let startGain = rustStartGainDB(path: playable.path)
        Self.rustRelay.player = self
        // Speed/pitch apply to every deck the engine opens.
        _ = try? Self.rust.setSpeedPitch(speed: Double(audioSettings.speed * transientRate) * Self.togetherRate, pitchSemitones: Double(audioSettings.pitchSemitones))
        do {
            let id = try Self.rust.load(path: playable.path, startSecs: max(0, startTime), gainDb: startGain)
            rustDeckID = id
            rustNextDeckID = nil
            rustNextPath = nil
        } catch {
            appWarn("Rust engine could not open \(url.lastPathComponent): \(error.localizedDescription)", category: "audio")
            reportEngineFallback(reason: "open_failed", url: url, error: error.localizedDescription)
            return false
        }
        audioFile = nil
        resetReplayGainForNewTrack(startGainDB: startGain)
        analyzeReplayGain(for: url)
        let probed = probeDuration(path: playable.path, cacheDir: CoreAudio.unlockDir)
        duration = probed > 0 ? probed : (currentSong?.duration ?? 0)
        position = startTime
        gaplessScheduled = false
        pendingNextIndex = nil
        setRustCrossfadeTrigger()
        applyRustSettings()
        prewarmBPM(for: currentSong)
        prewarmBPM(for: peekNextSong())
        queueRustGaplessNext()
        if let song = currentSong { EngineExclusiveService.shared.trackStartedOnEngine(song) }
        appLog("Rust engine: loaded \(currentSong?.displayName ?? "?") at \(String(format: "%.1f", startTime))s", category: "audio")
        return true
    }

    func queueRustGaplessNext() {
        guard isUsingRustEngine, rustNextDeckID == nil,
              let next = peekNextSong(), let nextURL = next.url else { return }
        // A streamed next track plays from its cached download (core stream
        // cache). Not fetched yet: fetch it now and come back, so streamed
        // queues get gapless and Smart Crossfade like local files.
        let url: URL
        if nextURL.isFileURL {
            url = nextURL
        } else if ["http", "https"].contains(nextURL.scheme?.lowercased() ?? "") {
            if let cached = StreamCache.cachedFile(for: nextURL) {
                url = cached
            } else {
                let gen = scheduleGeneration, nextID = next.id
                let key = StreamCache.key(for: nextURL), headers = StreamCache.headers(for: next)
                Task { [weak self] in
                    guard (try? await streamCacheFetch(sourceKey: key, url: nextURL.absoluteString, headers: headers, timeoutSecs: 180)) != nil else { return }
                    await MainActor.run { [weak self] in
                        guard let self, self.scheduleGeneration == gen, self.peekNextSong()?.id == nextID else { return }
                        self.queueRustGaplessNext()
                    }
                }
                return
            }
        } else {
            return
        }
        prewarmReplayGain(path: url.path)
        if audioSettings.smartCrossfadeEnabled {
            queueRustBlendNext(next: next, url: url)
            return
        }
        guard audioSettings.gaplessEnabled, !audioSettings.crossfadeActive else { return }
        // Locked tracks are read in place by the core: nothing to prewarm.
        let path = url.path
        let start = SilenceTrimService.openingOffset(for: url)
        guard CoreAudio.canDecode(path: path), let id = try? Self.rust.queueNextAt(path: path, startSecs: start, gainDb: rustStartGainDB(path: path)) else { return }
        rustNextDeckID = id
        rustNextPath = path
        rustNextStart = start
        rustNextBlendSecs = 0
    }

    /// Smart Crossfade (Lumisound Blend, core `blend.rs`): both tracks'
    /// ends are profiled off the main thread, the core plans the transition
    /// (downbeat-aligned start, whole-bar length, beat-match, bass swap) and
    /// the engine runs it sample-accurately. `rustTrackStarted` fires when
    /// the fade begins.
    func queueRustBlendNext(next: Song, url: URL) {
        // The outgoing track's local file (a stream plays from its cache).
        guard let curURL = currentSong?.url,
              let outPath = (curURL.isFileURL ? curURL : StreamCache.cachedFile(for: curURL))?.path else { return }
        // Streamed tracks share their profile through the bridge by source id,
        // so a track another device already measured isn't decoded again.
        let outKey = curURL.isFileURL ? nil : currentSong?.sourceTrackID
        let inKey = next.url?.isFileURL == false ? next.sourceTrackID : nil
        let inPath = url.path
        guard CoreAudio.canDecode(path: inPath) else { return }
        let gen = scheduleGeneration
        let base = max(1, audioSettings.crossfadeDuration)
        let fadeCurve = audioSettings.fadeCurve
        let beatMatch = audioSettings.beatMatchActive
        let nextID = next.id
        // Every settings change re-runs this (applyRustSettings). It used to
        // cancel the profiling in flight each time, so a run of changes (an
        // EQ slider drag) could keep the blend from ever being queued: the
        // track then ended with a gap and the app advanced late (2026-12-14).
        let key = "\(gen)|\(curURL.absoluteString)|\(nextID)|\(base)|\(fadeCurve)|\(beatMatch)"
        if rustBlendKey == key, let running = rustBlendTask, !running.isCancelled { return }
        rustBlendKey = key
        rustBlendTask?.cancel()
        rustBlendTask = Task.detached(priority: .utility) { [weak self] in
            let a = if let outKey { await blendProfileForStream(path: outPath, sourceKey: outKey) } else { blendProfile(path: outPath) }
            let b = if let inKey { await blendProfileForStream(path: inPath, sourceKey: inKey) } else { blendProfile(path: inPath) }
            await MainActor.run { [weak self] in
                guard let self, self.rustBlendKey == key else { return }
                self.rustBlendKey = nil
                self.rustBlendTask = nil
            }
            guard let a, let b, !Task.isCancelled else { return }
            let plan = blendPlan(out: a, inc: b, settings: BlendSettings(baseSecs: base, beatMatch: beatMatch, bassSwap: true))
            await MainActor.run { [weak self] in
                guard let self, self.scheduleGeneration == gen, self.rustNextDeckID == nil,
                      self.peekNextSong()?.id == nextID, self.currentSong?.url == curURL else { return }
                guard let id = try? Self.rust.queueBlend(path: inPath, plan: plan, gainDb: self.rustStartGainDB(path: inPath), curve: fadeCurve) else { return }
                self.rustNextDeckID = id
                self.rustNextPath = inPath
                self.rustNextStart = plan.inStart
                self.rustNextBlendSecs = plan.fadeSecs
                if let cur = self.currentSong?.id, plan.outStart > 0 {
                    self.plannedBlendStart = (cur, plan.outStart)
                }
                appLog(String(format: "Blend planned: %.1fs at %.1fs → %@ from %.1fs (%@)", plan.fadeSecs, plan.outStart,
                              next.displayName, plan.inStart, plan.reason), category: "audio")
            }
        }
    }

    func applyRustSettings() {
        let s = audioSettings
        // Advanced Sound Options win over the basic setting doing the same
        // job (core `sound_rules`): e.g. 8D Pro holds 8D Audio off.
        let eff = effectiveBasic(basic: s.basicSound, lab: SoundLabService.shared.settings)
        applyRustVolume()
        // Pitch-preserving speed + pitch shift (WSOLA) — re-opens the deck at
        // the current position when they change.
        if let newID = try? Self.rust.setSpeedPitch(speed: Double(s.speed * transientRate) * Self.togetherRate, pitchSemitones: Double(s.pitchSemitones)) {
            rustDeckID = newID
            rustNextDeckID = nil
            rustNextPath = nil
            queueRustGaplessNext()
        }
        Self.rust.setEqWith(gainsDb: effectiveEqGains(bands: s.eqBands, eqEnabled: eff.equalizer,
                                                       bassBoostEnabled: eff.bassBoost, bassBoostGain: s.bassBoostGain),
                            enabled: eff.equalizer || eff.bassBoost,
                            loudnessMatch: s.eqLoudnessMatch ?? true)
        // The active LumiFX effect may bring its own room and character; it
        // sits on top of (never overwrites) the listener's reverb setting.
        let fx = AudioEffectsService.fx(s.activeEffectID)
        var wet = eff.reverb ? min(max(s.reverbWetDryMix, 0), 100) / 100 : 0
        var room = s.reverbPreset.rawValue
        if let fxWet = fx?.reverbWet, let fxRoom = fx?.reverbPreset {
            wet = min(max(fxWet, 0), 100) / 100
            room = fxRoom
        }
        Self.rust.setEffects(reverbWet: wet, reverbPreset: room,
                             mono: eff.mono, nightMode: eff.nightMode)
        Self.rust.setCharacter(character: fx?.character ?? AudioEffectsService.neutralCharacter)
        applyRustModulation()
        applyRustSpatial()
        // Sound Lab: Lumi Pure, correction, contour, Surround, 8D Pro.
        SoundLabService.shared.apply()
    }

    /// Volume and LumiBoost. `volume` above 1.0 (100 %) is boost: the engine
    /// keeps the master at unity and LumiBoost adds the rest as loudness
    /// (multiband, route-aware) instead of plain gain into the limiter.
    func applyRustVolume() {
        let v = audioSettings.volume
        Self.rust.setVolume(volume: min(max(v, 0), 1))
        let setting: Float = v > 1 ? min(20 * log10(v), AudioSettings.maxBoostDB) : 0
        // LumiBoost 2.0: evened out by the track's loudness; remembered per output.
        let lab = SoundLabService.shared
        // The hearing-dose cap applies to every way the boost is set (the Now
        // Playing slider and LumiBoost 2.0 share this one path).
        let boostDB = min(lab.trackBoost(settingDB: setting, replayGainLinear: audioSettings.replayGainEnabled ? replayGainLinearGain : nil), doseBoostCap())
        lab.rememberBoost(setting)
        Self.rust.setBoost(db: boostDB, route: Self.boostRoute())
        if boostDB > 0 { HearingHealthService.markBoostActiveToday() }
    }

    /// LumiBoost profile for the current output.
    static func boostRoute() -> BoostRoute {
        guard let port = AVAudioSession.sharedInstance().currentRoute.outputs.first?.portType else { return .headphones }
        switch port {
        case .builtInSpeaker, .builtInReceiver: return .speaker
        case .headphones, .headsetMic: return .headphones
        case .bluetoothA2DP, .bluetoothLE, .bluetoothHFP, .airPlay: return .wireless
        default: return .external
        }
    }

    /// Short name of the current LumiBoost profile, for the volume UI.
    static var boostRouteName: String {
        switch boostRoute() {
        case .speaker: return "Speaker profile"
        case .headphones: return "Headphone profile"
        case .wireless: return "Wireless profile"
        case .external: return "External profile"
        }
    }

    /// LumiSpace in the engine: the chosen room, steered by headphone head
    /// tracking (Crossfeed isn't tracked).
    func applyRustSpatial() {
        guard isUsingRustEngine else { return }
        // Rooms and crossfeed are for headphones: not on speakers, cars, TVs (core devices.rs).
        let on = effectiveBasic(basic: audioSettings.basicSound, lab: SoundLabService.shared.settings).spatial && outputAllowsSpatial()
        let room = audioSettings.lumiSpaceMode
        let mode: SpatialMode
        if !on {
            mode = .off
        } else {
            switch room {
            case .studio: mode = .studio
            case .wide: mode = .wide
            case .concert: mode = .concert
            case .crossfeed: mode = .crossfeed
            }
        }
        Self.rust.setSpatialMode(mode: mode, yawDegrees: 0)
        let tracker = SpatialAudioService.shared
        let track = on && room.isHeadTracked
        if track, tracker.isHeadTrackingAvailable {
            tracker.onOrientationUpdate = { orientation in
                Self.rust.setSpatialMode(mode: mode, yawDegrees: orientation.yaw)
            }
            tracker.startTracking()
        } else if !track, rustSpatialTracking {
            tracker.stopTracking()
            tracker.onOrientationUpdate = nil
        }
        rustSpatialTracking = track
    }

    /// ReplayGain (tags or measured) applied inside the engine; volume is separate.
    func applyRustTrackGain() {
        let linear: Float = audioSettings.replayGainEnabled ? replayGainLinearGain : 1.0
        Self.rust.setTrackGain(gainDb: 20 * log10(max(linear, 0.0001)))
    }

    /// 8D rotation / tremolo state -> engine modulation.
    func applyRustModulation() {
        guard isUsingRustEngine else { return }
        // 8D Pro (Advanced Sound Options) replaces the basic rotation.
        let eightD = (is8DActive || audioSettings.eightDAudioEnabled == true) && SoundLabService.shared.settings.orbitBars == 0
        let pan = eightD ? Float(rotationHz) : 0
        let trem = isTremoloActive ? Float(tremoloFrequency) : 0
        Self.rust.setModulation(panHz: pan, tremoloHz: trem, tremoloDepth: isTremoloActive ? tremoloDepth : 0,
                                vibratoHz: isVibratoActive ? Float(vibratoFrequency) : 0,
                                vibratoSemitones: isVibratoActive ? Float(vibratoDepth) : 0)
    }

    func rustPlay() {
        let wasStarted = rustOutputStarted
        guard ensureRustOutput() else {
            // No output even after retries: never sit there silently "playing".
            if let song = currentSong, EngineExclusiveService.shared.isExclusive(song) {
                refuseSystemEngine(for: song, reason: "output_start_failed")
            } else {
                tearDownRustEngine()
                rustBypassOnce = true
                playCurrent(from: position)
                rustBypassOnce = false
            }
            return
        }
        // Play on a stream iOS has stopped does nothing audible: restart it.
        // (A stream started just now hasn't called back yet — skip that one.)
        if wasStarted, !Self.rust.outputAlive(maxAgeMs: 1500) { restartRustOutput(reason: "play", force: true) }
        Self.rust.play()
    }

    func rustPause() {
        Self.rust.pause(fadeSecs: 0.06)
    }

    func rustSeek(to target: TimeInterval) {
        rustNextDeckID = nil
        rustNextPath = nil
        Self.rust.clearNext()
        if let id = try? Self.rust.seek(secs: target) { rustDeckID = id }
        position = target
        queueRustGaplessNext()
    }

    func tearDownRustEngine() {
        guard isUsingRustEngine else { return }
        Self.rust.stop()
        rustDeckID = nil
        rustNextDeckID = nil
        rustNextPath = nil
    }

    func releaseRustOutputIfIdle() {
        guard rustOutputStarted, !isPlaying else { return }
        Self.rust.stopOutput()
        rustOutputStarted = false
    }

    func updatePositionFromRustEngine() {
        guard isUsingRustEngine, !isSchedulingAsync else { return }
        let p = Self.rust.position()
        position = min(duration > 0 ? duration : p, max(0, p))
    }

    private func setRustCrossfadeTrigger() {
        if audioSettings.smartCrossfadeEnabled {
            // The engine starts planned blends itself (queueRustBlendNext).
            crossfadeTriggerPosition = nil
        } else if audioSettings.crossfadeActive && audioSettings.crossfadeDuration > 0 {
            let trigger = duration - transitionLead()
            crossfadeTriggerPosition = trigger > 0 ? trigger : nil
        } else {
            crossfadeTriggerPosition = nil
        }
    }

    /// Fade into the next track inside the engine (equal-power or linear,
    /// smart-crossfade length when enabled).
    func beginRustCrossfade() {
        guard let nextSong = peekNextSong(), let nextURL = nextSong.url, nextURL.isFileURL else {
            skipToNext(); return
        }
        let path = nextURL.path
        guard CoreAudio.canDecode(path: path) else { skipToNext(); return }
        let plan = audioSettings.smartCrossfadeEnabled ? transitionPlan(into: nextSong) : nil
        let fade = max(0.1, plan?.duration ?? audioSettings.crossfadeDuration)
        Self.rust.clearNext()
        rustNextDeckID = nil
        rustNextPath = nil
        let fadeCurve = audioSettings.fadeCurve
        // Beat-match (opt-in): the incoming track runs at the outgoing tempo
        // through the overlap, then eases to its own.
        var tempoMatch = 1.0
        if audioSettings.beatMatchActive,
           let oBPM = currentSong.flatMap({ bpmCache[$0.id] }), let iBPM = bpmCache[nextSong.id] {
            tempoMatch = Lumisound.beatmatchRatio(outgoingBpm: oBPM, incomingBpm: iBPM)
        }
        let introStart = SilenceTrimService.openingOffset(for: nextURL)
        let inGain = rustStartGainDB(path: path)
        guard let id = try? Self.rust.crossfadeTo(path: path, secs: fade, startSecs: introStart, gainDb: inGain,
                                                  curve: fadeCurve, tempoMatch: tempoMatch) else {
            skipToNext(); return
        }
        rustDeckID = id
        isCrossfading = true
        advanceIndex()
        currentSong = nextSong
        resetReplayGainForNewTrack(ramped: true, startGainDB: inGain)
        analyzeReplayGain(for: nextURL)
        let probed = probeDuration(path: path, cacheDir: CoreAudio.unlockDir)
        duration = probed > 0 ? probed : nextSong.duration
        position = introStart
        // Live Activity / widgets: the real start and length, in the same update as the title (2026-12-06).
        WidgetDataService.shared.trackStarted(trackID: nextSong.id, position: position, duration: duration)
        updateNowPlaying()
        applyAutoEQIfNeeded(bpm: bpmCache[nextSong.id] ?? nextSong.bpm)
        prewarmBPM(for: peekNextSong())
        let nextTrigger = duration - fade
        crossfadeTriggerPosition = nextTrigger > 0 ? nextTrigger : nil
        let gen = scheduleGeneration
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(fade * 1_000_000_000))
            guard let self, self.scheduleGeneration == gen else { return }
            self.isCrossfading = false
        }
        appLog(String(format: "Rust engine: crossfade %.1fs (tempo x%.3f) → %@", fade, tempoMatch, nextSong.displayName), category: "audio")
    }

    // MARK: ReplayGain at load

    /// The track's ReplayGain (dB) when it is already known — its tag, or a
    /// loudness measurement made earlier (core, instant, nothing unlocked) —
    /// else 0 until `analyzeReplayGain` measures it.
    func rustStartGainDB(path: String) -> Float {
        guard audioSettings.replayGainEnabled else { return 0 }
        return replaygainDbCached(path: path) ?? 0
    }

    /// Measure the next track's loudness while this one plays (cached by the
    /// core), so it starts at its level too.
    func prewarmReplayGain(path: String) {
        guard audioSettings.replayGainEnabled, replaygainDbCached(path: path) == nil else { return }
        Task.detached(priority: .utility) { _ = replaygainDb(path: path, cacheDir: CoreAudio.unlockDir) }
    }

    // MARK: Engine events

    func rustTrackStarted(id: UInt64) {
        guard id == rustNextDeckID, let path = rustNextPath else {
            // The engine moved to a deck the app doesn't know: the app (and
            // the Live Activity) would keep showing the previous track.
            if id != rustDeckID {
                appWarn("Rust engine: started deck \(id) the app didn't queue (next=\(rustNextDeckID.map(String.init) ?? "nil"))", category: "audio")
                RemoteLogger.log(category: "audio", event: "engine_unknown_deck_started", level: "warning",
                                 message: "Engine started an unqueued deck", detail: ["hasNext": rustNextDeckID != nil])
            }
            return
        }
        let blended = rustNextBlendSecs > 0
        advanceIndex()
        rustDeckID = id
        rustNextDeckID = nil
        rustNextPath = nil
        // Measured while the previous track played (prewarmReplayGain): known now.
        let startGain = rustStartGainDB(path: path)
        Self.rust.adoptCurrent(path: path, gainDb: startGain)
        resetReplayGainForNewTrack(ramped: true, startGainDB: startGain)
        if let url = currentSong?.url { analyzeReplayGain(for: url) }
        let probed = probeDuration(path: path, cacheDir: CoreAudio.unlockDir)
        duration = probed > 0 ? probed : (currentSong?.duration ?? 0)
        position = rustNextStart
        rustNextStart = 0
        // Live Activity / widgets: a blend enters past the incoming intro; show
        // that start and the probed length with the new title (2026-12-06).
        WidgetDataService.shared.trackStarted(trackID: currentSong?.id, position: position, duration: duration)
        if rustNextBlendSecs > 0 {
            let fade = rustNextBlendSecs
            rustNextBlendSecs = 0
            isCrossfading = true
            let gen = scheduleGeneration
            Task { @MainActor [weak self] in
                try? await Task.sleep(nanoseconds: UInt64(fade * 1_000_000_000))
                guard let self, self.scheduleGeneration == gen else { return }
                self.isCrossfading = false
            }
        }
        updateNowPlaying()
        prewarmBPM(for: peekNextSong())
        prefetchUpcomingStreamIfNeeded()
        queueRustGaplessNext()
        appLog("Rust engine: \(blended ? "blend" : "gapless") → \(currentSong?.displayName ?? "?")", category: "audio")
    }

    func rustTrackEnded(id: UInt64) {
        guard id == rustDeckID else { return }
        handleTrackEnded()
    }

    func rustTrackFailed(id: UInt64) {
        guard id == rustDeckID else { return }
        if let song = currentSong, EngineExclusiveService.shared.isExclusive(song) {
            refuseSystemEngine(for: song, reason: "decode_failed")
            return
        }
        // A cached stream that doesn't decode must not be served again.
        if let u = currentSong?.url, !u.isFileURL { streamCacheRemove(sourceKey: StreamCache.key(for: u)) }
        appWarn("Rust engine failed to decode \(currentSong?.displayName ?? "?") — using AVAudioEngine", category: "audio")
        reportEngineFallback(reason: "decode_failed", url: currentSong?.url,
                             error: Self.rust.incidents().last(where: { $0.kind == .deckFailed })?.message)
        tearDownRustEngine()
        rustBypassOnce = true
        playCurrent(from: position)
        rustBypassOnce = false
    }

    /// An engine-exclusive track couldn't start on the Lumisound engine: it
    /// is never handed to the system engine. Tell the listener, report it,
    /// and move on.
    func refuseSystemEngine(for song: Song, reason: String) {
        appWarn("Engine-exclusive \(song.displayName): \(reason) — not falling back to the system engine", category: "audio")
        reportEngineFallback(reason: "exclusive_refused_\(reason)", url: song.url)
        ToastCenter.shared.show("\"\(song.displayName)\" plays only on the Lumisound engine and couldn't start", category: .warning)
        tearDownRustEngine()
        isPlaying = false
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 600_000_000)
            self?.skipToNext()
        }
    }
}
