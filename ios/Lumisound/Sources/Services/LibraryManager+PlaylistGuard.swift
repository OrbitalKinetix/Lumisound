import Foundation

// Playlist lock and Playlist History (core playlist_history.rs). Every
// edit of a playlist's songs goes through `playlistEditAllowed` first and
// `playlistEdited` after.
extension LibraryManager {

    /// False (with a toast) when the playlist is locked.
    func playlistEditAllowed(_ index: Int) -> Bool {
        let p = playlists[index]
        if playlistIsLocked(playlistId: p.id.uuidString) {
            ToastCenter.shared.show("\"\(p.name)\" is locked. Unlock it to make changes.", category: .warning, icon: "lock.fill")
            return false
        }
        // First edit ever: keep how it was so it can be restored.
        if playlistHistoryList(playlistId: p.id.uuidString).isEmpty {
            playlistHistoryRecord(playlistId: p.id.uuidString, name: p.name, songIds: p.songIDs, reason: "Before changes")
        }
        return true
    }

    func playlistEdited(_ index: Int, reason: String) {
        let p = playlists[index]
        playlistHistoryRecord(playlistId: p.id.uuidString, name: p.name, songIds: p.songIDs, reason: reason)
    }

    /// Restore a playlist to one of its saved versions.
    func restorePlaylistVersion(playlistID: UUID, versionID: String) {
        guard let index = playlists.firstIndex(where: { $0.id == playlistID }),
              let ids = playlistHistorySongs(playlistId: playlistID.uuidString, versionId: versionID) else { return }
        guard playlistEditAllowed(index) else { return }
        playlists[index].songIDs = ids
        if let name = playlistHistoryName(playlistId: playlistID.uuidString, versionId: versionID), !name.isEmpty {
            playlists[index].name = name
        }
        persistence.savePlaylists(playlists)
        playlistEdited(index, reason: "Restored")
        ToastCenter.shared.show("Restored \"\(playlists[index].name)\"", category: .success, icon: "clock.arrow.circlepath")
    }

    /// Add songs without a toast per song (downloads, imports). Skips songs
    /// already there; respects the playlist lock.
    func appendToPlaylist(ids: [String], playlistID: UUID, reason: String) {
        guard let index = playlists.firstIndex(where: { $0.id == playlistID }) else { return }
        let new = ids.filter { !playlists[index].songIDs.contains($0) }
        guard !new.isEmpty, playlistEditAllowed(index) else { return }
        playlists[index].songIDs.append(contentsOf: new)
        persistence.savePlaylists(playlists)
        playlistEdited(index, reason: reason)
    }
}
