import AVFoundation
import Foundation
import UIKit

/// Sound Lab (2026-11-30): the thin app side of the core's playback
/// upgrades. Every decision lives in Rust (`soundplus.rs`, `listening.rs`,
/// `engine/pro.rs`, `engine/immersive.rs`); this only reads the settings,
/// watches iOS state (output route, system volume, battery, heat) and hands
/// both to the engine.
@MainActor
final class SoundLabService: ObservableObject {
    static let shared = SoundLabService()

    /// The core-owned settings; saving applies them at once.
    @Published var settings: SoundLabSettings = soundLabSettings() {
        didSet {
            guard settings != oldValue else { return }
            soundLabSave(settings: settings)
            apply()
            restartShuffleTimer()
            restartWatchTimer()
        }
    }

    /// The settings as they run: options whose basic setting is off (e.g.
    /// Watch taps without Music Haptics) count as off (core `sound_rules`).
    var live: SoundLabSettings {
        guard let basic = AudioPlayerManager.shared?.audioSettings.basicSound else { return settings }
        return advancedEffective(basic: basic, lab: settings)
    }

    /// Headphone model in use (picked or matched from the output name), for the UI.
    @Published private(set) var activeHeadphone: String?

    /// The output playing now as the core knows it (devices.rs): which
    /// device, its delay, the correction and boost remembered for it.
    @Published private(set) var outputProfile: OutputProfile?

    private var volumeObservation: NSKeyValueObservation?
    private var shuffleTimer: Timer?
    private var watchTimer: Timer?
    private var watchScore: (songID: String, score: HapticScore)?
    private var lastRouteChange = Date.distantPast
    private var correctionKey = ""
    private var lastShuffle = Date()
    /// Auto EQ pick for the current song: (song id, gains), for taste learning.
    private var autoPick: (songID: String, gains: [Float])?

    private init() {
        volumeObservation = AVAudioSession.sharedInstance().observe(\.outputVolume, options: [.new]) { _, _ in
            Task { @MainActor in SoundLabService.shared.applyContour() }
        }
        restartShuffleTimer()
        restartWatchTimer()
        refreshOutputDevice()
    }

    // MARK: Output device

    /// What iOS says about the current output; the core decides the rest.
    static func currentOutputInfo() -> AudioOutputInfo? {
        let session = AVAudioSession.sharedInstance()
        guard let out = session.currentRoute.outputs.first else { return nil }
        return AudioOutputInfo(portType: out.portType.rawValue, portName: out.portName, uid: out.uid,
                               channels: UInt32(out.channels?.count ?? 0), sampleRate: session.sampleRate,
                               outputLatency: session.outputLatency, ioBuffer: session.ioBufferDuration,
                               spatialAudio: out.isSpatialAudioEnabled, dataSource: out.selectedDataSource?.dataSourceName)
    }

    /// Reads the current output into the core's device memory.
    func refreshOutputDevice() {
        guard let info = Self.currentOutputInfo() else { return }
        outputProfile = outputDeviceConnected(info: info, headphoneAuto: settings.headphoneAuto, nowEpoch: Date().timeIntervalSince1970)
    }

    /// After the listener changed a device's options on the devices screen.
    func outputDeviceEdited(_ profile: OutputProfile) {
        if profile.device.key == outputProfile?.device.key {
            outputProfile = profile
            apply()
            AudioPlayerManager.shared?.applyRustSpatial()
        }
    }

    // MARK: Engine

    /// Everything the engine needs from Sound Lab (call after the engine's
    /// own settings and on route changes).
    func apply() {
        guard AudioPlayerManager.shared?.isUsingRustEngine == true else { return }
        let s = settings
        let route = AudioPlayerManager.boostRoute()
        AudioPlayerManager.rust.setMaster(pure: s.pure, truePeak: s.truePeak, route: route)
        applyContour()
        let model = headphoneModel(for: route)
        activeHeadphone = model
        // Re-design the correction only when what it depends on changed (a
        // settings apply happens on every slider move; re-sending identical
        // filters would cross-fade into cold filter state for nothing).
        let key = "\(model ?? "")|\(s.hearingTune)|\(hearingProfile()?.takenAt ?? 0)|\(AudioPlayerManager.rust.outputRate())"
        if key != correctionKey {
            correctionKey = key
            let f = listeningFilters(headphone: model, hearingTune: s.hearingTune)
            AudioPlayerManager.rust.setCorrection(left: f.left, right: f.right, preampDb: f.preampDb)
        }
        AudioPlayerManager.rust.setHead(radiusCm: s.headRadiusCm, pinnaHz: s.pinnaHz)
        applyImmersive()
        SoundPlus.apply()
        // A basic setting a running option needs may have just changed.
        if live.watchTaps != (watchTimer != nil) { restartWatchTimer() }
        reportSnapshot()
    }

    // MARK: Smart telemetry

    /// The sound setup, sent only when the combination changes (or once a
    /// day): which basic and advanced options are on, which are waiting on
    /// a basic setting, which basic ones are held off. No track or device data.
    private func reportSnapshot() {
        guard let basic = AudioPlayerManager.shared?.audioSettings.basicSound else { return }
        let snap = soundSettingsSnapshot(basic: basic, lab: settings)
        let d = UserDefaults.standard
        let now = Date().timeIntervalSince1970
        guard soundSnapshotDue(key: snap.key, lastKey: d.string(forKey: "sound_snapshot_key"), lastSentEpoch: d.double(forKey: "sound_snapshot_at"), nowEpoch: now) else { return }
        d.set(snap.key, forKey: "sound_snapshot_key")
        d.set(now, forKey: "sound_snapshot_at")
        // Debounced: a slider drag or several toggles in a row send one.
        snapshotTask?.cancel()
        snapshotTask = Task { @MainActor in
            try? await Task.sleep(for: .seconds(3))
            guard !Task.isCancelled else { return }
            let detail = (try? JSONSerialization.jsonObject(with: Data(snap.detail.utf8))) as? [String: Any] ?? [:]
            RemoteLogger.log(category: "audio", event: "sound_settings", message: snap.key, detail: detail)
        }
    }

    /// Someone turned on an advanced option whose basic setting is off.
    func noteBlocked(_ rule: AdvancedRule) {
        RemoteLogger.log(category: "audio", event: "advanced_sound_needs_basic", message: rule.key, detail: ["option": rule.key, "needs": rule.needs])
    }

    private var snapshotTask: Task<Void, Never>?

    func applyContour() {
        guard AudioPlayerManager.shared?.isUsingRustEngine == true else { return }
        AudioPlayerManager.rust.setContour(enabled: settings.contour, systemVolume: AVAudioSession.sharedInstance().outputVolume)
    }

    /// 8D Pro's lap follows the current song's tempo.
    func applyImmersive() {
        guard let player = AudioPlayerManager.shared, player.isUsingRustEngine else { return }
        let s = settings
        var lap: Float = 0
        if s.orbitBars > 0 {
            let bpm = player.currentSong.flatMap { $0.bpm ?? player.bpmCache[$0.id] } ?? 0
            lap = Float(orbitLapSecs(bpm: bpm, bars: s.orbitBars))
        }
        let focus: OrbitFocus = s.orbitFocus == .vocals ? .vocals : .full
        AudioPlayerManager.rust.setImmersive(surround: s.surround, lapSecs: lap, focus: focus, height: s.orbitHeight)
    }

    private func headphoneModel(for route: BoostRoute) -> String? {
        if let chosen = settings.headphoneModel, !chosen.isEmpty { return chosen }
        // Per device (core devices.rs): its own chosen model, else the match.
        if outputProfile != nil { return outputCorrectionModel(headphoneAuto: settings.headphoneAuto) }
        guard settings.headphoneAuto, route == .headphones || route == .wireless,
              let name = AVAudioSession.sharedInstance().currentRoute.outputs.first?.portName else { return nil }
        return headphoneMatch(portName: name)
    }

    /// Lumi Pure: ask iOS for the file's own sample rate on wired/USB
    /// outputs, so the engine plays it without resampling. Called before a
    /// track is loaded; the engine follows the device's rate itself.
    func preparePureRate(for url: URL) {
        guard settings.pure, url.isFileURL else { return }
        let rate = pureSessionRate(trackRate: trackSampleRate(path: url.path), route: AudioPlayerManager.boostRoute(), pure: true)
        let session = AVAudioSession.sharedInstance()
        guard abs(session.sampleRate - Double(rate)) > 1 else { return }
        do {
            try session.setPreferredSampleRate(Double(rate))
        } catch {
            appWarn("Lumi Pure: \(rate) Hz not accepted: \(error.localizedDescription)", category: "audio")
        }
    }

    /// The route changed: remembered boost for that output, filters, ceiling.
    func routeChanged() {
        lastRouteChange = Date()
        refreshOutputDevice()
        // A new Bluetooth link reports its real delay only once the codec has
        // settled: read the device again shortly after.
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .seconds(2.5))
            self?.refreshOutputDevice()
        }
        if settings.boostRouteMemory, let player = AudioPlayerManager.shared {
            let route = AudioPlayerManager.boostRoute()
            // This device's own level first, then the kind of output's.
            if let db = outputProfile?.boostDb ?? boostRouteAmount(route: route) {
                let v = db > 0 ? powf(10, db / 20) : min(player.audioSettings.volume, 1)
                if abs(v - player.audioSettings.volume) > 0.01 {
                    var a = player.audioSettings
                    a.volume = v
                    player.audioSettings = a
                }
            }
        }
        apply()
    }

    // MARK: LumiBoost

    /// The boost for this track: the setting, evened out by the track's
    /// measured loudness (ReplayGain 2 reference = -18 LUFS).
    func trackBoost(settingDB: Float, replayGainLinear: Float?) -> Float {
        guard live.boostTrackAware, settingDB > 0 else { return settingDB }
        let lufs = replayGainLinear.flatMap { $0 > 0 && $0 != 1 ? -18 - 20 * log10($0) : nil }
        return boostTrackAmount(settingDb: settingDB, trackLufs: lufs)
    }

    func rememberBoost(_ db: Float) {
        // Not while a route change is settling (that would store the old
        // output's level under the new one).
        guard settings.boostRouteMemory, Date().timeIntervalSince(lastRouteChange) > 2 else { return }
        boostRememberRouteAmount(route: AudioPlayerManager.boostRoute(), settingDb: db)
        if let key = outputProfile?.device.key { outputDeviceRememberBoost(key: key, settingDb: db) }
    }

    // MARK: Auto EQ taste

    /// Auto EQ chose `gains` for `songID`: learn from the previous song's
    /// final EQ if the listener changed it, then add the learned taste.
    func autoEQPicked(songID: String, gains: [Float], previousFinal: [Float]?) -> [Float] {
        let learn = live.eqLearn
        if learn, let prev = autoPick, prev.songID != songID, let final = previousFinal,
           final.count == 10, zip(prev.gains, final).contains(where: { abs($0 - $1) > 0.4 }) {
            eqTasteLearn(autoGains: prev.gains, finalGains: final)
        }
        // Remember what Auto EQ itself applied (learned offset included), so
        // only the listener's own changes are learned from next time.
        let applied = learn ? eqTasteApply(autoGains: gains) : gains
        autoPick = (songID, applied)
        return applied
    }

    /// The analyzer adjusted this song's automatic EQ: still automatic, not a nudge.
    func autoEQAdjusted(songID: String, gains: [Float]) {
        guard autoPick?.songID == songID else { return }
        autoPick = (songID, gains)
    }

    /// The gains Auto EQ applied to `songID`, if it's the current pick.
    func autoEQGains(songID: String) -> [Float]? {
        autoPick?.songID == songID ? autoPick?.gains : nil
    }

    // MARK: Haptics

    func hapticScale(energy: Float?) -> Float {
        guard live.hapticsAdaptive else { return 1 }
        let device = UIDevice.current
        device.isBatteryMonitoringEnabled = true
        let thermal: UInt8 = {
            switch ProcessInfo.processInfo.thermalState {
            case .nominal: return 0
            case .fair: return 1
            case .serious: return 2
            case .critical: return 3
            @unknown default: return 1
            }
        }()
        return hapticIntensityScale(energy: energy, battery: device.batteryLevel < 0 ? 1 : device.batteryLevel,
                                    lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled, thermalState: thermal)
    }

    // MARK: Apple Watch beat taps

    private func restartWatchTimer() {
        watchTimer?.invalidate()
        watchTimer = nil
        guard live.watchTaps else { return }
        // Every 5 s, the next 6 s of beats (a little overlap; the watch
        // replaces the previous batch).
        watchTimer = Timer.scheduledTimer(withTimeInterval: 5, repeats: true) { _ in
            Task { @MainActor in SoundLabService.shared.watchTick() }
        }
    }

    private func watchTick() {
        guard let player = AudioPlayerManager.shared, player.isPlaying, let song = player.currentSong,
              let url = song.url, url.isFileURL else { return }
        if watchScore?.songID != song.id {
            guard let score = hapticScoreCached(path: url.standardizedFileURL.path) else { return }
            watchScore = (song.id, score)
        }
        guard let score = watchScore?.score else { return }
        let pos = player.preciseRenderedPosition()
        let speed = max(Double(player.audioSettings.speed), 0.25)
        let taps = watchTaps(score: score, from: pos, to: pos + 6 * speed, maxPerSec: 2)
        PhoneWatchSync.shared.sendTaps(at: taps.map { ($0.time - pos) / speed }, strong: taps.map(\.strong))
    }

    // MARK: Timed auto-shuffle

    private func restartShuffleTimer() {
        shuffleTimer?.invalidate()
        shuffleTimer = nil
        guard settings.autoShuffleMinutes > 0 else { return }
        lastShuffle = Date()
        // Checked every 30 s; reshuffles when the interval has passed.
        shuffleTimer = Timer.scheduledTimer(withTimeInterval: 30, repeats: true) { _ in
            Task { @MainActor in SoundLabService.shared.shuffleTick() }
        }
    }

    private func shuffleTick() {
        guard let player = AudioPlayerManager.shared, player.isPlaying,
              Date().timeIntervalSince(lastShuffle) >= Double(settings.autoShuffleMinutes) * 60 else { return }
        lastShuffle = Date()
        let start = player.currentIndex + 1
        guard player.queue.count - start > 3 else { return }
        let upcoming = Array(player.queue[start...])
        let items = upcoming.map { song -> UpcomingItem in
            let bpm = song.bpm ?? player.bpmCache[song.id]
            return UpcomingItem(id: song.id, artist: song.artist, energy: bpm.map { Float(min(max(($0 - 70) / 100, 0), 1)) },
                                playCount: UInt32(PlayHistoryStore.shared.playCount(for: song.id)))
        }
        // The next song stays put: it may already be preloaded for gapless.
        let order = timedReshuffle(items: items, keep: 1, mode: settings.autoShuffleMode, seed: UInt64.random(in: 1...UInt64.max))
        guard order.count == upcoming.count else { return }
        player.queue = Array(player.queue[..<start]) + order.map { upcoming[Int($0)] }
        appLog("Auto-shuffle: reshuffled \(upcoming.count) upcoming songs (\(settings.autoShuffleMode))", category: "audio")
    }

    // MARK: Smart offline

    /// Note a play for Smart offline's time-of-day patterns.
    func notePlay(songID: String, completed: Bool) {
        offlineNotePlay(songId: songID, completed: completed)
    }

    /// Warm the stream cache with songs likely to play in the next hours
    /// (Wi-Fi, not Low Power Mode, charging or ≥ 50% battery).
    func runSmartOffline(onWiFi: Bool) {
        guard settings.smartOffline, let library = LibraryManager.shared else { return }
        let device = UIDevice.current
        device.isBatteryMonitoringEnabled = true
        guard offlineShouldRun(onWifi: onWiFi, lowPower: ProcessInfo.processInfo.isLowPowerModeEnabled,
                               charging: device.batteryState == .charging || device.batteryState == .full,
                               battery: device.batteryLevel < 0 ? 1 : device.batteryLevel) else { return }
        let songs = library.allSongs
        let have = songs.filter { song in
            guard let url = song.url else { return false }
            return url.isFileURL || streamCacheLookup(sourceKey: StreamCache.key(for: url)) != nil
        }.map(\.id)
        let picks = offlinePredictNow(downloaded: have, utcOffsetHours: Double(TimeZone.current.secondsFromGMT()) / 3600,
                                      limit: settings.smartOfflineLimit)
        let byID = library.songsByID
        let items: [StreamPrefetch] = picks.compactMap { pick in
            guard let song = byID[pick.songId], let url = song.url, !url.isFileURL else { return nil }
            return StreamPrefetch(sourceKey: StreamCache.key(for: url), url: url.absoluteString, headers: StreamCache.headers(for: song))
        }
        guard !items.isEmpty else { return }
        streamCachePrefetch(items: items)
        appLog("Smart offline: warming \(items.count) likely-next songs", category: "background")
    }
}


extension AudioSettings {
    /// The basic settings the advanced ones depend on or override.
    var basicSound: BasicSound {
        BasicSound(equalizer: equalizerEnabled, autoEq: autoEQEnabled, bassBoost: bassBoostEnabled, reverb: reverbEnabled,
                   nightMode: nightModeEnabled ?? false, replayGain: replayGainEnabled, eightD: eightDAudioEnabled ?? false,
                   spatial: spatialAudioEnabled ?? false, mono: monoAudioEnabled ?? false, musicHaptics: musicHapticsEnabled ?? false)
    }
}
