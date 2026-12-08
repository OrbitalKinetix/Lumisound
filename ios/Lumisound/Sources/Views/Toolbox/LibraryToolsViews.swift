import SwiftUI

// MARK: - Library filters

struct LibraryFilterView: View {
    @EnvironmentObject private var library: LibraryManager
    @State private var filter = LibFilter(sources: [], qualities: [], formats: [], lock: nil, location: nil, neverPlayed: false, addedWithinDays: 0, minRating: 0)
    @State private var facets: LibFacets?
    @State private var resultIDs: [String] = []
    @State private var loading = true

    private var input: [LibFilterSong] {
        library.allSongs.map {
            LibFilterSong(id: $0.id, path: $0.corePath, sourceTrackId: $0.sourceTrackID, appleMusic: $0.persistentID != nil && $0.url?.isFileURL != true,
                          dateAdded: $0.dateAdded?.timeIntervalSince1970)
        }
    }

    private var results: [Song] { resultIDs.compactMap { library.songsByID[$0] } }

    var body: some View {
        LKPage(title: "Filter Library", icon: "line.3.horizontal.decrease.circle", tint: .cyan) {
            if loading && facets == nil {
                ProgressView("Reading your library…").frame(maxWidth: .infinity).padding(30)
            } else if let f = facets {
                chips("Source", f.sources.map { ($0.value, "\($0.value.capitalized) \($0.count)") }, selected: Set(filter.sources)) { v in toggle(&filter.sources, v) }
                chips("Quality", f.qualities.map { ($0.value, "\($0.value.capitalized) \($0.count)") }, selected: Set(filter.qualities.map(Self.tierName))) { v in
                    if let t = Self.tier(v) { toggle(&filter.qualities, t) }
                }
                chips("Format", f.formats.map { ($0.value, "\($0.value.uppercased()) \($0.count)") }, selected: Set(filter.formats)) { v in toggle(&filter.formats, v) }
                chips("More", [
                    ("locked", "Locked \(f.locked)"), ("unlocked", "Not locked \(f.unlocked)"),
                    ("device", "On iPhone \(f.onDevice)"), ("cloud", "Cloud only \(f.cloudOnly)"),
                    ("never", "Never played \(f.neverPlayed)"), ("week", "Added this week \(f.addedThisWeek)"), ("rated", "Rated 4★+"),
                ], selected: moreSelected) { v in toggleMore(v) }
                LKCard(title: "\(results.count) songs") {
                    ForEach(results.prefix(300)) { s in
                        Button { AudioPlayerManager.shared?.play(song: s, in: results, uiSource: "library_filter") } label: {
                            LKRow(icon: "music.note", tint: .cyan, title: s.title, subtitle: s.artistName, chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                    }
                }
                if !results.isEmpty {
                    LKPrimaryButton(title: "Save as playlist", icon: "music.note.list", prominent: false) {
                        let p = library.createPlaylist(name: "Filtered \(Date().formatted(date: .abbreviated, time: .omitted))", songIDs: resultIDs)
                        ToastCenter.shared.show("Created \"\(p.name)\"", category: .success)
                    }
                }
            }
        }
        .task { await refresh(facetsToo: true) }
        .onChange(of: filter) { _, _ in Task { await refresh(facetsToo: false) } }
    }

    private var moreSelected: Set<String> {
        var s = Set<String>()
        if filter.lock == .locked { s.insert("locked") }
        if filter.lock == .unlocked { s.insert("unlocked") }
        if filter.location == .onDevice { s.insert("device") }
        if filter.location == .cloudOnly { s.insert("cloud") }
        if filter.neverPlayed { s.insert("never") }
        if filter.addedWithinDays == 7 { s.insert("week") }
        if filter.minRating >= 4 { s.insert("rated") }
        return s
    }

    private func toggleMore(_ v: String) {
        switch v {
        case "locked": filter.lock = filter.lock == .locked ? nil : .locked
        case "unlocked": filter.lock = filter.lock == .unlocked ? nil : .unlocked
        case "device": filter.location = filter.location == .onDevice ? nil : .onDevice
        case "cloud": filter.location = filter.location == .cloudOnly ? nil : .cloudOnly
        case "never": filter.neverPlayed.toggle()
        case "week": filter.addedWithinDays = filter.addedWithinDays == 7 ? 0 : 7
        case "rated": filter.minRating = filter.minRating >= 4 ? 0 : 4
        default: break
        }
    }

    private func toggle<T: Equatable>(_ list: inout [T], _ v: T) {
        if let i = list.firstIndex(of: v) { list.remove(at: i) } else { list.append(v) }
    }

    private func refresh(facetsToo: Bool) async {
        loading = true
        let songs = input, f = filter
        let (ids, fc) = await Task.detached(priority: .userInitiated) {
            (libraryFilter(songs: songs, filter: f), facetsToo ? libraryFacets(songs: songs) : nil)
        }.value
        resultIDs = ids
        if let fc { facets = fc }
        loading = false
    }

    @ViewBuilder
    private func chips(_ title: String, _ items: [(String, String)], selected: Set<String>, tap: @escaping (String) -> Void) -> some View {
        if !items.isEmpty {
            VStack(alignment: .leading, spacing: 6) {
                LKSectionTitle(title)
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(items, id: \.0) { v, label in
                            Button { tap(v) } label: { LKChip(title: label, selected: selected.contains(v), tint: .cyan) }
                                .buttonStyle(.plain)
                        }
                    }
                }
            }
        }
    }

    static func tierName(_ t: QualityTier) -> String {
        switch t {
        case .premium: "premium"
        case .lossless: "lossless"
        case .high: "high"
        case .standard: "standard"
        case .low: "low"
        case .unknown: "unknown"
        }
    }

    static func tier(_ s: String) -> QualityTier? {
        [QualityTier.premium, .lossless, .high, .standard, .low, .unknown].first { tierName($0) == s }
    }
}

// MARK: - Batch tag editor

struct BatchTagEditorView: View {
    @EnvironmentObject private var library: LibraryManager
    @State private var songIDs: [String] = []
    @State private var picking = false
    @State private var title = ""
    @State private var artist = ""
    @State private var album = ""
    @State private var genre = ""
    @State private var year = ""
    @State private var track = ""
    @State private var artworkURL: String?
    @State private var suggestions: [TagSuggestion] = []
    @State private var looking = false
    @State private var saving = false
    /// Also retag the copies in the Cloud Library (signed in only).
    @AppStorage("tag_editor_also_cloud") private var alsoCloud = true

    private var songs: [Song] { songIDs.compactMap { library.songsByID[$0] } }
    private var signedIn: Bool { AccountService.shared?.isLoggedIn == true }
    private var single: Bool { songs.count == 1 }

    var body: some View {
        LKPage(title: "Tag Editor", subtitle: "Change tags for one song or many at once. Empty fields stay as they are.", icon: "tag", tint: .orange) {
            LKCard(title: songs.isEmpty ? nil : "\(songs.count) song\(single ? "" : "s")") {
                ForEach(songs.prefix(5)) { s in Text("\(s.title) — \(s.artistName)").font(.footnote).lineLimit(1) }
                if songs.count > 5 { Text("and \(songs.count - 5) more").font(.footnote).foregroundStyle(.secondary) }
                Button(songs.isEmpty ? "Choose songs" : "Change songs") { picking = true }.font(.footnote.weight(.semibold))
            }
            if !songs.isEmpty {
                LKCard {
                    if single {
                        LKField(placeholder: "Title", text: $title)
                    }
                    LKField(placeholder: "Artist", text: $artist)
                    LKField(placeholder: "Album", text: $album)
                    LKField(placeholder: "Genre", text: $genre)
                    HStack {
                        LKField(placeholder: "Year", text: $year)
                        if single { LKField(placeholder: "Track #", text: $track) }
                    }
                    if let artworkURL {
                        HStack {
                            Thumb(url: artworkURL, size: 48)
                            Text("New cover art").font(.footnote)
                            Spacer()
                            Button("Remove") { self.artworkURL = nil }.font(.footnote)
                        }
                    }
                }
                LKPrimaryButton(title: looking ? "Asking MusicBrainz…" : "Suggest from MusicBrainz", icon: "sparkle.magnifyingglass", prominent: false, busy: looking) {
                    Task { await suggest() }
                }
                if !suggestions.isEmpty {
                    LKCard(title: "Suggestions") {
                        ForEach(Array(suggestions.enumerated()), id: \.offset) { _, s in
                            Button { apply(s) } label: {
                                LKRow(icon: "checkmark.seal", tint: .green, title: "\(s.title) — \(s.artist)",
                                      subtitle: [s.album, s.year].compactMap { $0 }.joined(separator: " · "), value: "\(Int(s.score))%", chevron: false)
                            }
                            .buttonStyle(LKRowLinkStyle())
                        }
                    }
                }
                if signedIn {
                    LKCard(footer: "Your other devices and the web player see the new tags too. Cover art changes stay on this iPhone.") {
                        LKToggle(icon: "icloud", tint: .blue, title: "Also update the Cloud Library copy", isOn: $alsoCloud)
                    }
                }
                LKPrimaryButton(title: "Save tags", icon: "checkmark", busy: saving) { Task { await save() } }
            }
        }
        .sheet(isPresented: $picking) {
            NavigationStack { SongPickerView(title: "Choose songs") { ids in songIDs = ids; prefill() } }
        }
    }

    private func prefill() {
        suggestions = []
        artworkURL = nil
        guard let first = songs.first else { return }
        title = single ? first.title : ""
        let same = { (k: KeyPath<Song, String>) -> String in Set(songs.map { $0[keyPath: k] }).count == 1 ? first[keyPath: k] : "" }
        artist = same(\.artist); album = same(\.album); genre = same(\.genre); year = same(\.year)
        track = single && first.trackNumber > 0 ? "\(first.trackNumber)" : ""
    }

    private func suggest() async {
        guard let first = songs.first else { return }
        looking = true
        suggestions = await tagSuggestions(title: single ? title : first.title, artist: artist.isEmpty ? first.artistName : artist)
        looking = false
        if suggestions.isEmpty { ToastCenter.shared.show("No matches on MusicBrainz", category: .info) }
    }

    private func apply(_ s: TagSuggestion) {
        if single { title = s.title; track = s.trackNumber.map(String.init) ?? track }
        artist = s.artist
        album = s.album ?? album
        year = s.year ?? year
        genre = s.genre.map { $0.capitalized } ?? genre
        artworkURL = s.artworkUrl
    }

    private func save() async {
        let paths = songs.compactMap(\.corePath)
        let cloud = signedIn && alsoCloud
        guard !paths.isEmpty || cloud else {
            ToastCenter.shared.show("Only songs saved on this iPhone can be tagged", category: .warning)
            return
        }
        saving = true
        defer { saving = false }
        let tags = TrackTags(title: title, artist: artist, album: album, genre: genre, year: year, trackNumber: UInt32(track),
                             sourceTrackId: nil, thumbnailUrl: nil)
        var result = TagBatchResult(written: 0, failed: [])
        if !paths.isEmpty {
            result = await Task.detached(priority: .userInitiated) { tagsWriteBatch(paths: paths, tags: tags) }.value
            if let artworkURL, let url = URL(string: artworkURL), let (data, _) = try? await URLSession.shared.data(from: url) {
                let art = await Task.detached(priority: .userInitiated) { tagsWriteArtwork(paths: paths, image: data) }.value
                result.failed += art.failed
            }
            library.scanLocalDocuments()
        }
        var cloudWritten: UInt32 = 0
        if cloud, let streaming = StreamingService.shared, let token = AccountService.shared?.token {
            if streaming.userMusicTracks.isEmpty { await streaming.fetchUserMusic(token: token) }
            let names = tagsCloudTargets(localIds: songs.map(\.id), cloudNames: streaming.userMusicTracks.map(\.filename)).compactMap { $0 }
            if !names.isEmpty {
                let r = await tagsWriteCloud(filenames: names, tags: tags)
                cloudWritten = r.written
                result.failed += r.failed
                await streaming.fetchUserMusic(token: token)
            }
        }
        let cloudNote = cloudWritten > 0 ? " (\(cloudWritten) in the cloud too)" : ""
        if result.failed.isEmpty {
            let n = max(result.written, cloudWritten)
            ToastCenter.shared.show("Saved tags for \(n) song\(n == 1 ? "" : "s")\(cloudNote)", category: .success, icon: "tag")
        } else {
            ToastCenter.shared.show("Saved \(result.written)\(cloudNote), \(result.failed.count) couldn't be changed: \(result.failed[0])", category: .warning)
        }
    }
}

// MARK: - Flow Sort

struct FlowSortPickerView: View {
    @EnvironmentObject private var library: LibraryManager

    var body: some View {
        LKPage(title: "Flow Sort", subtitle: "Reorder a playlist so each song leads smoothly into the next: tempo, key and energy.", icon: "point.topleft.down.to.point.bottomright.curvepath", tint: .indigo) {
            LKCard {
                ForEach(library.playlists) { p in
                    LKLink(icon: "music.note.list", tint: .indigo, title: p.name, value: "\(p.songIDs.count)") { FlowSortView(playlistID: p.id) }
                }
            }
        }
    }
}

struct FlowSortView: View {
    let playlistID: UUID
    @EnvironmentObject private var library: LibraryManager
    @State private var shape: FlowShape = .arc
    @State private var result: FlowResult?
    @State private var analysing = 0
    @State private var total = 0

    private var playlist: Playlist? { library.playlists.first { $0.id == playlistID } }

    var body: some View {
        LKPage(title: playlist?.name ?? "Flow Sort", showsHero: false) {
            LKSegmented(options: [(FlowShape.arc, "Build & cool"), (.rise, "Keep rising"), (.smooth, "Smoothest")], selection: $shape, tint: .indigo)
            if analysing < total {
                LKCard(title: "Listening to songs \(analysing) of \(total)") { ProgressView(value: Double(analysing), total: Double(max(total, 1))) }
            } else if let r = result {
                LKGrid {
                    LKStat(value: String(format: "%.0f%%", r.smoothnessBefore * 100), label: "Smooth now", icon: "waveform.path", tint: .gray)
                    LKStat(value: String(format: "%.0f%%", r.smoothnessAfter * 100), label: "After Flow Sort", icon: "waveform.path.ecg", tint: .indigo)
                }
                LKCard(title: "New order") {
                    ForEach(Array(r.order.enumerated()), id: \.offset) { i, id in
                        if let s = library.songsByID[id] {
                            LKRow(icon: "\(min(i + 1, 50)).circle", tint: .indigo, title: s.title, subtitle: s.artistName, chevron: false)
                        }
                    }
                }
                LKPrimaryButton(title: "Use this order", icon: "checkmark", tint: .indigo) {
                    library.reorderSongs(in: playlistID, to: r.order)
                    ToastCenter.shared.show("Playlist reordered. Undo it from Playlist History.", category: .success)
                }
            }
        }
        .task(id: shape) { await run() }
    }

    private func run() async {
        guard let p = playlist else { return }
        let songs = p.songIDs.compactMap { library.songsByID[$0] }
        total = songs.count
        analysing = 0
        var flow: [FlowSong] = []
        for s in songs {
            var insights: SongInsights?
            if let path = s.corePath {
                insights = songInsightsCached(path: path)
                if insights == nil {
                    insights = await Task.detached(priority: .utility) { songInsights(path: path, cacheDir: CoreAudio.unlockDir) }.value
                }
            }
            let curve = insights?.energyCurve ?? []
            let energy: Double? = curve.isEmpty ? nil : Double(curve.reduce(0, +)) / Double(curve.count)
            flow.append(FlowSong(id: s.id, bpm: s.bpm ?? insights?.bpm, key: insights?.camelot ?? insights?.key, energy: energy))
            analysing += 1
        }
        let sh = shape
        result = await Task.detached(priority: .userInitiated) { flowSort(songs: flow, shape: sh) }.value
    }
}

// MARK: - Playlist history & lock

struct PlaylistHistoryPickerView: View {
    @EnvironmentObject private var library: LibraryManager

    var body: some View {
        LKPage(title: "Playlist History", subtitle: "Every change to a playlist is kept, so you can go back. Locked playlists can't be changed by accident.", icon: "clock.arrow.circlepath", tint: .brown) {
            LKCard {
                ForEach(library.playlists) { p in
                    LKLink(icon: playlistIsLocked(playlistId: p.id.uuidString) ? "lock.fill" : "music.note.list", tint: .brown, title: p.name,
                           value: "\(playlistHistoryList(playlistId: p.id.uuidString).count)") { PlaylistHistoryView(playlistID: p.id) }
                }
            }
        }
    }
}

struct PlaylistHistoryView: View {
    let playlistID: UUID
    @EnvironmentObject private var library: LibraryManager
    @State private var versions: [PlaylistVersion] = []
    @State private var locked = false

    private var playlist: Playlist? { library.playlists.first { $0.id == playlistID } }

    var body: some View {
        LKPage(title: playlist?.name ?? "History", showsHero: false) {
            LKCard {
                LKToggle(icon: "lock", tint: .red, title: "Lock this playlist", subtitle: "No adding, removing, reordering or deleting", isOn: $locked)
            }
            if versions.isEmpty {
                LKEmpty(icon: "clock", title: "No changes yet", message: "Changes show up here from now on.")
            } else {
                LKCard(title: "Versions") {
                    ForEach(Array(versions.enumerated()), id: \.element.id) { i, v in
                        HStack {
                            VStack(alignment: .leading, spacing: 2) {
                                Text(v.reason).font(.subheadline)
                                Text("\(Date(timeIntervalSince1970: v.at).formatted(date: .abbreviated, time: .shortened)) · \(v.songCount) songs\(changeText(v))")
                                    .font(.caption).foregroundStyle(.secondary)
                            }
                            Spacer()
                            if i == 0 {
                                LKPill(text: "Now", tint: .green)
                            } else {
                                Button("Restore") { library.restorePlaylistVersion(playlistID: playlistID, versionID: v.id); reload() }
                                    .font(.footnote.weight(.semibold))
                                    .disabled(locked)
                            }
                        }
                        .padding(.vertical, 4)
                    }
                }
            }
        }
        .onAppear(perform: reload)
        .onChange(of: locked) { _, v in playlistLockSet(playlistId: playlistID.uuidString, locked: v) }
    }

    private func reload() {
        versions = playlistHistoryList(playlistId: playlistID.uuidString)
        locked = playlistIsLocked(playlistId: playlistID.uuidString)
    }

    private func changeText(_ v: PlaylistVersion) -> String {
        var parts: [String] = []
        if v.added > 0 { parts.append("+\(v.added)") }
        if v.removed > 0 { parts.append("−\(v.removed)") }
        if v.reordered { parts.append("reordered") }
        return parts.isEmpty ? "" : " · " + parts.joined(separator: " ")
    }
}
