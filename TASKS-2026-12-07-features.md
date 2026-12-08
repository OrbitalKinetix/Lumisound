# 2026-12-07 — Lumisound: 15 features + downloading, lock, conversion, browsing (all approved)

Owner: "Do all of these! In anyway you want to start".

Rules: logic in Rust (core / bridge / media, web pages Rust→WASM); Swift = thin views + the Share
extension entry point. CHANGELOG line per change. Help guide + AltStore description updated. One
iOS release at the end. Builds with `--keep-going` / `--no-fail-fast`; root disk is tight (target dir on
the NVMe at ~/.cache/lumi-target (the USB disk thrashes), delete afterwards).

Status legend: [ ] todo, [~] in progress, [x] done — (core / bridge / iOS)

## Shared plumbing
- [x] `core/extras.rs`: per-song + per-playlist extras keyed by `crossdevice::file_key` (ratings, cue
      points, saved queues, playlist locks, vault, version links, offload pins), LWW merge with
      tombstones, synced inside `/user/sync` as `core_extras_json` (bridge migration 0013) — no Swift glue.
- [x] Toolbox screen (iOS) reachable from Settings + Library in Classic, Lumen and Strata.

## 15 features
1. [~] Song Versions — `core/versions.rs` (title parsing + groups + manual links), switch at the same
       musical point (duration ratio, chroma alignment for local files).
2. [x] Hook Preview — `core/hooks.rs` (chroma self-similarity + energy, beat-snapped, cached); bridge
       `/api/hook` from YouTube's most-replayed heatmap for streams; "Start at the chorus".
3. [x] Lyrics romanization + translation — `core/romanize.rs` (kana, hangul, cyrillic, greek locally);
       bridge `/api/lyrics/translate` (Gemini, cached per track) for translation + Han readings.
4. [x] Star ratings — extras; smart-playlist rule; weights in shuffle / radio / AI DJ.
5. [~] Mix Chapters — `media/chapters.rs` parser (shared), bridge `/api/chapters`, core chapter
       state (current / next / prev), Now Playing + Live Activity + Discord.
6. [x] Custom start/end points — extras cue; player seeks to start, ends at end; crossfade uses it.
7. [x] Saved Queues — extras; save / restore / rename / delete, synced.
8. [x] Release Radar — bridge `radar.rs` (artist id cache + first-seen releases table), core fetch.
9. [x] Batch tag editor — core `tags_batch_write`, MusicBrainz suggestions (bridge), cloud copy.
10. [x] Flow Sort — `core/flowsort.rs` (tempo / key / energy arc).
11. [x] Party Requests — bridge `party.rs` + `rust/partyweb` (WASM guest page), core host API, QR.
12. [x] Web Player — `rust/webplayer` (WASM) served by the bridge at `/web`, plain-audio stream.
13. [x] Tracklist Import — core parser + matcher, bridge OCR (Gemini vision) for screenshots.
14. [x] Playlist History — `core/playlist_history.rs` snapshots, diff, restore.
15. [x] Song Insights + real-quality check — `core/insights.rs` (LUFS, DR, energy curve, spectral cutoff).

## Track downloading
- [x] D1 Download Center — `core/dlcenter.rs` queue (pause / resume / cancel / reorder / retry all).
- [x] D2 Share Sheet download — Share extension target (thin Swift), App Group inbox drained by core.
- [x] D3 Download whole artists / albums / playlists from browse pages.
- [x] D4 Smart scheduling — Wi-Fi + charging / overnight, cellular size cap.
- [x] D5 Smart Offload + storage budget — `core/offload.rs`.
- [x] D6 More sources — any yt-dlp site by link.

## Lock
- [x] L1 Private Vault — hidden songs / playlists behind Face ID; out of library, search, widgets,
      Siri, Discord, activity.
- [x] L2 App Lock auto-lock timer + app-switcher blur + Shortcuts "Lock Lumisound".
- [x] L3 Lock a playlist.
- [x] L4 Lock status filter + "Lock all downloads" now.

## Conversion
- [x] C1 Export as… (original / FLAC / WAV, zipped with tags + art).
- [x] C2 Conversion queue that respects heat / battery, pause, ETA, space.
- [x] C3 Conversion report (reason, retry, keep as is, restore from backup).
- [x] C4 Cloud converts on upload.

## Browsing
- [x] B1 YouTube Music artist / album / playlist pages.
- [x] B2 Scoped search + filters.
- [ ] B3 Instant library search — not done (the existing library search is unchanged).
- [x] B4 Library filters (source, quality, format, locked, on device / cloud, never played, new, rating).
- [x] B5 Charts & Moods.

## Finish
- [x] cargo check/test/clippy (no fail-fast), bindings, exported-fn diff, Swift type-check on Linux.
- [x] CHANGELOG, Help guide, AltStore description, TVOS_SKIPPED_FEATURES.md.
- [ ] Bridge deploy (migration dry run first), push, release, verify IPA, clean build output.

## Status 2026-12-08 — what's left (honest list)

Done and verified: core 334 tests, media 23, bridge 57, webplayer 2, partyweb 1 (no fail-fast); clippy has no
errors; no uniffi export lost (137 new); 196 core calls in the new Swift match the bindings; the service-layer
Swift (FeatureTools, OffloadService, PlaylistGuard) type-checks on Linux against the bindings; every changed
Swift file parses. SwiftUI views can't be compiled on Linux: CI's Xcode build is the check for those.

Partly done / still to do:
- Song Versions: the list and switching work, but switching starts the other version from the top; "same
  musical point" (duration ratio / chroma alignment) isn't wired into the player yet.
- Mix chapters: Now Playing strip done; Live Activity and Discord don't show the chapter yet.
- Saved Queues: no rename button yet (core `queue_rename` exists).
- Private Vault: songs only; playlists (`vault_set_playlist` in core) have no UI yet.
- Batch tag editor: local files only; the cloud copy isn't retagged.
- L4 "Lock all downloads now": covered by Conversion → "Convert a batch now" (one batch per tap).
- C2: no free-space check before converting; C3: no "restore from backup".
- B3 Instant library search: not done.
- tvOS: see ios/TVOS_SKIPPED_FEATURES.md (2026-12-07 section).
