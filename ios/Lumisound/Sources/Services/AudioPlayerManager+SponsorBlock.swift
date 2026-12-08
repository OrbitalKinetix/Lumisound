import Foundation

/// SponsorBlock in streams: the YouTube file is uncut, so parts the listener
/// chose to skip (non-music skits, sponsors, …) are jumped over here.
/// Downloads are cut by the bridge instead. Decisions: rust/core/src/sponsorblock.rs.
extension AudioPlayerManager {

    /// On every track change (main thread, so a quick skip can't race).
    func sponsorBlockTrackChanged() {
        let url = currentSong?.url
        let streamURL = (url?.isFileURL == false) ? url?.absoluteString ?? "" : ""
        guard let video = sponsorblockTrackStarted(url: streamURL, enabled: SponsorBlockPrefs.enabled) else { return }
        let length = currentSong?.duration ?? 0
        let categories = SponsorBlockPrefs.categories
        Task.detached(priority: .utility) {
            let parts = await sponsorblockLoad(video: video, duration: length, categories: categories)
            if parts > 0 {
                appLog("SponsorBlock: \(parts) part(s) to skip in \(video)", category: "audio")
            }
        }
    }

    /// Each position tick: jump past a part to skip (each once per play;
    /// going back into one plays it).
    func checkSponsorBlockSkip() {
        checkCueEnd()
        guard isPlaying, !isCrossfading, let url = currentSong?.url, !url.isFileURL else { return }
        let length = duration > 0 ? duration : (currentSong?.duration ?? 0)
        guard let skip = sponsorblockSkip(url: url.absoluteString, position: position, duration: length) else { return }
        appLog("SponsorBlock: skipping \(skip.category) \(Int(position))s → \(Int(skip.to))s", category: "audio")
        // A part that runs to the end: let the track end normally (crossfade,
        // gapless, radio and repeat all behave as at a natural end).
        seek(to: skip.endOfTrack ? max(0, length - 0.25) : skip.to)
        ToastCenter.shared.show(skip.label, icon: "forward.fill")
    }

    /// The song's own end point (Start & End): move on as at a natural end.
    private func checkCueEnd() {
        guard isPlaying, !isCrossfading, let song = currentSong else { return }
        let length = duration > 0 ? duration : song.duration
        guard length > 10, cueShouldEnd(songId: song.id, position: position, duration: length) else { return }
        appLog("Start & End: \"\(song.displayName)\" ends at \(Int(position))s", category: "audio")
        seek(to: max(0, length - 0.25))
    }
}
