import Foundation
import ImageIO
import SwiftUI
import UIKit

/// Everything the Home Screen / Lock Screen widgets and the Live Activity show
/// for the current track, as one value.
///
/// Compiled into the app and the widget extension. The app writes it as a
/// single JSON blob in the App Group (`save`), so the widget can never read a
/// new title next to the previous track's artwork or timing, which separate
/// keys allowed. The Live Activity carries the same value as its
/// `ContentState`, so both surfaces are built from identical data.
///
/// Timing: `position` was the playback position at `anchor`, advancing at
/// `rate` × real time while `isPlaying`. Views turn that into wall-clock dates
/// (`wallRange`) so the system can animate the progress bar and time labels
/// on its own between updates, and the app re-anchors whenever the real
/// position drifts from that prediction (see `WidgetDataService.resync`).
struct NowPlayingSnapshot: Codable, Hashable, Sendable {
    var trackID: String
    var title: String
    var artist: String
    /// "Rust engine · LMS OPUS · 48 kHz" — how the track is being played.
    var detail: String?
    var bpm: Double?
    var isPlaying: Bool
    var position: TimeInterval
    var duration: TimeInterval
    /// Playback speed (1 = normal).
    var rate: Double
    var anchor: Date
    var isFavorite: Bool
    /// Artwork file names inside `artworkDirectory`, one per track; nil when
    /// the track has no artwork (never the previous track's file).
    var artworkFile: String?
    /// Smaller copy for the Live Activity, whose renderer refuses large images.
    var thumbFile: String?
    /// Artwork width / height after letterbox trimming. ≥ `wideAspect` means
    /// a video frame, which is shown 16:9 instead of being cropped square.
    var artworkAspect: Double
    /// Average artwork colour (0xRRGGBB), used to tint backgrounds and bars.
    var tint: UInt32?
    /// Publish stamp (ms since 1970, strictly increasing per app run). An
    /// integer so it survives every encoder exactly; lets the app confirm what
    /// a Live Activity holds, and lets the Live Activity view prefer the App
    /// Group copy when that is newer than an update that was dropped.
    var revision: Int64?
    /// The next tracks in the queue (up to `upNextLimit`), for the Up Next
    /// widget and the Live Activity's "Up next" line. Optional so snapshots
    /// saved by older builds still decode.
    var upNext: [UpNextItem]?
    /// 1-based position of this track in the queue, and the queue length.
    var queueIndex: Int?
    var queueCount: Int?
    /// When the next queue track takes over if nothing changes: the planned
    /// crossfade/blend start, else the track's end. nil when nothing follows
    /// automatically (paused, repeat-one, end of queue). Lets the Live
    /// Activity and widgets switch to `nextTrack` on their own at that
    /// instant — the app's own updates don't reach the Lock Screen while it
    /// plays in the background.
    var advanceAt: Date?
    /// Folder of `artworkFile`/`thumbFile` (nil = `artworkDirectory`); a
    /// predicted next track points into `upNextDirectory`.
    var artDirectory: String?
    /// Where the next track starts (seconds) when it takes over at
    /// `advanceAt`: a Smart Crossfade blend enters past the incoming intro.
    /// nil = from the top. Optional so older snapshots still decode.
    var advanceFrom: TimeInterval?
    /// The chapter playing now in a long mix ("Artist - Song"), shown under
    /// the title. nil for songs without chapters. Optional so older
    /// snapshots still decode.
    var chapter: String?

    /// One upcoming track. `artFile` lives in `upNextDirectory` (small
    /// thumbnails, separate from the current track's artwork files).
    struct UpNextItem: Codable, Hashable, Sendable, Identifiable {
        var id: String
        var title: String
        var artist: String
        var artFile: String?
        var tint: UInt32?
        /// Seconds, for the predicted timeline once this track takes over.
        var duration: Double?
    }

    static let upNextLimit = 3

    static let empty = NowPlayingSnapshot(
        trackID: "", title: "", artist: "", detail: nil, bpm: nil, isPlaying: false,
        position: 0, duration: 0, rate: 1, anchor: .distantPast, isFavorite: false,
        artworkFile: nil, thumbFile: nil, artworkAspect: 1, tint: nil, revision: nil,
        upNext: nil, queueIndex: nil, queueCount: nil, advanceAt: nil, artDirectory: nil, advanceFrom: nil,
        chapter: nil
    )

    /// Same content, ignoring the publish stamp.
    func sameContent(as other: NowPlayingSnapshot) -> Bool {
        var a = self, b = other
        a.revision = nil
        b.revision = nil
        return a == b
    }

    /// Whether this (what an activity holds) is the delivery of `latest`.
    func isDelivery(of latest: NowPlayingSnapshot) -> Bool {
        if let r = latest.revision { return revision == r }
        return trackID == latest.trackID && isPlaying == latest.isPlaying
    }

    /// The newer of two snapshots by publish stamp (`self` on a tie).
    func newest(_ other: NowPlayingSnapshot?) -> NowPlayingSnapshot {
        guard let other, other.hasTrack, (other.revision ?? 0) > (revision ?? 0) else { return self }
        return other
    }

    static let defaultsKey = "now_playing_snapshot_v2"
    static let artworkDirectory = "NowPlayingArt"
    static let upNextDirectory = "UpNextArt"
    static let wideAspect = 1.3

    var hasTrack: Bool { !title.isEmpty }

    /// What is playing at `date`: this snapshot, or — once `advanceAt` has
    /// passed while playing — the next queue track, started at `advanceAt`.
    /// Keeps this revision, so any real update from the app wins.
    func resolved(at date: Date = Date()) -> NowPlayingSnapshot {
        guard isPlaying, let adv = advanceAt, date >= adv, let next = upNext?.first else { return self }
        var s = self
        s.trackID = next.id
        s.title = next.title
        s.artist = next.artist
        s.detail = nil
        s.chapter = nil
        s.bpm = nil
        s.isFavorite = false
        s.duration = max(0, next.duration ?? 0)
        // A blend enters past the incoming intro (when known and inside the track).
        let from = advanceFrom.flatMap { $0.isFinite && $0 > 0 ? $0 : nil } ?? 0
        s.position = s.duration > from ? from : 0
        s.advanceFrom = nil
        s.anchor = adv
        s.artworkFile = next.artFile
        s.thumbFile = next.artFile
        s.artDirectory = next.artFile == nil ? nil : Self.upNextDirectory
        s.artworkAspect = 1
        s.tint = next.tint ?? tint
        s.upNext = Array((upNext ?? []).dropFirst())
        s.queueIndex = queueIndex.map { i in queueCount.map { $0 > 0 ? i % $0 + 1 : i + 1 } ?? i + 1 }
        // The track after that only if its length is known (one step is
        // what matters: the app catches up as soon as it runs again).
        s.advanceAt = s.duration > 0 && !(s.upNext ?? []).isEmpty ? adv.addingTimeInterval((s.duration - s.position) / safeRate) : nil
        return s
    }

    /// Artwork for this snapshot from its own folder.
    func artworkImage(maxPixel: Int) -> UIImage? {
        Self.loadImage(artworkFile, maxPixel: maxPixel, directory: artDirectory ?? Self.artworkDirectory)
    }

    func thumbImage(maxPixel: Int) -> UIImage? {
        Self.loadImage(thumbFile, maxPixel: maxPixel, directory: artDirectory ?? Self.artworkDirectory)
    }
    var nextTrack: UpNextItem? { upNext?.first }
    /// "3 of 24", when the queue has more than one track.
    var queueLabel: String? {
        guard let i = queueIndex, let n = queueCount, n > 1, i >= 1, i <= n else { return nil }
        return "\(i) of \(n)"
    }
    var isWide: Bool { artworkAspect >= Self.wideAspect }
    private var safeRate: Double { rate.isFinite && rate > 0.05 ? rate : 1 }

    /// Track position at `date`, clamped to the track.
    func elapsed(at date: Date = Date()) -> TimeInterval {
        guard isPlaying else { return clamp(position) }
        return clamp(position + date.timeIntervalSince(anchor) * safeRate)
    }

    private func clamp(_ t: TimeInterval) -> TimeInterval {
        duration > 0 ? min(max(0, t), duration) : max(0, t)
    }

    /// Wall-clock span of the whole track at the current speed: "now" sits at
    /// the current position. Feeds `ProgressView(timerInterval:)` and
    /// `Text(timerInterval:)`.
    var wallRange: ClosedRange<Date> {
        let start = anchor.addingTimeInterval(-position / safeRate)
        let end = start.addingTimeInterval(max(duration, position) / safeRate)
        return start...max(start, end)
    }

    /// When the track will finish if nothing changes; nil while paused.
    var endDate: Date? {
        guard isPlaying, duration > 0 else { return nil }
        return wallRange.upperBound
    }

    /// Whether the system can animate progress on its own right now.
    var isLive: Bool { isPlaying && duration > 0 && (endDate ?? .distantPast) > Date() }

    var fraction: Double { duration > 0 ? min(1, max(0, elapsed() / duration)) : 0 }

    /// Normal speed: the elapsed-time label can tick by itself. At other
    /// speeds a ticking label would count real seconds, not track seconds.
    var isNormalSpeed: Bool { abs(safeRate - 1) < 0.01 }

    /// The same track paused at its end — what a widget shows once the track's
    /// time has run out without the app saying what came next.
    var finished: NowPlayingSnapshot {
        var s = self
        s.isPlaying = false
        s.position = duration
        s.anchor = endDate ?? anchor
        return s
    }

    var tintColor: Color {
        guard let tint else { return Color(red: 0.36, green: 0.85, blue: 0.95) }
        return Color(red: Double((tint >> 16) & 0xFF) / 255, green: Double((tint >> 8) & 0xFF) / 255, blue: Double(tint & 0xFF) / 255)
    }

    /// Dark, saturated version of the tint for backgrounds.
    var backdropColor: Color {
        guard let tint else { return Color(white: 0.08) }
        let r = Double((tint >> 16) & 0xFF) / 255, g = Double((tint >> 8) & 0xFF) / 255, b = Double(tint & 0xFF) / 255
        return Color(red: r * 0.32, green: g * 0.32, blue: b * 0.32)
    }

    // MARK: App Group storage

    static func load(from defaults: UserDefaults? = UserDefaults(suiteName: AppGroup.id)) -> NowPlayingSnapshot? {
        guard let data = defaults?.data(forKey: defaultsKey) else { return nil }
        return try? JSONDecoder().decode(NowPlayingSnapshot.self, from: data)
    }

    /// JSON can't hold NaN or infinity, and the player reports those while a
    /// track loads; one of them would make the whole save fail.
    var sanitized: NowPlayingSnapshot {
        func finite(_ v: Double, _ fallback: Double) -> Double { v.isFinite ? v : fallback }
        var s = self
        s.position = max(0, finite(position, 0))
        s.duration = max(0, finite(duration, 0))
        s.rate = finite(rate, 1)
        s.artworkAspect = artworkAspect.isFinite && artworkAspect > 0 ? artworkAspect : 1
        s.bpm = bpm.flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
        s.advanceFrom = advanceFrom.flatMap { $0.isFinite && $0 > 0 ? $0 : nil }
        if !anchor.timeIntervalSinceReferenceDate.isFinite { s.anchor = Date() }
        return s
    }

    @discardableResult
    func save(to defaults: UserDefaults? = UserDefaults(suiteName: AppGroup.id)) -> Bool {
        guard let defaults, let data = try? JSONEncoder().encode(sanitized) else { return false }
        defaults.set(data, forKey: Self.defaultsKey)
        return true
    }

    static func artworkURL(_ file: String?, directory: String = artworkDirectory) -> URL? {
        guard let file, !file.isEmpty, !file.contains("/"),
              let container = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.id)
        else { return nil }
        return container.appendingPathComponent(directory, isDirectory: true).appendingPathComponent(file)
    }

    /// Where artwork goes when the App Group folder isn't reachable but the
    /// shared defaults are (some sideloaded installs): small JPEGs stored
    /// under this prefix + file name.
    static let defaultsArtPrefix = "now_playing_art."

    static func artworkExists(_ file: String?, in defaults: UserDefaults? = UserDefaults(suiteName: AppGroup.id)) -> Bool {
        guard let file, !file.isEmpty else { return false }
        if let url = artworkURL(file) { return FileManager.default.fileExists(atPath: url.path) }
        return defaults?.data(forKey: defaultsArtPrefix + file) != nil
    }

    /// Decodes an artwork file straight to at most `maxPixel` on its long
    /// side (ImageIO thumbnailing, no full-size decode) — widget extensions
    /// run under a tight memory cap.
    static func loadImage(_ file: String?, maxPixel: Int, directory: String = artworkDirectory) -> UIImage? {
        let srcOpts = [kCGImageSourceShouldCache: false] as CFDictionary
        let src: CGImageSource?
        if let url = artworkURL(file, directory: directory) {
            src = CGImageSourceCreateWithURL(url as CFURL, srcOpts)
        } else if let file, !file.isEmpty,
                  let data = UserDefaults(suiteName: AppGroup.id)?.data(forKey: defaultsArtPrefix + file) {
            src = CGImageSourceCreateWithData(data as CFData, srcOpts)
        } else {
            src = nil
        }
        guard let src else { return nil }
        let opts: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: maxPixel,
        ]
        guard let cg = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
        return UIImage(cgImage: cg)
    }
}

/// Time formatting shared by the widget and Live Activity.
enum NowPlayingFormat {
    static func time(_ seconds: TimeInterval) -> String {
        guard seconds.isFinite, seconds >= 0, seconds < 360_000 else { return "0:00" }
        let total = Int(seconds.rounded(.down))
        return total >= 3600
            ? String(format: "%d:%02d:%02d", total / 3600, (total / 60) % 60, total % 60)
            : String(format: "%d:%02d", total / 60, total % 60)
    }

    static func rate(_ r: Double) -> String {
        String(format: "%g×", (r * 100).rounded() / 100)
    }
}
