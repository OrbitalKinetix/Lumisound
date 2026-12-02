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
- Lumisound on Discord (the desktop companion) can now be downloaded from the Apps page on gallery.xenusanimations.studio, and Settings → Discord on your computer downloads it from there too.
- [iOS] Settings → Discord on your computer now has the Mac download too.
- [RPC] Works with Serein and other third-party Discord apps, including Flatpak installs.

### Changed
- [RPC] "Update available" notices now link to the download on the Xenus apps site, and keep working when the GitHub repository is private.

### Fixed
- [RPC] Your Discord status no longer flips between "Lumisound" and the song's name.
- [RPC] Long song titles in Japanese, Korean and other non-Latin scripts no longer hide your Discord card.
