import SwiftUI
import UIKit

extension NowPlayingView {

    // MARK: - Lyrics

    var lyricsSection: some View {
        DisclosureGroup(
            isExpanded: $showLyrics,
            content: {
                Group {
                    if lyricsLines.isEmpty {
                        Text("Lyrics not available")
                            .font(.subheadline)
                            .foregroundStyle(AppTheme.textSecondary)
                            .frame(maxWidth: .infinity, alignment: .center)
                            .padding(.vertical, 20)
                    } else {
                        LyricsWithExtras(lines: lyricsLines)
                    }
                }
                .padding(.top, 8)

                if player.currentSong != nil {
                    HStack(spacing: 16) {
                        if !lyricsLines.isEmpty {
                            Button {
                                showLyricsSyncEditor = true
                            } label: {
                                Label("Sync Editor", systemImage: "waveform.and.mic")
                                    .font(.caption)
                                    .foregroundStyle(AppTheme.dynamicAccent)
                            }
                        }
                        // Always available, even with no lyrics found yet —
                        // "Open up custom lyrics files injecting": a user's
                        // own .lrc (synced) or .txt (plain) file for this
                        // track, picked from the system document browser.
                        Button {
                            showLyricsFileImporter = true
                        } label: {
                            Label("Import File", systemImage: "square.and.arrow.down")
                                .font(.caption)
                                .foregroundStyle(AppTheme.dynamicAccent)
                        }
                        // The only lyrics source that works for a track no
                        // database has ever heard of (a personal/unreleased
                        // recording) and the only one that verifies wording
                        // against the actual audio — see
                        // AriaLyricsSheet.swift. Always available (not
                        // just when `lyricsLines` is empty), since it's also
                        // how an existing fetched/imported guess gets
                        // cross-checked and re-timed against the real track.
                        LyricsExtrasMenu(lines: lyricsLines)
                        Button {
                            ariaLyricsSong = player.currentSong
                        } label: {
                            Label("Generate with Aria", systemImage: "sparkles")
                                .font(.caption)
                                .foregroundStyle(AppTheme.dynamicAccent)
                        }
                        .disabled(player.currentSong == nil)
                    }
                    .padding(.top, 4)
                }
            },
            label: {
                Text("Lyrics")
                    .font(.subheadline.weight(.semibold))
                    .foregroundStyle(AppTheme.textPrimary)
            }
        )
        .tint(AppTheme.dynamicAccent)
        .panelStyle()
        // `.lumiSheet(isPresented: $showLyricsSyncEditor)` lives on
        // `NowPlayingView.body` now, not here — the 2026-07 redesign's
        // full-lyrics hero mode (`NowPlayingDisplayMode.lyrics`) also opens
        // this same sync editor, and that hero can be showing while this
        // disclosure-group panel isn't even selected/mounted.
    }
}

// MARK: - Progress-isolated subview
//
// Declares its own `@EnvironmentObject var progress` rather than relying on
// `NowPlayingView`'s — see NowPlayingView+Timeline.swift's isolation comment
// for why. Lyrics sync highlighting genuinely needs live position updates
// (unlike the one-shot reads in NowPlayingView+Bookmarks.swift), so this
// stays a real `PlaybackProgress` subscriber, just scoped to this small view
// instead of the whole Now Playing screen.
private struct NowPlayingLyricsBody: View {
    @EnvironmentObject private var progress: PlaybackProgress
    @EnvironmentObject private var player: AudioPlayerManager
    let lines: [LrcLine]

    var body: some View {
        LyricsView(lines: lines, currentPosition: outputHeardPosition(positionSecs: progress.position, engineClock: player.isUsingRustEngine), isPlaying: player.isPlaying)
            .frame(height: 260)
            .clipped()
    }
}

// MARK: - Romanized / translated lyrics

/// Off, sung lyrics with a romanized line under each (Japanese, Korean,
/// Chinese, Cyrillic, Greek, …: core romanize.rs, on-device), or with a
/// translation (Gemini through the bridge, cached per song).
enum LyricsExtraMode: String { case off, romanized, translated }

private struct LyricsExtrasMenu: View {
    let lines: [LrcLine]
    @AppStorage("lyrics.extraMode") private var mode = LyricsExtraMode.off.rawValue

    var body: some View {
        if !lines.isEmpty {
            Menu {
                Picker("Show", selection: $mode) {
                    Text("Lyrics only").tag(LyricsExtraMode.off.rawValue)
                    if lyricsHasForeignScript(lines: lines.map(\.text)) {
                        Text("With romanization").tag(LyricsExtraMode.romanized.rawValue)
                    }
                    Text("With translation").tag(LyricsExtraMode.translated.rawValue)
                }
            } label: {
                Label("Translate", systemImage: "character.bubble")
                    .font(.caption)
                    .foregroundStyle(AppTheme.dynamicAccent)
            }
        }
    }
}

private struct LyricsWithExtras: View {
    let lines: [LrcLine]
    @EnvironmentObject private var player: AudioPlayerManager
    @AppStorage("lyrics.extraMode") private var mode = LyricsExtraMode.off.rawValue
    @State private var shown: [LrcLine] = []

    var body: some View {
        NowPlayingLyricsBody(lines: shown.isEmpty ? lines : shown)
            .task(id: "\(player.currentSong?.id ?? "")|\(mode)|\(lines.count)") { await build() }
    }

    private func build() async {
        let texts = lines.map(\.text)
        var extra: [String?] = []
        switch LyricsExtraMode(rawValue: mode) ?? .off {
        case .off:
            shown = []
            return
        case .romanized:
            extra = await Task.detached(priority: .userInitiated) { lyricsRomanize(lines: texts) }.value
            // Chinese characters and kanji need a dictionary: the bridge
            // romanizes those lines (cached per song).
            let needsBridge = zip(texts, extra).contains { text, r in r == nil && text.unicodeScalars.contains { $0.value >= 0x2E80 } }
            if needsBridge, let id = player.currentSong?.id,
               let t = await lyricsTranslate(songId: id, lines: texts, language: "en", translate: false), t.romanized.count == extra.count {
                extra = zip(extra, t.romanized).map { $0 ?? $1 }
            }
        case .translated:
            guard let id = player.currentSong?.id else { return }
            let lang = Locale.preferredLanguages.first.map { String($0.prefix(2)) } ?? "en"
            if let t = await lyricsTranslate(songId: id, lines: texts, language: lang, translate: true) {
                extra = t.translated.map { Optional($0) }
            }
        }
        guard extra.count == lines.count else { shown = []; return }
        shown = zip(lines, extra).map { line, more in
            guard let more, !more.isEmpty, more != line.text else { return line }
            return LrcLine(time: line.time, text: line.text + "\n" + more)
        }
    }
}
