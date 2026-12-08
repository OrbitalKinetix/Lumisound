import SwiftUI

/// Explore: YouTube Music charts, moods & genres, new releases, and search
/// for artists / albums / playlists. Pages come from the core (`ytm*`),
/// which the bridge caches, so they open instantly the second time.
struct ExploreView: View {
    enum Tab: Hashable { case charts, moods, releases, search }
    @State private var tab: Tab = .charts
    @State private var page: YtmPage?
    @State private var loading = false
    @State private var query = ""
    @State private var kind = "artists"
    @State private var cards: [YtmCard] = []
    @AppStorage("explore.country") private var country = Locale.current.region?.identifier ?? "ZZ"

    var body: some View {
        LKPage(title: "Explore", icon: "safari", tint: .red) {
            LKSegmented(options: [(Tab.charts, "Charts"), (.moods, "Moods"), (.releases, "New"), (.search, "Search")], selection: $tab, tint: .red)
            if tab == .search {
                LKCard {
                    LKField(placeholder: "Artists, albums or playlists", text: $query)
                        .onSubmit { Task { await search() } }
                    LKSegmented(options: [("artists", "Artists"), ("albums", "Albums"), ("playlists", "Playlists")], selection: $kind, tint: .red)
                }
                CardGrid(cards: cards)
            } else if loading && page == nil {
                ProgressView().frame(maxWidth: .infinity).padding(40)
            } else if let page {
                if tab == .charts {
                    LKCard {
                        LKControlRow(icon: "globe", tint: .blue, title: "Country") {
                            Picker("Country", selection: $country) {
                                ForEach(Self.countries, id: \.0) { Text($0.1).tag($0.0) }
                            }
                            .labelsHidden()
                        }
                    }
                }
                YtmSectionsView(sections: page.sections)
            } else {
                LKEmpty(icon: "wifi.exclamationmark", title: "Couldn't load", message: "Check your connection and try again.")
            }
        }
        .task(id: "\(tab)-\(country)") { await load() }
        .onChange(of: kind) { _, _ in Task { await search() } }
    }

    private func load() async {
        guard tab != .search else { return }
        loading = true
        page = nil
        switch tab {
        case .charts: page = await ytmCharts(country: country)
        case .moods: page = await ytmMoods()
        case .releases: page = await ytmNewReleases()
        case .search: break
        }
        loading = false
    }

    private func search() async {
        let q = query.trimmingCharacters(in: .whitespaces)
        guard !q.isEmpty else { cards = []; return }
        cards = await ytmSearchCards(query: q, kind: kind)
    }

    static let countries: [(String, String)] = [
        ("ZZ", "Global"), ("US", "United States"), ("GB", "United Kingdom"), ("CA", "Canada"), ("AU", "Australia"),
        ("DE", "Germany"), ("FR", "France"), ("ES", "Spain"), ("IT", "Italy"), ("NL", "Netherlands"), ("SE", "Sweden"),
        ("BR", "Brazil"), ("MX", "Mexico"), ("AR", "Argentina"), ("JP", "Japan"), ("KR", "South Korea"), ("IN", "India"),
        ("ID", "Indonesia"), ("PH", "Philippines"), ("NG", "Nigeria"), ("ZA", "South Africa"), ("TR", "Turkey"),
    ]
}

/// Sections of songs (rows) and cards (album / artist / playlist tiles).
struct YtmSectionsView: View {
    let sections: [YtmSection]

    var body: some View {
        ForEach(Array(sections.enumerated()), id: \.offset) { _, section in
            if !section.songs.isEmpty {
                LKCard(title: section.title.isEmpty ? nil : section.title) {
                    SongRows(songs: section.songs)
                }
            }
            if !section.cards.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    if !section.title.isEmpty { LKSectionTitle(section.title) }
                    ScrollView(.horizontal, showsIndicators: false) {
                        LazyHStack(spacing: 12) {
                            ForEach(Array(section.cards.enumerated()), id: \.offset) { _, c in CardTile(card: c).frame(width: 140) }
                        }
                    }
                }
            }
        }
    }
}

private struct SongRows: View {
    let songs: [YtmSong]

    var body: some View {
        ForEach(Array(songs.prefix(100).enumerated()), id: \.offset) { i, s in
            Button { Task { await StreamPlay.play(songs, from: i) } } label: {
                HStack(spacing: 12) {
                    Thumb(url: s.thumbnailUrl, size: 44)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(s.title).font(.subheadline).lineLimit(1)
                        Text(s.artist).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer(minLength: 0)
                    if s.duration > 0 { Text(clockText(s.duration)).font(.caption).foregroundStyle(.secondary).monospacedDigit() }
                }
                .padding(.vertical, 3)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .contextMenu {
                Button("Play", systemImage: "play") { Task { await StreamPlay.play(songs, from: i) } }
                Button("Download", systemImage: "arrow.down.circle") { StreamPlay.download([s], group: nil, kind: .song) }
            }
        }
    }
}

private struct CardGrid: View {
    let cards: [YtmCard]
    var body: some View {
        LKGrid {
            ForEach(Array(cards.enumerated()), id: \.offset) { _, c in CardTile(card: c) }
        }
    }
}

private struct CardTile: View {
    let card: YtmCard

    var body: some View {
        Group {
            if let id = card.browseId {
                NavigationLink { YtmPageView(browseId: id, params: card.params, title: card.title) } label: { tile }
            } else if let v = card.videoId {
                Button {
                    Task { await StreamPlay.play([YtmSong(id: v, title: card.title, artist: card.subtitle, album: nil, duration: 0, thumbnailUrl: card.thumbnailUrl)]) }
                } label: { tile }
            } else {
                tile
            }
        }
        .buttonStyle(.plain)
    }

    private var tile: some View {
        VStack(alignment: .leading, spacing: 4) {
            Thumb(url: card.thumbnailUrl, size: nil, round: card.kind == "artist")
            Text(card.title).font(.footnote.weight(.semibold)).lineLimit(2)
            Text(card.subtitle).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
        }
    }
}

struct Thumb: View {
    let url: String?
    var size: CGFloat?
    var round = false

    /// A square (the given size, or the width it's offered) with the picture
    /// filling it. The square is the layout, not the picture: a wide artist
    /// photo or chart banner used to fill past its tile and cover the next one.
    var body: some View {
        Color.clear
            .frame(width: size, height: size)
            .aspectRatio(1, contentMode: .fit)
            .overlay {
                AsyncImage(url: url.flatMap(URL.init(string:))) { img in img.resizable().scaledToFill() } placeholder: {
                    Color.secondary.opacity(0.15).overlay(Image(systemName: "music.note").foregroundStyle(.secondary))
                }
            }
            .clipShape(RoundedRectangle(cornerRadius: round ? 999 : 8, style: .continuous))
            .contentShape(RoundedRectangle(cornerRadius: round ? 999 : 8, style: .continuous))
    }
}

/// An artist, album or playlist page.
struct YtmPageView: View {
    let browseId: String
    let params: String?
    let title: String
    @State private var page: YtmPage?
    @State private var loaded = false

    private var allSongs: [YtmSong] { page?.sections.flatMap(\.songs) ?? [] }

    var body: some View {
        LKPage(title: page?.title ?? title, showsHero: false) {
            if let page {
                HStack(alignment: .top, spacing: 14) {
                    Thumb(url: page.thumbnailUrl, size: 110, round: page.kind == "artist")
                    VStack(alignment: .leading, spacing: 4) {
                        Text(page.title).font(.title3.weight(.bold)).lineLimit(2)
                        Text(page.subtitle).font(.footnote).foregroundStyle(.secondary).lineLimit(3)
                    }
                }
                if !allSongs.isEmpty {
                    HStack {
                        LKPrimaryButton(title: "Play", icon: "play.fill") { Task { await StreamPlay.play(allSongs) } }
                        LKPrimaryButton(title: page.kind == "artist" ? "Download top songs" : "Download all", icon: "arrow.down.circle", prominent: false) {
                            if page.kind == "artist" {
                                StreamPlay.download(allSongs, group: page.title, kind: .artist)
                            } else {
                                Task {
                                    // Albums / playlists: the full track list, not only what's on the page.
                                    let full = await ytmPageSongs(browseId: browseId, params: params)
                                    StreamPlay.download(full.isEmpty ? allSongs : full, group: page.title, kind: page.kind == "playlist" ? .playlist : .album)
                                }
                            }
                        }
                    }
                }
                if !page.description.isEmpty {
                    Text(page.description).font(.footnote).foregroundStyle(.secondary).lineLimit(6)
                }
                YtmSectionsView(sections: page.sections)
            } else if loaded {
                LKEmpty(icon: "wifi.exclamationmark", title: "Couldn't load this page")
            } else {
                ProgressView().frame(maxWidth: .infinity).padding(40)
            }
        }
        .task {
            page = await ytmBrowse(browseId: browseId, params: params)
            loaded = true
        }
    }
}

// MARK: - Release Radar

struct ReleaseRadarView: View {
    @EnvironmentObject private var library: LibraryManager
    @State private var releases: [RadarRelease] = []
    @State private var loading = true

    var body: some View {
        LKPage(title: "Release Radar", subtitle: "New albums and singles from the artists you play most.", icon: "dot.radiowaves.left.and.right", tint: .pink) {
            if loading && releases.isEmpty {
                ProgressView("Checking your artists…").frame(maxWidth: .infinity).padding(40)
            } else if releases.isEmpty {
                LKEmpty(icon: "dot.radiowaves.left.and.right", title: "Nothing new yet", message: "Releases from this year and last show up here.", tint: .pink)
            } else {
                LKCard {
                    ForEach(releases, id: \.browseId) { r in
                        NavigationLink { YtmPageView(browseId: r.browseId, params: nil, title: r.title) } label: {
                            HStack(spacing: 12) {
                                Thumb(url: r.thumbnailUrl, size: 54)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(r.title).font(.subheadline.weight(.semibold)).lineLimit(1)
                                    Text([r.artist, r.kind.capitalized, r.year].compactMap { $0 }.joined(separator: " · "))
                                        .font(.caption).foregroundStyle(.secondary).lineLimit(1)
                                }
                                Spacer(minLength: 0)
                                if Date().timeIntervalSince1970 - r.firstSeen < 7 * 86400 { LKPill(text: "New", tint: .pink) }
                            }
                            .padding(.vertical, 3)
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .refreshable { await load(refresh: true) }
        .task { await load(refresh: false) }
        .onDisappear { radarMarkSeen() }
    }

    private func load(refresh: Bool) async {
        loading = true
        let history = PlayHistoryStore.shared
        let artists = library.songsByArtist.map { name, songs in
            RadarArtist(name: name, songs: UInt32(songs.count), plays: UInt32(songs.reduce(0) { $0 + history.playCount(for: $1.id) }))
        }
        releases = await radarReleases(library: artists, refresh: refresh)
        loading = false
    }
}
