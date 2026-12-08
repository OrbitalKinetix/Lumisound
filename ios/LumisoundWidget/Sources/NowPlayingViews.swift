import AppIntents
import SwiftUI
import WidgetKit

// Building blocks shared by the Home Screen / Lock Screen widgets and the
// Live Activity. Everything takes a `NowPlayingSnapshot`, and every moving
// part (bar, elapsed, remaining) is driven by the system from the snapshot's
// wall-clock range, so it advances smoothly between updates and lands exactly
// where the app's own scrubber is.

/// Artwork in its own shape: square art as a square, a 16:9 video frame as a
/// 16:9 tile. `height` fixes the tile height; width follows the shape.
struct NowPlayingArtwork: View {
    let image: UIImage?
    let snapshot: NowPlayingSnapshot
    var height: CGFloat
    var cornerRadius: CGFloat = 10
    /// Force a square tile (tight spots like the compact Dynamic Island).
    var square = false

    private var width: CGFloat {
        square || !snapshot.isWide ? height : (height * 16 / 9).rounded()
    }

    var body: some View {
        Group {
            if let image {
                Image(uiImage: image)
                    .resizable()
                    .widgetAccentedRenderingMode(.fullColor)
                    .scaledToFill()
            } else {
                ZStack {
                    LinearGradient(colors: [snapshot.tintColor.opacity(0.55), snapshot.backdropColor], startPoint: .topLeading, endPoint: .bottomTrailing)
                    Image(systemName: "music.note")
                        .font(.system(size: height * 0.38, weight: .semibold))
                        .foregroundStyle(.white.opacity(0.8))
                }
            }
        }
        .frame(width: width, height: height)
        .clipShape(RoundedRectangle(cornerRadius: cornerRadius, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: cornerRadius, style: .continuous)
                .strokeBorder(.white.opacity(0.12), lineWidth: 0.5)
        )
    }
}

/// Track progress. While playing it is a system timer bar (no updates needed
/// to move); paused, it sits at the exact paused position.
struct NowPlayingProgressBar: View {
    let snapshot: NowPlayingSnapshot
    var tint: Color? = nil
    var height: CGFloat = 4

    var body: some View {
        let color = tint ?? snapshot.tintColor
        Group {
            if snapshot.isLive {
                ProgressView(timerInterval: snapshot.wallRange, countsDown: false) {
                    EmptyView()
                } currentValueLabel: {
                    EmptyView()
                }
                .progressViewStyle(.linear)
                .tint(color)
            } else {
                ProgressView(value: snapshot.fraction)
                    .progressViewStyle(.linear)
                    .tint(color)
            }
        }
        .frame(height: height)
    }
}

/// The Live Activity's tap-to-seek bar. A Live Activity can't host a
/// Slider, so the usual self-animating timer bar sits under a row of
/// invisible buttons, one per segment, each jumping (in the app's process,
/// `SeekToFractionIntent`) to where its segment starts. The bar moves on its
/// own between updates; a tap lands within one segment of the finger.
struct NowPlayingScrubber: View {
    let snapshot: NowPlayingSnapshot
    var barHeight: CGFloat = 4
    /// Height of the touch strip (the bar is centred in it).
    var hitHeight: CGFloat = 18
    /// 16 segments: about 20 pt each on a Lock Screen card, 6.25 % of the track.
    static let segments = 16

    var body: some View {
        ZStack {
            NowPlayingProgressBar(snapshot: snapshot, height: barHeight)
                .accessibilityHidden(true)
            if snapshot.duration > 0 {
                HStack(spacing: 0) {
                    ForEach(0..<Self.segments, id: \.self) { i in
                        let fraction = Double(i) / Double(Self.segments)
                        Button(intent: SeekToFractionIntent(fraction: fraction, trackID: snapshot.trackID)) {
                            Color.clear
                                .frame(maxWidth: .infinity, maxHeight: .infinity)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Jump to \(NowPlayingFormat.time(fraction * snapshot.duration))")
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Seek bar")
            }
        }
        .frame(height: hitHeight)
    }
}

/// Small circular progress ring (compact Dynamic Island, Lock Screen circle).
struct NowPlayingRing: View {
    let snapshot: NowPlayingSnapshot

    var body: some View {
        Group {
            if snapshot.isLive {
                ProgressView(timerInterval: snapshot.wallRange, countsDown: false) {
                    EmptyView()
                } currentValueLabel: {
                    EmptyView()
                }
            } else {
                ProgressView(value: snapshot.fraction)
            }
        }
        .progressViewStyle(.circular)
        .tint(snapshot.tintColor)
    }
}

/// "1:12 ........ -2:31". Elapsed ticks by itself at normal speed; at other
/// speeds it shows the speed instead (a ticking label would count real
/// seconds). Remaining is real time left either way.
struct NowPlayingTimeRow: View {
    let snapshot: NowPlayingSnapshot
    var font: Font = .system(size: 11, weight: .medium)
    var opacity: Double = 0.7

    var body: some View {
        HStack(spacing: 0) {
            elapsed
                .frame(maxWidth: .infinity, alignment: .leading)
            remaining
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .font(font)
        .monospacedDigit()
        .foregroundStyle(.white.opacity(opacity))
        .lineLimit(1)
    }

    @ViewBuilder private var elapsed: some View {
        if snapshot.isLive, snapshot.isNormalSpeed {
            Text(timerInterval: snapshot.wallRange, countsDown: false, showsHours: snapshot.duration >= 3600)
                .multilineTextAlignment(.leading)
        } else if snapshot.isLive {
            Text(NowPlayingFormat.rate(snapshot.rate))
        } else {
            Text(NowPlayingFormat.time(snapshot.elapsed()))
        }
    }

    @ViewBuilder private var remaining: some View {
        if snapshot.duration <= 0 {
            Text("--:--")
        } else if snapshot.isLive, let end = snapshot.endDate {
            // A date-style timer counts down to the track's end. (The
            // countsDown `Text(timerInterval:)` variant crashed the widget
            // renderer on iOS 27 — medium/large and the Live Activity.)
            Text("-\(Text(end, style: .timer))")
                .multilineTextAlignment(.trailing)
        } else {
            Text("-" + NowPlayingFormat.time(max(0, snapshot.duration - snapshot.elapsed())))
        }
    }
}

/// Previous / play-pause / next (+ favourite). Buttons run their intents in
/// the app's process (see LumisoundPlaybackIntents.swift).
struct NowPlayingControls: View {
    let snapshot: NowPlayingSnapshot
    var size: CGFloat = 20
    var spacing: CGFloat = 26
    var showsFavorite = false
    var showsSkips = true
    /// ±15 s on the outside (Live Activity / Dynamic Island).
    var showsSeekButtons = false

    var body: some View {
        HStack(spacing: spacing) {
            if showsFavorite {
                Button(intent: ToggleFavoriteIntent()) {
                    Image(systemName: snapshot.isFavorite ? "heart.fill" : "heart")
                        .font(.system(size: size * 0.8, weight: .semibold))
                        .foregroundStyle(snapshot.isFavorite ? Color.pink : .white.opacity(0.85))
                        .contentTransition(.symbolEffect(.replace))
                }
                .buttonStyle(.plain)
                .accessibilityLabel(snapshot.isFavorite ? "Remove from Favorites" : "Add to Favorites")
            }
            if showsSeekButtons {
                seekButton(seconds: -15, symbol: "gobackward.15", label: "Back 15 seconds")
            }
            if showsSkips {
                Button(intent: SkipPreviousIntent()) {
                    Image(systemName: "backward.fill")
                        .font(.system(size: size * 0.82, weight: .semibold))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Previous track")
            }
            Button(intent: TogglePlaybackIntent()) {
                Image(systemName: snapshot.isPlaying ? "pause.fill" : "play.fill")
                    .font(.system(size: size * 1.15, weight: .bold))
                    .contentTransition(.symbolEffect(.replace))
                    .frame(width: size * 1.6, height: size * 1.6)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(snapshot.isPlaying ? "Pause" : "Play")
            if showsSkips {
                Button(intent: SkipNextIntent()) {
                    Image(systemName: "forward.fill")
                        .font(.system(size: size * 0.82, weight: .semibold))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Next track")
            }
            if showsSeekButtons {
                seekButton(seconds: 15, symbol: "goforward.15", label: "Forward 15 seconds")
            }
        }
        .foregroundStyle(.white)
    }

    private func seekButton(seconds: Double, symbol: String, label: String) -> some View {
        Button(intent: SeekByIntent(seconds: seconds)) {
            Image(systemName: symbol)
                .font(.system(size: size * 0.78, weight: .semibold))
                .foregroundStyle(.white.opacity(0.8))
                .frame(width: size * 1.4, height: size * 1.6)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(snapshot.duration <= 0)
        .accessibilityLabel(label)
    }
}

/// Title, artist and the engine/format line.
struct NowPlayingLabels: View {
    let snapshot: NowPlayingSnapshot
    var titleSize: CGFloat = 15
    var titleLines = 1
    var showsDetail = true
    var alignment: HorizontalAlignment = .leading

    var body: some View {
        VStack(alignment: alignment, spacing: 2) {
            Text(snapshot.hasTrack ? snapshot.title : "Nothing Playing")
                .font(.system(size: titleSize, weight: .semibold))
                .foregroundStyle(.white)
                .lineLimit(titleLines)
            if let chapter = snapshot.chapter, !chapter.isEmpty {
                // A mix: the chapter playing now is the song you hear.
                Text("\(Image(systemName: "list.bullet.indent")) \(chapter)")
                    .font(.system(size: titleSize * 0.82, weight: .medium))
                    .foregroundStyle(.white.opacity(0.85))
                    .lineLimit(1)
            } else if !snapshot.artist.isEmpty {
                Text(snapshot.artist)
                    .font(.system(size: titleSize * 0.82))
                    .foregroundStyle(.white.opacity(0.72))
                    .lineLimit(1)
            }
            if showsDetail, let line = detailLine {
                Text(line)
                    .font(.system(size: max(9, titleSize * 0.66), weight: .medium))
                    .foregroundStyle(snapshot.tintColor)
                    .lineLimit(1)
            }
        }
        .multilineTextAlignment(alignment == .center ? .center : .leading)
    }

    private var detailLine: String? {
        var parts: [String] = []
        if let d = snapshot.detail, !d.isEmpty { parts.append(d) }
        if let bpm = snapshot.bpm, bpm.isFinite, bpm > 0, bpm < 1000 { parts.append("\(Int(bpm.rounded())) BPM") }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }
}

/// Background: the artwork itself, heavily blurred, under the artwork's
/// darkened colour, so every widget looks like its track while text stays
/// readable on any art. Without artwork it is the tint gradient alone.
struct NowPlayingBackdrop: View {
    let snapshot: NowPlayingSnapshot
    var artwork: UIImage? = nil

    var body: some View {
        ZStack {
            LinearGradient(
                colors: [snapshot.backdropColor, Color(white: 0.04)],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
            if let artwork {
                GeometryReader { geo in
                    Image(uiImage: artwork)
                        .resizable()
                        .scaledToFill()
                        .frame(width: geo.size.width, height: geo.size.height)
                        .blur(radius: 28, opaque: true)
                        .saturation(1.25)
                        .opacity(0.55)
                        .clipped()
                }
                LinearGradient(
                    colors: [Color.black.opacity(0.25), Color.black.opacity(0.62)],
                    startPoint: .top,
                    endPoint: .bottom
                )
            }
        }
    }
}

/// One Up Next row: small art, title and artist. A button that skips ahead
/// to that track.
struct UpNextRow: View {
    let item: NowPlayingSnapshot.UpNextItem
    var artSize: CGFloat = 34
    var titleSize: CGFloat = 13

    var body: some View {
        Button(intent: PlayUpNextIntent(trackID: item.id)) {
            HStack(spacing: 10) {
                art
                VStack(alignment: .leading, spacing: 1) {
                    Text(item.title)
                        .font(.system(size: titleSize, weight: .semibold))
                        .foregroundStyle(.white)
                        .lineLimit(1)
                    if !item.artist.isEmpty {
                        Text(item.artist)
                            .font(.system(size: titleSize * 0.82))
                            .foregroundStyle(.white.opacity(0.65))
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "play.fill")
                    .font(.system(size: titleSize * 0.75, weight: .bold))
                    .foregroundStyle(.white.opacity(0.45))
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder private var art: some View {
        let shape = RoundedRectangle(cornerRadius: artSize * 0.22, style: .continuous)
        if let image = NowPlayingSnapshot.loadImage(item.artFile, maxPixel: 120, directory: NowPlayingSnapshot.upNextDirectory) {
            Image(uiImage: image)
                .resizable()
                .widgetAccentedRenderingMode(.fullColor)
                .scaledToFill()
                .frame(width: artSize, height: artSize)
                .clipShape(shape)
        } else {
            shape
                .fill(LinearGradient(colors: [tint.opacity(0.6), tint.opacity(0.2)], startPoint: .topLeading, endPoint: .bottomTrailing))
                .frame(width: artSize, height: artSize)
                .overlay(Image(systemName: "music.note").font(.system(size: artSize * 0.4, weight: .semibold)).foregroundStyle(.white.opacity(0.8)))
        }
    }

    private var tint: Color {
        guard let t = item.tint else { return Color(white: 0.5) }
        return Color(red: Double((t >> 16) & 0xFF) / 255, green: Double((t >> 8) & 0xFF) / 255, blue: Double(t & 0xFF) / 255)
    }
}
