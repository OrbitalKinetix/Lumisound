import Foundation
import UIKit
import WidgetKit

/// Publishes the current track to the Home Screen / Lock Screen widgets and the
/// Live Activity as one `NowPlayingSnapshot`. Must be called on @MainActor.
///
/// Sync rules that keep both surfaces 1:1 with the player:
/// - One atomic record: title, artist, artwork file, timing and favourite are
///   written together, so a widget can't pair a new title with old artwork.
/// - Per-track artwork files: the snapshot names the file for *its* track, and
///   a track whose artwork hasn't loaded yet shows none rather than the
///   previous track's.
/// - The timeline is anchored (`position` at `anchor`, advancing at `rate`) and
///   the system animates it; `resync` compares that prediction against the
///   player every tick and re-anchors when they drift apart (stalls, seeks
///   from other paths, probed durations, speed changes).
/// - Widget reloads are throttled with a trailing reload, never dropped: the
///   last change inside a burst always reaches the widget.
@MainActor
final class WidgetDataService {
    static let shared = WidgetDataService()

    private let appGroupID = AppGroup.id
    private var defaults: UserDefaults? { UserDefaults(suiteName: appGroupID) }

    /// What the surfaces currently show.
    private(set) var current: NowPlayingSnapshot = .empty

    private var lastReloadTime: Date = .distantPast
    private var pendingReload: Task<Void, Never>?
    private static let reloadSpacing: TimeInterval = 1.0

    /// Last time `resync` re-anchored, so a stalled stream (position frozen
    /// while the prediction runs on) re-anchors every few seconds, not every tick.
    private var lastResync: Date = .distantPast
    /// When the track last changed. For a moment after that the player's
    /// position can still be the previous track's (files load asynchronously),
    /// so `resync` waits before trusting it.
    private var trackChangedAt: Date = .distantPast

    private var loggedMissingAppGroup = false
    private static var lastRevision: Int64 = 0

    /// Up Next for `upNextTrackID` (the queue after that track), carried into
    /// every snapshot published for it.
    private var upNextTrackID: String?
    private var upNextItems: [NowPlayingSnapshot.UpNextItem] = []
    private var queuePosition: (index: Int, count: Int)?
    private var upNextArtTask: Task<Void, Never>?
    private var queueChangeTask: Task<Void, Never>?

    private init() {
        current = NowPlayingSnapshot.load(from: defaults) ?? .empty
    }

    /// Whether the shared App Group container is reachable from this process.
    ///
    /// Unlike `UserDefaults(suiteName:)` (which always returns a usable, but
    /// possibly sandbox-local and unshared, object even without the
    /// entitlement), `containerURL(forSecurityApplicationGroupIdentifier:)`
    /// reliably returns `nil` when the App Group isn't actually provisioned
    /// for this build. `AppGroup.id` already handles the team-suffixed ID that
    /// sideloading tools register, so `false` here means the App Group is
    /// genuinely missing from signing and widgets stay on their placeholder.
    var isAppGroupAvailable: Bool {
        FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroupID) != nil
    }

    // MARK: - Updates from the player

    /// The current track changed. Publishes the new title/artist at once
    /// (artwork follows from `update(song:...artwork:)` when it has loaded).
    /// The player's own position/duration can still describe the previous
    /// track at this point, so the new track starts from 0 with the song's
    /// catalogued duration; `resync` corrects both within a tick.
    func trackChanged(song: Song?, isPlaying: Bool, isFavorite: Bool) {
        guard let song else {
            publish(.empty, widgets: true)
            return
        }
        trackChangedAt = Date()
        computeUpNext(for: song.id)
        var s = baseSnapshot(for: song, isFavorite: isFavorite)
        s.isPlaying = isPlaying
        s.position = 0
        s.duration = song.duration > 0 ? song.duration : 0
        s.anchor = Date()
        // Artwork already written for this track (replay, or skipping back).
        if let meta = Self.artworkMeta[song.id], let file = Self.artworkFileName(for: song.id),
           NowPlayingSnapshot.artworkExists(file, in: defaults) {
            s.artworkFile = file
            s.thumbFile = Self.thumbFileName(for: song.id)
            s.artworkAspect = meta.aspect
            s.tint = meta.tint
        }
        publish(s, widgets: true)
    }

    /// Full update once the track's artwork has loaded (or is known to be
    /// missing). Writes the per-track artwork files, then publishes.
    func update(song: Song?, isPlaying: Bool, artwork: UIImage?, position: TimeInterval = 0, duration: TimeInterval = 0, isFavorite: Bool = false) {
        guard let song else {
            publish(.empty, widgets: true)
            return
        }
        var s = baseSnapshot(for: song, isFavorite: isFavorite)
        s.isPlaying = isPlaying
        if current.trackID == song.id, Date().timeIntervalSince(trackChangedAt) <= 1.0 {
            // Artwork came back before the player's timing can be trusted.
            s.position = current.elapsed()
            s.duration = current.duration
        } else {
            s.position = position
            s.duration = duration > 0 ? duration : song.duration
        }
        s.anchor = Date()
        if let artwork, let meta = writeArtwork(artwork, trackID: song.id) {
            s.artworkFile = Self.artworkFileName(for: song.id)
            s.thumbFile = Self.thumbFileName(for: song.id)
            s.artworkAspect = meta.aspect
            s.tint = meta.tint
        }
        publish(s, widgets: true)
        appLog("WidgetDataService: pushed \"\(song.displayName)\" (playing=\(isPlaying), art=\(s.artworkFile != nil))", category: "widget")
    }

    /// The engine has started the current track at `position` with its real
    /// length: a Smart Crossfade blend enters past the incoming intro, and the
    /// probed length replaces the catalogued one. Called right after
    /// `trackChanged` (same run-loop turn), so the Live Activity gets the new
    /// title, start and length as one update instead of a second correction
    /// a second later (which iOS could drop in the background).
    func trackStarted(trackID: String?, position: TimeInterval, duration: TimeInterval) {
        guard current.hasTrack, let trackID, current.trackID == trackID, position.isFinite else { return }
        var s = current
        s.position = max(0, position)
        if duration.isFinite, duration > 0 { s.duration = duration }
        s.rate = Self.playerRate
        s.anchor = Date()
        publish(s, widgets: false)
    }

    /// Same track, corrected title/artist (e.g. a metadata fix).
    func retitle(song: Song) {
        guard current.trackID == song.id else { return }
        var s = current
        s.title = song.displayName
        s.artist = song.artistName
        publish(s, widgets: true)
    }

    /// Play/pause, seek, or a corrected position/duration on the same track.
    func updatePlayState(isPlaying: Bool, position: TimeInterval = 0, duration: TimeInterval = 0) {
        guard current.hasTrack else { return }
        var s = current
        s.isPlaying = isPlaying
        s.position = position
        if duration > 0 { s.duration = duration }
        s.rate = Self.playerRate
        s.anchor = Date()
        publish(s, widgets: true, urgent: true)
    }

    func updateFavoriteState(isFavorite: Bool) {
        // Also compared with the stored copy: a widget's favourite button
        // writes an optimistic guess there that this must overwrite.
        guard current.hasTrack, current.isFavorite != isFavorite || NowPlayingSnapshot.load(from: defaults)?.isFavorite != isFavorite else { return }
        var s = current
        s.isFavorite = isFavorite
        publish(s, widgets: true, urgent: true)
    }

    /// Called every player tick (0.5 s). Re-anchors the surfaces when the
    /// player has drifted from the published timeline, or when duration,
    /// speed, play state or engine details changed without an explicit call.
    func resync(isPlaying: Bool, position: TimeInterval, duration: TimeInterval, detail: String?) {
        guard current.hasTrack else { return }
        LiveActivityManager.verify()
        let now = Date()
        guard now.timeIntervalSince(trackChangedAt) > 1.0 else { return }
        let rate = Self.playerRate
        let drift = abs(current.elapsed(at: now) - position)
        let durationChanged = duration > 0 && abs(duration - current.duration) > 0.5
        // A blend planned after the track started moves when the next track
        // takes over; the Live Activity is told that time in advance.
        let advanceMoved: Bool = {
            let predicted = Self.predictedAdvance(current)
            switch (predicted, current.advanceAt) {
            case (nil, nil): return false
            case let (p?, c?): return abs(p.timeIntervalSince(c)) > 0.5
            default: return true
            }
        }()
        // A mix moving to its next chapter changes the line under the title.
        let chapter = Self.chapterTitle(trackID: current.trackID, position: position, duration: duration > 0 ? duration : current.duration)
        let chapterChanged = chapter != current.chapter
        let structural = isPlaying != current.isPlaying || durationChanged || abs(rate - current.rate) > 0.001 || (detail != nil && detail != current.detail) || advanceMoved || chapterChanged
        guard structural || drift > 1.0 else { return }
        // A frozen position (buffering) keeps "drifting": re-anchor at most
        // every 3 s for that, immediately for everything else.
        if !structural, now.timeIntervalSince(lastResync) < 3 { return }
        lastResync = now
        var s = current
        s.isPlaying = isPlaying
        s.position = position
        if duration > 0 { s.duration = duration }
        s.rate = rate
        if let detail { s.detail = detail }
        s.chapter = chapter
        s.anchor = now
        // The Live Activity always follows; widgets (reload budget) only for
        // changes a viewer would notice, not sub-3 s nudges.
        publish(s, widgets: structural || drift > 3)
    }

    /// Re-sends the current snapshot, e.g. when the app returns to the
    /// foreground and can start a Live Activity it couldn't from the background.
    func republish() {
        guard current.hasTrack else { return }
        publish(current, widgets: false)
    }

    // MARK: - Publishing

    /// `urgent`: a button the user just pressed (play/pause, favourite), so
    /// the widgets reload now instead of waiting out the reload spacing.
    private func publish(_ snapshot: NowPlayingSnapshot, widgets: Bool, urgent: Bool = false) {
        var snapshot = snapshot.sanitized
        if snapshot.hasTrack, snapshot.trackID == upNextTrackID {
            snapshot.upNext = upNextItems.isEmpty ? nil : upNextItems
            snapshot.queueIndex = queuePosition?.index
            snapshot.queueCount = queuePosition?.count
        } else {
            snapshot.upNext = nil
            snapshot.queueIndex = nil
            snapshot.queueCount = nil
        }
        snapshot.advanceAt = Self.predictedAdvance(snapshot)
        snapshot.advanceFrom = snapshot.advanceAt == nil ? nil : Self.predictedAdvanceFrom(snapshot)
        // Strictly increasing, so the Live Activity view can tell which of its
        // two copies (ActivityKit state, App Group) is the newer one.
        let now = Int64(Date().timeIntervalSince1970 * 1000)
        Self.lastRevision = max(now, Self.lastRevision + 1)
        snapshot.revision = Self.lastRevision
        current = snapshot
        // The shared defaults can work even when the App Group *folder* isn't
        // reachable (seen on sideloaded installs), so always write them: the
        // widget then shows the track, just without artwork files.
        if !isAppGroupAvailable { logMissingAppGroupOnce() }
        if let ud = defaults {
            if !snapshot.save(to: ud) {
                appError("WidgetDataService: could not encode snapshot for \"\(snapshot.title)\"", category: "widget")
            }
            if widgets { reloadTimelines(urgent: urgent) }
        }
        LiveActivityManager.publish(snapshot)
    }

    private func baseSnapshot(for song: Song, isFavorite: Bool) -> NowPlayingSnapshot {
        let player = AudioPlayerManager.shared
        var s = NowPlayingSnapshot.empty
        s.trackID = song.id
        s.title = song.displayName
        s.artist = song.artistName
        s.bpm = (song.bpm ?? player?.bpmCache[song.id]).flatMap { $0 > 0 ? $0 : nil }
        s.detail = player?.engineSummary
        s.chapter = Self.chapterTitle(trackID: song.id, position: player?.position ?? 0, duration: song.duration)
        s.rate = Self.playerRate
        s.isFavorite = isFavorite
        // Keep the current track's art while its own artwork call is pending.
        if current.trackID == song.id {
            s.artworkFile = current.artworkFile
            s.thumbFile = current.thumbFile
            s.artworkAspect = current.artworkAspect
            s.tint = current.tint
        }
        return s
    }

    /// Title of the chapter playing at `position` (core chapters.rs), when
    /// the track is a mix with chapters.
    nonisolated static func chapterTitle(trackID: String, position: TimeInterval, duration: TimeInterval) -> String? {
        guard !trackID.isEmpty, duration > 0,
              let c = chapterState(songId: trackID, position: position, duration: duration),
              !c.title.isEmpty else { return nil }
        return c.title
    }

    private static var playerRate: Double {
        let r = Double(AudioPlayerManager.shared?.audioSettings.speed ?? 1)
        return r.isFinite && r > 0.05 ? r : 1
    }

    /// Trailing-edge throttle: at most one reload per `reloadSpacing`, and a
    /// change that lands inside the window is reloaded when it ends instead of
    /// being dropped (the old throttle dropped it, leaving widgets a track or
    /// a play/pause behind).
    private func reloadTimelines(urgent: Bool = false) {
        let since = Date().timeIntervalSince(lastReloadTime)
        if urgent || since >= Self.reloadSpacing {
            pendingReload?.cancel()
            pendingReload = nil
            lastReloadTime = Date()
            WidgetCenter.shared.reloadAllTimelines()
            ControlCenter.shared.reloadAllControls()
            return
        }
        guard pendingReload == nil else { return }
        let wait = Self.reloadSpacing - since
        pendingReload = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: UInt64(wait * 1_000_000_000))
            guard let self, !Task.isCancelled else { return }
            self.pendingReload = nil
            self.lastReloadTime = Date()
            WidgetCenter.shared.reloadAllTimelines()
            ControlCenter.shared.reloadAllControls()
        }
    }

    // MARK: - Up Next

    /// When the next queue track will take over if nothing changes: the
    /// planned Smart Crossfade start, the plain crossfade trigger, else the
    /// track's end. nil while paused, on repeat-one, or with nothing queued.
    static func predictedAdvance(_ s: NowPlayingSnapshot) -> Date? {
        guard s.isPlaying, s.duration > 0, s.upNext?.isEmpty == false,
              let player = AudioPlayerManager.shared, player.repeatMode != .one,
              player.currentSong?.id == s.trackID else { return nil }
        var at = s.duration
        if let plan = player.plannedBlendStart, plan.songID == s.trackID, plan.position > s.position, plan.position < s.duration {
            at = plan.position
        } else if let trigger = player.crossfadeTriggerPosition, trigger > s.position, trigger < s.duration {
            at = trigger
        }
        let rate = s.rate.isFinite && s.rate > 0.05 ? s.rate : 1
        return s.anchor.addingTimeInterval(max(0, at - s.position) / rate)
    }

    /// Where the next track starts when it takes over at `advanceAt`: a
    /// planned Smart Crossfade blend enters past the incoming intro (the
    /// engine's queued `rustNextStart`). nil = from the top. Lets the Live
    /// Activity's self-advance (`NowPlayingSnapshot.resolved`) show the right
    /// position for a blend before the app's own update lands.
    static func predictedAdvanceFrom(_ s: NowPlayingSnapshot) -> TimeInterval? {
        guard let player = AudioPlayerManager.shared, let plan = player.plannedBlendStart, plan.songID == s.trackID,
              plan.position > s.position, plan.position < s.duration,
              player.rustNextDeckID != nil, player.rustNextStart > 0, player.rustNextStart.isFinite else { return nil }
        return player.rustNextStart
    }

    /// The queue changed (added, removed, reordered, shuffled, or the index
    /// moved without a track change). Coalesced: a drag-reorder or a batch
    /// edit fires many of these.
    func queueDidChange() {
        queueChangeTask?.cancel()
        queueChangeTask = Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 600_000_000)
            guard let self, !Task.isCancelled, self.current.hasTrack else { return }
            let before = (self.upNextItems.map(\.id), self.queuePosition?.index, self.queuePosition?.count)
            self.computeUpNext(for: self.current.trackID)
            let after = (self.upNextItems.map(\.id), self.queuePosition?.index, self.queuePosition?.count)
            if before.0 != after.0 || before.1 != after.1 || before.2 != after.2 {
                self.publish(self.current, widgets: true)
            }
        }
    }

    /// The next `upNextLimit` tracks after `trackID` (wrapping when repeat-all
    /// is on), with artwork already on disk; missing art is fetched after.
    private func computeUpNext(for trackID: String) {
        guard let player = AudioPlayerManager.shared else { return }
        let queue = player.queue
        upNextTrackID = trackID
        guard let i = queue.indices.contains(player.currentIndex) && queue[player.currentIndex].id == trackID
                ? player.currentIndex : queue.firstIndex(where: { $0.id == trackID }) else {
            upNextItems = []
            queuePosition = nil
            return
        }
        queuePosition = (i + 1, queue.count)
        var next: [Song] = []
        var j = i + 1
        while next.count < NowPlayingSnapshot.upNextLimit, next.count < queue.count - 1 {
            if j >= queue.count {
                guard player.repeatMode == .all else { break }
                j = 0
            }
            next.append(queue[j])
            j += 1
        }
        upNextItems = next.map { song in
            let file = Self.upNextFileName(for: song.id)
            let have = file.flatMap { NowPlayingSnapshot.artworkURL($0, directory: NowPlayingSnapshot.upNextDirectory) }
                .map { FileManager.default.fileExists(atPath: $0.path) } ?? false
            return NowPlayingSnapshot.UpNextItem(id: song.id, title: song.displayName, artist: song.artistName,
                                                 artFile: have ? file : nil, tint: Self.upNextTints[song.id],
                                                 duration: song.duration > 0 ? song.duration : nil)
        }
        fillUpNextArtwork(next)
    }

    /// Tint per up-next track ID (this session).
    private static var upNextTints: [String: UInt32] = [:]

    private static func upNextFileName(for trackID: String) -> String? {
        trackID.isEmpty ? nil : "next-\(fileStem(for: trackID)).jpg"
    }

    /// Loads and writes 160 px thumbnails for up-next tracks that have none
    /// yet, then republishes once. Skipped without an App Group folder (the
    /// defaults fallback only keeps the current track's art).
    private func fillUpNextArtwork(_ songs: [Song]) {
        upNextArtTask?.cancel()
        let missing = songs.filter { song in upNextItems.first(where: { $0.id == song.id })?.artFile == nil }
        guard !missing.isEmpty, NowPlayingSnapshot.artworkURL("x", directory: NowPlayingSnapshot.upNextDirectory) != nil else { return }
        let forTrack = upNextTrackID
        upNextArtTask = Task { @MainActor [weak self] in
            var wrote = false
            for song in missing {
                guard !Task.isCancelled else { return }
                guard let image = await ArtworkService.shared.loadArtwork(for: song),
                      let name = Self.upNextFileName(for: song.id),
                      let url = NowPlayingSnapshot.artworkURL(name, directory: NowPlayingSnapshot.upNextDirectory),
                      let data = ImageDownsampler.jpegData(image, maxPixelSize: 160, compressionQuality: 0.8)
                else { continue }
                do {
                    try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
                    try data.write(to: url, options: .atomic)
                } catch { continue }
                Self.upNextTints[song.id] = Self.averageTint(image)
                guard let self, self.upNextTrackID == forTrack else { return }
                if let k = self.upNextItems.firstIndex(where: { $0.id == song.id }) {
                    self.upNextItems[k].artFile = name
                    self.upNextItems[k].tint = Self.upNextTints[song.id]
                    wrote = true
                }
            }
            guard let self, wrote, self.upNextTrackID == forTrack, self.current.trackID == forTrack else { return }
            self.pruneUpNextArtwork()
            self.publish(self.current, widgets: true)
        }
    }

    /// Keeps the current up-next thumbnails plus a few recent ones.
    private func pruneUpNextArtwork() {
        guard let probe = NowPlayingSnapshot.artworkURL("x", directory: NowPlayingSnapshot.upNextDirectory) else { return }
        let dir = probe.deletingLastPathComponent()
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]) else { return }
        let keep = Set(upNextItems.compactMap(\.artFile))
        let date = { (url: URL) in (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast }
        let stale = files.filter { !keep.contains($0.lastPathComponent) }.sorted { date($0) > date($1) }
        for url in stale.dropFirst(6) { try? fm.removeItem(at: url) }
    }

    // MARK: - Artwork

    private struct ArtworkMeta { let aspect: Double; let tint: UInt32 }
    /// Aspect/tint of artwork written this session, by track ID.
    private static var artworkMeta: [String: ArtworkMeta] = [:]
    /// How many tracks' artwork files are kept (current + recent, so skipping
    /// back shows art at once).
    private static let keptArtwork = 4

    private static func fileStem(for trackID: String) -> String {
        // FNV-1a: stable across launches (unlike `hashValue`) and file-name safe.
        var h: UInt64 = 0xcbf29ce484222325
        for b in trackID.utf8 { h = (h ^ UInt64(b)) &* 0x100000001b3 }
        return String(h, radix: 16)
    }

    private static func artworkFileName(for trackID: String) -> String? {
        trackID.isEmpty ? nil : "art-\(fileStem(for: trackID)).jpg"
    }

    private static func thumbFileName(for trackID: String) -> String? {
        trackID.isEmpty ? nil : "thumb-\(fileStem(for: trackID)).jpg"
    }

    /// Writes the widget-size (640 px) and Live Activity (180 px) copies for a
    /// track and prunes old tracks' files.
    private func writeArtwork(_ image: UIImage, trackID: String) -> ArtworkMeta? {
        guard let artName = Self.artworkFileName(for: trackID), let thumbName = Self.thumbFileName(for: trackID) else { return nil }
        let pw = image.size.width * image.scale, ph = image.size.height * image.scale
        guard pw > 0, ph > 0 else { return nil }
        guard let artURL = NowPlayingSnapshot.artworkURL(artName), let thumbURL = NowPlayingSnapshot.artworkURL(thumbName) else {
            return writeArtworkToDefaults(image, trackID: trackID, artName: artName, thumbName: thumbName, aspect: Double(pw / ph))
        }
        guard let big = ImageDownsampler.jpegData(image, maxPixelSize: 640, compressionQuality: 0.85),
              let small = ImageDownsampler.jpegData(image, maxPixelSize: 180, compressionQuality: 0.8)
        else { return nil }
        let dir = artURL.deletingLastPathComponent()
        do {
            try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try big.write(to: artURL, options: .atomic)
            try small.write(to: thumbURL, options: .atomic)
        } catch {
            appWarn("WidgetDataService: failed to write artwork: \(error.localizedDescription)", category: "widget")
            return nil
        }
        let meta = ArtworkMeta(aspect: Double(pw / ph), tint: Self.averageTint(image))
        Self.artworkMeta[trackID] = meta
        pruneArtwork(in: dir, keeping: trackID)
        return meta
    }

    /// No App Group folder: keep small copies of the current and previous
    /// track's artwork in the shared defaults instead.
    private func writeArtworkToDefaults(_ image: UIImage, trackID: String, artName: String, thumbName: String, aspect: Double) -> ArtworkMeta? {
        guard let ud = defaults,
              let big = ImageDownsampler.jpegData(image, maxPixelSize: 400, compressionQuality: 0.75),
              let small = ImageDownsampler.jpegData(image, maxPixelSize: 180, compressionQuality: 0.75)
        else { return nil }
        let prefix = NowPlayingSnapshot.defaultsArtPrefix
        let listKey = prefix + "files"
        var files = (ud.stringArray(forKey: listKey) ?? []).filter { $0 != artName && $0 != thumbName }
        // Previous track's pair stays (skipping back); anything older goes.
        while files.count > 2 { ud.removeObject(forKey: prefix + files.removeFirst()) }
        ud.set(big, forKey: prefix + artName)
        ud.set(small, forKey: prefix + thumbName)
        ud.set(files + [artName, thumbName], forKey: listKey)
        let meta = ArtworkMeta(aspect: aspect, tint: Self.averageTint(image))
        Self.artworkMeta[trackID] = meta
        return meta
    }

    private func pruneArtwork(in dir: URL, keeping trackID: String) {
        let fm = FileManager.default
        guard let files = try? fm.contentsOfDirectory(at: dir, includingPropertiesForKeys: [.contentModificationDateKey]) else { return }
        let stem = Self.fileStem(for: trackID)
        let byStem = Dictionary(grouping: files) { url -> String in
            let name = url.deletingPathExtension().lastPathComponent
            return String(name.drop(while: { $0 != "-" }).dropFirst())
        }
        let date = { (url: URL) in (try? url.resourceValues(forKeys: [.contentModificationDateKey]).contentModificationDate) ?? .distantPast }
        let ordered = byStem.keys.filter { $0 != stem }.sorted { a, b in
            (byStem[a]?.map(date).max() ?? .distantPast) > (byStem[b]?.map(date).max() ?? .distantPast)
        }
        for old in ordered.dropFirst(Self.keptArtwork - 1) {
            byStem[old]?.forEach { try? fm.removeItem(at: $0) }
        }
        // The legacy single-file artwork from older builds.
        if let container = fm.containerURL(forSecurityApplicationGroupIdentifier: appGroupID) {
            try? fm.removeItem(at: container.appendingPathComponent("widget_artwork.jpg"))
        }
    }

    /// Average colour of the artwork, lifted so it reads as an accent on dark
    /// backgrounds (very dark or grey art would otherwise give a black bar).
    private static func averageTint(_ image: UIImage) -> UInt32 {
        var px = [UInt8](repeating: 0, count: 4)
        guard let cg = image.cgImage,
              let ctx = CGContext(data: &px, width: 1, height: 1, bitsPerComponent: 8, bytesPerRow: 4,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
        else { return 0x5CD9F2 }
        ctx.interpolationQuality = .medium
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: 1, height: 1))
        var h: CGFloat = 0, s: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        UIColor(red: CGFloat(px[0]) / 255, green: CGFloat(px[1]) / 255, blue: CGFloat(px[2]) / 255, alpha: 1)
            .getHue(&h, saturation: &s, brightness: &b, alpha: &a)
        let lifted = UIColor(hue: h, saturation: min(1, max(s, 0.35) * 1.15), brightness: max(b, 0.82), alpha: 1)
        var r: CGFloat = 0, g: CGFloat = 0, bl: CGFloat = 0
        lifted.getRed(&r, green: &g, blue: &bl, alpha: &a)
        return (UInt32(r * 255) << 16) | (UInt32(g * 255) << 8) | UInt32(bl * 255)
    }

    private func logMissingAppGroupOnce() {
        guard !loggedMissingAppGroup else { return }
        loggedMissingAppGroup = true
        appError("WidgetDataService: App Group folder '\(appGroupID)' is unavailable — widgets get track info but no artwork", category: "widget")
    }
}
