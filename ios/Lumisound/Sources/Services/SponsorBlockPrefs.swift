import Foundation

/// SponsorBlock settings as stored (synced by the core's preference list).
/// The categories, presets and wording live in rust/core/src/sponsorblock.rs.
enum SponsorBlockPrefs {
    static let enabledKey = "sponsorblock_enabled"
    static let categoriesKey = "sponsorblock_categories"

    /// On unless turned off.
    static var enabled: Bool {
        UserDefaults.standard.object(forKey: enabledKey) as? Bool ?? true
    }

    /// Comma list; empty = the recommended set.
    static var categories: String {
        UserDefaults.standard.string(forKey: categoriesKey) ?? ""
    }

    /// The `sponsorblock` query item for a bridge download request, or nil
    /// when SponsorBlock is off.
    static var queryItem: URLQueryItem? {
        sponsorblockParam(enabled: enabled, categories: categories).map { URLQueryItem(name: "sponsorblock", value: $0) }
    }
}
