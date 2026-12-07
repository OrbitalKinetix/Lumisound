import AppIntents
import Foundation
import WidgetKit

// MARK: - Transport buttons for widgets and the Live Activity
//
// Each is also a `LiveActivityIntent`: iOS lets an app update its Live
// Activity from the background while such an intent runs, but drops updates
// from an app that is merely playing audio in the background. So a skip from
// the Lock Screen updates the card at once (see `LiveActivityManager.flush`).
//
// Compiled into BOTH the app and the widget extension. That is what lets iOS
// run these in the app's own process: an `AudioPlaybackIntent` attached to a
// widget or Live Activity button is executed in the app (launching it in the
// background if it is not running) when the app target contains the same
// intent type.
//
// These lived in the widget extension alone and worked by posting a Darwin
// notification for the app to pick up. A Darwin notification only reaches a
// process that is running, and a paused app is suspended within seconds of
// leaving the foreground, so Play on the Lock Screen / Dynamic Island usually
// went nowhere: pause worked (audio keeps the app alive) and resume did not.
//
// The Darwin notification remains the fallback for when the intent does run in
// the extension, which is what an older app build installed alongside a newer
// widget would cause.

enum WidgetNotificationNames {
    static let togglePlayback = "com.lumisound.ios.widget.togglePlayback"
    static let skipNext       = "com.lumisound.ios.widget.skipNext"
    static let skipPrevious   = "com.lumisound.ios.widget.skipPrevious"
    static let toggleFavorite = "com.lumisound.ios.widget.toggleFavorite"
}

enum LumisoundPlaybackCommand: Sendable {
    case togglePlayback
    case skipNext
    case skipPrevious
    case toggleFavorite
    /// Control Center toggles say what they want, not "flip it".
    case setPlaying(Bool)
    case setFavorite(Bool)
    /// Jump to an upcoming queue track (Up Next widget rows).
    case playUpNext(trackID: String)
    /// Jump to a fraction (0…1) of the track the Live Activity showed (its
    /// tap-to-seek bar). Ignored when the app is on another track by now.
    case seekToFraction(Double, trackID: String)
    /// Move by seconds (the Live Activity's ±15 s buttons).
    case seekBy(Double)

    /// Darwin fallback for when the intent ran in the widget extension (an
    /// older app build): only the plain commands have one; a set-command
    /// becomes a toggle when the shared snapshot says the state differs.
    var darwinName: String? {
        switch self {
        case .togglePlayback: return WidgetNotificationNames.togglePlayback
        case .skipNext:       return WidgetNotificationNames.skipNext
        case .skipPrevious:   return WidgetNotificationNames.skipPrevious
        case .toggleFavorite: return WidgetNotificationNames.toggleFavorite
        case .setPlaying(let on):
            return NowPlayingSnapshot.load()?.isPlaying == on ? nil : WidgetNotificationNames.togglePlayback
        case .setFavorite(let on):
            return NowPlayingSnapshot.load()?.isFavorite == on ? nil : WidgetNotificationNames.toggleFavorite
        case .playUpNext, .seekToFraction, .seekBy:
            return nil
        }
    }
}

/// Where a command goes once its intent runs.
@MainActor
enum LumisoundPlaybackCommandRouter {
    /// Installed by the app's player at launch; never set in the widget
    /// extension. Returns whether the command was carried out.
    static var handler: (@MainActor (LumisoundPlaybackCommand) -> Bool)?
    /// Installed by the app: waits until the widgets and Live Activity have
    /// been given the command's result. iOS redraws the Live Activity when
    /// the intent returns, so returning before the update has landed showed
    /// the old state until the next redraw (the delay after tapping pause).
    static var settle: (@MainActor () async -> Void)?
    /// Installed by the app: counts each command for the Live Activity
    /// telemetry ("intent.<command>", "intent.darwin_fallback").
    static var telemetry: (@MainActor (String) -> Void)?

    static func perform(_ command: LumisoundPlaybackCommand) async {
        // Inside the app the player may still be starting: a button tapped
        // while the app was not running launches it to run this intent, and
        // the handler is installed when the player is created. Give that a
        // few seconds rather than dropping the tap.
        if !isAppExtension {
            for _ in 0..<50 where handler == nil {
                try? await Task.sleep(nanoseconds: 100_000_000)
            }
        }
        telemetry?("intent." + String(String(describing: command).prefix { $0 != "(" }))
        if let handler, handler(command) {
            await settle?()
            return
        }
        telemetry?("intent.darwin_fallback")
        guard let name = command.darwinName else { return }
        CFNotificationCenterPostNotification(
            CFNotificationCenterGetDarwinNotifyCenter(),
            CFNotificationName(name as CFString),
            nil, nil, true
        )
    }

    private static var isAppExtension: Bool {
        Bundle.main.bundleURL.pathExtension == "appex"
    }
}

// MARK: - Toggle Playback

struct TogglePlaybackIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Toggle Playback"
    static let description = IntentDescription("Play or pause Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.togglePlayback)
        return .result()
    }
}

// MARK: - Skip Previous

struct SkipPreviousIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Skip to Previous"
    static let description = IntentDescription("Skip to the previous track in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.skipPrevious)
        return .result()
    }
}

// MARK: - Skip Next

struct SkipNextIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Skip to Next"
    static let description = IntentDescription("Skip to the next track in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.skipNext)
        return .result()
    }
}

// MARK: - Toggle Favorite

/// Favorites/unfavorites the currently-playing track from a widget or the Live
/// Activity.
///
/// Writes an optimistic flag to the App Group first so the heart flips at once
/// even if the app cannot be reached, then routes the real toggle to the app,
/// whose authoritative value overwrites that guess (see
/// `AudioPlayerManager.toggleFavoriteFromWidget()`).
struct ToggleFavoriteIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Toggle Favorite"
    static let description = IntentDescription("Favorites or unfavorites the current track in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    func perform() async throws -> some IntentResult {
        if var snapshot = NowPlayingSnapshot.load() {
            snapshot.isFavorite.toggle()
            snapshot.save()
            WidgetCenter.shared.reloadAllTimelines()
        }

        await LumisoundPlaybackCommandRouter.perform(.toggleFavorite)
        return .result()
    }
}

// MARK: - Control Center / Lock Screen controls

/// Play/Pause as a Control Center toggle (on = playing).
struct SetPlayingIntent: SetValueIntent, AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Play or Pause"
    static let description = IntentDescription("Plays or pauses Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    @Parameter(title: "Playing")
    var value: Bool

    init() {}

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.setPlaying(value))
        return .result()
    }
}

/// Favourite as a Control Center toggle (on = favourited).
struct SetFavoriteIntent: SetValueIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Favorite Current Track"
    static let description = IntentDescription("Favorites or unfavorites the track playing in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    @Parameter(title: "Favorite")
    var value: Bool

    init() {}

    func perform() async throws -> some IntentResult {
        if var snapshot = NowPlayingSnapshot.load(), snapshot.isFavorite != value {
            snapshot.isFavorite = value
            snapshot.save()
            WidgetCenter.shared.reloadAllTimelines()
        }
        await LumisoundPlaybackCommandRouter.perform(.setFavorite(value))
        return .result()
    }
}

// MARK: - Scrubbing (Live Activity / Dynamic Island)
//
// A Live Activity can't host a Slider, so its progress bar is a row of
// buttons, each seeking to where its segment starts, plus ±15 s buttons.
// Both run in the app's process (AudioPlaybackIntent + LiveActivityIntent,
// compiled into the app too), where the core works out the target
// (`live_activity_seek_target`) and the player's own `seek(to:)` does it.

/// Jumps to a point in the track: one segment of the Live Activity's
/// tap-to-seek bar.
struct SeekToFractionIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Jump to Point in Track"
    static let description = IntentDescription("Jumps to a point in the track playing in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    /// 0 = start of the track, 1 = its end.
    @Parameter(title: "Position")
    var fraction: Double

    /// The track the card showed; the jump is ignored if another one plays now.
    @Parameter(title: "Track")
    var trackID: String

    init() {}

    init(fraction: Double, trackID: String) {
        self.fraction = fraction
        self.trackID = trackID
    }

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.seekToFraction(fraction, trackID: trackID))
        return .result()
    }
}

/// Skips forward or back within the track (the Live Activity's ±15 s buttons).
struct SeekByIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Skip Forward or Back in Track"
    static let description = IntentDescription("Moves forward or back in the track playing in Lumisound.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    /// Negative = back.
    @Parameter(title: "Seconds")
    var seconds: Double

    init() {}

    init(seconds: Double) {
        self.seconds = seconds
    }

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.seekBy(seconds))
        return .result()
    }
}

// MARK: - Up Next

/// Plays an upcoming track from the Up Next widget (skipping to it in the queue).
struct PlayUpNextIntent: AudioPlaybackIntent, LiveActivityIntent {
    static let title: LocalizedStringResource = "Play Up Next Track"
    static let description = IntentDescription("Skips ahead to a track in Lumisound's Up Next.")
    static let openAppWhenRun: Bool = false
    static let isDiscoverable: Bool = false

    @Parameter(title: "Track")
    var trackID: String

    init() {}

    init(trackID: String) {
        self.trackID = trackID
    }

    func perform() async throws -> some IntentResult {
        await LumisoundPlaybackCommandRouter.perform(.playUpNext(trackID: trackID))
        return .result()
    }
}
