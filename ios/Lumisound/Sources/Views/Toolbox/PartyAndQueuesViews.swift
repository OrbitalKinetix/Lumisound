import PhotosUI
import SwiftUI

// MARK: - Party Requests

struct PartyHostView: View {
    @ObservedObject private var host = PartyHost.shared
    @State private var name = "Party"
    @State private var autoAccept = false
    @State private var limit: UInt32 = 3
    @State private var busy = false
    @State private var qr: PartyQr?

    var body: some View {
        LKPage(title: "Party Requests", subtitle: "Guests scan the code with their phone camera and request songs. No app needed.", icon: "party.popper", tint: .purple) {
            if let info = host.info {
                LKCard {
                    VStack(spacing: 10) {
                        if let qr { QRCodeView(qr: qr).frame(width: 220, height: 220) }
                        Text(info.code).font(.system(.title, design: .monospaced).weight(.bold)).tracking(4)
                        Text(info.url).font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
                        ShareLink(item: info.url) { Label("Share link", systemImage: "square.and.arrow.up") }.font(.footnote)
                    }
                    .frame(maxWidth: .infinity)
                }
                let pending = host.requests.filter { $0.status == "pending" }
                LKCard(title: pending.isEmpty ? "No requests yet" : "Requests (\(pending.count))") {
                    ForEach(pending, id: \.id) { r in
                        HStack(spacing: 10) {
                            Thumb(url: r.thumbnailUrl, size: 44)
                            VStack(alignment: .leading, spacing: 2) {
                                Text(r.title).font(.subheadline).lineLimit(1)
                                Text("\(r.artist) · from \(r.guest)").font(.caption).foregroundStyle(.secondary).lineLimit(1)
                            }
                            Spacer(minLength: 0)
                            Button { Task { await host.decline(r) } } label: { Image(systemName: "xmark.circle.fill").font(.title2).foregroundStyle(.secondary) }
                                .accessibilityLabel("Decline")
                            Button { Task { await host.queue(r) } } label: { Image(systemName: "plus.circle.fill").font(.title2).foregroundStyle(.purple) }
                                .accessibilityLabel("Add to queue")
                        }
                        .buttonStyle(.plain)
                        .padding(.vertical, 3)
                    }
                }
                LKPrimaryButton(title: "End the party", icon: "stop.fill", tint: .red, prominent: false, busy: busy) {
                    Task { busy = true; await host.stop(); busy = false }
                }
            } else {
                LKCard {
                    LKField(placeholder: "Party name", text: $name)
                    LKDivider()
                    LKToggle(icon: "checkmark.circle", tint: .green, title: "Add requests automatically", isOn: $autoAccept)
                    LKDivider()
                    LKControlRow(icon: "person", tint: .blue, title: "Songs per guest", value: "\(limit)") {
                        Stepper("", value: $limit, in: 1...20).labelsHidden()
                    }
                }
                LKPrimaryButton(title: "Start a party", icon: "party.popper", tint: .purple, busy: busy) {
                    Task {
                        busy = true
                        host.info = await partyStart(name: name, autoAccept: autoAccept, perGuestLimit: limit)
                        if host.info == nil { ToastCenter.shared.show("Sign in to host a party", category: .warning) }
                        await host.refresh()
                        busy = false
                    }
                }
            }
        }
        .task { await host.refresh() }
        .onChange(of: host.info?.url) { _, url in qr = url.flatMap { partyQr(url: $0) } }
        .onAppear { qr = host.info.flatMap { partyQr(url: $0.url) } }
    }
}

/// Draws the core's QR matrix.
struct QRCodeView: View {
    let qr: PartyQr

    var body: some View {
        Canvas { ctx, size in
            let n = Int(qr.size) + 8
            let cell = min(size.width, size.height) / CGFloat(n)
            ctx.fill(Path(CGRect(origin: .zero, size: size)), with: .color(.white))
            for y in 0..<Int(qr.size) {
                for x in 0..<Int(qr.size) where qr.dark[y * Int(qr.size) + x] {
                    ctx.fill(Path(CGRect(x: CGFloat(x + 4) * cell, y: CGFloat(y + 4) * cell, width: cell + 0.5, height: cell + 0.5)), with: .color(.black))
                }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityLabel("QR code to join the party")
    }
}

// MARK: - Tracklist Import

struct TracklistImportView: View {
    @EnvironmentObject private var library: LibraryManager
    @State private var text = ""
    @State private var name = ""
    @State private var matches: [TracklistMatch] = []
    @State private var online: [Int: OnlineMatch] = [:]
    @State private var searching = false
    @State private var photo: PhotosPickerItem?
    @State private var reading = false

    var body: some View {
        LKPage(title: "Import a Tracklist", subtitle: "Paste a list of songs (from a DJ set, a post, a note), or pick a screenshot.", icon: "text.viewfinder", tint: .orange) {
            LKCard {
                TextEditor(text: $text)
                    .frame(minHeight: 140)
                    .font(.footnote)
                    .scrollContentBackground(.hidden)
                HStack {
                    PhotosPicker(selection: $photo, matching: .images) {
                        Label(reading ? "Reading…" : "From a screenshot", systemImage: "photo")
                    }
                    .disabled(reading)
                    Spacer()
                    Button("Find songs") { find() }.disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                }
                .font(.footnote)
            }
            if !matches.isEmpty {
                let inLibrary = matches.filter { $0.songId != nil }.count
                LKCard(title: "\(inLibrary) of \(matches.count) in your library") {
                    ForEach(Array(matches.enumerated()), id: \.offset) { i, m in
                        let local = m.songId.flatMap { library.songsByID[$0] }
                        LKRow(icon: local != nil ? "checkmark.circle.fill" : (online[i] != nil ? "icloud.and.arrow.down" : "questionmark.circle"),
                              tint: local != nil ? .green : (online[i] != nil ? .blue : .gray),
                              title: local?.title ?? online[i]?.title ?? m.line.title,
                              subtitle: local?.artistName ?? online[i]?.artist ?? m.line.artist ?? m.line.raw, chevron: false)
                    }
                }
                if matches.contains(where: { $0.songId == nil }) {
                    LKPrimaryButton(title: searching ? "Searching…" : "Find the rest online", icon: "magnifyingglass", prominent: false, busy: searching) { Task { await findOnline() } }
                }
                LKCard {
                    LKField(placeholder: "Playlist name", text: $name)
                }
                LKPrimaryButton(title: "Create playlist", icon: "music.note.list") { create() }
            }
        }
        .onChange(of: photo) { _, item in
            guard let item else { return }
            Task {
                reading = true
                defer { reading = false; photo = nil }
                guard let data = try? await item.loadTransferable(type: Data.self) else { return }
                if let t = await tracklistReadImage(image: data), !t.isEmpty {
                    text = t
                    find()
                } else {
                    ToastCenter.shared.show("Couldn't read songs from that picture", category: .warning)
                }
            }
        }
    }

    private func find() {
        let lines = tracklistParse(text: text)
        matches = tracklistMatchLibrary(lines: lines, library: library.allSongs.map { MatchSong(id: $0.id, title: $0.title, artist: $0.artistName) })
        online = [:]
        if name.isEmpty { name = "Imported \(Date().formatted(date: .abbreviated, time: .omitted))" }
    }

    private func findOnline() async {
        searching = true
        defer { searching = false }
        for (i, m) in matches.enumerated() where m.songId == nil && online[i] == nil {
            if let o = await tracklistFindOnline(line: m.line) { online[i] = o }
        }
    }

    private func create() {
        let localIDs = matches.compactMap(\.songId)
        let playlist = library.createPlaylist(name: name.isEmpty ? "Imported" : name, songIDs: localIDs)
        let downloads = online.sorted { $0.key < $1.key }.map { _, o in
            DlRequest(kind: .tracklist, title: o.title, artist: o.artist, thumbnailUrl: o.thumbnailUrl, source: o.source,
                      sourceId: o.id, duration: o.duration, playlistId: playlist.id.uuidString, group: playlist.name)
        }
        let n = DownloadCenterRunner.shared.enqueue(downloads)
        ToastCenter.shared.show("Created \"\(playlist.name)\"" + (n > 0 ? ", downloading \(n) more" : ""), category: .success, icon: "music.note.list")
        matches = []; online = [:]; text = ""
    }
}

// MARK: - Saved Queues

struct SavedQueuesView: View {
    @EnvironmentObject private var player: AudioPlayerManager
    @EnvironmentObject private var library: LibraryManager
    @State private var queues: [SavedQueueInfo] = []
    @State private var naming = false
    @State private var name = ""
    @State private var renaming: SavedQueueInfo?
    @State private var newName = ""

    var body: some View {
        LKPage(title: "Saved Queues", subtitle: "Keep a queue to come back to, with where you were in it.", icon: "list.bullet.rectangle", tint: .green) {
            if !player.queue.isEmpty {
                LKPrimaryButton(title: "Save the current queue (\(player.queue.count))", icon: "square.and.arrow.down") {
                    name = player.currentSong.map { "\($0.title) and more" } ?? "My queue"
                    naming = true
                }
            }
            if queues.isEmpty {
                LKEmpty(icon: "list.bullet.rectangle", title: "No saved queues", tint: .green)
            } else {
                LKNote("Long-press a queue to rename, replace or delete it.", inset: 0)
                LKCard {
                    ForEach(queues, id: \.id) { q in
                        Button { Task { await restore(q) } } label: {
                            LKRow(icon: "list.bullet", tint: .green, title: q.name,
                                  subtitle: "\(q.count) songs · \(clockText(q.totalSeconds))", value: Date(timeIntervalSince1970: q.updated).formatted(.relative(presentation: .named)), chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                        .contextMenu {
                            Button("Rename", systemImage: "pencil") {
                                newName = q.name
                                renaming = q
                            }
                            Button("Replace with current queue", systemImage: "arrow.triangle.2.circlepath") {
                                _ = queueUpdate(id: q.id, items: currentItems(), currentIndex: UInt32(max(0, player.currentIndex)), position: player.position)
                                reload()
                            }
                            Button("Delete", systemImage: "trash", role: .destructive) { queueDelete(id: q.id); reload() }
                        }
                    }
                }
            }
        }
        .onAppear(perform: reload)
        .alert("Name this queue", isPresented: $naming) {
            TextField("Name", text: $name)
            Button("Save") {
                _ = queueSave(name: name, items: currentItems(), currentIndex: UInt32(max(0, player.currentIndex)), position: player.position)
                reload()
                ToastCenter.shared.show("Queue saved", category: .success, icon: "checkmark")
            }
            Button("Cancel", role: .cancel) {}
        }
        .alert("Rename queue", isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } })) {
            TextField("Name", text: $newName)
            Button("Rename") {
                let trimmed = newName.trimmingCharacters(in: .whitespacesAndNewlines)
                if let q = renaming, !trimmed.isEmpty, queueRename(id: q.id, name: trimmed) { reload() }
                renaming = nil
            }
            Button("Cancel", role: .cancel) { renaming = nil }
        }
    }

    private func reload() { queues = queueList() }

    private func currentItems() -> [SavedQueueItem] {
        player.queue.filter { !vaultPrivate(songId: $0.id) }.map {
            SavedQueueItem(songId: $0.id, title: $0.title, artist: $0.artistName, url: $0.url?.isFileURL == true ? nil : $0.url?.absoluteString,
                      sourceKey: $0.sourceTrackID, duration: $0.duration)
        }
    }

    private func restore(_ q: SavedQueueInfo) async {
        guard let saved = queueGet(id: q.id) else { return }
        let refs = library.allSongs.map { LibraryRef(id: $0.id, sourceKey: $0.sourceTrackID) }
        let resolved = queueResolve(id: q.id, library: refs)
        var songs: [Song] = []
        for r in resolved {
            if let id = r.libraryId, let s = library.songsByID[id] {
                songs.append(s)
            } else if let key = r.item.sourceKey, key.hasPrefix("youtube:"), let streaming = StreamingService.shared {
                let t = StreamPlay.track(YtmSong(id: String(key.dropFirst("youtube:".count)), title: r.item.title, artist: r.item.artist, album: nil, duration: r.item.duration, thumbnailUrl: nil))
                if let url = try? await streaming.streamURL(for: t) { songs.append(streaming.toSong(track: t, streamURL: url)) }
            }
        }
        guard !songs.isEmpty else {
            ToastCenter.shared.show("None of these songs are available", category: .warning)
            return
        }
        let index = min(Int(saved.currentIndex), songs.count - 1)
        player.play(song: songs[index], in: songs, uiSource: "saved_queue")
        if saved.position > 5 {
            try? await Task.sleep(nanoseconds: 600_000_000)
            player.seek(to: saved.position)
        }
    }
}
