import Foundation
import WidgetKit

/// Keeps the "Friends Listening" widget's data in the App Group: who's
/// playing what right now. The widget can't reach the network or the core,
/// so the app fetches the friends list and presence, the core builds the
/// snapshot (`friendsWidgetSnapshot`) and this writes it.
@MainActor
final class FriendsWidgetService {
    static let shared = FriendsWidgetService()
    static let fileName = "friends-listening.json"
    static let widgetKind = "FriendsListening"

    private var lastRefresh = Date.distantPast

    /// At most every 5 minutes (the widget itself refreshes every 15).
    func refreshIfNeeded() {
        guard Date().timeIntervalSince(lastRefresh) > 300 else { return }
        lastRefresh = Date()
        Task { await refresh() }
    }

    func refresh() async {
        guard let account = AccountService.shared, account.isLoggedIn,
              let dir = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.id) else { return }
        async let f = try? account._makeRequest("/api/social/friends", method: "GET", bodyData: nil)
        async let p = try? account._makeRequest("/api/social/presence/friends", method: "GET", bodyData: nil)
        let (friends, presence) = await (f, p)
        guard let friends, let presence else { return }
        let json = friendsWidgetSnapshot(friends: friends, presence: presence, max: 4, now: Date().timeIntervalSince1970)
        do {
            try Data(json.utf8).write(to: dir.appendingPathComponent(Self.fileName), options: .atomic)
            WidgetCenter.shared.reloadTimelines(ofKind: Self.widgetKind)
        } catch {
            appWarn("Friends widget: couldn't write snapshot: \(error.localizedDescription)", category: "widget")
        }
    }
}
