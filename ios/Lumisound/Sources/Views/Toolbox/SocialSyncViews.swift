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

// MARK: - Profile 2 (2026-12-18), spread over the Profile tab and Edit Profile
//
// "My Profile" used to be its own Toolbox page that repeated what the
// profile already had (a second status, a second Rewind, a second set of
// privacy switches). Its parts now live where profiles live:
// listening stats and guestbook approval on your own profile, the extra
// privacy choices in Edit Profile → Privacy, the QR code behind the
// profile's Share button, close friends (and their alerts) on Friends.

/// Your listening for a week, month, year or all time (bridge stats), with
/// your Rewind one tap away. Shown on your own profile.
struct ProfileListeningCard: View {
    let tint: Color
    @State private var stats: ListenStats?
    @State private var range = "month"
    @State private var loading = true

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Picker("Period", selection: $range) {
                Text("Week").tag("week"); Text("Month").tag("month"); Text("Year").tag("year"); Text("All").tag("all")
            }
            .pickerStyle(.segmented)
            .accessibilityIdentifier("profile.listening.range")
            HStack(spacing: 10) {
                // "…" while loading, "–" when it couldn't be loaded.
                let none = loading ? "…" : "–"
                tile(stats.map { compact($0.minutes) } ?? none, "minutes", "clock.fill")
                tile(stats.map { compact($0.plays) } ?? none, "plays", "play.fill")
                tile(stats.map { compact($0.artists) } ?? none, "artists", "music.mic")
                tile(stats.map { "\($0.activeDays)" } ?? none, "days", "calendar")
            }
            if let s = stats, !s.topArtists.isEmpty {
                VStack(spacing: 8) {
                    ForEach(Array(s.topArtists.prefix(3).enumerated()), id: \.offset) { i, a in
                        HStack(spacing: 10) {
                            Text("\(i + 1)").font(.caption.weight(.heavy).monospacedDigit()).foregroundStyle(tint).frame(width: 16)
                            Text(a.artist).font(.subheadline.weight(.semibold)).foregroundStyle(AppTheme.textPrimary).lineLimit(1)
                            Spacer()
                            Text("\(a.plays) plays").font(.caption.monospacedDigit()).foregroundStyle(AppTheme.textSecondary)
                        }
                    }
                }
            }
            if let s = stats, s.streakDays > 0 || s.newArtists > 0 {
                Text("\(s.streakDays)-day streak · \(s.newArtists) new artists")
                    .font(.caption).foregroundStyle(AppTheme.textSecondary)
            }
            NavigationLink { RewindView() } label: {
                Label("Your Rewind", systemImage: "gift.fill")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(tint)
                    .frame(maxWidth: .infinity)
                    .padding(.vertical, 10)
                    .background(Capsule().fill(tint.opacity(0.14)))
            }
            .buttonStyle(PressableButtonStyle())
            .accessibilityIdentifier("profile.rewind")
        }
        .task(id: range) {
            loading = true
            stats = await profileStats(range: range)
            loading = false
        }
    }

    private func tile(_ value: String, _ label: String, _ icon: String) -> some View {
        VStack(spacing: 4) {
            Image(systemName: icon).font(.caption.weight(.bold)).foregroundStyle(tint)
            Text(value).font(.headline.monospacedDigit()).foregroundStyle(AppTheme.textPrimary).lineLimit(1).minimumScaleFactor(0.7)
            Text(label).font(.caption2).foregroundStyle(AppTheme.textSecondary)
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 10)
        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(tint.opacity(0.10)))
    }

    private func compact(_ n: Int64) -> String { Int(n).formatted(.number.notation(.compactName)) }
}

/// Guestbook messages waiting for your approval (shown on your own profile).
struct GuestbookApprovalList: View {
    let tint: Color
    var onChange: () -> Void = {}
    @State private var pending: [GuestbookEntry] = []

    var body: some View {
        Group {
            if !pending.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Label("\(pending.count) waiting for you", systemImage: "tray.and.arrow.down.fill")
                        .font(.caption.weight(.bold)).foregroundStyle(tint)
                    ForEach(pending, id: \.id) { e in
                        VStack(alignment: .leading, spacing: 6) {
                            Text(e.author.displayName ?? e.author.username ?? "Someone").font(.subheadline.weight(.semibold)).foregroundStyle(AppTheme.textPrimary)
                            Text(e.body).font(.footnote).foregroundStyle(AppTheme.textSecondary)
                            HStack(spacing: 8) {
                                Button { answer(e, true) } label: {
                                    Label("Show", systemImage: "checkmark").font(.caption.weight(.bold)).padding(.horizontal, 12).padding(.vertical, 6).background(Capsule().fill(tint.opacity(0.18)))
                                }
                                .accessibilityIdentifier("guestbook.approve")
                                Button(role: .destructive) { answer(e, false) } label: {
                                    Label("Remove", systemImage: "trash").font(.caption.weight(.bold)).padding(.horizontal, 12).padding(.vertical, 6).background(Capsule().fill(AppTheme.error.opacity(0.14)))
                                }
                                .accessibilityIdentifier("guestbook.remove")
                            }
                            .buttonStyle(.plain)
                            .foregroundStyle(tint)
                        }
                        .padding(12)
                        .background(RoundedRectangle(cornerRadius: 14, style: .continuous).fill(Color.white.opacity(0.05)))
                    }
                }
            }
        }
        .task { pending = await guestbookPending() }
    }

    private func answer(_ e: GuestbookEntry, _ approve: Bool) {
        Task {
            _ = await guestbookAnswer(commentId: e.id, approve: approve)
            pending = await guestbookPending()
            onChange()
        }
    }
}

/// The 2026-12-18 privacy choices, for Edit Profile → Privacy: who sees each
/// section (the two sections that have their own switch there are left out;
/// see core `privacy_menu_sections`), and the opt-ins.
struct ProfilePrivacyExtras: View {
    let tint: Color
    @State private var me: ProfileExt?
    @State private var error: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let me {
                ForEach(privacyMenuSections(), id: \.self) { sec in
                    let level = me.privacy.first { $0.section == sec }?.level ?? "friends"
                    HStack {
                        Text(sec.replacingOccurrences(of: "_", with: " ").capitalized).foregroundStyle(AppTheme.textPrimary)
                        Spacer()
                        Menu {
                            ForEach([("everyone", "Everyone"), ("friends", "Friends"), ("close", "Close friends"), ("me", "Only me")], id: \.0) { l in
                                Button { setLevel(sec, l.0) } label: {
                                    if l.0 == level { Label(l.1, systemImage: "checkmark") } else { Text(l.1) }
                                }
                            }
                        } label: {
                            HStack(spacing: 4) { Text(levelName(level)); Image(systemName: "chevron.up.chevron.down").font(.caption2) }
                                .font(.subheadline.weight(.semibold)).foregroundStyle(tint)
                        }
                        .accessibilityIdentifier("privacy.\(sec)")
                    }
                }
                Divider().background(AppTheme.textSecondary.opacity(0.2))
                Toggle("Suggest me to people", isOn: Binding(get: { me.discoverable }, set: { save(ProfileEdit(discoverable: $0)) })).tint(tint)
                Toggle("Show me on leaderboards", isOn: Binding(get: { me.leaderboards }, set: { save(ProfileEdit(leaderboards: $0)) })).tint(tint)
                Toggle("Read receipts", isOn: Binding(get: { me.readReceipts }, set: { save(ProfileEdit(readReceipts: $0)) })).tint(tint)
            } else {
                ProgressView().tint(tint).frame(maxWidth: .infinity)
            }
            if let error { Text(error).font(.caption).foregroundStyle(AppTheme.error) }
        }
        .foregroundStyle(AppTheme.textPrimary)
        .task { me = await profileMe() }
    }

    private func levelName(_ l: String) -> String {
        switch l { case "everyone": "Everyone"; case "close": "Close friends"; case "me": "Only me"; default: "Friends" }
    }

    private func setLevel(_ sec: String, _ level: String) {
        guard let me else { return }
        var p = me.privacy.filter { $0.section != sec }
        p.append(PrivacyEntry(section: sec, level: level))
        save(ProfileEdit(privacy: p))
    }

    private func save(_ e: ProfileEdit) {
        Task {
            let r = await profileSave(edit: e)
            if let p = r.profile { me = p }
            error = r.error
        }
    }

    /// A Share-now-playing / guestbook switch changed in Edit Profile: move
    /// its section's level with it (core `privacy_follow_switch`).
    static func follow(section: String, on: Bool) {
        Task {
            guard let me = await profileMe() else { return }
            _ = await profileSave(edit: ProfileEdit(privacy: privacyFollowSwitch(current: me.privacy, section: section, on: on)))
        }
    }
}

extension ProfileEdit {
    init(showcase: [ShowcaseSlot]? = nil, privacy: [PrivacyEntry]? = nil, status: StatusEdit?? = nil, discoverable: Bool? = nil, leaderboards: Bool? = nil, readReceipts: Bool? = nil, alerts: AlertPrefs? = nil) {
        self.init(showcase: showcase, privacy: privacy, status: status, theme: nil, anthem: nil, looks: nil, activeLook: nil, discoverable: discoverable, leaderboards: leaderboards, readReceipts: readReceipts, alerts: alerts)
    }
}

/// A profile's QR card and link (the profile's Share button).
struct ProfileQRView: View {
    var userId: String? = nil
    var username: String? = nil
    @State private var card: ShareCard?
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        LKPage(title: "Share profile", subtitle: username.map { "@\($0)" }, icon: "qrcode", tint: .pink) {
            if let c = card {
                LKCard {
                    Canvas { ctx, size in
                        let n = Int(c.qrSize), cell = min(size.width, size.height) / CGFloat(max(n, 1))
                        for y in 0..<n { for x in 0..<n where c.qrDark[y * n + x] {
                            ctx.fill(Path(CGRect(x: CGFloat(x) * cell, y: CGFloat(y) * cell, width: cell, height: cell)), with: .color(.black))
                        } }
                    }
                    .aspectRatio(1, contentMode: .fit)
                    .padding(14)
                    .background(RoundedRectangle(cornerRadius: 18, style: .continuous).fill(.white))
                    .padding()
                    .accessibilityLabel("QR code for this profile")
                    ShareLink(item: c.link) { LKRow(icon: "link", tint: .pink, title: "Share link", chevron: false) }
                }
            } else {
                ProgressView().frame(maxWidth: .infinity).padding(.vertical, 40)
            }
        }
        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
        .task {
            if let id = userId ?? SocialService.shared?.myProfile?.userId { card = profileShareCard(userId: id) }
        }
    }
}

struct CloseFriendsView: View {
    @State private var close: Set<String> = []
    @State private var alerts: AlertPrefs?
    private var friends: [SocialFriend] { SocialService.shared?.friends ?? [] }
    var body: some View {
        LKPage(title: "Close friends", subtitle: "They can see sections set to “Close friends”, and you can be alerted when they drop a song or open a room.", icon: "star.circle", tint: .pink) {
            if let a = alerts {
                LKCard(title: "Alerts", footer: "A notification when a close friend drops you a song or opens a listening room.") {
                    LKToggle(icon: "music.note", tint: .pink, title: "They drop a song", isOn: Binding(get: { a.drop }, set: { var n = a; n.drop = $0; saveAlerts(n) }))
                    LKToggle(icon: "person.3", tint: .pink, title: "They open a room", isOn: Binding(get: { a.room }, set: { var n = a; n.room = $0; saveAlerts(n) }))
                }
            }
            LKCard(title: "Your friends") {
                if friends.isEmpty { LKNote("Add friends first; then pick your close ones here.", inset: 0) }
                ForEach(friends, id: \.id) { f in
                    LKToggle(icon: "person", tint: .pink, title: f.displayName ?? f.username, isOn: Binding(get: { close.contains(f.id) }, set: { on in
                        Task { if await closeFriendSet(userId: f.id, close: on) == nil { if on { close.insert(f.id) } else { close.remove(f.id) } } }
                    }))
                }
            }
        }
        .task {
            close = Set(await closeFriends())
            alerts = await profileMe()?.alerts
        }
    }

    private func saveAlerts(_ a: AlertPrefs) {
        alerts = a
        Task { if let p = await profileSave(edit: ProfileEdit(alerts: a)).profile { alerts = p.alerts } }
    }
}

// MARK: - Friends tab extras (2026-12-18)
//
// The weekly challenge, sharing streaks and people you might know, shown as
// sections on the Friends tab. (They were a separate Toolbox "Social" page;
// its inbox repeated Song Drops, which now shows EQ shares too.)

struct FriendsExtrasSections: View {
    let tint: Color
    @State private var challenge: Challenge?
    @State private var streaks: [ShareStreak] = []
    @State private var sugg: Suggestions?

    var body: some View {
        VStack(alignment: .leading, spacing: 18) {
            if let c = challenge, !c.entries.isEmpty || !c.theme.isEmpty {
                section("This week: \(c.theme)", icon: "trophy.fill") {
                    if c.entries.isEmpty {
                        Text("No songs in yet. Drop one from a song's menu.").font(.footnote).foregroundStyle(AppTheme.textSecondary)
                    }
                    ForEach(c.entries, id: \.userId) { e in
                        Button { Task { _ = await challengeVote(userId: e.userId); challenge = await challengeCurrent() } } label: {
                            HStack(spacing: 12) {
                                Image(systemName: c.myVote == e.userId ? "hand.thumbsup.fill" : "hand.thumbsup").foregroundStyle(tint).frame(width: 22)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(e.title).font(.subheadline.weight(.semibold)).foregroundStyle(AppTheme.textPrimary).lineLimit(1)
                                    Text(e.name).font(.caption).foregroundStyle(AppTheme.textSecondary).lineLimit(1)
                                }
                                Spacer()
                                Text("\(e.votes)").font(.subheadline.weight(.bold).monospacedDigit()).foregroundStyle(tint)
                            }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("challenge.vote")
                    }
                    if let last = c.lastTheme { Text("Last week: \(last)").font(.caption).foregroundStyle(AppTheme.textSecondary) }
                }
            }
            if !streaks.isEmpty {
                section("Sharing streaks", icon: "flame.fill") {
                    ScrollView(.horizontal, showsIndicators: false) {
                        HStack(spacing: 10) {
                            ForEach(streaks, id: \.userId) { s in
                                VStack(spacing: 6) {
                                    SocialAvatarView(userId: s.userId, size: 48)
                                    Text(s.name).font(.caption.weight(.semibold)).foregroundStyle(AppTheme.textPrimary).lineLimit(1)
                                    Label("\(s.days)", systemImage: "flame.fill").font(.caption2.weight(.bold)).foregroundStyle(.orange)
                                }
                                .frame(width: 76)
                            }
                        }
                    }
                }
            }
            if let s = sugg, s.optedIn, !s.people.isEmpty {
                section("People you might know", icon: "person.badge.plus") {
                    ForEach(s.people, id: \.userId) { p in
                        NavigationLink { PublicProfileView(userId: p.userId) } label: {
                            HStack(spacing: 12) {
                                SocialAvatarView(userId: p.userId, size: 36)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(p.name).font(.subheadline.weight(.semibold)).foregroundStyle(AppTheme.textPrimary)
                                    Text("\(p.mutualFriends) mutual · \(p.taste)% taste match").font(.caption).foregroundStyle(AppTheme.textSecondary)
                                }
                                Spacer()
                                Image(systemName: "chevron.right").font(.caption.weight(.bold)).foregroundStyle(AppTheme.textSecondary)
                            }
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
        .task {
            async let b = challengeCurrent(); async let c = shareStreaks(); async let d = friendSuggestions2()
            challenge = await b
            streaks = await c
            sugg = await d
        }
    }

    private func section<C: View>(_ title: String, icon: String, @ViewBuilder content: () -> C) -> some View {
        VStack(alignment: .leading, spacing: 10) {
            Label(title, systemImage: icon).font(.headline).foregroundStyle(AppTheme.textPrimary)
            content()
        }
        .padding(16)
        .cellSurface(in: RoundedRectangle(cornerRadius: 22, style: .continuous), fallback: tint.opacity(0.10))
        .padding(.horizontal, 16)
    }
}

/// EQ presets friends shared with you (the inbox's "eq" drops), for Song
/// Drops: tap to use one; long-press to mute or report who sent it.
struct EQSharesInbox: View {
    @State private var items: [InboxItem] = []
    @State private var note: String?

    var body: some View {
        Group {
            if !items.isEmpty {
                VStack(alignment: .leading, spacing: 10) {
                    Label("EQ presets for you", systemImage: "slider.vertical.3").font(.headline).foregroundStyle(AppTheme.textPrimary)
                    ForEach(items, id: \.id) { i in
                        Button { use(i) } label: {
                            HStack(spacing: 12) {
                                Image(systemName: "slider.vertical.3").foregroundStyle(.indigo).frame(width: 22)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(i.title ?? "EQ preset").font(.subheadline.weight(.semibold)).foregroundStyle(AppTheme.textPrimary)
                                    Text([i.from.displayName ?? i.from.username, i.note].compactMap { $0 }.joined(separator: " · ")).font(.caption).foregroundStyle(AppTheme.textSecondary)
                                }
                                Spacer()
                                Text("Use").font(.caption.weight(.bold)).foregroundStyle(.indigo)
                            }
                            .opacity(i.seen ? 0.75 : 1)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .contextMenu { SenderSafetyMenu(from: i.from, kind: "drop", targetId: i.id) }
                    }
                    if let note { Text(note).font(.caption).foregroundStyle(AppTheme.textSecondary) }
                }
                .padding(14)
                .cellSurface(in: RoundedRectangle(cornerRadius: 20, style: .continuous), fallback: Color.indigo.opacity(0.12))
            }
        }
        .task { items = await socialInbox().items.filter { $0.dropKind == "eq" } }
    }

    private func use(_ i: InboxItem) {
        Task {
            guard let id = i.sourceTrackId, let p = await eqGalleryGet(id: id) else { note = "That preset isn't available any more."; return }
            var s = p.settings
            s.enabled = true
            _ = studioEdit(settings: s, merge: false)
            SoundPlus.apply()
            note = "Now using “\(i.title ?? p.name)” in EQ Studio"
        }
    }
}

/// Mute / report / report-and-block for whoever sent something.
struct SenderSafetyMenu: View {
    let from: PersonRef
    let kind: String
    let targetId: String
    var body: some View {
        Button("Mute \(from.displayName ?? from.username ?? "them")", systemImage: "speaker.slash") { Task { _ = await socialMute(userId: from.userId, muted: true) } }
        Button("Report", systemImage: "flag", role: .destructive) { Task { _ = await socialReport(userId: from.userId, kind: kind, targetId: targetId, reason: nil, block: false) } }
        Button("Report and block", systemImage: "hand.raised", role: .destructive) { Task { _ = await socialReport(userId: from.userId, kind: kind, targetId: targetId, reason: nil, block: true) } }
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
            // Sync Center is the one home for devices and backups: the older
            // Active Sessions and Backup History screens open from here.
            LKCard(title: "Devices", footer: "Long-press a device to sign it out. Every sign-in lists each login, including the web player.") {
                LKLink(icon: "laptopcomputer.and.iphone", tint: .blue, title: "Every sign-in") { ActiveSessionsView() }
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
                LKLink(icon: "clock.badge.checkmark", tint: .blue, title: "Backups before each sync", subtitle: "Taken before every push and restore") {
                    BackupHistoryView().lumiScreen("Backup History")
                }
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

/// Download Settings (2026-12-18): shown inline on Settings → Downloads
/// (where downloads were already set up) rather than as a Toolbox page.
struct DownloadsPlusView: View {
    var body: some View {
        LKPage(title: "Download Settings", subtitle: "Speed, networks, quality and naming.", icon: "arrow.down.circle.dotted", tint: .blue) {
            DownloadsPlusCards()
        }
    }
}

/// The Download Settings cards, for embedding in a settings page.
struct DownloadsPlusCards: View {
    @State private var s = dlplusSettings()
    @State private var ledger: [LedgerEntry] = []
    @State private var stats = dlTransferStats()

    var body: some View {
        Group {
            LKCard(title: "Speed and networks", footer: stats.resumed > 0 ? "\(stats.resumed) downloads carried on after a dropped connection." : "Downloads that drop carry on where they stopped.") {
                LKControlRow(icon: "speedometer", tint: .blue, title: "Speed limit", value: s.capMbps > 0 ? String(format: "%.0f Mbps", s.capMbps) : "None") {
                    Slider(value: $s.capMbps, in: 0...100, step: 5) { e in if !e { save() } }
                }
                LKToggle(icon: "personalhotspot", tint: .blue, title: "Pause on a Personal Hotspot", isOn: bind(\.pauseOnHotspot))
                LKToggle(icon: "antenna.radiowaves.left.and.right.slash", tint: .blue, title: "Pause in Low Data Mode", isOn: bind(\.pauseOnLowData))
            }
            LKCard(title: "What gets downloaded") {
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
