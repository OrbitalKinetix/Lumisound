import AVFoundation
import Foundation
import MediaPlayer
import UIKit

final class ArtworkService {
    static let shared = ArtworkService()

    /// Caps how many thumbnail decodes run at once, regardless of how many
    /// cells ask for one in the same instant.
    ///
    /// BUGFIX (reported: scrolling is fine until the grid is set to 3
    /// columns, where it lags the most): lowering the decode `Task`'s
    /// priority to `.utility` (previous fix) controls how the SCHEDULER
    /// favors this work relative to rendering, but not how MUCH of it runs
    /// at the same instant — priority is a scheduling hint, not a
    /// concurrency cap. A fast fling through a 3-column grid brings several
    /// more brand-new cells into view per scroll step than 1 or 2 columns
    /// do, each firing its own independent decode with no shared limit
    /// between them — a burst the CPU still has to absorb all at once
    /// regardless of priority, which is exactly why column count was the
    /// variable that mattered. Same actor-based semaphore shape as
    /// `LumisoundExclusiveExtensionService`'s own `ConvertConcurrencyLimiter`
    /// for its (unrelated) conversion pipeline. A low cap smooths a burst
    /// into a short queue instead of letting it all land on the CPU at once,
    /// at the cost of the tail of a big burst finishing a little later —
    /// imperceptible for a decode this cheap, unlike blocking on it.
    private actor DecodeConcurrencyLimiter {
        private let limit = 3
        private var active = 0
        private var waiters: [CheckedContinuation<Void, Never>] = []

        func acquire() async {
            if active < limit {
                active += 1
                return
            }
            await withCheckedContinuation { waiters.append($0) }
        }

        func release() {
            if !waiters.isEmpty {
                waiters.removeFirst().resume()
            } else {
                active -= 1
            }
        }
    }
    private let thumbnailDecodeLimiter = DecodeConcurrencyLimiter()

    private let memoryCache = NSCache<NSString, UIImage>()
    private let diskCacheURL: URL

    /// Small decoded-image cache for list/grid thumbnails. Rows only need
    /// ~100–540 physical px, but `memoryCache` stores full
    /// `artworkCacheDimension` decodes (~5.5 MB each) — serving rows from those
    /// churns the big cache while scrolling and re-decodes constantly.
    /// Bucketed thumbnails are 10–100× cheaper. Configured in `init`.
    private let thumbnailCache = NSCache<NSString, UIImage>()

    /// Thread-safe cache for MPMediaLibrary lookups keyed by persistentID.
    private let mediaQueryCache = NSCache<NSNumber, UIImage>()

    /// In-memory map of cache keys for which all artwork sources failed, to the
    /// moment that happened. Prevents repeated lookups (including remote API
    /// calls) for tracks that have no artwork — but only for a bounded cooldown
    /// (see `noArtworkCooldown`), not permanently.
    ///
    /// This used to be a plain `Set` with no expiry at all — a genuinely
    /// no-artwork track and one that just hit a transient network blip on its
    /// one and only YouTube-search/iTunes-search attempt (rate limit, a dropped
    /// request, momentarily poor connectivity) were treated identically:
    /// blacklisted for the rest of the session, full stop, with no way for the
    /// user to force a recheck short of relaunching the app. For anyone who
    /// keeps Lumisound open/backgrounded for hours (the common case), one bad
    /// moment on first scroll-past permanently locked a track's artwork blank
    /// for the entire session even with a perfectly good network the rest of
    /// the time — the "metadata's there but artwork just refuses to load"
    /// reports. A time-boxed cooldown keeps the original intent (don't hammer
    /// remote APIs on every single re-scroll of a track with no art) while
    /// letting a transient miss heal itself automatically within a few
    /// minutes instead of needing a full relaunch.
    ///
    /// `loadArtwork` is a plain (non-actor-isolated) async function invoked
    /// concurrently from many `ArtworkThumbnail.task` instances while scrolling
    /// plus the background `prefetch` loop, so it can run on different threads of
    /// the cooperative pool at the same time. A bare dictionary mutated from
    /// concurrent reads/inserts is a data race (unlike `memoryCache`/`mediaQueryCache`,
    /// which are `NSCache` and already thread-safe) — guard it with a lock.
    /// Sentinel image stored in `mediaQueryCache` to signal "already checked, no artwork".
    private let noArtworkSentinel = UIImage()

    private static let videoExtensions: Set<String> = ["mp4", "m4v", "mov"]

    /// Cap for cached/persisted artwork dimensions. Was 600 — visibly blurry
    /// on @3x displays where the largest artwork view (NowPlaying, 300pt) needs
    /// ~900 physical px, even when the source file embeds UHD artwork. 1200
    /// covers that with headroom across @2x/@3x without ballooning disk usage.
    private static let artworkCacheDimension: CGFloat = 1200

    /// Bump whenever `artworkCacheDimension`/JPEG quality changes — triggers a
    /// one-time purge of disk-cached artwork written under the old settings, so
    /// upgrading users see the quality improvement without having to find and
    /// tap "Clear Artwork Cache" in Settings themselves.
    // v4: resize/crop renders previously inherited the device's screen scale
    // (UIGraphicsImageRenderer's default format), so the "1200px" cap actually
    // wrote 3600×3600 files on @3x devices — 9× the intended pixels on disk and
    // ~52 MB per decoded image in memory. Purge so entries regenerate at the
    // true capped size.
    // v5: artwork keeps its whole picture (aspect up to 2.5:1, panned in
    // the UI) instead of a center square crop — the old squares can't pan.
    private static let cacheFormatVersion = 5
    private static let cacheVersionFileName = ".cache_format_version"

    private init() {
        // .cachesDirectory essentially never fails to resolve on a real device,
        // but ArtworkService is a singleton created the moment any artwork view
        // appears — a fatalError here would crash the app on nearly its first
        // frame. Fall back to temporaryDirectory (always available) instead.
        let caches = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        diskCacheURL = caches.appendingPathComponent("Artwork", isDirectory: true)
        try? FileManager.default.createDirectory(at: diskCacheURL, withIntermediateDirectories: true)
        purgeStaleArtworkCacheIfNeeded()
        Self.configureBlobCache()
        StreamCache.configure()

        // LRU eviction: cap at 200 images. NSCache evicts least-recently-used entries
        // automatically under memory pressure and when countLimit is exceeded.
        memoryCache.countLimit = 200
        memoryCache.totalCostLimit = 100 * 1024 * 1024   // 100 MB (was 50; video frames are large)

        // Row/grid thumbnails are small (≤768px → ≤2.4 MB each, list rows
        // ≤0.15 MB), so a high count limit should stay well under the cost
        // cap — but the cap this used to carry (48 MB) didn't actually
        // deliver that: at ≤0.15 MB/row, 48 MB only holds ~320 list-row
        // thumbnails before NSCache's COST limit starts evicting, well
        // short of the 1000-item `countLimit` above it, and the 768px grid
        // bucket (folder/album covers — exactly what the Folders tab and
        // folder/album grids use) fit barely ~20 before the same thing. Any
        // library bigger than that re-hit disk (a visible placeholder
        // flash, not just wasted CPU) every time a folder/list scrolled
        // back into view — read as "artwork doesn't actually stay cached,"
        // and a real contributor to Folders/Songs tab scroll lag. Sized up
        // so the stated 1000-item intent is actually reachable for the
        // common (list-row) case, with real headroom left for grid-bucket
        // entries too.
        // BUGFIX (reported: track cards randomly going blank mid-scroll in a
        // large folder/library, then reloading once almost off-screen): the
        // 768px grid bucket (folder/album covers, and any grid-style list)
        // costs ~2.25 MB per entry, so 192 MB only holds ~85 of them before
        // NSCache starts evicting — easy to blow through scrolling a single
        // folder with hundreds of tracks in grid view, at which point a
        // thumbnail scrolled back into view is a genuine cache miss and has
        // to re-hit disk (a visible blank-then-reload, not just wasted CPU).
        // Raised for real headroom on that specific bucket; still well
        // within a safe mobile memory budget, and this cache is already
        // cleared outright on a memory warning or while backgrounded (below).
        thumbnailCache.countLimit = 1000
        thumbnailCache.totalCostLimit = 256 * 1024 * 1024
        // Per-iPhone (2026-12-18): the core's device budget sizes both caches
        // for this phone's RAM and shrinks them on memory warnings / tight
        // headroom / background; re-applied whenever the budget moves.
        applyDeviceBudget()
        NotificationCenter.default.addObserver(forName: PanSlots.changed, object: nil, queue: .main) { _ in
            ArtworkService.shared.applyDeviceBudget()
        }

        // Media-library lookups were previously unbounded; cap them like the
        // main cache so a huge Apple Music library can't accumulate freely.
        mediaQueryCache.countLimit = 200
        mediaQueryCache.totalCostLimit = 100 * 1024 * 1024

        // Give memory back explicitly rather than trusting NSCache's own
        // pressure handling, which can lag behind jetsam for an app holding
        // ~250 MB of decoded art. Backgrounded, the app is usually just
        // playing audio (the lock-screen art is already handed to
        // MPNowPlayingInfoCenter), so the full-size caches go; row
        // thumbnails stay so returning to a list doesn't flash. A memory
        // warning clears everything — it all reloads from the disk cache.
        let center = NotificationCenter.default
        center.addObserver(forName: UIApplication.didReceiveMemoryWarningNotification, object: nil, queue: nil) { [weak self] _ in
            self?.memoryCache.removeAllObjects()
            self?.mediaQueryCache.removeAllObjects()
            self?.thumbnailCache.removeAllObjects()
        }
        center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: nil) { [weak self] _ in
            self?.memoryCache.removeAllObjects()
            self?.mediaQueryCache.removeAllObjects()
            Task.detached(priority: .utility) { blobCacheFlush() }
        }
    }

    /// Wipes previously-cached artwork files once per `cacheFormatVersion` bump,
    /// so stale low-resolution/low-quality images don't linger on disk and keep
    /// being served instead of freshly (re)generated ones.
    ///
    /// Runs entirely off the main thread: `ArtworkService.shared` is first
    /// touched from `LibraryManager.init` during app launch, and synchronously
    /// deleting hundreds/thousands of cache files there would stall startup —
    /// exactly the kind of "update install freakout" users were already hitting
    /// from an unrelated full-library-rescan bug. The version-file write happens
    /// last so a process kill mid-purge re-triggers the purge next launch instead
    /// of leaving the cache in a mixed old/new state.
    private func purgeStaleArtworkCacheIfNeeded() {
        let versionFile = diskCacheURL.appendingPathComponent(Self.cacheVersionFileName)
        let storedVersion = (try? String(contentsOf: versionFile, encoding: .utf8))
            .flatMap { Int($0.trimmingCharacters(in: .whitespacesAndNewlines)) }
        guard storedVersion != Self.cacheFormatVersion else { return }

        let cacheURL = diskCacheURL
        let newVersion = Self.cacheFormatVersion
        Task.detached(priority: .utility) {
            let fm = FileManager.default
            if let contents = try? fm.contentsOfDirectory(
                at: cacheURL, includingPropertiesForKeys: nil, options: .skipsHiddenFiles
            ) {
                for url in contents { try? fm.removeItem(at: url) }
            }
            try? "\(newVersion)".write(to: versionFile, atomically: true, encoding: .utf8)
        }
    }

    func artwork(for song: Song) -> UIImage? {
        let key = cacheKey(for: song)
        if let cached = memoryCache.object(forKey: key as NSString) {
            return cached
        }
        if let onDisk = loadFromDisk(key: key) {
            setMemoryCache(onDisk, forKey: key)
            return onDisk
        }
        return nil
    }

    /// Whether cached artwork exists for `song`, without decoding anything —
    /// for "is artwork missing?" checks (e.g. LibraryManager's import
    /// maintenance pass), where calling `artwork(for:)` would decode every
    /// existing entry into the memory cache just to throw the result away.
    /// Checks the file's size (a cheap `stat`, not a decode) rather than mere
    /// existence, so a zero-byte file left by an interrupted write still
    /// reads as "missing" and gets regenerated instead of silently persisting
    /// as permanently-broken artwork.
    func hasCachedArtwork(for song: Song) -> Bool {
        let key = cacheKey(for: song)
        if memoryCache.object(forKey: key as NSString) != nil { return true }
        if blobCachePath(namespace: Self.artNS, key: key) != nil { return true }
        let path = diskPath(key: key)
        guard let size = try? FileManager.default.attributesOfItem(atPath: path.path)[.size] as? Int
        else { return false }
        return size > 0
    }

    /// Stores `image` in both memory and disk cache under `key`.
    /// Used by DocumentImportService to persist video-frame thumbnails so they
    /// survive app restarts and NSCache evictions.
    func cacheImage(_ image: UIImage, forKey key: String) {
        // Square-crop + downscale once, then use the SAME processed image for
        // both caches so the in-memory and on-disk copies match (previously the
        // raw, possibly non-square image went into memory while the squared one
        // went to disk — the artwork appeared to "re-crop" after a relaunch).
        _ = persistFullArtwork(image, forKey: key)
    }

    /// Fetches a remote image and writes it to both memory and disk cache under `key`.
    /// Call this before `scanLocalDocuments()` when you know the artwork URL in advance
    /// (e.g. after a YouTube/SoundCloud download to pre-seed the thumbnail).
    func prefetchRemoteImage(url: URL, forKey key: String) async {
        // Skip if already on disk.
        if loadFromDisk(key: key) != nil { return }
        guard let image = await fetchRemoteImage(url: url) else { return }
        cacheImage(image, forKey: key)
    }

    /// Full async artwork load: memory → disk → remote URL → media library →
    /// embedded asset metadata → video frame extraction → iTunes Search API.
    func loadArtwork(for song: Song) async -> UIImage? {
        let key = cacheKey(for: song)
        let startedAt = Date()
        // Logged once per full pipeline run (not on memory/disk cache hits,
        // which fire constantly during ordinary scrolling and would drown
        // out everything else) — the elapsed-time warning below is what
        // actually matters diagnostically: which songs are slow, and why.
        defer {
            let elapsed = Date().timeIntervalSince(startedAt)
            if elapsed > 2.0 {
                appWarn(
                    "Artwork: pipeline for \"\(song.displayName)\" took \(String(format: "%.1f", elapsed))s "
                    + "(key=\(key), hasURL=\(song.url != nil), hasPersistentID=\(song.persistentID != nil), "
                    + "hasCacheKey=\(song.artworkCacheKey != nil), sourceTrackID=\(song.sourceTrackID ?? "nil"))",
                    category: "artwork"
                )
            }
        }

        if let cached = memoryCache.object(forKey: key as NSString) {
            return cached
        }

        if let onDisk = loadFromDisk(key: key) {
            setMemoryCache(onDisk, forKey: key)
            return onDisk
        }

        // Negative cache (core): a track with no art anywhere isn't asked
        // for again for 5 minutes.
        if artworkNoArtCheck(key: key) {
            return nil
        }

        // Apple Music items: only MediaPlayer can read their artwork.
        if let persistentID = song.persistentID {
            if let image = await fetchMediaLibraryArtwork(persistentID: persistentID) {
                return persistFullArtwork(image, forKey: key)
            }
            return nil
        }

        let maxShort = UInt32(Self.artworkCacheDimension)
        let remote = song.artworkCacheKey.flatMap { $0.hasPrefix("http") ? $0 : nil }
        let localPath = song.url.flatMap { $0.isFileURL ? $0.path : StreamCache.localURL(for: $0)?.path }
        // The track's own sources, in the core: remote thumbnail, embedded
        // cover (locked files read in place), LUMISOUND_THUMBNAIL tag,
        // YouTube hqdefault. Returned processed (bars trimmed, sized, JPEG).
        let query = ArtworkQuery(remoteUrl: remote,
                                 headers: (song.httpHeaders ?? [:]).map { HttpHeader(name: $0.key, value: $0.value) },
                                 path: localPath, unlockDir: CoreAudio.unlockDir,
                                 sourceTrackId: song.sourceTrackID, maxShort: maxShort)
        if let found = await artworkResolveLocal(q: query), let image = persistProcessed(found.data, forKey: key) {
            appLog("Artwork: \(found.source) for \"\(song.displayName)\"", category: "artwork")
            return image
        }

        if let url = song.url, url.isFileURL {
            let isVideo = Self.videoExtensions.contains(LumisoundExclusiveExtensionService.effectiveExtension(for: url))
            let locked = LumisoundExclusiveExtensionService.isConverted(url)
            // Plain files lofty can't parse: AVFoundation's metadata reader, in
            // place. A locked audio track was already read in full by the core
            // above; unlocking it to disk to look again (every 5 min for a
            // track with no art) only wore the disk.
            if !locked, let image = await fetchAVFoundationArtwork(url: url) {
                return persistFullArtwork(image, forKey: key)
            }
            // Local video files: the first frame (AVAssetImageGenerator).
            if isVideo, let image = await extractVideoFrame(url: locked ? LumisoundExclusiveExtensionService.playableURL(for: url) : url) {
                return persistFullArtwork(image, forKey: key)
            }
        }

        // Last resorts (core): YouTube search through the bridge (title must
        // overlap), then iTunes Search.
        if let found = await artworkSearch(title: song.title, artist: song.artist, maxShort: maxShort),
           let image = persistProcessed(found.data, forKey: key) {
            appLog("Artwork: \(found.source) match for \"\(song.displayName)\"", category: "artwork")
            return image
        }

        artworkNoArtMark(key: key)
        appWarn("Artwork: no source found for \"\(song.displayName)\" (key=\(key), sourceTrackID=\(song.sourceTrackID ?? "nil")) — next try after a growing pause (5 min to a week)",
                category: "artwork")
        return nil
    }

    /// Caches artwork the core already processed (JPEG at the cache size).
    private func persistProcessed(_ data: Data, forKey key: String) -> UIImage? {
        guard let image = UIImage(data: data) else { return nil }
        artworkNoArtForget(key: key)
        setMemoryCache(image, forKey: key)
        _ = blobCachePut(namespace: Self.artNS, key: key, data: data)
        invalidateThumbnails(forKey: key)
        return image
    }

    /// Resizes, memory-caches, disk-caches, and invalidates any stale bucketed
    /// thumbnails for `image` under `key` — the common tail of every
    /// `loadArtwork` source branch. Centralizing this also fixes a case the
    /// branches used to handle inconsistently: media-library-sourced artwork
    /// was never written to disk (so `loadThumbnail`'s cheap ImageIO disk path
    /// could never engage for it, forcing a full `MPMediaQuery` on every
    /// bucket-cache miss), and none of the branches invalidated stale
    /// bucketed thumbnails when re-fetching art for a key that already had
    /// some cached.
    private func persistFullArtwork(_ image: UIImage, forKey key: String) -> UIImage {
        artworkNoArtForget(key: key)
        let resized = resizedImage(image, maxDimension: Self.artworkCacheDimension)
        setMemoryCache(resized, forKey: key)
        saveToDisk(image: resized, key: key)
        invalidateThumbnails(forKey: key)
        return resized
    }

    // MARK: - Cache Management

    /// Evicts all in-memory artwork entries immediately.
    /// The disk cache is left intact so artwork can be reloaded on next access.
    func clearCache() {
        memoryCache.removeAllObjects()
        mediaQueryCache.removeAllObjects()
        thumbnailCache.removeAllObjects()
        artworkNoArtClear()
    }

    /// Warms the thumbnail cache — and, for songs with no disk entry yet, the
    /// full pipeline that seeds it — at background priority. Used for
    /// scroll-ahead prefetch in list/grid views, which display bucketed
    /// thumbnails; warming full `artworkCacheDimension` decodes here (the old
    /// behaviour) churned ~5.5 MB decodes per row the visible cells never read.
    /// Skips songs already warmed; NSCache evicts as needed at capacity.
    ///
    /// `pixelSize` has no default — callers must pass the actual physical
    /// pixel size their cells render at (a mismatched default previously
    /// warmed a bucket no visible cell read, defeating the prefetch).
    func prefetch(songs: [Song], pixelSize: CGFloat) {
        Task(priority: .background) {
            for song in songs {
                guard thumbnail(for: song, pixelSize: pixelSize) == nil else { continue }
                _ = await loadThumbnail(for: song, pixelSize: pixelSize)
            }
        }
    }

    // MARK: - Thumbnails

    /// Pixel-size buckets thumbnails are rendered at, so one cached copy is
    /// shared by every row/grid size that maps into the same bucket. Requests
    /// larger than the biggest bucket fall through to the full-size pipeline.
    ///
    /// 192 covers every `SongRow` style (32–60pt) at @2x and @3x, so all list
    /// rows share ONE bucket. 384 covers 3-column grid cells; 768 covers
    /// 2-column grid cells and the 256pt album/folder grids at @3x (which
    /// would otherwise fall through to full ~5.5 MB decodes per visible cell).
    private static let thumbnailBuckets: [CGFloat] = [192, 384, 768]

    private func thumbnailBucket(forPixelSize pixelSize: CGFloat) -> CGFloat? {
        Self.thumbnailBuckets.first { $0 >= pixelSize }
    }

    private func thumbnailCacheKey(_ key: String, bucket: CGFloat) -> NSString {
        "\(key)#thumb\(Int(bucket))" as NSString
    }

    /// Synchronous, memory-only thumbnail lookup — the fast path views use to
    /// avoid a placeholder flash for artwork that's already been rendered.
    /// `pixelSize` is in physical pixels (point size × display scale). Falls
    /// back to downscaling a full-size image already resident in
    /// `memoryCache` (e.g. loaded for Now Playing) rather than reporting a
    /// miss — cheap relative to a disk read + decode, and avoids a
    /// placeholder flash for art the app already has decoded.
    /// Cache sizes from the core's per-iPhone budget (devprofile.rs). Only
    /// touches the caches when the size actually moved (a new limit makes
    /// NSCache re-check, and possibly evict, everything it holds).
    func applyDeviceBudget() {
        let mb = Int(deviceBudget().imageCacheMb)
        guard mb != appliedCacheMb else { return }
        appliedCacheMb = mb
        thumbnailCache.totalCostLimit = mb * 1024 * 1024
        memoryCache.totalCostLimit = max(24, mb * 2 / 5) * 1024 * 1024
    }

    private var appliedCacheMb = -1

    func thumbnail(for song: Song, pixelSize: CGFloat) -> UIImage? {
        let key = cacheKey(for: song)
        guard let bucket = thumbnailBucket(forPixelSize: pixelSize) else {
            return memoryCache.object(forKey: key as NSString)
        }
        return thumbnailFromCaches(key: key, bucket: bucket)
    }

    /// Async thumbnail load for list/grid cells. Downsamples straight from the
    /// disk-cache JPEG via ImageIO (never decodes the full-size image) off the
    /// main thread; only falls back to the full `loadArtwork` pipeline when no
    /// disk entry exists yet. `pixelSize` is in physical pixels.
    func loadThumbnail(for song: Song, pixelSize: CGFloat) async -> UIImage? {
        let key = cacheKey(for: song)
        guard let bucket = thumbnailBucket(forPixelSize: pixelSize) else {
            return await loadArtwork(for: song)
        }
        if let cached = thumbnailFromCaches(key: key, bucket: bucket) { return cached }

        // ImageIO returns nil for a missing/unreadable file, so there's no
        // need to `fileExists`-check first — this saves a stat per miss on
        // the scroll hot path.
        //
        // BUGFIX (reported: scrolling still jank/stutters through a large
        // library, confirmed in a screen recording as a continuous ragged
        // frame cadence during a fast flick through the Folders grid, not a
        // multi-hundred-ms freeze): this was `.userInitiated` — the highest
        // background QoS, scheduled with near-interactive urgency, directly
        // competing with the scroll view's own rendering for CPU time. Every
        // OTHER decode path in this file already uses `.utility` for exactly
        // this reason; this was the one spot that didn't, and it's the
        // highest-traffic one — a cell for every song scrolling into view
        // fires one of these. A fast fling through a grid surfaces half a
        // dozen-plus brand new cells at once, each spawning a `.userInitiated`
        // decode that fights the renderer for the same CPU cycles frame by
        // frame — exactly the shape of dropped-frame scroll jank, as opposed
        // to a dead stop. `.utility` is the same priority UIKit's own
        // prefetch APIs recommend for scroll-driven image decode for this
        // exact reason.
        // Caps how many of these run AT ONCE — see `DecodeConcurrencyLimiter`'s
        // doc comment for why priority alone (the fix above) wasn't enough
        // once the grid holds more simultaneous cells (3 columns): a burst
        // of new cells all requesting a decode in the same instant still
        // lands on the CPU all at once regardless of what priority they're
        // scheduled at.
        await thumbnailDecodeLimiter.acquire()
        defer { Task { await thumbnailDecodeLimiter.release() } }
        let thumbNS = Self.thumbNS(bucket)
        let legacyPath = diskPath(key: key)
        // 1. Ready-made bucket thumbnail from the persistent store (tiny file,
        //    no full-size decode); 2. downsample the stored full artwork and
        //    keep the result for next time.
        let thumb = await Task.detached(priority: .utility) { () -> UIImage? in
            if let p = blobCachePath(namespace: thumbNS, key: key),
               let t = ImageDownsampler.downsampled(at: URL(fileURLWithPath: p), fillingSide: bucket) {
                return t
            }
            let full = blobCachePath(namespace: Self.artNS, key: key).map(URL.init(fileURLWithPath:)) ?? legacyPath
            guard let t = ImageDownsampler.downsampled(at: full, fillingSide: bucket) else { return nil }
            Self.storeThumbnail(t, ns: thumbNS, key: key)
            return t
        }.value
        if let thumb {
            setThumbnailCache(thumb, forKey: thumbnailCacheKey(key, bucket: bucket))
            return thumb
        }

        // No disk entry yet — run the full pipeline (which seeds the disk
        // cache), then scale its result down to the bucket.
        guard let full = await loadArtwork(for: song) else { return nil }
        let thumb2 = ImageDownsampler.downscaled(full, fillingSide: bucket)
        setThumbnailCache(thumb2, forKey: thumbnailCacheKey(key, bucket: bucket))
        Task.detached(priority: .utility) { Self.storeThumbnail(thumb2, ns: thumbNS, key: key) }
        return thumb2
    }

    /// Shared fast path for both `thumbnail(for:)` and `loadThumbnail(for:)`:
    /// checks the bucketed cache, then falls back to downscaling a resident
    /// full-size image rather than reporting a miss.
    private func thumbnailFromCaches(key: String, bucket: CGFloat) -> UIImage? {
        let tKey = thumbnailCacheKey(key, bucket: bucket)
        if let cached = thumbnailCache.object(forKey: tKey) { return cached }
        guard let full = memoryCache.object(forKey: key as NSString) else { return nil }
        let thumb = ImageDownsampler.downscaled(full, fillingSide: bucket)
        setThumbnailCache(thumb, forKey: tKey)
        return thumb
    }

    private func setThumbnailCache(_ image: UIImage, forKey key: NSString) {
        let cost = Int(image.size.width * image.scale * image.size.height * image.scale * 4)
        thumbnailCache.setObject(image, forKey: key, cost: cost)
    }

    /// Drops every bucketed thumbnail derived from `key` — called when the
    /// full-size artwork under that key is replaced, so rows don't keep
    /// serving a stale rendition.
    private func invalidateThumbnails(forKey key: String) {
        for bucket in Self.thumbnailBuckets {
            thumbnailCache.removeObject(forKey: thumbnailCacheKey(key, bucket: bucket))
            blobCacheRemove(namespace: Self.thumbNS(bucket), key: key)
        }
    }

    // MARK: - Private Helpers

    private func cacheKey(for song: Song) -> String {
        song.artworkCacheKey ?? song.id
    }

    private func sanitizedKey(_ key: String) -> String {
        let illegal = CharacterSet(charactersIn: "/:\\*?\"<>|")
        return key.components(separatedBy: illegal).joined(separator: "_")
    }

    private func diskPath(key: String) -> URL {
        diskCacheURL.appendingPathComponent("\(sanitizedKey(key)).jpg")
    }

    // MARK: - Persistent store (rust/core/src/blobcache.rs)

    /// Full-size artwork and per-bucket thumbnails live in Lumisound's own
    /// cache store under Application Support: iOS never purges it (Caches
    /// is purged whenever storage runs low, which made artwork "reload"
    /// after relaunches), and each namespace is size-capped with
    /// least-recently-used eviction so it can't grow without bound.
    // "v2": whole-picture artwork (see cacheFormatVersion); the square-cropped
    // v1 namespaces are emptied once at launch.
    static let artNS = "artwork-v2"
    static func thumbNS(_ bucket: CGFloat) -> String { "thumb-v2-\(Int(bucket))" }
    private static let retiredNamespaces = ["artwork", "thumb192", "thumb384", "thumb768"]

    private static func configureBlobCache() {
        let support = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        let root = support.appendingPathComponent("LumiCache", isDirectory: true)
        var r = root
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try? r.setResourceValues(values)
        blobCacheConfigure(rootDir: root.path)
        let retiredKey = "artwork_store_v1_retired"
        if !UserDefaults.standard.bool(forKey: retiredKey) {
            for ns in retiredNamespaces { blobCacheClear(namespace: ns) }
            UserDefaults.standard.set(true, forKey: retiredKey)
        }
        blobCacheSetCap(namespace: artNS, maxBytes: 512 * 1024 * 1024)
        for b in thumbnailBuckets { blobCacheSetCap(namespace: thumbNS(b), maxBytes: 96 * 1024 * 1024) }
    }

    /// Every namespace this service keeps in the store.
    static var storeNamespaces: [String] { [artNS] + thumbnailBuckets.map(thumbNS) }

    /// (files, bytes) held in the persistent store (Cache Manager).
    static func storeStats() -> (files: Int, bytes: Int64) {
        _ = shared // configures the store
        return storeNamespaces.map { blobCacheStats(namespace: $0) }
            .reduce((0, 0)) { ($0.0 + Int($1.entries), $0.1 + Int64($1.bytes)) }
    }

    /// Empties the persistent artwork + thumbnail store.
    static func clearStore() {
        _ = shared
        for ns in storeNamespaces { blobCacheClear(namespace: ns) }
    }

    private static func storeThumbnail(_ image: UIImage, ns: String, key: String) {
        guard let data = image.jpegData(compressionQuality: 0.85) else { return }
        _ = blobCachePut(namespace: ns, key: key, data: data)
    }

    private func loadFromDisk(key: String) -> UIImage? {
        if let p = blobCachePath(namespace: Self.artNS, key: key),
           let data = FileManager.default.contents(atPath: p),
           let image = UIImage(data: data) {
            return image
        }
        // Older builds kept artwork in Caches: move a hit into the store.
        let path = diskPath(key: key)
        guard FileManager.default.fileExists(atPath: path.path),
              let data = try? Data(contentsOf: path),
              let image = UIImage(data: data)
        else { return nil }
        if blobCachePut(namespace: Self.artNS, key: key, data: data) {
            try? FileManager.default.removeItem(at: path)
        }
        return image
    }

    private func saveToDisk(image: UIImage, key: String) {
        let path = diskPath(key: key)
        guard let data = image.jpegData(compressionQuality: 0.92) else {
            appWarn("Artwork: saveToDisk encode failed for key \(key)", category: "artwork")
            return
        }
        if blobCachePut(namespace: Self.artNS, key: key, data: data) {
            try? FileManager.default.removeItem(at: path)
            return
        }
        do {
            try data.write(to: path, options: .atomic)
        } catch {
            appWarn("Artwork: saveToDisk write failed for key \(key): \(error)", category: "artwork")
        }
    }

    private func setMemoryCache(_ image: UIImage, forKey key: String) {
        // Cost in real pixels — `size` is in points, so ignoring `scale` would
        // undercount a @3x image's decoded footprint by 9× and let the cache
        // blow far past `totalCostLimit`.
        let cost = Int(image.size.width * image.scale * image.size.height * image.scale * 4)
        memoryCache.setObject(image, forKey: key as NSString, cost: cost)
    }

    private func resizedImage(_ image: UIImage, maxDimension: CGFloat) -> UIImage {
        // Letterbox trim, square crop, downscale + JPEG in the Rust core
        // (same rules as below, which remain the fallback).
        if let data = image.jpegData(compressionQuality: 0.95) ?? image.pngData(),
           let out = artworkProcessFull(imageData: data, maxShort: UInt32(max(16, maxDimension))),
           let processed = UIImage(data: out) {
            return processed
        }
        // 1) Trim solid letterbox/pillarbox bars (e.g. a 16:9 video frame padded
        //    into a 4:3 `hqdefault` YouTube thumbnail, which a plain square crop
        //    would otherwise keep — the "artwork still shows 16:9 with black
        //    bars" symptom). 2) center-crop the remaining content to a square so
        //    it fills the square frames used everywhere. Already-square art with
        //    no bars passes through both steps unchanged.
        // Whole picture: no square crop (the UI pans across what doesn't fit).
        let trimmed = trimmedLetterbox(image)
        // `ImageDownsampler.downscaled` works in real pixels (size × scale)
        // and renders at scale 1 — `UIImage.size` alone is in points, so a
        // scale-3 image measured against a pixel cap without this would slip
        // through at 3× the intended pixel count (e.g. MPMediaItemArtwork
        // returns screen-scale images).
        return ImageDownsampler.downscaled(trimmed, fillingSide: maxDimension)
    }

    /// Detects and crops away near-uniform horizontal (letterbox) and vertical
    /// (pillarbox) bars around an image's real content — the matte/black bars
    /// baked into padded thumbnails (e.g. a 16:9 still inside a 4:3
    /// `hqdefault.jpg`). Scans a small downsampled copy for speed, maps the
    /// content rect back to the original, and crops. Returns the original
    /// unchanged when no significant bars are found.
    private func trimmedLetterbox(_ image: UIImage) -> UIImage {
        guard let cg = image.cgImage else { return image }
        let origW = cg.width, origH = cg.height
        guard origW > 8, origH > 8 else { return image }

        // Downsample to a small buffer (max 64px on the long edge) for a cheap scan.
        let maxScan = 64
        let scale = min(1.0, Double(maxScan) / Double(max(origW, origH)))
        let sw = max(2, Int(Double(origW) * scale))
        let sh = max(2, Int(Double(origH) * scale))
        let bytesPerRow = sw * 4
        var buf = [UInt8](repeating: 0, count: bytesPerRow * sh)
        let colorSpace = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: &buf, width: sw, height: sh, bitsPerComponent: 8, bytesPerRow: bytesPerRow,
            space: colorSpace, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return image }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: sw, height: sh))

        // A row/column is a "bar" if every pixel is near-uniform AND close to the
        // corner color (the matte). Uniform: low spread from the line's first px.
        func brightness(_ i: Int) -> Int { Int(buf[i]) + Int(buf[i + 1]) + Int(buf[i + 2]) }
        let tol = 48  // per-channel-sum tolerance (~16/channel)

        func rowIsBar(_ y: Int) -> Bool {
            let base = y * bytesPerRow
            let ref = brightness(base)
            if ref > 170 * 3 { return false }  // bars are dark; skip bright rows
            for x in 0..<sw {
                if abs(brightness(base + x * 4) - ref) > tol { return false }
            }
            return true
        }
        func colIsBar(_ x: Int) -> Bool {
            let ref = brightness(x * 4)
            if ref > 170 * 3 { return false }
            for y in 0..<sh {
                if abs(brightness(y * bytesPerRow + x * 4) - ref) > tol { return false }
            }
            return true
        }

        var top = 0; while top < sh && rowIsBar(top) { top += 1 }
        var bottom = sh - 1; while bottom > top && rowIsBar(bottom) { bottom -= 1 }
        var left = 0; while left < sw && colIsBar(left) { left += 1 }
        var right = sw - 1; while right > left && colIsBar(right) { right -= 1 }

        let contentW = right - left + 1
        let contentH = bottom - top + 1
        // Ignore tiny trims (noise) — only act when a real bar (>4% of a side) exists.
        let trimmedX = (left + (sw - 1 - right))
        let trimmedY = (top + (sh - 1 - bottom))
        guard contentW > sw / 2, contentH > sh / 2,
              (trimmedY > sh / 25 || trimmedX > sw / 25) else { return image }

        // Map the content rect back to original pixel coordinates.
        let fx = Double(origW) / Double(sw)
        let fy = Double(origH) / Double(sh)
        let cropRect = CGRect(
            x: Double(left) * fx, y: Double(top) * fy,
            width: Double(contentW) * fx, height: Double(contentH) * fy
        ).integral
        guard let cropped = cg.cropping(to: cropRect) else { return image }
        return UIImage(cgImage: cropped, scale: image.scale, orientation: image.imageOrientation)
    }

    // MARK: - Fetch methods

    private func fetchMediaLibraryArtwork(persistentID: UInt64) async -> UIImage? {
        let cacheKey = NSNumber(value: persistentID)
        if let cached = mediaQueryCache.object(forKey: cacheKey) {
            return cached.size == .zero ? nil : cached
        }

        let raw = await Task.detached(priority: .utility) {
            let predicate = MPMediaPropertyPredicate(
                value: NSNumber(value: persistentID),
                forProperty: MPMediaItemPropertyPersistentID
            )
            let query = MPMediaQuery()
            query.addFilterPredicate(predicate)
            guard let item = query.items?.first else { return nil as UIImage? }
            return item.artwork?.image(at: CGSize(width: Self.artworkCacheDimension, height: Self.artworkCacheDimension))
        }.value

        // MPMediaItemArtwork interprets the requested size in points and returns
        // a screen-scale image — cap it to real pixels like every other source.
        let image = raw.map { resizedImage($0, maxDimension: Self.artworkCacheDimension) }
        // Cost in real pixels, matching `setMemoryCache` — otherwise every
        // entry defaults to cost 0 and `totalCostLimit` never triggers
        // eviction; only `countLimit` would bound this cache.
        let cost = image.map { Int($0.size.width * $0.scale * $0.size.height * $0.scale * 4) } ?? 0
        mediaQueryCache.setObject(image ?? noArtworkSentinel, forKey: cacheKey, cost: cost)
        return image
    }

    func fetchRemoteImage(url: URL, headers: [String: String]? = nil) async -> UIImage? {
        var req = URLRequest(url: url)
        headers?.forEach { req.setValue($1, forHTTPHeaderField: $0) }
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await Core.data(for: req)
        } catch {
            appWarn("Artwork: fetchRemoteImage request failed for \(url.absoluteString): \(error.localizedDescription)", category: "artwork")
            return nil
        }
        guard (response as? HTTPURLResponse)?.statusCode == 200 else {
            appWarn(
                "Artwork: fetchRemoteImage got HTTP \((response as? HTTPURLResponse)?.statusCode ?? -1) for \(url.absoluteString)",
                category: "artwork"
            )
            return nil
        }
        guard let image = UIImage(data: data) else {
            appWarn("Artwork: fetchRemoteImage got 200 but undecodable data (\(data.count) bytes) for \(url.absoluteString)", category: "artwork")
            return nil
        }
        return image
    }

    /// Embedded artwork through AVFoundation, for the few files the core's
    /// tag reader (lofty) can't parse. Local files only.
    private func fetchAVFoundationArtwork(url: URL) async -> UIImage? {
        await Task.detached(priority: .utility) {
            let asset = AVURLAsset(url: url)
            if let commonMetadata = try? await asset.load(.commonMetadata) {
                for item in commonMetadata where item.commonKey == .commonKeyArtwork {
                    if let data = try? await item.load(.dataValue), let image = UIImage(data: data) { return image }
                }
            }
            if let allMeta = try? await asset.load(.metadata) {
                for item in allMeta {
                    guard let id = item.identifier?.rawValue.lowercased(),
                          id.contains("artwork") || id.contains("covr") || id.contains("apic") || id.contains("picture") else { continue }
                    if let data = try? await item.load(.dataValue), data.count > 500, let image = UIImage(data: data) { return image }
                }
            }
            return nil as UIImage?
        }.value
    }

    /// Extracts the first frame of a video file as a thumbnail.
    /// Uses the modern async `image(at:)` API on iOS 16+ with sync fallback.
    private func extractVideoFrame(url: URL) async -> UIImage? {
        guard let url = StreamCache.localURL(for: url) else { return nil }
        return await Task.detached(priority: .utility) {
            let asset = AVURLAsset(url: url)
            let generator = AVAssetImageGenerator(asset: asset)
            generator.appliesPreferredTrackTransform = true
            generator.maximumSize = CGSize(width: Self.artworkCacheDimension, height: Self.artworkCacheDimension)
            let time = CMTime(seconds: 1, preferredTimescale: 600)

            if #available(iOS 16, *) {
                if let result = try? await generator.image(at: time) {
                    return UIImage(cgImage: result.image)
                }
            } else {
                if let cgImage = try? generator.copyCGImage(at: time, actualTime: nil) {
                    return UIImage(cgImage: cgImage)
                }
            }
            return nil as UIImage?
        }.value
    }

}
