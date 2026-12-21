import SwiftUI
import MediaPlayer

// MARK: - Song sort order

/// Backs `SongsTab`'s sort-chip row — persisted via `@AppStorage` so the
/// chosen order survives relaunches, same as `library_songs_columns`. The
/// Library toolbar's sort menu writes the same `library_songs_sort` key, so
/// the chips and the menu are one setting.
enum SongSortOrder: String {
    case title
    case artist
    case dateAdded
    case playCount
    case duration

    static let allCases: [SongSortOrder] = [.title, .artist, .dateAdded, .playCount, .duration]

    var label: String {
        switch self {
        case .title:     return "Title"
        case .artist:    return "Artist"
        case .dateAdded: return "Recently Added"
        case .playCount: return "Most Played"
        case .duration:  return "Duration"
        }
    }

    var icon: String {
        switch self {
        case .title:     return "textformat"
        case .artist:    return "person.fill"
        case .dateAdded: return "clock.fill"
        case .playCount: return "flame.fill"
        case .duration:  return "timer"
        }
    }
}

// MARK: - Songs Tab

struct SongsTab: View {
    let songs: [Song]
    @Binding var searchText: String
    @Binding var showAddMusic: Bool
    @Binding var isSelecting: Bool
    @Binding var selectedSongIDs: Set<String>
    @EnvironmentObject private var player: AudioPlayerManager
    @EnvironmentObject private var library: LibraryManager

    private func toggleSelection(_ song: Song) {
        if selectedSongIDs.contains(song.id) {
            selectedSongIDs.remove(song.id)
        } else {
            selectedSongIDs.insert(song.id)
        }
    }

    @AppStorage("library_songs_columns") private var songColumns: Int = 1
    /// Tracks whether the entrance animation has already fired for the current song list.
    @State private var didAnimateEntrance: Bool = false

    /// Persisted sort order — a horizontally-scrollable chip row (see
    /// `statsAndSortHeader`) rather than a hidden sort menu, matching the pattern
    /// Spotify's 2026 "Your Library" redesign moved to: sort/filter controls
    /// surfaced as chips directly above the list instead of buried behind a
    /// single button.
    @AppStorage("library_songs_sort") private var sortOrderRaw: String = SongSortOrder.title.rawValue
    private var sortOrder: SongSortOrder { SongSortOrder(rawValue: sortOrderRaw) ?? .title }

    /// Logic hook the active theme preset can set (`hooks.pin_favorites_first`
    /// in the preset — see `Services/PresetEngine.swift`): when on,
    /// favorited songs float to the top of whatever `sortOrder` is chosen,
    /// keeping that order stable within each of the two groups.
    @AppStorage("lua_pin_favorites_first") private var pinFavoritesFirst: Bool = false

    /// `songs`, sorted per `sortOrder` — every place `songs` used to be
    /// rendered/played/shuffled/prefetched now goes through this instead, so
    /// "Play" starts from the top of whatever order is currently showing.
    ///
    /// Backed by `sortedSongsCache` (recomputed only when a real dependency
    /// changes — see `recomputeSortedSongs`/the `.onChange` modifiers on
    /// `body`), not derived inline. This is referenced from ~8 separate
    /// places across this view's several computed subviews (the action
    /// header, both the list and grid bodies, prefetch bounds, entrance-
    /// animation triggers, …) — as a plain computed property recomputing a
    /// full O(n log n) sort (plus, with "Most Played" selected, two
    /// `PlayHistoryStore` lookups per comparison) EVERY time any of those
    /// read it, a single `body` evaluation for a several-thousand-song
    /// library was paying for the same sort many times over, on every
    /// render — including every keystroke while the search field above is
    /// focused. Caching cuts that to one recompute per actual change.
    ///
    /// `sortedSongsCache` is `nil` (not `[]`) until the first `.onAppear`
    /// populates it — falling straight back to a live compute in that gap
    /// (rather than showing an empty list) matters because the very first
    /// `body` evaluation renders the list/grid content synchronously, before
    /// any `.onAppear`/`.onChange` modifier has had a chance to run.
    ///
    /// Falls back to `songs` as passed in (already in the Library's order),
    /// not a fresh sort: the body reads this ~8 times, so a sorting fallback
    /// meant ~8 full sorts on the first frame.
    ///
    /// A cache whose size doesn't match `songs` is stale (the tab can mount
    /// while the library is still loading, cache an empty sort, and the
    /// debounced recompute lands later): show `songs` until it catches up,
    /// never an empty list under a "24 songs" header (seen 2026-12-21).
    private var sortedSongs: [Song] {
        if let cache = sortedSongsCache, cache.count == songs.count { return cache }
        return songs
    }

    @State private var sortedSongsCache: [Song]? = nil
    @State private var recomputeDebounceTask: Task<Void, Never>?

    /// Synchronous — only for the first appearance, so the list opens in its
    /// final order without a visible reshuffle.
    ///
    /// Wrapped in `MainThreadActivity.measure` (unlike the background path
    /// below) because this one actually runs ON the main actor: a full
    /// O(n log n) sort plus an O(n) index/alpha-section rebuild over
    /// `songs`, synchronously, every time this view is freshly mounted —
    /// which per the `.searchable` note on `body` is EVERY switch between
    /// Library's Songs/Albums/Artists/Genres/Folders sub-tabs, not just
    /// first launch. Unconfirmed whether this is a measurable contributor
    /// to the Library-tab hangs telemetry keeps showing (no prior
    /// instrumentation existed here to say either way, which is the gap
    /// this closes) — left as the deliberate synchronous tradeoff described
    /// above rather than also moved off-main, since doing so would bring
    /// back the visible reshuffle-on-open this was written to avoid.
    private func recomputeSortedSongs() {
        MainThreadActivity.measure("songsTab.recomputeSync") {
            applyLayout(Self.buildLayout(from: layoutInputs()))
        }
    }

    /// Everything after the first appearance: the sort, index and sections
    /// are built off the main thread and swapped in when ready.
    private func recomputeSortedSongsInBackground(after delay: UInt64 = 0) {
        recomputeDebounceTask?.cancel()
        recomputeDebounceTask = Task {
            if delay > 0 {
                try? await Task.sleep(nanoseconds: delay)
                guard !Task.isCancelled else { return }
            }
            let inputs = layoutInputs()
            let layout = await Task.detached(priority: .userInitiated) {
                Self.buildLayout(from: inputs)
            }.value
            guard !Task.isCancelled else { return }
            applyLayout(layout)
        }
    }

    /// Debounced entry point for `songs` changing — used ONLY for that
    /// trigger (see the `.onChange(of: songs)` below), not the others, which
    /// are single deliberate user actions (change sort order, toggle pin-
    /// favorites) that should recompute immediately for responsiveness.
    /// `songs` itself changes once per song as the library grows/shrinks
    /// (e.g. several downloads landing within a couple seconds of each
    /// other), and this is an O(n log n) sort PLUS a full index-cache
    /// rebuild over the whole library on every single increment — undebounced,
    /// a burst repeatedly restarted that full recompute before the previous
    /// one even finished rendering, which is what "the Songs tab freaks out"
    /// during/after a batch of downloads landing turned out to be (confirmed
    /// via a screen recording's frame-diff timeline showing the same pattern
    /// as the Home hub's identical `allSongs.count`-driven storm).
    private func scheduleRecompute() {
        recomputeSortedSongsInBackground(after: 400_000_000)
    }

    private struct LayoutInputs {
        let songs: [Song]
        let order: SongSortOrder
        let history: [String: PlayHistoryEntry]
        /// Favourite song IDs when "pin favourites first" is on, else nil.
        let pinnedIDs: Set<String>?
    }

    private struct Layout {
        let sorted: [Song]
        let index: [String: Int]
        let sections: [(letter: String, songs: [Song])]
    }

    /// Snapshots what the sort needs on the main thread (the play history
    /// and favourites live on main-actor objects), so `buildLayout` can run
    /// anywhere.
    private func layoutInputs() -> LayoutInputs {
        LayoutInputs(
            songs: songs,
            order: sortOrder,
            history: sortOrder == .playCount ? PlayHistoryStore.shared.entries : [:],
            pinnedIDs: pinFavoritesFirst
                ? Set(songs.lazy.filter { library.isFavorite(songID: $0.id) }.map(\.id))
                : nil
        )
    }

    private func applyLayout(_ layout: Layout) {
        sortedSongsCache = layout.sorted
        songIndexCache = layout.index
        alphaSectionsCache = layout.sections
    }

    nonisolated private static func buildLayout(from inputs: LayoutInputs) -> Layout {
        let songs = inputs.songs
        let base: [Song]
        switch inputs.order {
        case .title:
            base = songs.sortedByDisplayName()
        case .artist:
            base = songs.sorted { $0.artistName.localizedCaseInsensitiveCompare($1.artistName) == .orderedAscending }
        case .dateAdded:
            base = songs.sorted { ($0.dateAdded ?? .distantPast) > ($1.dateAdded ?? .distantPast) }
        case .playCount:
            let history = inputs.history
            base = songs.sorted { (history[$0.id]?.playCount ?? 0) > (history[$1.id]?.playCount ?? 0) }
        case .duration:
            base = songs.sorted { $0.duration > $1.duration }
        }

        // Pinned favourites first, keeping `base`'s order within each group
        // (a filter+filter split, not a sort, so it's stable).
        let sorted: [Song]
        if let pinned = inputs.pinnedIDs {
            sorted = base.filter { pinned.contains($0.id) } + base.filter { !pinned.contains($0.id) }
        } else {
            sorted = base
        }

        var index: [String: Int] = [:]
        index.reserveCapacity(sorted.count)
        for (i, song) in sorted.enumerated() { index[song.id] = i }

        let sections: [(letter: String, songs: [Song])]
        switch inputs.order {
        case .title:  sections = alphabeticalSections(of: sorted) { $0.displayName }
        case .artist: sections = alphabeticalSections(of: sorted) { $0.artistName }
        default:      sections = []
        }
        return Layout(sorted: sorted, index: index, sections: sections)
    }

    private var gridColumns: [GridItem] {
        Array(repeating: GridItem(.flexible(), spacing: 12), count: songColumns)
    }

    /// Physical pixel size to prefetch artwork thumbnails at for whichever
    /// layout (`List` rows vs. grid cells) is currently showing — must match
    /// what `ArtworkThumbnail` actually requests, or the prefetched bucket
    /// goes unread and scrolling still shows a placeholder flash.
    private var prefetchPixelSize: CGFloat {
        songColumns == 1 ? 192 : 768
    }

    /// The Songs header (2026-12-21 revamp). It scrolls away with the list
    /// instead of staying pinned over a third of the screen, and holds every
    /// control the tab has: Play and Shuffle, one Sort menu (the chip row
    /// and the toolbar's sort menu were the same setting twice) and the
    /// list/grid layout switch (it used to crowd the top bar).
    private var songsHeader: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(alignment: .center, spacing: 12) {
                VStack(alignment: .leading, spacing: 3) {
                    Text("\(songs.count.formatted()) song\(songs.count == 1 ? "" : "s")")
                        .font(.system(size: 28, weight: .heavy, design: .rounded))
                        .foregroundStyle(AppTheme.textPrimary)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                    Text("\(libraryDurationText) of music")
                        .font(.subheadline.weight(.medium))
                        .foregroundStyle(AppTheme.textSecondary)
                }
                Spacer(minLength: 8)
                Button {
                    player.setQueue(sortedSongs.smartShuffled(), startIndex: 0, autoplay: true)
                } label: {
                    Image(systemName: "shuffle")
                        .font(.system(size: 18, weight: .bold))
                        .foregroundStyle(AppTheme.textPrimary)
                        .frame(width: 50, height: 50)
                        .styleAwareMaterial(.ultraThinMaterial, in: Circle())
                        .overlay(Circle().stroke(.white.opacity(0.15), lineWidth: 1))
                }
                .accessibilityLabel("Shuffle all songs")
                .accessibilityIdentifier("songs.shuffle")
                Button {
                    player.setQueue(sortedSongs, startIndex: 0, autoplay: true)
                } label: {
                    Image(systemName: "play.fill")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundStyle(.white)
                        .frame(width: 58, height: 58)
                        .background(AppTheme.dynamicAccentGradient, in: Circle())
                        .shadowBehind(Circle(), opacity: 0.35, radius: 10, y: 5)
                }
                .accessibilityLabel("Play all songs")
                .accessibilityIdentifier("songs.play")
            }
            .buttonStyle(PressableButtonStyle())

            HStack(spacing: 10) {
                LumiMenu {
                    ForEach(SongSortOrder.allCases, id: \.self) { order in
                        Button {
                            withAnimation(LumiMotion.fade(0.2)) { sortOrderRaw = order.rawValue }
                        } label: {
                            Label(order.label, systemImage: order.icon)
                            if sortOrder == order { Image(systemName: "checkmark") }
                        }
                    }
                } label: {
                    HStack(spacing: 6) {
                        Image(systemName: sortOrder.icon).font(.caption.weight(.bold))
                        Text(sortOrder.label).font(.subheadline.weight(.semibold)).lineLimit(1)
                        Image(systemName: "chevron.down").font(.caption2.weight(.bold))
                    }
                    .foregroundStyle(AppTheme.textPrimary)
                    .padding(.horizontal, 14)
                    .padding(.vertical, 9)
                    .background(Capsule().fill(Color.white.opacity(0.08)))
                    .overlay(Capsule().stroke(AppTheme.dynamicAccent.opacity(0.35), lineWidth: 1))
                }
                .accessibilityLabel("Sort: \(sortOrder.label)")
                .accessibilityIdentifier("songs.sort")
                Spacer(minLength: 0)
                layoutSwitch
            }
        }
        .padding(18)
        .background {
            HeroArtworkBackdrop(song: sortedSongs.first, height: 220)
                .opacity(0.9)
        }
        .clipShape(RoundedRectangle(cornerRadius: 26, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 26, style: .continuous).stroke(Color.white.opacity(0.07), lineWidth: 1))
        .padding(.horizontal, 16)
        .padding(.top, 6)
        .padding(.bottom, 6)
    }

    /// List / 2 / 3 columns, as one capsule.
    private var layoutSwitch: some View {
        HStack(spacing: 2) {
            ForEach([(1, "list.bullet", "List"), (2, "square.grid.2x2", "Two columns"), (3, "square.grid.3x3", "Three columns")], id: \.0) { cols, icon, label in
                Button {
                    withAnimation(LumiMotion.fade(0.18)) { songColumns = cols }
                } label: {
                    Image(systemName: icon)
                        .font(.system(size: 14, weight: .bold))
                        .foregroundStyle(songColumns == cols ? .white : AppTheme.textSecondary)
                        .frame(width: 38, height: 32)
                        .background(Capsule().fill(songColumns == cols ? AppTheme.dynamicAccent : .clear))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(label)
                .accessibilityAddTraits(songColumns == cols ? .isSelected : [])
            }
        }
        .padding(3)
        .background(Capsule().fill(Color.white.opacity(0.08)))
    }

    /// "18h 32m" alone — split out of the old combined stats string now that
    /// the song count has its own chip.
    private var libraryDurationText: String {
        let totalSeconds = songs.reduce(0.0) { $0 + $1.duration }
        let hours = Int(totalSeconds) / 3600
        let minutes = (Int(totalSeconds) % 3600) / 60
        return hours > 0 ? "\(hours)h \(minutes)m" : "\(minutes)m"
    }

    /// Alphabetical sections (only meaningful for the Title/Artist sort
    /// orders — Recently Added/Most Played/Duration have no letter to index
    /// by) — shared by the sectioned list and its index rail so both are
    /// always built from the identical grouping.
    ///
    /// Backed by `alphaSectionsCache` (recomputed only in `recomputeSortedSongs`,
    /// same as `sortedSongsCache`) rather than derived live — this was a plain
    /// computed property doing its own O(n) grouping pass over the whole
    /// library, read from 4 separate call sites in `body` (`showsIndexRail`
    /// alone reads it once, plus the list content and the rail each read it
    /// again) — 4 redundant full-library regroups on EVERY body evaluation,
    /// which for `@EnvironmentObject player`-driven re-renders means on every
    /// playback position tick, not just when the song list actually changes.
    /// Confirmed via user report as the dominant Songs-tab-specific lag on an
    /// iPhone 13 with a 3,000+ song library.
    private var alphaSections: [(letter: String, songs: [Song])] { alphaSectionsCache }
    /// The sections cover exactly the songs on screen (see `sortedSongs`).
    private var alphaSectionsCurrent: Bool { alphaSectionsCache.reduce(0) { $0 + $1.songs.count } == songs.count }
    @State private var alphaSectionsCache: [(letter: String, songs: [Song])] = []

    private var showsIndexRail: Bool { !alphaSectionsCache.isEmpty && alphaSectionsCurrent && songColumns == 1 && sortedSongs.count > 20 }

    /// Flat song id → position in `sortedSongs`, recomputed alongside
    /// `sortedSongsCache`. The sectioned list still needs prefetch/stagger
    /// timing keyed on a song's position in the OVERALL order (not its
    /// position within just its own letter section), and re-deriving that
    /// with `sortedSongs.firstIndex(of:)` per row would be an O(n) scan for
    /// every one of n rows on every appearance — this is the O(1) lookup
    /// that avoids turning a 1,000-song library into an O(n²) render.
    @State private var songIndexCache: [String: Int] = [:]


    @ViewBuilder
    private func songRowContent(_ song: Song, flatIndex: Int) -> some View {
        Button {
            if isSelecting {
                toggleSelection(song)
            } else {
                player.play(song: song, in: sortedSongs, uiSource: "library_songs")
            }
        } label: {
            HStack(spacing: 12) {
                if isSelecting {
                    Image(systemName: selectedSongIDs.contains(song.id) ? "checkmark.circle.fill" : "circle")
                        .font(.system(size: 20))
                        .foregroundStyle(
                            selectedSongIDs.contains(song.id)
                                ? AppTheme.dynamicAccent
                                : AppTheme.textSecondary
                        )
                        .transition(.scale.combined(with: .opacity))
                        .animation(LumiMotion.snap, value: selectedSongIDs)
                }
                SongRow(song: song, isCurrent: player.currentSong?.id == song.id)
            }
            // Room for the A–Z rail, so it never sits on the durations.
            .padding(.trailing, showsIndexRail ? 18 : 0)
            .animation(LumiMotion.fade(0.15), value: isSelecting)
        }
        .buttonStyle(.plain)
        .listRowBackground(Color.clear)
        // Fast one-handed actions alongside the existing long-press
        // context menu (SongContextMenuContent, via SongRow) — 2026's
        // expected pattern per current gesture-UX research is swipe
        // actions with distinct semantics/tint per edge, not everything
        // buried behind a single long-press menu.
        .swipeActions(edge: .leading, allowsFullSwipe: true) {
            Button {
                library.toggleFavorite(songID: song.id)
            } label: {
                let isFav = library.isFavorite(songID: song.id)
                Label(isFav ? "Unfavorite" : "Favorite", systemImage: isFav ? "heart.slash.fill" : "heart.fill")
            }
            .tint(AppTheme.dynamicAccent)
        }
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            Button {
                player.insertNext(song: song)
            } label: {
                Label("Play Next", systemImage: "text.insert")
            }
            .tint(AppTheme.success)
        }
        // Staggered entrance: first 20 rows slide in from the left
        .modifier(StaggeredSlideInModifier(
            index: flatIndex,
            maxIndex: 19,
            didAnimate: didAnimateEntrance
        ))
        // Windowed artwork prefetch: the initial onAppear below
        // only warms the first 30 — fine at the top of a 1,100-song
        // library, useless once the user scrolls past row 200.
        // `List` only calls onAppear for rows that actually become
        // visible, so this stays cheap (and `prefetch` itself skips
        // anything already cached) while keeping artwork ready a
        // little ahead of and behind wherever the user is scrolling.
        .onAppear {
            // Widened ahead/behind window when the active
            // theme preset's `flags.aggressive_prefetch` is on
            // (see PresetFeatureFlags) — trades some extra network/
            // decode work for artwork being ready further in
            // advance of fast scrolling.
            let behind = PresetFeatureFlags.aggressivePrefetch ? 16 : 8
            let ahead = PresetFeatureFlags.aggressivePrefetch ? 48 : 24
            let lower = max(0, flatIndex - behind)
            let upper = min(sortedSongs.count, flatIndex + ahead)
            guard lower < upper else { return }
            ArtworkService.shared.prefetch(songs: Array(sortedSongs[lower..<upper]), pixelSize: 192)
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            // Content — list or grid (the header scrolls with it)
            Group {
                if songColumns == 1 {
                    ScrollViewReader { proxy in
                        List {
                                if !songs.isEmpty {
                                    songsHeader
                                        .listRowInsets(EdgeInsets())
                                        .listRowBackground(Color.clear)
                                        .listRowSeparator(.hidden)
                                }
                                if songs.isEmpty {
                                    EmptyLibraryView(
                                        isScanning: library.isScanning,
                                        onAddMusic: { showAddMusic = true }
                                    )
                                    .listRowBackground(Color.clear)
                                } else if showsIndexRail {
                                    // Sectioned-by-letter path — only taken for
                                    // Title/Artist sort with enough songs to make
                                    // an index worth having (see `showsIndexRail`).
                                    ForEach(alphaSections, id: \.letter) { section in
                                        Section {
                                            ForEach(section.songs) { song in
                                                songRowContent(song, flatIndex: songIndexCache[song.id] ?? 0)
                                            }
                                        } header: {
                                            HStack(spacing: 10) {
                                                Text(section.letter)
                                                    .font(.system(.title3, design: .rounded).weight(.heavy))
                                                    .foregroundStyle(AppTheme.dynamicAccent)
                                                Text("\(section.songs.count)")
                                                    .font(.caption.weight(.bold).monospacedDigit())
                                                    .foregroundStyle(AppTheme.textSecondary)
                                                Rectangle().fill(AppTheme.textSecondary.opacity(0.15)).frame(height: 1)
                                            }
                                            .padding(.trailing, 22)
                                            .id(section.letter)
                                        }
                                    }
                                } else {
                                    // Index from `songIndexCache`: `Array(sortedSongs.enumerated())`
                                    // copied the whole library (thousands of songs) into a
                                    // new array on every body pass of this tab.
                                    ForEach(sortedSongs) { song in
                                        songRowContent(song, flatIndex: songIndexCache[song.id] ?? 0)
                                    }
                                }
                            }
                            .listStyle(.plain)
                            .scrollContentBackground(.hidden)
                            .onAppear {
                                guard !didAnimateEntrance else { return }
                                didAnimateEntrance = true
                            }
                            .onChange(of: sortedSongs.first?.id) { _ in
                                // Re-trigger entrance animation when the song list changes substantially
                                didAnimateEntrance = false
                                DispatchQueue.main.asyncAfter(deadline: .now() + 0.05) {
                                    didAnimateEntrance = true
                                }
                            }
                            .overlay(alignment: .trailing) {
                                if showsIndexRail {
                                    AlphabetIndexRail(letters: alphaSections.map(\.letter)) { letter in
                                        withAnimation(LumiMotion.fade(0.15)) {
                                            proxy.scrollTo(letter, anchor: .top)
                                        }
                                    }
                                    .padding(.trailing, 2)
                                }
                            }
                    }
                } else {
                    ScrollView {
                        if songs.isEmpty {
                            EmptyLibraryView(
                                isScanning: library.isScanning,
                                onAddMusic: { showAddMusic = true }
                            )
                            .padding(.top, 60)
                        } else {
                            songsHeader
                            // More breathing room and a heavier per-tile shadow
                            // than the old grid (column count is still the
                            // user's own 1/2/3 toggle, unchanged) so this reads
                            // as a deliberate "card wall" instead of a denser
                            // version of the list.
                            LazyVGrid(columns: gridColumns, spacing: 20) {
                                ForEach(sortedSongs) { song in
                                    Button {
                                        player.play(song: song, in: sortedSongs, uiSource: "library_songs")
                                    } label: {
                                        SongGridCell(song: song, isCurrent: player.currentSong?.id == song.id)
                                            .shadowBehind(RoundedRectangle(cornerRadius: 10, style: .continuous))
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                            .padding(.horizontal, 16)
                            .padding(.top, 10)
                            // Extra clearance below the last row — a plain
                            // ScrollView's grid content was settling close
                            // enough to the MiniPlayerBar + tab bar that the
                            // last row could still peek through their
                            // translucent material while scrolling.
                            .padding(.bottom, 190)
                        }
                    }
                    .background(Color.clear.ignoresSafeArea())
                }
            }
        }
        // Keeps `sortedSongsCache` (see `sortedSongs`) current — every
        // modifier below that reads `sortedSongs` relies on one of these
        // having already run first, which holds true here since SwiftUI
        // fires same-event `.onAppear`/`.onChange` modifiers on one view in
        // the order they're attached.
        .onAppear {
            if sortedSongsCache == nil {
                recomputeSortedSongs()
            } else {
                recomputeSortedSongsInBackground()
            }
        }
        .onChange(of: songs) { _ in scheduleRecompute() }
        .onChange(of: sortOrderRaw) { _ in recomputeSortedSongsInBackground() }
        .onChange(of: pinFavoritesFirst) { _ in recomputeSortedSongsInBackground() }
        .onChange(of: library.favoriteSongIDs) { _ in
            // Only reorders anything when favourites are pinned.
            if pinFavoritesFirst { recomputeSortedSongsInBackground() }
        }
        .onAppear {
            // Warm the first 30 songs' artwork at background priority so
            // rows/cells have images ready before the user scrolls to them.
            ArtworkService.shared.prefetch(songs: Array(sortedSongs.prefix(30)), pixelSize: prefetchPixelSize)
        }
        .onChange(of: songs.count) { _ in
            // A different number of songs always gets a fresh sort (the
            // debounced `songs` recompute can be cancelled by later changes).
            scheduleRecompute()
            // Re-trigger prefetch when the song list grows (e.g. after a scan).
            ArtworkService.shared.prefetch(songs: Array(sortedSongs.prefix(30)), pixelSize: prefetchPixelSize)
        }
        // NOTE: `.searchable` used to live here, but this view is
        // mounted/torn down every time the user switches the Library's
        // internal Songs/Albums/Artists/Genres/Folders tab, while the
        // `UISearchController` SwiftUI creates for `.searchable` is owned by
        // the enclosing `NavigationStack`, not by this view's lifecycle.
        // Tearing SongsTab down mid-presentation could leave that search
        // controller's full-screen dimming/obscuring view stuck in the
        // window hierarchy, silently swallowing every subsequent touch —
        // including taps on the app-level `CustomTabBar` — which is exactly
        // the "select Songs, then every tab is unresponsive" bug. Moved to
        // LibraryView's `NavigationStack` root (a stable view that's never
        // torn down) so the search controller is created once and just
        // toggles visibility per sub-tab instead of remounting. See
        // LibraryView.swift's `.searchable` call.
    }
}
// MARK: - Empty Library State (Songs tab)

private struct EmptyLibraryView: View {
    let isScanning: Bool
    let onAddMusic: () -> Void

    var body: some View {
        VStack(spacing: 20) {
            Image(systemName: isScanning ? "waveform" : "music.note.list")
                .font(.system(size: 56, weight: .medium))
                .foregroundStyle(AppTheme.dynamicAccent)

            Text(isScanning ? "Scanning…" : "No music yet")
                .font(.title2.weight(.bold))
                .foregroundStyle(AppTheme.textPrimary)

            if !isScanning {
                Text("Add music from your Files app or connect via USB")
                    .font(.subheadline)
                    .foregroundStyle(AppTheme.textSecondary)
                    .multilineTextAlignment(.center)
                    .padding(.horizontal)

                Button {
                    onAddMusic()
                } label: {
                    Label("Add Music", systemImage: "plus.circle.fill")
                        .font(.headline)
                        .frame(maxWidth: .infinity)
                }
                .buttonStyle(.borderedProminent)
                .tint(AppTheme.dynamicAccent)
                .padding(.horizontal, 32)
            }
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 60)
    }
}
// MARK: - StaggeredSlideInModifier

/// Slides a view in from the left with a per-index delay, capped at `maxIndex`.
/// Once `didAnimate` flips to true the animation fires once and the view
/// settles in its final position.
private struct StaggeredSlideInModifier: ViewModifier {
    let index: Int
    let maxIndex: Int
    let didAnimate: Bool

    private var cappedIndex: Int { min(index, maxIndex) }
    private var delay: Double { Double(cappedIndex) * 0.03 }

    func body(content: Content) -> some View {
        content
            .opacity(didAnimate ? 1 : 0)
            .offset(x: didAnimate ? 0 : -30)
            .animation(
                didAnimate
                    ? LumiMotion.settle.delay(delay)
                    : .none,
                value: didAnimate
            )
    }
}
