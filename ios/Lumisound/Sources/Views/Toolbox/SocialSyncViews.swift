import SwiftUI
import UniformTypeIdentifiers

// Thin views over the Rust core (social2.rs, sync2.rs, dlplus.rs,
// eqstudio.rs gallery). Rules, limits, privacy and merging all live in
// Rust and on the bridge; these draw and forward taps.

// MARK: - EQ gallery

struct EQGalleryView: View {
    @State private var sort = "top"
    @State private var items: [GalleryPreset] = []
    @State private var note: String?
    @State private var publishName = ""

    var body: some View {
        LKPage(title: "Community EQ", subtitle: "Presets people share. Rate the ones you like.", icon: "globe", tint: .indigo) {
            LKSegmented(options: [("top", "Top"), ("new", "New"), ("mine", "Mine")], selection: $sort, tint: .indigo)
            LKCard {
                if items.isEmpty { LKNote("Nothing here yet.", inset: 0) }
                ForEach(items, id: \.id) { p in
                    Button {
                        _ = studioEdit(settings: p.settings, merge: false)
                        SoundPlus.apply()
                        note = "Now using “\(p.name)”"
                    } label: {
                        LKRow(icon: "slider.vertical.3", tint: .indigo, title: p.name, subtitle: "by \(p.by)", value: p.rating.map { String(format: "★ %.1f", $0) + " (\(p.ratings))" }, chevron: false)
                    }
                    .buttonStyle(LKRowLinkStyle())
                    .contextMenu {
                        if p.mine {
                            Button("Delete", systemImage: "trash", role: .destructive) { Task { note = await eqGalleryDelete(id: p.id); await load() } }
                        } else {
                            ForEach(1...5, id: \.self) { n in Button(String(repeating: "★", count: n)) { Task { note = await eqGalleryRate(id: p.id, stars: UInt32(n)) ?? "Thanks for rating" } } }
                        }
                    }
                }
            }
            LKCard(title: "Share yours") {
                LKField(placeholder: "Preset name", text: $publishName)
                LKButtonRow(icon: "square.and.arrow.up", tint: .indigo, title: "Publish my current EQ") {
                    Task { note = await eqGalleryPublish(name: publishName, settings: studioCurrent(), public: true) ?? "Published"; await load() }
                }
            }
            if let note { LKNote(note, inset: 0) }
        }
        .task(id: sort) { await load() }
    }

    private func load() async { items = await eqGallery(sort: sort) }
}

// MARK: - Profile 2

struct ProfilePlusView: View {
    @State private var me: ProfileExt?
    @State private var stats: ListenStats?
    @State private var range = "month"
    @State private var pending: [GuestbookEntry] = []
    @State private var statusText = ""
    @State private var error: String?

    private let sections = ["stats", "activity", "playlists", "guestbook", "badges", "now_playing"]

    var body: some View {
        LKPage(title: "My Profile", subtitle: "What friends see, and what stays private.", icon: "person.crop.circle", tint: .pink) {
            LKCard(title: "Status") {
                LKField(placeholder: me?.status?.text ?? "What's on your mind? (24 h)", text: $statusText)
                LKButtonRow(icon: "checkmark", tint: .pink, title: "Set status") { save(ProfileEdit(status: .some(StatusEdit(text: statusText, emoji: nil, hours: 24)))) }
                if me?.status != nil { LKButtonRow(icon: "xmark", tint: .pink, title: "Clear status", destructive: true) { save(ProfileEdit(status: .some(nil))) } }
            }
            LKCard(title: "Listening", footer: stats.map { "\($0.streakDays)-day streak · \($0.newArtists) new artists" }) {
                LKSegmented(options: [("week", "Week"), ("month", "Month"), ("year", "Year"), ("all", "All")], selection: $range, tint: .pink)
                if let s = stats {
                    LKGrid {
                        LKStat(value: "\(s.minutes)", label: "minutes", icon: "clock", tint: .pink)
                        LKStat(value: "\(s.plays)", label: "plays", icon: "play", tint: .pink)
                        LKStat(value: "\(s.artists)", label: "artists", icon: "person.2", tint: .pink)
                        LKStat(value: "\(s.activeDays)", label: "days", icon: "calendar", tint: .pink)
                    }
                    ForEach(s.topArtists.prefix(5), id: \.artist) { a in LKRow(icon: "music.mic", tint: .pink, title: a.artist, value: "\(a.plays)", chevron: false) }
                }
                LKLink(icon: "gift", tint: .pink, title: "Rewind", subtitle: "Your month and year in music") { ProfileRewindView() }
            }
            if let me {
                LKCard(title: "Who sees what", footer: "Friends, close friends or only you — per section.") {
                    ForEach(sections, id: \.self) { sec in
                        let level = me.privacy.first { $0.section == sec }?.level ?? "friends"
                        Menu {
                            ForEach([("everyone", "Everyone"), ("friends", "Friends"), ("close", "Close friends"), ("me", "Only me")], id: \.0) { l in
                                Button(l.1) {
                                    var p = me.privacy.filter { $0.section != sec }
                                    p.append(PrivacyEntry(section: sec, level: l.0))
                                    save(ProfileEdit(privacy: p))
                                }
                            }
                        } label: { LKRow(icon: "eye", tint: .pink, title: sec.replacingOccurrences(of: "_", with: " ").capitalized, value: level) }
                    }
                    LKToggle(icon: "person.badge.plus", tint: .pink, title: "Suggest me to people", isOn: Binding(get: { me.discoverable }, set: { save(ProfileEdit(discoverable: $0)) }))
                    LKToggle(icon: "trophy", tint: .pink, title: "Show me on leaderboards", isOn: Binding(get: { me.leaderboards }, set: { save(ProfileEdit(leaderboards: $0)) }))
                    LKToggle(icon: "checkmark.message", tint: .pink, title: "Read receipts", isOn: Binding(get: { me.readReceipts }, set: { save(ProfileEdit(readReceipts: $0)) }))
                }
                LKCard(title: "Close-friend alerts", footer: "A notification when a close friend drops you a song or opens a listening room.") {
                    LKToggle(icon: "music.note", tint: .pink, title: "They drop a song", isOn: Binding(get: { me.alerts.drop }, set: { var a = me.alerts; a.drop = $0; save(ProfileEdit(alerts: a)) }))
                    LKToggle(icon: "person.3", tint: .pink, title: "They open a room", isOn: Binding(get: { me.alerts.room }, set: { var a = me.alerts; a.room = $0; save(ProfileEdit(alerts: a)) }))
                }
            }
            if !pending.isEmpty {
                LKCard(title: "Guestbook — waiting for you") {
                    ForEach(pending, id: \.id) { e in
                        LKRow(icon: "text.bubble", tint: .pink, title: e.author.displayName ?? e.author.username ?? "Someone", subtitle: e.body, chevron: false)
                            .contextMenu {
                                Button("Show on my profile", systemImage: "checkmark") { Task { _ = await guestbookAnswer(commentId: e.id, approve: true); pending = await guestbookPending() } }
                                Button("Remove", systemImage: "trash", role: .destructive) { Task { _ = await guestbookAnswer(commentId: e.id, approve: false); pending = await guestbookPending() } }
                            }
                    }
                }
            }
            LKCard {
                LKLink(icon: "qrcode", tint: .pink, title: "Share my profile") { ProfileQRView() }
                LKLink(icon: "star.circle", tint: .pink, title: "Close friends") { CloseFriendsView() }
            }
            if let error { LKNote(error, inset: 0) }
        }
        .task { me = await profileMe(); pending = await guestbookPending() }
        .task(id: range) { stats = await profileStats(range: range) }
    }

    private func save(_ e: ProfileEdit) {
        Task {
            let r = await profileSave(edit: e)
            if let p = r.profile { me = p }
            error = r.error
        }
    }
}

extension ProfileEdit {
    init(showcase: [ShowcaseSlot]? = nil, privacy: [PrivacyEntry]? = nil, status: StatusEdit?? = nil, discoverable: Bool? = nil, leaderboards: Bool? = nil, readReceipts: Bool? = nil, alerts: AlertPrefs? = nil) {
        self.init(showcase: showcase, privacy: privacy, status: status, theme: nil, anthem: nil, looks: nil, activeLook: nil, discoverable: discoverable, leaderboards: leaderboards, readReceipts: readReceipts, alerts: alerts)
    }
}

struct ProfileRewindView: View {
    @State private var period = rewindPeriods(nowUnix: Date().timeIntervalSince1970).first ?? ""
    @State private var stats: ListenStats?
    var body: some View {
        LKPage(title: "Rewind", icon: "gift", tint: .pink) {
            Picker("Period", selection: $period) { ForEach(rewindPeriods(nowUnix: Date().timeIntervalSince1970), id: \.self) { Text($0) } }.pickerStyle(.menu)
            if let s = stats {
                LKCard {
                    LKStat(value: "\(s.minutes)", label: "minutes listened", icon: "clock", tint: .pink)
                    if let d = s.biggestDay { LKRow(icon: "flame", tint: .pink, title: "Biggest day", value: "\(d.day) · \(d.plays) plays", chevron: false) }
                }
                LKCard(title: "Top songs") { ForEach(s.topSongs.prefix(10), id: \.title) { t in LKRow(icon: "music.note", tint: .pink, title: t.title, subtitle: t.artist, value: "\(t.plays)", chevron: false) } }
            }
        }
        .task(id: period) { stats = await profileRewind(period: period) }
    }
}

struct ProfileQRView: View {
    @State private var card: ShareCard?
    var body: some View {
        LKPage(title: "Share my profile", icon: "qrcode", tint: .pink) {
            if let c = card {
                LKCard {
                    Canvas { ctx, size in
                        let n = Int(c.qrSize), cell = min(size.width, size.height) / CGFloat(max(n, 1))
                        for y in 0..<n { for x in 0..<n where c.qrDark[y * n + x] {
                            ctx.fill(Path(CGRect(x: CGFloat(x) * cell, y: CGFloat(y) * cell, width: cell, height: cell)), with: .color(.primary))
                        } }
                    }
                    .aspectRatio(1, contentMode: .fit)
                    .padding()
                    ShareLink(item: c.link) { LKRow(icon: "link", tint: .pink, title: "Share link", chevron: false) }
                }
            }
        }
        .task { if let id = SocialService.shared?.myProfile?.userId { card = profileShareCard(userId: id) } }
    }
}

struct CloseFriendsView: View {
    @State private var close: Set<String> = []
    private var friends: [SocialFriend] { SocialService.shared?.friends ?? [] }
    var body: some View {
        LKPage(title: "Close friends", subtitle: "They can see sections set to “Close friends”, and you can be alerted when they drop a song or open a room.", icon: "star.circle", tint: .pink) {
            LKCard {
                ForEach(friends, id: \.id) { f in
                    LKToggle(icon: "person", tint: .pink, title: f.displayName ?? f.username, isOn: Binding(get: { close.contains(f.id) }, set: { on in
                        Task { if await closeFriendSet(userId: f.id, close: on) == nil { if on { close.insert(f.id) } else { close.remove(f.id) } } }
                    }))
                }
            }
        }
        .task { close = Set(await closeFriends()) }
    }
}

// MARK: - Social hub

struct SocialPlusView: View {
    @State private var inbox: Inbox?
    @State private var challenge: Challenge?
    @State private var streaks: [ShareStreak] = []
    @State private var sugg: Suggestions?

    var body: some View {
        LKPage(title: "Social", subtitle: "Drops, the weekly challenge, streaks and people you might know.", icon: "person.2.wave.2", tint: .purple) {
            LKCard(title: "Inbox" + ((inbox?.unread ?? 0) > 0 ? " · \(inbox!.unread) new" : "")) {
                if inbox?.items.isEmpty ?? true { LKNote("Nothing yet.", inset: 0) }
                ForEach(inbox?.items.prefix(30) ?? [], id: \.id) { i in
                    LKRow(icon: i.dropKind == "eq" ? "slider.vertical.3" : "music.note", tint: .purple, title: i.title ?? i.kind.capitalized,
                          subtitle: [i.from.displayName ?? i.from.username, i.note].compactMap { $0 }.joined(separator: " · "), chevron: false)
                        .opacity(i.seen ? 0.7 : 1)
                        .contextMenu {
                            Button("Mute \(i.from.displayName ?? i.from.username ?? "them")", systemImage: "speaker.slash") { Task { _ = await socialMute(userId: i.from.userId, muted: true) } }
                            Button("Report", systemImage: "flag", role: .destructive) { Task { _ = await socialReport(userId: i.from.userId, kind: "drop", targetId: i.id, reason: nil, block: false) } }
                            Button("Report and block", systemImage: "hand.raised", role: .destructive) { Task { _ = await socialReport(userId: i.from.userId, kind: "drop", targetId: i.id, reason: nil, block: true) } }
                        }
                        .onTapGesture { Task { if i.dropKind == "eq", let id = i.sourceTrackId, let p = await eqGalleryGet(id: id) { _ = studioEdit(settings: p.settings, merge: false); SoundPlus.apply() } } }
                }
            }
            if let c = challenge {
                LKCard(title: "This week: \(c.theme)", footer: c.lastTheme.map { "Last week: \($0)" }) {
                    ForEach(c.entries, id: \.userId) { e in
                        LKRow(icon: c.myVote == e.userId ? "hand.thumbsup.fill" : "hand.thumbsup", tint: .purple, title: e.title, subtitle: e.name, value: "\(e.votes)", chevron: false)
                            .onTapGesture { Task { _ = await challengeVote(userId: e.userId); challenge = await challengeCurrent() } }
                    }
                }
            }
            if !streaks.isEmpty {
                LKCard(title: "Sharing streaks") { ForEach(streaks, id: \.userId) { s in LKRow(icon: "flame", tint: .orange, title: s.name, value: "\(s.days) days", chevron: false) } }
            }
            if let s = sugg, s.optedIn, !s.people.isEmpty {
                LKCard(title: "People you might know") {
                    ForEach(s.people, id: \.userId) { p in
                        LKRow(icon: "person.badge.plus", tint: .purple, title: p.name, subtitle: "\(p.mutualFriends) mutual · \(p.taste)% taste match", chevron: false)
                    }
                }
            }
        }
        .task {
            async let a = socialInbox(); async let b = challengeCurrent(); async let c = shareStreaks(); async let d = friendSuggestions2()
            inbox = await a
            challenge = await b
            streaks = await c
            sugg = await d
        }
    }
}

// MARK: - Sync Center

struct SyncCenterView: View {
    @State private var status: SyncStatus?
    @State private var devices: [AccountDevice] = []
    @State private var conflicts: [SyncConflict] = []
    @State private var points: [RestorePoint] = []
    @State private var kinds = sync2Kinds()
    @State private var passphrase = ""
    @State private var note: String?
    @State private var exportURL: URL?
    @State private var importing = false

    var body: some View {
        LKPage(title: "Sync Center", subtitle: "Everything your account keeps in step across your devices.", icon: "arrow.triangle.2.circlepath", tint: .blue) {
            if let s = status {
                LKCard(footer: s.lastError) {
                    LKRow(icon: s.pending == 0 ? "checkmark.icloud" : "icloud.and.arrow.up", tint: .blue, title: s.pending == 0 ? "Up to date" : "\(s.pending) changes waiting", chevron: false)
                    LKButtonRow(icon: "arrow.clockwise", tint: .blue, title: "Sync now") { Task { _ = await sync2Flush(); _ = await sync2Pull(); await load() } }
                }
                LKCard(title: "What syncs") {
                    ForEach(kinds, id: \.kind) { k in
                        LKToggle(icon: "circle.grid.2x2", tint: .blue, title: k.title, subtitle: s.kinds.first { $0.kind == k.kind }.map { "\($0.count) items" },
                                 isOn: Binding(get: { k.on }, set: { sync2SetKind(kind: k.kind, on: $0); kinds = sync2Kinds() }))
                    }
                }
            }
            if !conflicts.isEmpty {
                LKCard(title: "Needs a decision", footer: "Both devices changed these playlists. Merged keeps every song from both.") {
                    ForEach(conflicts, id: \.id) { c in
                        Menu {
                            Button("Merge both") { resolve(c, "merged") }
                            Button("Keep this device's") { resolve(c, "device") }
                            Button("Keep the other's") { resolve(c, "server") }
                        } label: { LKRow(icon: "exclamationmark.triangle", tint: .orange, title: c.name, subtitle: "\(c.deviceSongs.count) here · \(c.serverSongs.count) there") }
                    }
                }
            }
            LKCard(title: "Devices") {
                ForEach(devices, id: \.deviceId) { d in
                    LKRow(icon: d.platform == "ios" ? "iphone" : "desktopcomputer", tint: .blue, title: d.name + (d.thisDevice ? " (this one)" : ""), subtitle: "\(d.model) · last seen \(d.lastSeen.prefix(10))", chevron: false)
                        .contextMenu { if !d.thisDevice { Button("Sign out", systemImage: "rectangle.portrait.and.arrow.right", role: .destructive) { Task { _ = await sync2DeviceSignOut(deviceId: d.deviceId); await load() } } } }
                }
            }
            LKCard(title: "Restore points", footer: "One a day for 30 days. Restoring brings back your playlists and settings from that day.") {
                ForEach(points, id: \.id) { p in
                    LKRow(icon: "clock.arrow.circlepath", tint: .blue, title: p.day, value: "\(p.records) items", chevron: false)
                        .contextMenu { Button("Restore this day", systemImage: "arrow.uturn.backward") { Task { note = await sync2Restore(pointId: p.id) ? "Restored — pulling it down now" : "Couldn't restore"; _ = await sync2Pull() } } }
                }
                LKButtonRow(icon: "plus", tint: .blue, title: "Make one now") { Task { _ = await sync2RestorePointNow(); points = await sync2RestorePoints() } }
            }
            LKCard(title: "Private data", footer: "Vault items are encrypted on this device with your passphrase before they sync. Lumisound can't read them, and can't recover the passphrase.") {
                if status?.vaultReady == true {
                    LKRow(icon: "lock.shield", tint: .green, title: "Encryption on", chevron: false)
                } else {
                    LKField(placeholder: "Passphrase", text: $passphrase, secure: true)
                    LKButtonRow(icon: "key", tint: .blue, title: "Turn on encryption") {
                        guard let account = SocialService.shared?.myProfile?.userId else { note = "Sign in first"; return }
                        let p = passphrase
                        Task {
                            let r = await Task.detached(priority: .userInitiated) { sync2VaultUnlock(passphrase: p, accountId: account) }.value
                            if r.ok, let key = r.keyHex { KeychainTokenStore.set(key, account: "lumi_vault_key"); note = "Encryption on" } else { note = r.error }
                            passphrase = ""; await load()
                        }
                    }
                }
            }
            LKCard(title: "Your data") {
                LKButtonRow(icon: "square.and.arrow.up", tint: .blue, title: "Export everything") {
                    Task {
                        let path = FileManager.default.temporaryDirectory.appendingPathComponent("Lumisound-account.zip").path
                        if let err = await accountExport(path: path) { note = err } else { exportURL = URL(fileURLWithPath: path) }
                    }
                }
                if let exportURL { ShareLink(item: exportURL) { LKRow(icon: "doc.zipper", tint: .blue, title: "Share the export", chevron: false) } }
                LKButtonRow(icon: "square.and.arrow.down", tint: .blue, title: "Import an export") { importing = true }
            }
            if let note { LKNote(note, inset: 0) }
        }
        .task { await load() }
        .fileImporter(isPresented: $importing, allowedContentTypes: [.zip]) { r in
            guard case let .success(url) = r, url.startAccessingSecurityScopedResource() else { return }
            Task {
                defer { url.stopAccessingSecurityScopedResource() }
                note = await accountImport(path: url.path) ?? "Imported"
            }
        }
    }

    private func resolve(_ c: SyncConflict, _ choice: String) {
        Task { _ = await sync2ConflictResolve(id: c.id, choice: choice); conflicts = await sync2Conflicts() }
    }

    private func load() async {
        async let s = sync2Status(); async let d = sync2Devices(); async let c = sync2Conflicts(); async let p = sync2RestorePoints()
        status = await s
        devices = await d
        conflicts = await c
        points = await p
        kinds = sync2Kinds()
    }
}

// MARK: - Downloads+

struct DownloadsPlusView: View {
    @State private var s = dlplusSettings()
    @State private var ledger: [LedgerEntry] = []
    @State private var stats = dlTransferStats()

    var body: some View {
        LKPage(title: "Download Settings", subtitle: "Speed, networks, quality and naming.", icon: "arrow.down.circle.dotted", tint: .blue) {
            LKCard(footer: stats.resumed > 0 ? "\(stats.resumed) downloads carried on after a dropped connection." : nil) {
                LKControlRow(icon: "speedometer", tint: .blue, title: "Speed limit", value: s.capMbps > 0 ? String(format: "%.0f Mbps", s.capMbps) : "None") {
                    Slider(value: $s.capMbps, in: 0...100, step: 5) { e in if !e { save() } }
                }
                LKToggle(icon: "personalhotspot", tint: .blue, title: "Pause on a Personal Hotspot", isOn: bind(\.pauseOnHotspot))
                LKToggle(icon: "antenna.radiowaves.left.and.right.slash", tint: .blue, title: "Pause in Low Data Mode", isOn: bind(\.pauseOnLowData))
            }
            LKCard {
                LKToggle(icon: "music.note", tint: .blue, title: "Prefer the official audio", subtitle: "Skips music videos with intros and skits", isOn: bind(\.preferOfficialAudio))
                LKToggle(icon: "checkmark.seal", tint: .blue, title: "Check and analyse every download", subtitle: "Plays it through once, measures loudness, tempo and key, keeps lyrics inside the file", isOn: bind(\.verifyAndAnalyze))
                LKToggle(icon: "dot.radiowaves.left.and.right", tint: .blue, title: "Download new releases overnight", subtitle: "From Release Radar", isOn: bind(\.radarAuto))
            }
            LKCard(title: "File names", footer: "Use {artist} {album} {track} {title} {year}; “/” makes folders.") {
                LKField(placeholder: "{artist} - {title}", text: $s.nameTemplate, mono: true)
                LKNote("Example: " + exportName(template: s.nameTemplate, tags: NameTags(title: "Song", artist: "Artist", album: "Album", track: 3, year: "2026"), ext: "flac"), inset: 0)
            }
            LKCard(title: "Last 30 days") {
                if ledger.isEmpty { LKNote("Nothing downloaded yet.", inset: 0) }
                ForEach(ledger.prefix(50), id: \.filename) { e in
                    LKRow(icon: "arrow.down.circle", tint: .blue, title: e.title, subtitle: "\(e.artist) · \(e.origin)", value: ByteCountFormatter.string(fromByteCount: Int64(e.bytes), countStyle: .file), chevron: false)
                }
            }
        }
        .onDisappear { save() }
        .task { ledger = dlLedger() }
    }

    private func bind(_ k: WritableKeyPath<DlPlusSettings, Bool>) -> Binding<Bool> {
        Binding(get: { s[keyPath: k] }, set: { s[keyPath: k] = $0; save() })
    }

    private func save() {
        dlplusSettingsSet(s: s)
        s = dlplusSettings()
    }
}
