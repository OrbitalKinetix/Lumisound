import SwiftUI
import UIKit

// Per-song tools opened from the song menu: rating, start/end points,
// versions, insights, mix chapters and export. All state lives in the core.

extension View {
    /// Mount once per root (Classic, Lumen, Strata) next to `.clipMakerSheet()`.
    func songToolsSheet() -> some View { modifier(SongToolsModifier()) }
}

private struct SongToolsModifier: ViewModifier {
    @ObservedObject private var center = SongToolsCenter.shared

    func body(content: Content) -> some View {
        content
            .lumiSheet(item: $center.request) { req in
                NavigationStack { SongToolView(request: req) }
                    .presentationDetents(req.tool == .rate ? [.height(260)] : [.medium, .large])
            }
            .lumiSheet(isPresented: $center.showToolbox) {
                NavigationStack { ToolboxPage(page: center.toolboxPage) }
            }
    }
}

/// The Toolbox hub, or one of its screens by name (screenshot workflow).
private struct ToolboxPage: View {
    let page: String?

    var body: some View {
        switch page {
        case "explore": ExploreView()
        case "radar": ReleaseRadarView()
        case "tracklist": TracklistImportView()
        case "party": PartyHostView()
        case "downloads": DownloadCenterView()
        case "queues": SavedQueuesView()
        case "filter": LibraryFilterView()
        case "flowsort": FlowSortPickerView()
        case "history": PlaylistHistoryPickerView()
        case "tags": BatchTagEditorView()
        case "vault": PrivateVaultView()
        case "offload": OffloadView()
        case "conversion": ConversionReportView()
        case "eqstudio": EQStudioView()
        case "boost2": LumiBoost2View()
        case "engine": LumiEngineView()
        case "dlsettings": DownloadsPlusView()
        case "closefriends": CloseFriendsView()
        case "soundoptions": ScrollView { AdvancedSoundOptions().padding() }
        case "synccenter": SyncCenterView()
        default: ToolboxView()
        }
    }
}

private struct SongToolView: View {
    let request: SongToolRequest
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        Group {
            switch request.tool {
            case .rate: RateSongView(song: request.song)
            case .cues: CuePointsView(song: request.song)
            case .versions: SongVersionsView(song: request.song)
            case .insights: SongInsightsView(song: request.song)
            case .chapters: ChaptersEditorView(song: request.song)
            case .export: ExportSongsView(songs: [request.song])
            }
        }
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) { Button("Done") { dismiss() } }
        }
    }
}

// MARK: Rating

private struct RateSongView: View {
    let song: Song
    @State private var stars: UInt8 = 0

    var body: some View {
        VStack(spacing: 18) {
            Text(song.title).font(.headline).lineLimit(1)
            Text(song.artistName).font(.subheadline).foregroundStyle(.secondary).lineLimit(1)
            StarRatingControl(stars: $stars, size: 34)
            Text("Higher-rated songs come up more in shuffle and smart playlists.")
                .font(.footnote).foregroundStyle(.secondary).multilineTextAlignment(.center)
        }
        .padding()
        .navigationTitle("Rate")
        .navigationBarTitleDisplayMode(.inline)
        .onAppear { stars = ratingGet(songId: song.id) }
        .onChange(of: stars) { _, v in ratingSet(songId: song.id, stars: v) }
    }
}

// MARK: Start / end points

private struct CuePointsView: View {
    let song: Song
    @State private var start: Double = 0
    @State private var end: Double = 0
    @EnvironmentObject private var player: AudioPlayerManager

    private var duration: Double { max(song.duration, 1) }
    private var isCurrent: Bool { player.currentSong?.id == song.id }

    var body: some View {
        LKPage(title: "Start & End", subtitle: "Skip a long intro or outro every time this song plays.", icon: "scissors", showsMiniPlayer: false) {
            LKCard(title: "Start at \(clockText(start))") {
                Slider(value: $start, in: 0...duration, step: 1)
                if isCurrent {
                    Button("Use the current position") { start = min(player.position, end - 5) }.font(.footnote)
                }
            }
            LKCard(title: "End at \(clockText(end))") {
                Slider(value: $end, in: 0...duration, step: 1)
                if isCurrent {
                    Button("Use the current position") { end = max(player.position, start + 5) }.font(.footnote)
                }
            }
            LKPrimaryButton(title: "Save", icon: "checkmark") {
                let s = start < 1 ? nil : start
                let e = end > duration - 1 ? nil : end
                cueSet(songId: song.id, start: s, end: e)
                ToastCenter.shared.show(s == nil && e == nil ? "Plays in full" : "Start and end saved", category: .success, icon: "scissors")
            }
            LKPrimaryButton(title: "Play in full", icon: "arrow.uturn.backward", prominent: false) {
                cueSet(songId: song.id, start: nil, end: nil)
                start = 0; end = duration
            }
        }
        .onAppear {
            let w = cueEffective(songId: song.id, duration: duration)
            start = w.start; end = w.end > 0 ? w.end : duration
        }
    }
}

// MARK: Versions

private struct SongVersionsView: View {
    let song: Song
    @State private var members: [VersionMember] = []

    var body: some View {
        LKPage(title: "Versions", subtitle: "Remixes, live takes and edits of this song in your library.", icon: "square.stack.3d.up", showsMiniPlayer: false) {
            if members.count < 2 {
                LKEmpty(icon: "square.stack.3d.up", title: "No other versions", message: "When you have a remix, live or sped-up version of this song, it shows up here.")
            } else {
                LKCard {
                    ForEach(members, id: \.songId) { m in
                        let s = LibraryManager.shared?.songsByID[m.songId]
                        Button {
                            guard let s else { return }
                            Task { await switchTo(s, member: m) }
                        } label: {
                            LKRow(icon: m.songId == song.id ? "checkmark.circle.fill" : "music.note", title: s?.title ?? m.label,
                                  subtitle: m.label, value: clockText(m.duration), chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                        .contextMenu {
                            if m.songId != song.id {
                                Button("Not a version of this song", systemImage: "link.badge.plus") {
                                    versionsUnlink(songId: m.songId); reload()
                                }
                            }
                        }
                    }
                }
                LKNote(switchNote, inset: 0)
            }
        }
        .onAppear(perform: reload)
    }

    private var switchNote: String {
        AudioPlayerManager.shared?.currentSong?.id == song.id
            ? "Tap a version to carry on from the same place in the song. Long-press to unlink it."
            : "Long-press a version to unlink it."
    }

    private func reload() { members = versionsOf(songId: song.id) }

    /// Plays `target` in place of this song. When this song is playing now,
    /// the other version starts at the same point in the music (core
    /// `version_switch_to`: tempo ratio, or a harmony match between files)
    /// and takes this song's place in the queue.
    @MainActor
    private func switchTo(_ target: Song, member: VersionMember) async {
        guard let player = AudioPlayerManager.shared, target.id != song.id else { return }
        guard player.currentSong?.id == song.id else {
            player.play(song: target, in: [target], uiSource: "versions")
            return
        }
        let (fromID, toID) = (song.id, target.id)
        let position = player.position
        let fromDuration = player.duration > 0 ? player.duration : song.duration
        let toDuration = member.duration > 0 ? member.duration : target.duration
        let (fromPath, toPath) = (song.corePath, target.corePath)
        let start = await Task.detached(priority: .userInitiated) {
            versionSwitchTo(fromId: fromID, toId: toID, position: position, fromDuration: fromDuration, toDuration: toDuration,
                            fromPath: fromPath, toPath: toPath, cacheDir: CoreAudio.unlockDir)
        }.value
        var queue = player.queue
        if let i = queue.firstIndex(where: { $0.id == fromID }) { queue[i] = target } else { queue = [target] }
        player.play(song: target, in: queue, uiSource: "versions")
        guard start > 1 else { return }
        try? await Task.sleep(nanoseconds: 450_000_000)
        if player.currentSong?.id == toID { player.seek(to: start) }
    }
}

// MARK: Insights

private struct SongInsightsView: View {
    let song: Song
    @State private var info: SongInsights?
    @State private var loading = true

    var body: some View {
        LKPage(title: "Song Insights", subtitle: song.title, icon: "waveform.path.ecg", showsMiniPlayer: false) {
            if loading {
                ProgressView("Listening to the song…").frame(maxWidth: .infinity).padding()
            } else if let info {
                LKCard(title: info.quality.headline) {
                    Text(info.quality.detail).font(.footnote).foregroundStyle(.secondary)
                }
                LKGrid {
                    if let bpm = info.bpm { LKStat(value: String(format: "%.0f", bpm), label: "BPM", icon: "metronome") }
                    if let key = info.key { LKStat(value: key, label: info.camelot ?? "Key", icon: "pianokeys") }
                    if let l = info.lufs { LKStat(value: String(format: "%.1f", l), label: "LUFS", icon: "speaker.wave.2") }
                    if let r = info.loudnessRangeDb { LKStat(value: String(format: "%.1f dB", r), label: "Dynamic range", icon: "chart.bar") }
                    LKStat(value: info.codec.uppercased(), label: "\(info.sampleRate / 1000) kHz · \(info.fileKbps) kbps", icon: "doc")
                    if let c = info.cutoffHz { LKStat(value: String(format: "%.1f kHz", c / 1000), label: "Frequency cutoff", icon: "waveform") }
                }
                if !info.energyCurve.isEmpty {
                    LKCard(title: "Energy") {
                        EnergyCurve(values: info.energyCurve).frame(height: 70)
                    }
                }
            } else {
                LKEmpty(icon: "waveform.slash", title: "Couldn't read this song", message: "Insights work for songs saved on this iPhone.")
            }
        }
        .task {
            guard let path = song.corePath else { loading = false; return }
            info = await Task.detached(priority: .userInitiated) { songInsights(path: path, cacheDir: CoreAudio.unlockDir) }.value
            loading = false
        }
    }
}

private struct EnergyCurve: View {
    let values: [Float]
    var body: some View {
        GeometryReader { g in
            let maxV = max(values.max() ?? 1, 0.001)
            Path { p in
                for (i, v) in values.enumerated() {
                    let x = g.size.width * CGFloat(i) / CGFloat(max(values.count - 1, 1))
                    let y = g.size.height * (1 - CGFloat(v / maxV))
                    i == 0 ? p.move(to: CGPoint(x: x, y: y)) : p.addLine(to: CGPoint(x: x, y: y))
                }
            }
            .stroke(AppTheme.dynamicAccent, style: StrokeStyle(lineWidth: 2, lineJoin: .round))
        }
    }
}

// MARK: Mix chapters

private struct ChaptersEditorView: View {
    let song: Song
    @State private var text = ""
    @State private var found: [Chapter] = []

    var body: some View {
        LKPage(title: "Chapters", subtitle: "Split a long mix into its songs. Paste a tracklist with times.", icon: "list.number", showsMiniPlayer: false) {
            if !found.isEmpty {
                LKCard(title: "\(found.count) chapters") {
                    ForEach(Array(found.enumerated()), id: \.offset) { _, c in
                        Button {
                            if AudioPlayerManager.shared?.currentSong?.id == song.id { AudioPlayerManager.shared?.seek(to: c.start) }
                        } label: {
                            LKRow(icon: "play.circle", title: c.title, value: clockText(c.start), chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                    }
                }
            }
            LKCard(title: "Tracklist") {
                TextEditor(text: $text)
                    .frame(minHeight: 140)
                    .font(.system(.footnote, design: .monospaced))
                    .scrollContentBackground(.hidden)
                Text("One per line, like \"12:30 Artist - Title\".").font(.caption).foregroundStyle(.secondary)
            }
            LKPrimaryButton(title: "Save chapters", icon: "checkmark") {
                let n = chaptersSetManual(songId: song.id, text: text, duration: song.duration)
                found = chaptersFor(songId: song.id, sourceKey: song.coreSourceKey)
                ToastCenter.shared.show(n == 0 ? "No times found in that text" : "\(n) chapters saved", category: n == 0 ? .warning : .success)
            }
        }
        .task {
            found = chaptersFor(songId: song.id, sourceKey: song.coreSourceKey)
            if found.isEmpty, let key = song.coreSourceKey {
                _ = await chaptersLoad(songId: song.id, sourceKey: key, duration: song.duration)
                found = chaptersFor(songId: song.id, sourceKey: key)
            }
        }
    }
}

// MARK: Export

/// Export songs as their original file, FLAC or WAV (a zip for several).
struct ExportSongsView: View {
    let songs: [Song]
    @State private var format: ExportFormat = .original
    @State private var jobID: String?
    @State private var progress: ExportProgress?
    @State private var shareURL: URL?
    @State private var lossy: UInt32 = 0

    private var files: [Song] { songs.filter { $0.corePath != nil } }

    var body: some View {
        LKPage(title: "Export", subtitle: files.count == 1 ? files[0].title : "\(files.count) songs", icon: "square.and.arrow.up.on.square", showsMiniPlayer: false) {
            if files.isEmpty {
                LKEmpty(icon: "icloud", title: "Nothing to export", message: "Only songs saved on this iPhone can be exported.")
            } else {
                LKCard(title: "Format") {
                    LKSegmented(options: [(ExportFormat.original, "Original"), (.flac, "FLAC"), (.wav, "WAV")], selection: $format)
                    Text(formatNote).font(.footnote).foregroundStyle(.secondary).padding(.top, 6)
                }
                if let p = progress, !p.finished {
                    LKCard(title: "Exporting \(p.done) of \(p.total)") {
                        ProgressView(value: Double(p.done), total: Double(max(p.total, 1)))
                        Text(p.currentTitle).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        Button("Cancel", role: .destructive) { if let id = jobID { exportCancel(id: id) } }
                    }
                } else {
                    LKPrimaryButton(title: "Export", icon: "square.and.arrow.up") { start() }
                }
                if let p = progress, p.finished, !p.failed.isEmpty {
                    LKBanner(icon: "exclamationmark.triangle", text: "\(p.failed.count) couldn't be exported: \(p.failed.prefix(3).joined(separator: ", "))", tint: .orange)
                }
            }
        }
        .onAppear { lossy = exportLossyCount(paths: files.compactMap(\.corePath)) }
        .onDisappear { if let id = jobID { exportForget(id: id) } }
        .sheet(item: Binding(get: { shareURL.map(ShareItem.init) }, set: { shareURL = $0?.url })) { item in
            RewindShareSheet(items: [item.url])
        }
    }

    private var formatNote: String {
        switch format {
        case .original: return "The file as it is in your library, playable anywhere."
        case .flac: return lossy > 0 ? "Lossless FLAC. \(lossy) of these songs aren't lossless to begin with, so FLAC won't make them sound better." : "Lossless FLAC with tags and artwork."
        case .wav: return "Uncompressed WAV for editing apps and DJ software."
        }
    }

    private func start() {
        let items = files.map { ExportItem(path: $0.corePath ?? "", title: $0.title, artist: $0.artistName, album: $0.album.isEmpty ? nil : $0.album) }
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("lumisound-export", isDirectory: true)
        try? FileManager.default.removeItem(at: dir)
        try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let name = files.count == 1 ? files[0].title : "Lumisound export"
        let id = exportStart(items: items, format: format, outDir: dir.path, name: name)
        jobID = id
        Task {
            while true {
                try? await Task.sleep(nanoseconds: 300_000_000)
                guard let p = exportProgress(id: id) else { break }
                progress = p
                if p.finished {
                    if !p.cancelled, let out = p.outPath { shareURL = URL(fileURLWithPath: out) }
                    break
                }
            }
        }
    }
}

private struct ShareItem: Identifiable {
    let url: URL
    var id: String { url.path }
}
