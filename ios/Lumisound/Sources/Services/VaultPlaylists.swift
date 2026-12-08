import Foundation

/// Private Vault playlists (core extras.rs `vault_set_playlist`). While the
/// vault is closed they are taken out of `LibraryManager.playlists`, so no
/// list, menu, widget, search or Siri result shows them, and kept here.
/// Saving (`PersistenceService.savePlaylists`) and account sync always use
/// every playlist (`LibraryManager.everyPlaylist`), so closing the vault
/// never looks like a deletion to the disk or the server.
final class VaultPlaylistStash: @unchecked Sendable {
    static let shared = VaultPlaylistStash()
    private let lock = NSLock()
    private var hidden: [Playlist] = []
    private init() {}

    var items: [Playlist] {
        lock.lock(); defer { lock.unlock() }
        return hidden
    }

    /// `playlists` plus the hidden ones it doesn't already contain.
    func merged(with playlists: [Playlist]) -> [Playlist] {
        let stash = items
        guard !stash.isEmpty else { return playlists }
        let ids = Set(playlists.map(\.id))
        return playlists + stash.filter { !ids.contains($0.id) }
    }

    /// Keeps the vault's playlists here while the vault is closed and
    /// returns the ones to show.
    func split(_ all: [Playlist]) -> [Playlist] {
        let open = vaultIsOpen()
        var visible: [Playlist] = []
        var stash: [Playlist] = []
        for p in all {
            if !open && vaultPlaylistContains(playlistId: p.id.uuidString) { stash.append(p) } else { visible.append(p) }
        }
        lock.lock()
        hidden = stash
        lock.unlock()
        return visible
    }

    /// A song changed id (converted, merged, brought back from the cloud):
    /// hidden playlists follow it too.
    func rekey(from old: String, to new: String) {
        guard old != new else { return }
        lock.lock()
        for i in hidden.indices where hidden[i].songIDs.contains(old) {
            hidden[i].songIDs = hidden[i].songIDs.map { $0 == old ? new : $0 }
        }
        lock.unlock()
    }
}

extension LibraryManager {
    /// Every playlist, the vault's hidden ones included.
    var everyPlaylist: [Playlist] { VaultPlaylistStash.shared.merged(with: playlists) }

    /// Shows or hides the vault's playlists to match the vault.
    func applyVaultToPlaylists() {
        let visible = VaultPlaylistStash.shared.split(everyPlaylist)
        if visible.map(\.id) != playlists.map(\.id) { playlists = visible }
    }

    /// Replaces the whole set (sync): the vault's are kept aside again.
    func setEveryPlaylist(_ all: [Playlist]) {
        playlists = VaultPlaylistStash.shared.split(all)
        persistence.savePlaylists(playlists)
    }
}

/// Opening / closing the Private Vault and moving playlists in and out.
@MainActor
enum VaultControl {
    static func setOpen(_ open: Bool) {
        vaultSetOpen(open: open)
        guard let lib = LibraryManager.shared else { return }
        lib.applyVaultToPlaylists()
        lib.rebuildAllSongs()
    }

    static func setPlaylist(_ id: UUID, hidden: Bool) {
        vaultSetPlaylist(playlistId: id.uuidString, hidden: hidden)
        guard let lib = LibraryManager.shared else { return }
        lib.applyVaultToPlaylists()
        lib.persistence.savePlaylists(lib.playlists)
    }

    /// The vault's playlists (only while it's open: closed, they're hidden).
    static func playlists(in lib: LibraryManager) -> [Playlist] {
        lib.everyPlaylist.filter { vaultPlaylistContains(playlistId: $0.id.uuidString) }
    }
}
