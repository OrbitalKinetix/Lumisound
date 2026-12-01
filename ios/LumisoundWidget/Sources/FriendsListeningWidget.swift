import SwiftUI
import WidgetKit

// MARK: - Friends Listening widget
//
// What friends are playing right now, on the Home Screen and the Lock
// Screen. The app writes `friends-listening.json` into the App Group
// (FriendsWidgetService); this only reads and draws it.

struct FriendsListeningEntry: TimelineEntry {
    struct Friend: Decodable, Identifiable {
        let user_id: String
        let name: String
        let title: String?
        let artist: String?
        var id: String { user_id }
    }

    let date: Date
    let friends: [Friend]
    let updated: Date?
}

private struct FriendsFile: Decodable {
    let updated: Double
    let friends: [FriendsListeningEntry.Friend]
}

struct FriendsListeningProvider: TimelineProvider {
    func placeholder(in context: Context) -> FriendsListeningEntry {
        FriendsListeningEntry(date: Date(), friends: [.init(user_id: "1", name: "Sam", title: "Song", artist: "Artist")], updated: Date())
    }

    func getSnapshot(in context: Context, completion: @escaping (FriendsListeningEntry) -> Void) {
        completion(read())
    }

    func getTimeline(in context: Context, completion: @escaping (Timeline<FriendsListeningEntry>) -> Void) {
        completion(Timeline(entries: [read()], policy: .after(Date().addingTimeInterval(15 * 60))))
    }

    private func read() -> FriendsListeningEntry {
        guard let dir = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AppGroup.id),
              let data = try? Data(contentsOf: dir.appendingPathComponent("friends-listening.json")),
              let file = try? JSONDecoder().decode(FriendsFile.self, from: data) else {
            return FriendsListeningEntry(date: Date(), friends: [], updated: nil)
        }
        let updated = Date(timeIntervalSince1970: file.updated)
        // Older than an hour: nobody's "now playing" is still true.
        let fresh = Date().timeIntervalSince(updated) < 3600
        return FriendsListeningEntry(date: Date(), friends: fresh ? file.friends : [], updated: updated)
    }
}

struct FriendsListeningView: View {
    @Environment(\.widgetFamily) private var family
    let entry: FriendsListeningEntry

    var body: some View {
        switch family {
        case .accessoryRectangular:
            if let f = entry.friends.first {
                VStack(alignment: .leading, spacing: 1) {
                    Label(f.name, systemImage: "person.wave.2.fill").font(.system(size: 12, weight: .semibold))
                    Text(f.title ?? "").font(.system(size: 12)).lineLimit(1)
                    if entry.friends.count > 1 {
                        Text("+\(entry.friends.count - 1) more listening").font(.system(size: 10)).foregroundStyle(.secondary)
                    }
                }
            } else {
                Label("No friends listening", systemImage: "person.2").font(.system(size: 12))
            }
        default:
            VStack(alignment: .leading, spacing: 8) {
                Text("FRIENDS LISTENING")
                    .font(.system(size: 10, weight: .bold))
                    .tracking(0.8)
                    .foregroundStyle(.purple)
                if entry.friends.isEmpty {
                    Text("Nobody's playing right now.")
                        .font(.system(size: 12))
                        .foregroundStyle(.white.opacity(0.6))
                } else {
                    ForEach(entry.friends.prefix(family == .systemSmall ? 2 : 4)) { f in
                        VStack(alignment: .leading, spacing: 1) {
                            Text(f.name).font(.system(size: 12, weight: .semibold)).foregroundStyle(.white)
                            Text([f.title, f.artist].compactMap { $0 }.joined(separator: " · "))
                                .font(.system(size: 11))
                                .foregroundStyle(.white.opacity(0.7))
                                .lineLimit(1)
                        }
                    }
                }
                Spacer(minLength: 0)
            }
        }
    }
}

struct FriendsListeningWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "FriendsListening", provider: FriendsListeningProvider()) { entry in
            FriendsListeningView(entry: entry)
                .containerBackground(for: .widget) { Color.black }
        }
        .configurationDisplayName("Friends Listening")
        .description("What your friends are playing right now.")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryRectangular])
    }
}
