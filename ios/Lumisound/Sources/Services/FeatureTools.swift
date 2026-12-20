import AVFoundation
import Combine
import SwiftUI
import UIKit

// The 2026-12 feature set's thin Swift side. Decisions, parsing, scoring and
// storage live in the Rust core (extras.rs, hooks.rs, versions.rs,
// dlcenter.rs, convqueue.rs, …); this file only presents screens, reads
// device state the core can't see, and plays audio.

// MARK: - Song tools sheet

/// Which per-song tool sheet is open (from the song context menu in every
/// edition). Mounted once per root with `.songToolsSheet()`.
enum SongTool: String, Identifiable {
    case rate, cues, versions, insights, chapters, export
    var id: String { rawValue }
}

struct SongToolRequest: Identifiable {
    let id = UUID()
    let tool: SongTool
    let song: Song
}

@MainActor
final class SongToolsCenter: ObservableObject {
    static let shared = SongToolsCenter()
    @Published var request: SongToolRequest?
    /// Toolbox screen (from Strata's settings and the classic menu).
    @Published var showToolbox = false
    /// One Toolbox screen to open directly instead of the hub (screenshot
    /// workflow); nil = the hub.
    @Published var toolboxPage: String?
    private init() {}

    func open(_ tool: SongTool, song: Song) {
        request = SongToolRequest(tool: tool, song: song)
    }
}

extension Song {
    /// Path the core reads for this song's audio (locked/LMS3 files are read
    /// in place by the core).
    var corePath: String? { url?.isFileURL == true ? url?.path : nil }
    /// "youtube:<id>" or the stream URL: what the core keys stream facts by.
    var coreSourceKey: String? {
        if let s = sourceTrackID, !s.isEmpty { return s }
        if let u = url, !u.isFileURL { return u.absoluteString }
        return nil
    }
}

// MARK: - Device conditions the core decides with

enum DeviceConditions {
    static var charging: Bool {
        UIDevice.current.isBatteryMonitoringEnabled = true
        let s = UIDevice.current.batteryState
        return s == .charging || s == .full
    }

    static var batteryPercent: Double {
        UIDevice.current.isBatteryMonitoringEnabled = true
        let l = UIDevice.current.batteryLevel
        return l < 0 ? -1 : Double(l) * 100
    }

    static var hot: Bool {
        let t = ProcessInfo.processInfo.thermalState
        return t == .serious || t == .critical
    }

    /// Free space for the app's data in bytes (-1 when unknown). Never
    /// blocks: the "important usage" figure asks the system's purgeable-space
    /// service and took up to 2.5 s on the main thread (v2.0.0.90 telemetry),
    /// so it's measured on a background queue at most once a minute. Until
    /// the first measurement lands, the core's statvfs reading (a single
    /// syscall, errs low) stands in.
    static var freeBytes: Double {
        FreeSpace.shared.value()
    }

    static var conversion: ConvConditions {
        ConvConditions(hot: hot, lowPowerMode: ProcessInfo.processInfo.isLowPowerModeEnabled, charging: charging, batteryLevel: batteryPercent,
                       freeBytes: freeBytes)
    }

    static var download: DlConditions {
        let net = NetworkPathMonitor.shared.description
        let hour = UInt32(Calendar.current.component(.hour, from: Date()))
        return DlConditions(onWifi: net.kind == "wifi" || net.kind == "wired", charging: charging, hour: hour,
                            wifiOnly: UserDefaults.standard.bool(forKey: "wifiOnlyDownloads.enabled"), constrained: net.constrained)
    }
}

// MARK: - Hook Preview

/// Plays 15 seconds of a song's chorus without touching the queue: the main
/// player pauses and picks up again afterwards. The chorus is found by the
/// core (`hook_find` for files, YouTube's most-replayed part for streams).
@MainActor
final class HookPreviewPlayer: ObservableObject {
    static let shared = HookPreviewPlayer()
    @Published private(set) var playingSongID: String?
    private var player: AVPlayer?
    private var stopTask: Task<Void, Never>?
    private var resumeMain = false

    private init() {}

    func toggle(_ song: Song) {
        if playingSongID == song.id { stop(); return }
        stop()
        playingSongID = song.id
        Task { await start(song) }
    }

    private func start(_ song: Song) async {
        let hook: HookInfo
        var url = song.url
        if let path = song.corePath {
            hook = await Task.detached(priority: .userInitiated) { hookFind(path: path, cacheDir: CoreAudio.unlockDir, pcm: nil) }.value
            if let u = song.url { url = await Task.detached { LumisoundExclusiveExtensionService.playableURL(for: u) }.value }
        } else if let key = song.coreSourceKey {
            hook = await hookForStream(sourceKey: key, duration: song.duration)
        } else {
            playingSongID = nil
            return
        }
        guard playingSongID == song.id, let url else { return }
        if let main = AudioPlayerManager.shared, main.isPlaying {
            resumeMain = true
            main.pause()
        }
        var options: [String: Any] = [:]
        if let headers = song.httpHeaders { options["AVURLAssetHTTPHeaderFieldsKey"] = headers }
        let item = AVPlayerItem(asset: AVURLAsset(url: url, options: options))
        let p = AVPlayer(playerItem: item)
        player = p
        _ = await p.seek(to: CMTime(seconds: hook.start, preferredTimescale: 600))
        p.play()
        let length = max(3, hook.end - hook.start)
        stopTask = Task { [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(length * 1_000_000_000))
            guard !Task.isCancelled else { return }
            self?.stop()
        }
    }

    /// Play the song itself (in the queue as usual), starting at its chorus.
    func playFromChorus(_ song: Song) {
        stop()
        Task {
            let start: Double
            if let path = song.corePath {
                start = await Task.detached(priority: .userInitiated) { hookFind(path: path, cacheDir: CoreAudio.unlockDir, pcm: nil) }.value.start
            } else if let key = song.coreSourceKey {
                start = await hookForStream(sourceKey: key, duration: song.duration).start
            } else {
                start = 0
            }
            guard let player = AudioPlayerManager.shared else { return }
            player.play(song: song, in: [song], uiSource: "chorus")
            guard start > 1 else { return }
            try? await Task.sleep(nanoseconds: 500_000_000)
            if player.currentSong?.id == song.id { player.seek(to: start) }
        }
    }

    func stop() {
        stopTask?.cancel()
        player?.pause()
        player = nil
        playingSongID = nil
        if resumeMain {
            resumeMain = false
            AudioPlayerManager.shared?.resume()
        }
    }
}

// MARK: - Download Center runner

/// Runs the Download Center's queue: asks the core what may start now (its
/// schedule, Wi-Fi/charging rules, parallel limit) and downloads through the
/// app's normal download path, reporting progress and results back.
@MainActor
final class DownloadCenterRunner: ObservableObject {
    static let shared = DownloadCenterRunner()
    @Published private(set) var jobs: [DlJob] = []
    @Published private(set) var summary = DlSummary(running: 0, queued: 0, waiting: 0, failed: 0, doneToday: 0)
    private var pumping = false
    private var timer: Timer?

    private init() {}

    func start() {
        _ = dlRecoverAfterLaunch()
        refresh()
        timer?.invalidate()
        timer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { _ in
            Task { @MainActor in DownloadCenterRunner.shared.pump() }
        }
        pump()
    }

    func refresh() {
        jobs = dlList()
        summary = dlSummary()
    }

    /// Queue songs (search results, album / playlist / artist pages, radar).
    @discardableResult
    func enqueue(_ requests: [DlRequest]) -> Int {
        let ids = dlEnqueue(requests: requests)
        refresh()
        pump()
        return ids.count
    }

    func enqueue(songs: [YtmSong], kind: DlKind, group: String?) -> Int {
        enqueue(songs.map {
            DlRequest(kind: kind, title: $0.title, artist: $0.artist, thumbnailUrl: $0.thumbnailUrl, source: "youtube",
                      sourceId: $0.id, duration: $0.duration, playlistId: nil, group: group)
        })
    }

    func pump() {
        guard !pumping else { return }
        pumping = true
        defer { pumping = false }
        while let job = dlNext(conditions: DeviceConditions.download) {
            Task { await self.run(job) }
        }
        refresh()
    }

    private func run(_ job: DlJob) async {
        guard let streaming = StreamingService.shared else {
            _ = dlFail(id: job.id, message: "Downloads aren't set up")
            refresh()
            return
        }
        let isWeb = job.source != "youtube"
        let track = StreamTrack(id: job.sourceId, title: job.title, artist: job.artist,
                                durationSeconds: Int(job.duration), thumbnailURL: job.thumbnailUrl ?? "", source: job.source,
                                youtubeURL: isWeb ? job.sourceId : "https://www.youtube.com/watch?v=\(job.sourceId)")
        dlProgress(id: job.id, fraction: 0.05)
        refresh()
        do {
            let url = try await streaming.downloadToLibrary(track: track, existingSongs: LibraryManager.shared?.allSongs ?? [])
            // Check, measure and log it in the core (off the main thread).
            let (jobId, path, cache) = (job.id, url.path, FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask)[0].path)
            let check = await Task.detached(priority: .utility) { downloadCompleted(jobId: jobId, path: path, cacheDir: cache) }.value
            guard check.ok else {
                try? FileManager.default.removeItem(at: url)
                _ = dlFail(id: job.id, message: check.reason ?? "The download was damaged")
                refresh()
                pump()
                return
            }
            dlFinish(id: job.id, file: url.lastPathComponent)
            if let pid = job.playlistId.flatMap(UUID.init(uuidString:)), let rel = ScanCacheService.documentsRelativePath(for: url) {
                LibraryManager.shared?.appendToPlaylist(ids: ["local:\(rel)"], playlistID: pid, reason: "Downloaded")
            }
            LibraryManager.shared?.scanLocalDocuments()
        } catch {
            _ = dlFail(id: job.id, message: error.localizedDescription)
        }
        refresh()
        pump()
    }

    /// Links handed over by the Share extension since the app last ran.
    func drainShareInbox() {
        guard let dir = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.id)?.path else { return }
        let links = shareInboxDrain(groupDir: dir)
        guard !links.isEmpty else { return }
        var requests: [DlRequest] = []
        for link in links {
            if link.kind == .playlist {
                Task {
                    let tracks = await StreamingService.shared?.fetchPlaylistTracks(url: link.url, existingSongs: LibraryManager.shared?.allSongs ?? []) ?? []
                    _ = self.enqueue(tracks.map {
                        DlRequest(kind: .share, title: $0.title, artist: $0.artist, thumbnailUrl: $0.thumbnailURL, source: $0.source,
                                  sourceId: $0.source == "youtube" ? $0.id : $0.youtubeURL, duration: $0.duration, playlistId: nil, group: link.title)
                    })
                }
            } else {
                requests.append(DlRequest(kind: .share, title: link.title ?? link.url, artist: "", thumbnailUrl: nil, source: link.source,
                                          sourceId: link.sourceId, duration: 0, playlistId: nil, group: nil))
            }
        }
        let n = enqueue(requests)
        if n > 0 { ToastCenter.shared.show("Added \(n) shared link\(n == 1 ? "" : "s") to Downloads", category: .download, icon: "square.and.arrow.down") }
    }
}

/// The cached free-space figure behind `DeviceConditions.freeBytes`.
final class FreeSpace: @unchecked Sendable {
    static let shared = FreeSpace()
    private let lock = NSLock()
    private var bytes: Double?
    private var at: TimeInterval = 0
    private var refreshing = false

    func value() -> Double {
        let now = Date().timeIntervalSince1970
        lock.lock()
        let cached = bytes, stale = now - at > 60, start = stale && !refreshing
        if start { refreshing = true }
        lock.unlock()
        if start {
            DispatchQueue.global(qos: .utility).async { self.refresh() }
        }
        return cached ?? diskFreeBytes(path: NSHomeDirectory())
    }

    private func refresh() {
        let home = URL(fileURLWithPath: NSHomeDirectory())
        let v = (try? home.resourceValues(forKeys: [.volumeAvailableCapacityForImportantUsageKey]))?.volumeAvailableCapacityForImportantUsage
        lock.lock()
        if let v { bytes = Double(v) }
        at = Date().timeIntervalSince1970
        refreshing = false
        lock.unlock()
    }
}

// MARK: - Conversion pass gate

enum ConversionGate {
    /// Whether the Lumisound Audio pass may run now; logs why not.
    static func mayRun() -> Bool {
        let gate = convGate(conditions: DeviceConditions.conversion)
        if !gate.run { appLog("Lumisound Audio conversion waiting: \(gate.reason)", category: "background") }
        return gate.run
    }

    /// Room to convert this file now (the new file is written first).
    static func hasRoom(for url: URL) -> Bool {
        let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map { UInt64($0) } ?? 0
        return convSpaceOk(freeBytes: DeviceConditions.freeBytes, fileBytes: size)
    }

    /// Where originals are kept after converting (Application Support, so
    /// the system doesn't purge them like caches, and they aren't in the
    /// Documents folder the library scans).
    static var backupDir: String {
        let base = (try? FileManager.default.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true))
            ?? FileManager.default.temporaryDirectory
        let dir = base.appendingPathComponent("ConversionBackups", isDirectory: true)
        // Never backed up to iCloud: they are copies of files that are.
        var u = dir
        try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
        var rv = URLResourceValues()
        rv.isExcludedFromBackup = true
        try? u.setResourceValues(rv)
        return dir.path
    }

    static var docsDir: String {
        FileManager.default.urls(for: .documentDirectory, in: .userDomainMask)[0].path
    }
}

// MARK: - Small shared views

/// Five tappable stars (0 clears).
struct StarRatingControl: View {
    @Binding var stars: UInt8
    var size: CGFloat = 26

    var body: some View {
        HStack(spacing: 6) {
            ForEach(1...5, id: \.self) { i in
                Image(systemName: i <= Int(stars) ? "star.fill" : "star")
                    .font(.system(size: size))
                    .foregroundStyle(i <= Int(stars) ? Color.yellow : Color.secondary)
                    .onTapGesture { stars = (Int(stars) == i) ? 0 : UInt8(i) }
                    .accessibilityLabel("\(i) star\(i == 1 ? "" : "s")")
            }
        }
    }
}

/// mm:ss for a seconds value.
func clockText(_ secs: Double) -> String {
    guard secs.isFinite, secs > 0 else { return "0:00" }
    let s = Int(secs)
    return s >= 3600 ? String(format: "%d:%02d:%02d", s / 3600, s / 60 % 60, s % 60) : String(format: "%d:%02d", s / 60, s % 60)
}

// MARK: - Track-change hooks

/// One observer for what the new features do when a song starts: load its
/// mix chapters, open a stream at its own start point, tell a running
/// party what's playing, and stop a hook preview.
@MainActor
final class SongStartHooks {
    static let shared = SongStartHooks()
    private var cancellable: AnyCancellable?
    private weak var player: AudioPlayerManager?
    private init() {}

    func attach(player: AudioPlayerManager) {
        self.player = player
        cancellable = player.$currentSong
            .compactMap { $0 }
            .removeDuplicates { $0.id == $1.id }
            .sink { [weak self] song in self?.started(song) }
    }

    private func started(_ song: Song) {
        if HookPreviewPlayer.shared.playingSongID != nil { HookPreviewPlayer.shared.stop() }
        let key = song.coreSourceKey
        if chaptersTrackStarted(songId: song.id, sourceKey: key) == 0, let key, song.duration >= 600 || song.duration == 0 {
            Task { _ = await chaptersLoad(songId: song.id, sourceKey: key, duration: song.duration) }
        }
        if let url = song.url, !url.isFileURL {
            let start = cueStartFor(songId: song.id, duration: song.duration)
            if start > 0 {
                Task { [weak self] in
                    try? await Task.sleep(nanoseconds: 400_000_000)
                    guard let p = self?.player, p.currentSong?.id == song.id, p.position + 0.5 < start else { return }
                    p.seek(to: start)
                }
            }
        }
        if PartyHost.shared.info != nil, !vaultPrivate(songId: song.id) {
            partyNowPlaying(title: song.title, artist: song.artistName)
        }
    }
}

// MARK: - Party host state

@MainActor
final class PartyHost: ObservableObject {
    static let shared = PartyHost()
    @Published var info: PartyInfo?
    @Published var requests: [PartyRequest] = []
    private init() {}

    private var poll: Task<Void, Never>?

    func refresh() async {
        info = await partyCurrent()
        requests = info == nil ? [] : await partyRequests()
        // Auto-accepted (or accepted elsewhere) requests join the queue.
        for r in requests where r.status == "accepted" { await queue(r) }
        if info != nil { startPolling() } else { poll?.cancel(); poll = nil }
    }

    private func startPolling() {
        guard poll == nil else { return }
        poll = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(nanoseconds: 15_000_000_000)
                guard let self, UIApplication.shared.applicationState == .active else { continue }
                await self.refresh()
            }
        }
    }

    /// Play a request next in the queue and mark it played.
    func queue(_ r: PartyRequest) async {
        guard let streaming = StreamingService.shared, let player = AudioPlayerManager.shared else { return }
        let t = StreamPlay.track(YtmSong(id: r.videoId, title: r.title, artist: r.artist, album: nil, duration: r.duration, thumbnailUrl: r.thumbnailUrl))
        guard let url = try? await streaming.streamURL(for: t) else { return }
        let song = streaming.toSong(track: t, streamURL: url)
        if player.currentSong == nil {
            player.play(song: song, in: [song], uiSource: "party")
        } else {
            player.appendToQueue(song: song)
        }
        _ = await partyAnswer(requestId: r.id, status: "played")
        requests.removeAll { $0.id == r.id }
        ToastCenter.shared.show("\(r.guest) requested \"\(r.title)\"", category: .info, icon: "party.popper")
    }

    func decline(_ r: PartyRequest) async {
        _ = await partyAnswer(requestId: r.id, status: "declined")
        requests.removeAll { $0.id == r.id }
    }

    func stop() async {
        _ = await partyStop()
        poll?.cancel(); poll = nil
        info = nil
        requests = []
    }
}

// MARK: - Playing YouTube Music results

enum StreamPlay {
    static func track(_ s: YtmSong) -> StreamTrack {
        StreamTrack(id: s.id, title: s.title, artist: s.artist, durationSeconds: Int(s.duration), thumbnailURL: s.thumbnailUrl ?? "",
                    source: "youtube", youtubeURL: "https://www.youtube.com/watch?v=\(s.id)")
    }

    /// Play `songs` from `index`; the first starts at once, the rest queue
    /// as their stream addresses come in.
    @MainActor
    static func play(_ songs: [YtmSong], from index: Int = 0) async {
        guard let streaming = StreamingService.shared, let player = AudioPlayerManager.shared, songs.indices.contains(index) else { return }
        let ordered = Array(songs[index...]) + Array(songs[..<index])
        do {
            let first = track(ordered[0])
            let song = streaming.toSong(track: first, streamURL: try await streaming.streamURL(for: first))
            player.play(song: song, in: [song], uiSource: "explore")
        } catch {
            ToastCenter.shared.show("Couldn't play \"\(ordered[0].title)\"", category: .error)
            return
        }
        for s in ordered.dropFirst().prefix(49) {
            let t = track(s)
            guard let url = try? await streaming.streamURL(for: t) else { continue }
            player.appendToQueue(song: streaming.toSong(track: t, streamURL: url))
        }
    }

    @MainActor
    static func download(_ songs: [YtmSong], group: String?, kind: DlKind = .album) {
        let n = DownloadCenterRunner.shared.enqueue(songs: songs, kind: kind, group: group)
        ToastCenter.shared.show(n == 0 ? "Already downloading or in your library" : "Downloading \(n) song\(n == 1 ? "" : "s")",
                                category: .download, icon: "arrow.down.circle")
    }
}
