import ActivityKit
import AppIntents
import SwiftUI
import WidgetKit

/// Lock Screen banner, Dynamic Island, and the small presentation used by the
/// Apple Watch Smart Stack and CarPlay. Content is the same
/// `NowPlayingSnapshot` the Home Screen widgets read; artwork is that
/// snapshot's own per-track thumbnail, so art always matches the title.
struct LumisoundLiveActivity: Widget {
    var body: some WidgetConfiguration {
        ActivityConfiguration(for: LumisoundActivityAttributes.self) { context in
            LiveActivityLockScreen(snapshot: Self.snapshot(context))
                .activityBackgroundTint(Self.snapshot(context).backdropColor.opacity(0.92))
                .activitySystemActionForegroundColor(.white)
        } dynamicIsland: { context in
            let s = Self.snapshot(context)
            let art = s.thumbImage(maxPixel: 180)
            return DynamicIsland {
                DynamicIslandExpandedRegion(.leading) {
                    NowPlayingArtwork(image: art, snapshot: s, height: s.isWide ? 44 : 56, cornerRadius: 12)
                        .padding(.leading, 4)
                }
                DynamicIslandExpandedRegion(.trailing) {
                    Button(intent: ToggleFavoriteIntent()) {
                        Image(systemName: s.isFavorite ? "heart.fill" : "heart")
                            .font(.system(size: 18, weight: .semibold))
                            .foregroundStyle(s.isFavorite ? Color.pink : .white.opacity(0.85))
                            .frame(width: 40, height: 40)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(s.isFavorite ? "Remove from Favorites" : "Add to Favorites")
                }
                DynamicIslandExpandedRegion(.center) {
                    VStack(alignment: .leading, spacing: 2) {
                        NowPlayingLabels(snapshot: s, titleSize: 15, showsDetail: s.nextTrack == nil)
                        UpNextCaption(snapshot: s, size: 11)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                DynamicIslandExpandedRegion(.bottom) {
                    VStack(spacing: 2) {
                        // Tap anywhere on the bar to jump there; ±15 s beside the transport.
                        NowPlayingScrubber(snapshot: s, hitHeight: 18)
                        ZStack {
                            NowPlayingTimeRow(snapshot: s)
                            NowPlayingControls(snapshot: s, size: 18, spacing: 18, showsSeekButtons: true)
                        }
                    }
                    .padding(.horizontal, 4)
                }
            } compactLeading: {
                NowPlayingArtwork(image: art, snapshot: s, height: 24, cornerRadius: 6, square: true)
            } compactTrailing: {
                CompactRing(snapshot: s)
            } minimal: {
                CompactRing(snapshot: s)
            }
            .keylineTint(s.tintColor)
        }
        .supplementalActivityFamilies([.small, .medium])
    }

    /// The activity's own state, or the App Group copy when the app has
    /// published something newer since (an ActivityKit update that was
    /// dropped or arrived out of order around a crossfade, or a skip from a
    /// paused, backgrounded app). Both are written by the same publish, so
    /// whichever has the higher revision is what the player is on now.
    /// Past its stale date (the track ran out with no update from the app),
    /// a playing snapshot shows the track stopped at its end.
    ///
    /// Past `advanceAt` (the activity's stale date, so iOS redraws exactly
    /// then) a still-playing snapshot becomes the next queue track, started
    /// at that instant: an automatic advance or crossfade shows on time even
    /// though the app's updates don't reach the Lock Screen from the
    /// background. A later real update (higher revision) replaces it.
    static func snapshot(_ context: ActivityViewContext<LumisoundActivityAttributes>) -> NowPlayingSnapshot {
        let now = Date()
        let base = context.state.now
        let newest = base.newest(NowPlayingSnapshot.load())
        // Telemetry (LiveActivityMarks): the App Group copy was newer than what
        // ActivityKit delivered (an update the system dropped), the view moved
        // on to the next track by itself at `advanceAt`, or it ran out of track.
        if newest.revision != base.revision { LiveActivityMarks.mark("group_newer", key: newest.trackID) }
        let s = newest.resolved(at: now)
        if s.trackID != newest.trackID { LiveActivityMarks.mark("self_advance", key: "\(newest.trackID)->\(s.trackID)") }
        guard s.isPlaying, let end = s.endDate else { return s }
        if context.isStale && end <= now {
            LiveActivityMarks.mark("finished", key: s.trackID)
            return s.finished
        }
        return s
    }
}

private struct CompactRing: View {
    let snapshot: NowPlayingSnapshot

    var body: some View {
        ZStack {
            NowPlayingRing(snapshot: snapshot)
            Image(systemName: snapshot.isPlaying ? "waveform" : "pause.fill")
                .font(.system(size: 8, weight: .heavy))
                .foregroundStyle(snapshot.tintColor)
        }
        .frame(width: 22, height: 22)
    }
}

private struct LiveActivityLockScreen: View {
    @Environment(\.activityFamily) private var family
    let snapshot: NowPlayingSnapshot

    var body: some View {
        let art = snapshot.thumbImage(maxPixel: 180)
        switch family {
        case .small:
            // Watch Smart Stack / CarPlay: art, title, live bar.
            HStack(spacing: 8) {
                NowPlayingArtwork(image: art, snapshot: snapshot, height: 36, cornerRadius: 8, square: true)
                VStack(alignment: .leading, spacing: 3) {
                    NowPlayingLabels(snapshot: snapshot, titleSize: 13, showsDetail: false)
                    NowPlayingProgressBar(snapshot: snapshot, height: 3)
                }
            }
            .padding(10)
        default:
            // Lock Screen cards are capped at 160 pt: the art shrinks a
            // little when an "Up next" line has to fit underneath.
            let hasNext = snapshot.nextTrack != nil
            VStack(spacing: hasNext ? 8 : 10) {
                HStack(alignment: .center, spacing: 12) {
                    NowPlayingArtwork(image: art, snapshot: snapshot, height: snapshot.isWide ? 50 : (hasNext ? 56 : 62), cornerRadius: 12)
                    NowPlayingLabels(snapshot: snapshot, titleSize: 16)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.trailing, 28) // room for the heart
                }
                // Lock Screen cards are capped at 160 pt: the 16 pt touch strip
                // replaces the 4 pt gap, and the transport is 1 pt smaller.
                VStack(spacing: 0) {
                    NowPlayingScrubber(snapshot: snapshot, hitHeight: 16)
                    ZStack {
                        NowPlayingTimeRow(snapshot: snapshot)
                        NowPlayingControls(snapshot: snapshot, size: 18, spacing: 18, showsFavorite: false, showsSeekButtons: true)
                    }
                }
                if hasNext {
                    UpNextCaption(snapshot: snapshot, size: 11)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, hasNext ? 12 : 14)
            .background {
                // The track's own art, blurred, behind the tint (the Live
                // Activity thumbnail is small enough for its renderer).
                if let art {
                    Image(uiImage: art)
                        .resizable()
                        .scaledToFill()
                        .blur(radius: 24, opaque: true)
                        .opacity(0.35)
                        .clipped()
                }
            }
            .overlay(alignment: .topTrailing) {
                Button(intent: ToggleFavoriteIntent()) {
                    Image(systemName: snapshot.isFavorite ? "heart.fill" : "heart")
                        .font(.system(size: 16, weight: .semibold))
                        .foregroundStyle(snapshot.isFavorite ? Color.pink : .white.opacity(0.8))
                        .frame(width: 36, height: 36)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(snapshot.isFavorite ? "Remove from Favorites" : "Add to Favorites")
                .padding(6)
            }
        }
    }
}

/// "Up next · Title — Artist", with the queue position on the right.
private struct UpNextCaption: View {
    let snapshot: NowPlayingSnapshot
    var size: CGFloat = 11

    var body: some View {
        if let next = snapshot.nextTrack {
            HStack(spacing: 6) {
                Image(systemName: "text.line.first.and.arrowtriangle.forward")
                    .font(.system(size: size * 0.9, weight: .semibold))
                    .foregroundStyle(snapshot.tintColor)
                Text(next.artist.isEmpty ? next.title : "\(next.title) — \(next.artist)")
                    .font(.system(size: size, weight: .medium))
                    .foregroundStyle(.white.opacity(0.7))
                    .lineLimit(1)
                Spacer(minLength: 0)
                if let q = snapshot.queueLabel {
                    Text(q)
                        .font(.system(size: size * 0.9, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(.white.opacity(0.45))
                }
            }
        }
    }
}
