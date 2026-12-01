import SwiftUI

/// Weekly Friends Recap and Ghost session. The bridge builds the recap, the
/// core turns it into records (`friendsRecapParse`); ghost requests and
/// answers are core-shaped too (`ghostRequestBody` / `ghostParse`).
struct FriendsRecapView: View {
    @State private var recap: FriendsRecap?
    @State private var loading = true
    @State private var ghost = GhostState(enabled: false, until: nil)
    @State private var ghostBusy = false

    var body: some View {
        LKPage(title: "Friends Recap", subtitle: "Your week in music, next to your friends'.", icon: "person.2.wave.2", tint: .purple) {
            LKCard(title: "Ghost session", footer: "While it's on, friends see you offline and nothing you play is recorded — no history, taste, recommendations, streaks or scrobbles.") {
                LKToggle(icon: "eye.slash", tint: .gray, title: "Listen privately", subtitle: ghost.enabled ? ghostUntil : "Off", isOn: Binding(get: { ghost.enabled }, set: { setGhost($0) }))
            }
            if loading {
                ProgressView().frame(maxWidth: .infinity).padding(.top, 30)
            } else if let recap {
                LKCard {
                    Text(recap.headline)
                        .font(AppTheme.headlineFont(size: 18))
                        .foregroundStyle(AppTheme.textPrimary)
                    HStack(spacing: 10) {
                        LKStat(value: "\(recap.you.plays)", label: "your plays")
                        LKStat(value: "\(recap.you.minutes)", label: "minutes")
                    }
                    if let t = recap.you.topTrack {
                        LKRow(icon: "music.note", title: t.title, subtitle: "Your most played · \(t.artist)", chevron: false)
                    }
                }
                ForEach(recap.friends, id: \.userId) { f in
                    LKCard(title: f.name) {
                        HStack(spacing: 10) {
                            LKStat(value: "\(f.plays)", label: "plays")
                            LKStat(value: "\(f.minutes)", label: "minutes")
                            LKStat(value: "\(f.matchPercent)%", label: "match")
                        }
                        if let t = f.topTrack {
                            LKRow(icon: "music.note", title: t.title, subtitle: "Top track · \(t.artist)", chevron: false)
                        }
                        if !f.sharedTracks.isEmpty {
                            LKNote("You both played: " + f.sharedTracks.map(\.title).joined(separator: ", "), inset: 0)
                        }
                    }
                }
            } else {
                LKEmpty(icon: "person.2", title: "No recap yet", message: "Sign in and add friends to see your week together.")
            }
        }
        .task { await load() }
    }

    private var ghostUntil: String {
        guard let until = ghost.until, let date = ISO8601DateFormatter().date(from: until) else { return "On" }
        if date.timeIntervalSinceNow > 7 * 86_400 { return "On until you turn it off" }
        return "On until " + date.formatted(date: .omitted, time: .shortened)
    }

    private func load() async {
        guard let account = AccountService.shared, account.isLoggedIn else {
            loading = false
            return
        }
        async let r = try? account._makeRequest("/api/social/recap/weekly", method: "GET", bodyData: nil)
        async let g = try? account._makeRequest("/user/ghost", method: "GET", bodyData: nil)
        let (recapData, ghostData) = await (r, g)
        recap = recapData.flatMap { friendsRecapParse(body: $0) }
        if let ghostData { ghost = ghostParse(body: ghostData) }
        loading = false
    }

    private func setGhost(_ on: Bool) {
        guard let account = AccountService.shared, !ghostBusy else { return }
        ghostBusy = true
        Task {
            let body = ghostRequestBody(enabled: on, hours: nil)
            if let data = try? await account._makeRequest("/user/ghost", method: "PUT", bodyData: body) {
                ghost = ghostParse(body: data)
            }
            ghostBusy = false
        }
    }
}
