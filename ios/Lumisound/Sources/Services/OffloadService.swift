import Foundation

/// Smart Offload (core offload.rs decides what goes): removes the phone's
/// copy of songs that are safely in the cloud library and haven't been
/// played for a while, keeping them in playlists and favourites; "Bring
/// back" downloads them again to the same place, so nothing has to be
/// re-added.
@MainActor
final class OffloadService: ObservableObject {
    static let shared = OffloadService()
    @Published private(set) var busy = false
    @Published private(set) var lastPlan: OffloadPlan?
    @Published private(set) var status = ""
    private init() {}

    private var docs: URL? { FileManager.default.urls(for: .documentDirectory, in: .userDomainMask).first }

    /// Songs on this iPhone with their sizes and play history.
    private func candidates() -> [OffloadSong] {
        guard let lib = LibraryManager.shared else { return [] }
        let history = PlayHistoryStore.shared
        return lib.importedSongs.compactMap { s in
            guard let url = s.url, url.isFileURL, ScanCacheService.documentsRelativePath(for: url) != nil else { return nil }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map { UInt64($0) } ?? 0
            return OffloadSong(id: s.id, path: url.path, sizeBytes: size,
                               lastPlayed: history.lastPlayedAt(for: s.id)?.timeIntervalSince1970,
                               dateAdded: s.dateAdded?.timeIntervalSince1970,
                               favorite: lib.favoriteSongIDs.contains(s.id))
        }
    }

    private func cloudTracks() async -> [UserMusicTrack] {
        guard let streaming = StreamingService.shared, let token = AccountService.shared?.token else { return [] }
        if streaming.userMusicTracks.isEmpty { await streaming.fetchUserMusic(token: token) }
        return streaming.userMusicTracks
    }

    func plan() async -> OffloadPlan? {
        let cloud = await cloudTracks()
        guard !cloud.isEmpty else { status = "Sign in and back up songs to the cloud first."; return nil }
        let p = offloadPlan(songs: candidates(), cloudNames: cloud.map(\.filename), settings: offloadSettings(), now: Date().timeIntervalSince1970)
        lastPlan = p
        return p
    }

    /// Remove the phone's copy of the planned songs.
    func offloadNow() async {
        guard !busy, let lib = LibraryManager.shared else { return }
        busy = true
        defer { busy = false }
        guard let p = await plan(), !p.songIds.isEmpty else { status = "Nothing to offload right now."; return }
        let byID = Dictionary(lib.importedSongs.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        var done: [String] = [], sizes: [UInt64] = []
        for id in p.songIds {
            guard let url = byID[id]?.url, url.isFileURL, AudioPlayerManager.shared?.currentSong?.id != id else { continue }
            let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map { UInt64($0) } ?? 0
            do {
                try FileManager.default.removeItem(at: url)
                done.append(id); sizes.append(size)
            } catch {
                appWarn("Offload: couldn't remove \(url.lastPathComponent): \(error.localizedDescription)", category: "library")
            }
        }
        offloadRecord(songIds: done, sizes: sizes)
        // Playlists and favourites keep the ids, so the songs come back in place.
        lib.importedSongs.removeAll { done.contains($0.id) }
        lib.rebuildAllSongs()
        let gb = Double(sizes.reduce(0, +)) / 1_000_000_000
        status = "Offloaded \(done.count) songs, \(String(format: "%.1f", gb)) GB freed. They're in your Cloud Library."
        ToastCenter.shared.show(status, category: .success, icon: "icloud.and.arrow.up")
    }

    /// Download offloaded songs back to where they were.
    func bringBack(limit: Int = .max) async {
        guard !busy, let docs, let streaming = StreamingService.shared, let token = AccountService.shared?.token else { return }
        busy = true
        defer { busy = false }
        let cloud = await cloudTracks()
        func stem(_ name: String) -> String {
            var n = (name as NSString).lastPathComponent.lowercased()
            for ext in ["lms", "lms3"] where n.hasSuffix("." + ext) { n = String(n.dropLast(ext.count + 1)) }
            return (n as NSString).deletingPathExtension
        }
        let cloudByStem = Dictionary(cloud.map { (stem($0.filename), $0) }, uniquingKeysWith: { a, _ in a })
        var restored = 0
        for key in offloadOffloadedIds().prefix(limit) {
            guard key.hasPrefix("local:") else { offloadRestored(songId: key); continue }
            let rel = String(key.dropFirst("local:".count))
            guard let track = cloudByStem[stem(rel)], let src = streaming.userMusicStreamURL(for: track, token: token) else { continue }
            var req = URLRequest(url: src)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.timeoutInterval = 300
            guard let (tmp, resp) = try? await URLSession.shared.download(for: req),
                  (resp as? HTTPURLResponse)?.statusCode == 200 else { continue }
            // Same name as before when the cloud copy has it, so the song id
            // (and every playlist entry) is unchanged.
            let dir = docs.appendingPathComponent((rel as NSString).deletingLastPathComponent, isDirectory: true)
            let sameName = (rel as NSString).lastPathComponent.lowercased() == track.filename.lowercased()
            let dest = sameName ? docs.appendingPathComponent(rel) : dir.appendingPathComponent(track.filename)
            try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
            try? FileManager.default.removeItem(at: dest)
            do {
                try FileManager.default.moveItem(at: tmp, to: dest)
            } catch { continue }
            if !sameName, let newRel = ScanCacheService.documentsRelativePath(for: dest) {
                LibraryManager.shared?.rekeySong(from: key, to: "local:\(newRel)")
            }
            offloadRestored(songId: key)
            restored += 1
        }
        LibraryManager.shared?.scanLocalDocuments()
        status = restored == 0 ? "Nothing came back. Check your connection." : "Brought back \(restored) songs."
        ToastCenter.shared.show(status, category: restored == 0 ? .warning : .success, icon: "icloud.and.arrow.down")
    }
}

extension LibraryManager {
    /// A song's file got a new name: move its playlist entries, favourite
    /// and play history to the new id.
    func rekeySong(from old: String, to new: String) {
        guard old != new else { return }
        for i in playlists.indices where playlists[i].songIDs.contains(old) {
            playlists[i].songIDs = playlists[i].songIDs.map { $0 == old ? new : $0 }
        }
        VaultPlaylistStash.shared.rekey(from: old, to: new)
        persistence.savePlaylists(playlists)
        if favoriteSongIDs.remove(old) != nil {
            favoriteSongIDs.insert(new)
            persistence.saveFavorites(favoriteSongIDs)
        }
        PlayHistoryStore.shared.rekey(from: old, to: new)
    }
}
