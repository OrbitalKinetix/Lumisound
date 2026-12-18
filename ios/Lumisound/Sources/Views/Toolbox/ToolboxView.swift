import LocalAuthentication
import SwiftUI

/// Toolbox: the hub for the 2026-12 features, reachable from Settings in
/// every edition (Classic home, Lumen "You", Strata settings).
struct ToolboxView: View {
    @ObservedObject private var downloads = DownloadCenterRunner.shared
    @State private var radarUnseen: UInt32 = 0
    @State private var queues = 0

    var body: some View {
        LKPage(title: "Toolbox", subtitle: "Explore, downloads, queues, parties and tools for your library.", icon: "wrench.and.screwdriver", tint: .teal) {
            LKCard(title: "Discover") {
                LKLink(icon: "safari", tint: .red, title: "Explore", subtitle: "Charts, moods, new releases, artists and albums") { ExploreView() }
                LKDivider()
                LKLink(icon: "dot.radiowaves.left.and.right", tint: .pink, title: "Release Radar", subtitle: "New music from artists you play",
                       value: radarUnseen > 0 ? "\(radarUnseen) new" : nil, valueTint: .pink) { ReleaseRadarView() }
                LKDivider()
                LKLink(icon: "text.viewfinder", tint: .orange, title: "Import a Tracklist", subtitle: "Paste text or a screenshot, get a playlist") { TracklistImportView() }
                LKDivider()
                LKLink(icon: "party.popper", tint: .purple, title: "Party Requests", subtitle: "Guests scan a code and request songs") { PartyHostView() }
            }
            LKCard(title: "Downloads") {
                LKLink(icon: "arrow.down.circle", tint: .blue, title: "Download Center", subtitle: downloadSubtitle) { DownloadCenterView() }
                LKDivider()
                LKLink(icon: "arrow.down.circle.dotted", tint: .blue, title: "Download Settings", subtitle: "Speed limit, networks, official audio, names") { DownloadsPlusView() }
            }
            LKCard(title: "Sound") {
                LKLink(icon: "slider.vertical.3", tint: .indigo, title: "EQ Studio", subtitle: "16 bands, mid/side, dynamic bands, import and share") { EQStudioView() }
                LKDivider()
                LKLink(icon: "speaker.wave.3", tint: .orange, title: "LumiBoost 2.0", subtitle: "Band shares, hearing dose, presets per output") { LumiBoost2View() }
                LKDivider()
                LKLink(icon: "cpu", tint: .teal, title: "Lumisound Engine", subtitle: "Live engine status, Sound Profiles, self-repair") { LumiEngineView() }
            }
            LKCard(title: "Friends & account") {
                LKLink(icon: "person.crop.circle", tint: .pink, title: "My Profile", subtitle: "Status, stats, Rewind, privacy, guestbook") { ProfilePlusView() }
                LKDivider()
                LKLink(icon: "person.2.wave.2", tint: .purple, title: "Social", subtitle: "Inbox, weekly challenge, streaks") { SocialPlusView() }
                LKDivider()
                LKLink(icon: "arrow.triangle.2.circlepath", tint: .blue, title: "Sync Center", subtitle: "Devices, conflicts, restore points, export") { SyncCenterView() }
            }
            LKCard(title: "Listening") {
                LKLink(icon: "list.bullet.rectangle", tint: .green, title: "Saved Queues", value: queues > 0 ? "\(queues)" : nil) { SavedQueuesView() }
                LKDivider()
                LKLink(icon: "line.3.horizontal.decrease.circle", tint: .cyan, title: "Filter Library", subtitle: "Source, quality, format, locked, rating") { LibraryFilterView() }
                LKDivider()
                LKLink(icon: "point.topleft.down.to.point.bottomright.curvepath", tint: .indigo, title: "Flow Sort", subtitle: "Order a playlist by tempo, key and energy") { FlowSortPickerView() }
                LKDivider()
                LKLink(icon: "clock.arrow.circlepath", tint: .brown, title: "Playlist History & Lock") { PlaylistHistoryPickerView() }
            }
            LKCard(title: "Library care") {
                LKLink(icon: "tag", tint: .orange, title: "Tag Editor", subtitle: "Fix tags for many songs, with MusicBrainz") { BatchTagEditorView() }
                LKDivider()
                LKLink(icon: "lock.rectangle.stack", tint: .purple, title: "Private Vault") { PrivateVaultView() }
                LKDivider()
                LKLink(icon: "icloud.and.arrow.up", tint: .blue, title: "Smart Offload", subtitle: "Free space with songs that are in the cloud") { OffloadView() }
                LKDivider()
                LKLink(icon: "waveform.badge.exclamationmark", tint: .teal, title: "Lumisound Audio Conversion") { ConversionReportView() }
            }
            if let web = webPlayerURL {
                LKCard(footer: "Sign in with your Lumisound account on any computer.") {
                    Link(destination: web) {
                        LKRow(icon: "desktopcomputer", tint: .gray, title: "Web Player", subtitle: web.host ?? web.absoluteString)
                    }
                    .buttonStyle(LKRowLinkStyle())
                }
            }
        }
        .onAppear {
            radarUnseen = radarUnseenCount()
            queues = queueList().count
            downloads.refresh()
        }
    }

    private var downloadSubtitle: String {
        let s = downloads.summary
        if s.running + s.queued + s.waiting == 0 { return s.failed > 0 ? "\(s.failed) failed" : "Nothing downloading" }
        return "\(s.running) downloading · \(s.queued + s.waiting) waiting"
    }

    private var webPlayerURL: URL? {
        guard let base = StreamingService.shared?.bridgeURL, !base.isEmpty, StreamingService.shared?.isConfigured == true else { return nil }
        return URL(string: base.trimmingCharacters(in: CharacterSet(charactersIn: "/")) + "/web/")
    }
}

// MARK: - Private Vault

struct PrivateVaultView: View {
    @EnvironmentObject private var library: LibraryManager
    @State private var unlocked = vaultIsOpen()
    @State private var counts = vaultCounts()
    @State private var picking = false

    private var vaultSongs: [Song] {
        (library.importedSongs + library.mediaSongs).filter { vaultContains(songId: $0.id) }
    }

    var body: some View {
        LKPage(title: "Private Vault", subtitle: "Songs and playlists here stay out of your library, search, widgets, Siri, Discord and listening activity.", icon: "lock.rectangle.stack", tint: .purple) {
            if !unlocked {
                LKCard {
                    LKStat(value: "\(counts.songs)", label: "songs", icon: "music.note", tint: .purple)
                    if counts.playlists > 0 {
                        LKDivider()
                        LKStat(value: "\(counts.playlists)", label: "playlists", icon: "music.note.list", tint: .purple)
                    }
                }
                LKPrimaryButton(title: "Open the vault", icon: "faceid", tint: .purple) { Task { await open() } }
            } else {
                LKCard(title: "\(vaultSongs.count) songs") {
                    if vaultSongs.isEmpty {
                        Text("Add songs from the song menu (Move to Vault) or below.").font(.footnote).foregroundStyle(.secondary)
                    }
                    ForEach(vaultSongs) { s in
                        Button { AudioPlayerManager.shared?.play(song: s, in: vaultSongs, uiSource: "vault") } label: {
                            LKRow(icon: "music.note", tint: .purple, title: s.title, subtitle: s.artistName, chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                        .contextMenu {
                            Button("Take out of the vault", systemImage: "lock.open") {
                                vaultSetSongs(songIds: [s.id], hidden: false); refresh()
                            }
                        }
                    }
                }
                LKPrimaryButton(title: "Add songs", icon: "plus", tint: .purple, prominent: false) { picking = true }
                LKCard(title: "Playlists", footer: "Playlists in the vault are hidden everywhere else while it's closed. They still sync to your account.") {
                    let inVault = VaultControl.playlists(in: library)
                    if inVault.isEmpty {
                        Text("No playlists in the vault yet.").font(.footnote).foregroundStyle(.secondary)
                    }
                    ForEach(inVault) { p in
                        LKLink(icon: "music.note.list", tint: .purple, title: p.name, subtitle: "\(p.songIDs.count) songs") { PlaylistDetailView(playlist: p) }
                            .contextMenu {
                                Button("Take out of the vault", systemImage: "lock.open") {
                                    VaultControl.setPlaylist(p.id, hidden: false); refresh()
                                }
                            }
                    }
                    let others = library.playlists.filter { !vaultPlaylistContains(playlistId: $0.id.uuidString) }
                    if !others.isEmpty {
                        if !inVault.isEmpty { LKDivider() }
                        Menu {
                            ForEach(others) { p in
                                Button(p.name) { VaultControl.setPlaylist(p.id, hidden: true); refresh() }
                            }
                        } label: {
                            LKRow(icon: "plus", tint: .purple, title: "Move a playlist into the vault", chevron: false)
                        }
                    }
                }
                LKPrimaryButton(title: "Close the vault", icon: "lock", tint: .purple) { close() }
            }
        }
        .sheet(isPresented: $picking) {
            NavigationStack {
                SongPickerView(title: "Add to Vault") { ids in
                    vaultSetSongs(songIds: ids, hidden: true); refresh()
                }
            }
        }
        .onDisappear { close() }
    }

    private func open() async {
        let ctx = LAContext()
        let ok: Bool
        if ctx.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) {
            ok = (try? await ctx.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: "Open your Private Vault")) ?? false
        } else {
            ok = true
        }
        guard ok else { return }
        VaultControl.setOpen(true)
        unlocked = true
    }

    private func close() {
        guard unlocked else { return }
        VaultControl.setOpen(false)
        unlocked = false
        counts = vaultCounts()
    }

    private func refresh() {
        counts = vaultCounts()
        library.rebuildAllSongs()
    }
}

/// Pick songs from the library (searchable, multi-select).
struct SongPickerView: View {
    let title: String
    let onDone: ([String]) -> Void
    @EnvironmentObject private var library: LibraryManager
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var selected: Set<String> = []

    private var results: [Song] {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let all = library.allSongs
        return q.isEmpty ? Array(all.prefix(300)) : all.filter { $0.title.lowercased().contains(q) || $0.artistName.lowercased().contains(q) }.prefix(300).map { $0 }
    }

    var body: some View {
        List(results) { s in
            Button {
                if selected.contains(s.id) { selected.remove(s.id) } else { selected.insert(s.id) }
            } label: {
                HStack {
                    VStack(alignment: .leading) {
                        Text(s.title).lineLimit(1)
                        Text(s.artistName).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    Spacer()
                    Image(systemName: selected.contains(s.id) ? "checkmark.circle.fill" : "circle")
                        .foregroundStyle(selected.contains(s.id) ? AppTheme.dynamicAccent : .secondary)
                }
            }
            .buttonStyle(.plain)
        }
        .searchable(text: $query)
        .navigationTitle(title)
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } }
            ToolbarItem(placement: .confirmationAction) {
                Button("Add \(selected.count)") { onDone(Array(selected)); dismiss() }.disabled(selected.isEmpty)
            }
        }
    }
}

// MARK: - Smart Offload

struct OffloadView: View {
    @ObservedObject private var service = OffloadService.shared
    @State private var settings = offloadSettings()
    @State private var stats = offloadStats()
    @State private var confirm = false

    var body: some View {
        LKPage(title: "Smart Offload", subtitle: "Songs you haven't played for a while leave the iPhone but stay in your cloud library, playlists and favourites.", icon: "icloud.and.arrow.up", tint: .blue) {
            LKCard {
                LKToggle(icon: "icloud.and.arrow.up", tint: .blue, title: "Smart Offload", isOn: $settings.enabled)
                LKDivider()
                LKControlRow(icon: "calendar", tint: .orange, title: "Not played for", value: "\(settings.unplayedDays) days") {
                    Stepper("", value: $settings.unplayedDays, in: 7...3650, step: 15).labelsHidden()
                }
                LKDivider()
                LKControlRow(icon: "internaldrive", tint: .gray, title: "Keep music under", value: settings.budgetGb == 0 ? "No limit" : String(format: "%.0f GB", settings.budgetGb)) {
                    Stepper("", value: $settings.budgetGb, in: 0...512, step: 2).labelsHidden()
                }
                LKDivider()
                LKToggle(icon: "heart", tint: .pink, title: "Always keep favourites", isOn: $settings.keepFavorites)
            }
            LKNote("Never offloaded: favourites (if on), songs added in the last two weeks, songs not in the cloud, and Private Vault songs.", inset: 0)
            if stats.songs > 0 {
                LKCard {
                    LKStat(value: "\(stats.songs)", label: String(format: "songs offloaded · %.1f GB freed", Double(stats.bytesSaved) / 1e9), icon: "icloud", tint: .blue)
                }
                LKPrimaryButton(title: "Bring them back", icon: "icloud.and.arrow.down", prominent: false, busy: service.busy) {
                    Task { await service.bringBack(); stats = offloadStats() }
                }
            }
            LKPrimaryButton(title: "Check what would go", icon: "magnifyingglass", busy: service.busy) {
                Task { if await service.plan() != nil { confirm = true } }
            }
            if !service.status.isEmpty { LKBanner(icon: "info.circle", text: service.status) }
        }
        .onChange(of: settings) { _, s in offloadSettingsSet(s: s) }
        .confirmationDialog(planText, isPresented: $confirm, titleVisibility: .visible) {
            if (service.lastPlan?.songIds.count ?? 0) > 0 {
                Button("Offload now") { Task { await service.offloadNow(); stats = offloadStats() } }
            }
            Button("Cancel", role: .cancel) {}
        }
    }

    private var planText: String {
        guard let p = service.lastPlan, !p.songIds.isEmpty else { return "Nothing to offload right now." }
        return String(format: "%d songs would leave this iPhone, freeing %.1f GB. They stay in your cloud library.", p.songIds.count, Double(p.bytes) / 1e9)
    }
}

// MARK: - Conversion report

struct ConversionReportView: View {
    @State private var settings = convSettings()
    @State private var report = convReport()
    @State private var gate = convGate(conditions: DeviceConditions.conversion)
    @ObservedObject private var progress = LMS3LibraryProgress.shared
    @State private var converting = false
    @State private var backups = convBackups()

    var body: some View {
        LKPage(title: "Lumisound Audio", subtitle: "Songs are converted in the background, never while the iPhone is hot or low on battery.", icon: "waveform.badge.exclamationmark", tint: .teal) {
            LKCard {
                LKToggle(icon: "pause.circle", tint: .orange, title: "Pause conversion", isOn: $settings.paused)
                LKDivider()
                LKToggle(icon: "bolt.batteryblock", tint: .green, title: "Only while charging", isOn: $settings.onlyWhileCharging)
                LKDivider()
                LKControlRow(icon: "battery.50", tint: .yellow, title: "Unplugged, stop below", value: "\(settings.minBattery)%") {
                    Stepper("", value: $settings.minBattery, in: 0...90, step: 10).labelsHidden()
                }
                LKDivider()
                LKControlRow(icon: "clock.arrow.circlepath", tint: .blue, title: "Keep originals for", value: keepLabel(settings.keepBackupDays)) {
                    Picker("", selection: $settings.keepBackupDays) {
                        ForEach([UInt32(0), 3, 7, 14, 30], id: \.self) { Text(keepLabel($0)).tag($0) }
                    }
                    .labelsHidden()
                    .pickerStyle(.menu)
                }
            }
            LKCard(title: progress.summary) {
                Text(convEtaText(pending: progress.pending)).font(.footnote).foregroundStyle(.secondary)
            }
            LKBanner(icon: gate.run ? "checkmark.circle" : "hourglass", text: gate.run ? "Converting when there's work to do" : gate.reason, tint: gate.run ? .green : .orange)
            let open = report.failures.filter { !$0.kept }
            if !open.isEmpty {
                LKCard(title: "Didn't convert (\(open.count))") {
                    ForEach(open.prefix(100), id: \.songId) { f in
                        LKRow(icon: "exclamationmark.triangle", tint: .orange, title: f.title, subtitle: f.reason, chevron: false)
                            .contextMenu {
                                Button("Retry", systemImage: "arrow.clockwise") { convRetry(songIds: [f.songId]); reload() }
                                Button("Keep as is", systemImage: "checkmark") { convKeepAsIs(songIds: [f.songId]); reload() }
                            }
                    }
                }
                HStack {
                    LKPrimaryButton(title: "Retry all", icon: "arrow.clockwise", prominent: false) { convRetry(songIds: open.map(\.songId)); reload() }
                    LKPrimaryButton(title: "Keep all as is", icon: "checkmark", prominent: false) { convKeepAsIs(songIds: open.map(\.songId)); reload() }
                }
            }
            LKPrimaryButton(title: converting ? "Converting…" : "Convert a batch now", icon: "lock.fill", prominent: false, busy: converting) {
                Task {
                    converting = true
                    await LumisoundTrackVaultService.runExtensionConversionPass()
                    converting = false
                    progress.refresh()
                    reload()
                }
            }
            if !backups.isEmpty {
                let bytes = backups.reduce(UInt64(0)) { $0 + $1.bytes }
                LKCard(title: "Originals kept (\(backups.count) · \(ByteCountFormatter.string(fromByteCount: Int64(bytes), countStyle: .file)))",
                       footer: "Restore puts the song back in its original format. Long-press for more.") {
                    ForEach(backups.prefix(100), id: \.songId) { b in
                        Button { restore(b) } label: {
                            LKRow(icon: "arrow.uturn.backward.circle", tint: .blue, title: b.title,
                                  subtitle: "Converted " + Date(timeIntervalSince1970: b.at).formatted(.relative(presentation: .named)),
                                  value: "Restore", chevron: false)
                        }
                        .buttonStyle(LKRowLinkStyle())
                        .contextMenu {
                            Button("Restore the original", systemImage: "arrow.uturn.backward") { restore(b) }
                            Button("Delete this original", systemImage: "trash", role: .destructive) {
                                _ = convBackupsDelete(songId: b.songId, backupDir: ConversionGate.backupDir); reload()
                            }
                        }
                    }
                }
                LKPrimaryButton(title: "Delete all kept originals", icon: "trash", tint: .red, prominent: false) {
                    let freed = convBackupsDelete(songId: nil, backupDir: ConversionGate.backupDir)
                    reload()
                    ToastCenter.shared.show("Freed \(ByteCountFormatter.string(fromByteCount: Int64(freed), countStyle: .file))", category: .success, icon: "trash")
                }
            }
            if report.kept > 0 {
                LKNote("\(report.kept) songs are kept in their own format.", inset: 0)
            }
        }
        .onChange(of: settings) { _, s in convSettingsSet(settings: s); reload() }
        .onAppear { progress.refresh() }
    }

    private func reload() {
        report = convReport()
        gate = convGate(conditions: DeviceConditions.conversion)
        backups = convBackups()
    }

    private func keepLabel(_ days: UInt32) -> String {
        days == 0 ? "Don't keep" : "\(days) days"
    }

    /// Puts the original file back in place of the converted one; the
    /// song keeps its place in playlists, favourites and history.
    private func restore(_ b: ConvBackup) {
        guard AudioPlayerManager.shared?.currentSong?.id != b.songId else {
            ToastCenter.shared.show("Play something else first, then restore this song", category: .warning)
            return
        }
        guard let lib = LibraryManager.shared,
              let rel = convRestore(songId: b.songId, docsDir: ConversionGate.docsDir, backupDir: ConversionGate.backupDir) else {
            ToastCenter.shared.show("That original isn't there any more", category: .warning)
            reload()
            return
        }
        let newID = "local:\(rel)"
        lib.rekeySong(from: b.songId, to: newID)
        lib.importedSongs.removeAll { $0.id == b.songId }
        lib.rebuildAllSongs()
        lib.scanLocalDocuments()
        reload()
        progress.refresh()
        ToastCenter.shared.show("Restored \(b.title)", category: .success, icon: "arrow.uturn.backward")
    }
}
