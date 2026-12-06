# Lumisound changelog

Every change to Lumisound adds a line here **in the same commit**, under
**Unreleased** (newest first). When a release is published on GitHub, Aria
posts the lines added since the previous release of that platform to the
Lumisound updates channel in Midnight Gravity Observatory, and a release notice
with where to get it in the releases channel. With no new lines she falls
back to the commit titles, so write them here.

- One line per change, written for users: what they will notice.
- Under `### Added`, `### Changed` or `### Fixed` (also `### Removed`, `### Security`).
- Limit a line to some platforms with a leading tag: `[iOS]`, `[tvOS]`, `[watchOS]`, `[RPC]`
  (untagged = every app platform; the desktop RPC app only gets `[RPC]` lines).
- Never reword or move a line once it has been released: Aria would post it again.

## Unreleased

### Added
- [iOS] Five new crossfade styles in Settings → Fade Style: Smooth S, Quick swap, Overlap, Out then in, and Swell, alongside Linear and Equal power.
- Lumisound on Discord (the desktop companion) can now be downloaded from the Apps page on gallery.xenusanimations.studio, and Settings → Discord on your computer downloads it from there too.
- [iOS] Settings → Discord on your computer now has the Mac download too.
- [RPC] Works with Serein and other third-party Discord apps, including Flatpak installs.

### Changed
- [iOS] LumiBoost holds back much less: loud-mastered songs no longer get their boost cut twice when ReplayGain is on, and drum hits no longer pull the boost down on dynamic songs.
- [iOS] Auto EQ no longer falls back to Warm Tape, Woodgrain or Reference on songs where they don't fit. Warm Tape and Woodgrain now need a lo-fi or acoustic genre or title, and songs that are already balanced get Lumi Signature.
- [iOS] Smart Crossfade blends now use your chosen fade style too.
- [RPC] "Update available" notices now link to the download on the Xenus apps site, and keep working when the GitHub repository is private.

### Fixed
- [iOS] Auto EQ no longer cuts the bass on nearly every song, or a little more each time. Its live check now compares against how music normally sounds, and "Auto EQ learns from you" now learns only from your own changes. What it had learned so far is reset once, because it had picked up those cuts.
- [iOS] "Stop tracking" on a tracked playlist now sticks. Syncing no longer brings the playlist back, it is removed on your other devices too, and a download pass already running stops on it.
- [RPC] Your Discord status no longer flips between "Lumisound" and the song's name.
- [RPC] Long song titles in Japanese, Korean and other non-Latin scripts no longer hide your Discord card.
