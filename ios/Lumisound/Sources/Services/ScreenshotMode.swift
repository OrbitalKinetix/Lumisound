import Foundation

// MARK: - Screenshot mode
//
// Only used by the screenshot workflow (.github/workflows/screenshots-ios.yml
// and Lumisound/UITests/ScreenshotTests.swift). That workflow copies a
// generated demo library into the simulator's Documents folder and launches
// the app with `-LumisoundScreenshotMode`. With the flag set:
//   - `seed` gives the demo tracks listening history, favorites, two
//     playlists and a paused track, so Home's shelves have something to show.
//   - `LumisoundApp` skips launch work that would change the demo files or
//     cover the screen: the exclusive-extension conversion loop, the corrupt
//     and duplicate scanners (which can delete files), online metadata
//     re-enrichment, the notification permission prompt and the update check.
// Without the flag none of this runs.
enum ScreenshotMode {
    static let launchArgument = "-LumisoundScreenshotMode"
    static let isActive = ProcessInfo.processInfo.arguments.contains(launchArgument)

    /// `-LumisoundCalmMotion` (UI tests only, with screenshot mode): looping
    /// animations tick at 2 fps instead of 60 (see `LumiMotion.fps`). CI's
    /// Intel simulators render in software, and 60 fps loops kept the main
    /// thread too busy to answer XCUITest queries, which then timed out.
    static let calmMotion = isActive && ProcessInfo.processInfo.arguments.contains("-LumisoundCalmMotion")

    /// `-LumisoundScreenshotLibraryTab Albums` opens Library on that tab
    /// (a `LibraryTab` raw value). The screenshot test relaunches with this
    /// instead of tapping through the library's horizontally scrolling tab
    /// row, which UI tests couldn't reliably scroll or tap.
    static var initialLibraryTab: LibraryTab? {
        guard isActive,
              let raw = UserDefaults.standard.string(forKey: "LumisoundScreenshotLibraryTab")
        else { return nil }
        return LibraryTab(rawValue: raw)
    }

    /// `-LumisoundScreenshotTool downloads` opens that Toolbox screen once the
    /// launch screen is gone (see `ToolboxPage` for the names).
    static var initialToolPage: String? {
        guard isActive, let raw = UserDefaults.standard.string(forKey: "LumisoundScreenshotTool"), !raw.isEmpty else { return nil }
        return raw
    }

    /// The interaction sweep signs in the dedicated test account fresh on
    /// every launch, from LUMI_TEST_USER / LUMI_TEST_PASSWORD (GitHub secrets
    /// the workflow passes as TEST_RUNNER_ variables; never printed). Does
    /// nothing outside screenshot mode, or without both values.
    @MainActor
    static func signInTestAccount(_ account: AccountService) async {
        let env = ProcessInfo.processInfo.environment
        guard isActive, let user = env["LUMI_TEST_USER"], let pass = env["LUMI_TEST_PASSWORD"],
              !user.isEmpty, !pass.isEmpty else { return }
        // Signed in with a usable token already. An unsigned simulator build
        // can't keep the token in the Keychain between launches, so a cached
        // account with no token signs in again.
        if account.isLoggedIn, account.token != nil { return }
        // The simulator's network isn't always up at launch ("error sending
        // request" on the first login, 2026-12-22), so try a few times.
        for attempt in 0..<5 {
            await account.login(username: user, password: pass, deviceName: "UI sweep")
            if account.isLoggedIn, account.token != nil { return }
            try? await Task.sleep(nanoseconds: UInt64(3 + attempt * 3) * 1_000_000_000)
        }
    }

    /// Waits for the initial Documents scan to settle, then seeds. Safe to
    /// run on every launch: history merges keep the larger count and later
    /// date, favorites are a set union, and playlists are matched by name.
    @MainActor
    static func seed(library: LibraryManager, player: AudioPlayerManager) async {
        var lastCount = -1
        var stableTicks = 0
        for _ in 0..<120 {
            try? await Task.sleep(nanoseconds: 500_000_000)
            let count = library.allSongs.count
            stableTicks = (count > 0 && count == lastCount && !library.isScanning) ? stableTicks + 1 : 0
            lastCount = count
            if stableTicks >= 4 { break }
        }

        // Sorted so every run seeds the same songs the same way.
        let songs = library.allSongs.sorted { $0.title < $1.title }
        guard !songs.isEmpty else {
            appWarn("ScreenshotMode: no songs found to seed", category: "general")
            return
        }

        let now = Date()
        var history: [String: PlayHistoryEntry] = [:]
        for (index, song) in songs.enumerated() {
            switch index {
            case 0..<8:
                // Played today → Jump Back In, Recently Played, On Repeat.
                history[song.id] = PlayHistoryEntry(
                    playCount: 30 - index * 3,
                    lastPlayedAt: now.addingTimeInterval(-Double(index + 1) * 20 * 60)
                )
            case 8..<16:
                // Earlier this week → This Week recap.
                history[song.id] = PlayHistoryEntry(
                    playCount: 14 - (index - 8),
                    lastPlayedAt: now.addingTimeInterval(-Double(index - 6) * 86_400 * 0.7)
                )
            case 16..<22:
                history[song.id] = PlayHistoryEntry(
                    playCount: 3,
                    lastPlayedAt: now.addingTimeInterval(-Double(index + 4) * 86_400)
                )
            default:
                // Never played. Favorites among these become Forgotten Favorites.
                break
            }
        }
        PlayHistoryStore.shared.mergeFromSync(history)

        let favoriteIDs = Set(stride(from: 1, to: songs.count, by: 3).map { songs[$0].id })
        if !favoriteIDs.isSubset(of: library.favoriteSongIDs) {
            library.favoriteSongIDs.formUnion(favoriteIDs)
            library.persistence.saveFavorites(library.favoriteSongIDs)
        }

        // Signed in as the test account: let its first sync bring the
        // account's playlists down before adding the demo ones, or every
        // fresh simulator uploaded another copy of each (16 on Home by
        // 2026-12-22).
        let env = ProcessInfo.processInfo.environment
        if !(env["LUMI_TEST_USER"] ?? "").isEmpty, let account = AccountService.shared {
            var sawSync = false
            for _ in 0..<90 {   // up to 45 s
                if account.isSyncing { sawSync = true }
                if account.isLoggedIn, account.token != nil, sawSync, !account.isSyncing { break }
                try? await Task.sleep(nanoseconds: 500_000_000)
            }
        }
        let existingNames = Set(library.playlists.map(\.name))
        let demoPlaylists: [(name: String, songs: [Song])] = [
            ("Late Night Drive", Array(songs.prefix(8))),
            ("Focus Flow", Array(songs.suffix(8))),
        ]
        for playlist in demoPlaylists where !existingNames.contains(playlist.name) {
            library.createPlaylist(name: playlist.name, songIDs: playlist.songs.map(\.id))
        }

        // A loaded-but-paused track: fills Now Playing and shows Home's Resume card.
        if player.currentSong == nil {
            player.setQueue(Array(songs.prefix(8)), startIndex: 0, autoplay: false)
            player.savePlaybackState()
        }

        appLog("ScreenshotMode: seeded \(history.count) play histories, \(favoriteIDs.count) favorites", category: "general")
    }
}
