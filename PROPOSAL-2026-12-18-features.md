# 2026-12-18 — Lumisound: proposed features (approved "Do all" on 2026-12-18; status in TASKS-2026-12-18-features.md)

Owner asked: 15 new features for each of profiles, social, downloading/converting, custom EQ, the custom
Lumisound system (LMS3 format + engine), LumiBoost 2.0 and account syncing, plus strict guardrails, heavy
optimization, 60 Hz smoothness and the album-artwork slide back everywhere. **Owner wants to approve each
before implementation** — mark approved items `[a]`, then `[~]` / `[x]` as they're built.

Rules when building: logic in the Rust core / bridge / media (web pages Rust→WASM); Swift = thin views only.
CHANGELOG line per change, Help guide + AltStore description updated, builds `--keep-going` / `--no-fail-fast`.

Checked first so nothing below repeats what already ships: ProfileView/ProfileStage, avatar frames/decorations,
Song Drops & Vibes, Ghost mode, Friends Recap, listening rooms (together.rs), Party Requests, 10-band EQ +
self-training Auto EQ + taste learning + ear presets + 140 headphone models + per-device tuning, LumiBoost 2.0
(5-band, route profile, per-track, per-device level), LMS3 + conversion queue/backups, Download Center,
schedule, SponsorBlock, Export, Smart Offload, `/user/sync` + extras LWW merge.

## 1. Profiles page & functions
- [ ] P1 Showcase slots — pin up to 6 modules (top songs, current obsession, a playlist, Sonic Fingerprint, badges, latest Song Drop) and drag to reorder.
- [ ] P2 Live Now Playing header card — panning artwork + live progress on your profile; hidden by Ghost mode and the Vault.
- [ ] P3 Stats tab — hours, streak, top artists/genres/songs by week/month/year, computed on device in core from listening history.
- [ ] P4 Artwork-derived profile theme — accent + gradient taken from the pinned song's cover (core palette extraction on a 64 px thumbnail).
- [ ] P5 Badges — streaks, milestones, first LMS3 library, party host… computed in core, confirmed by the bridge (can't be faked client-side).
- [ ] P6 Profile anthem — a pinned song's chorus (hooks.rs) plays on visit; off/muted by default, never interrupts your own playback.
- [ ] P7 Share card — one image (avatar, top 3, accent) + QR to your profile for Stories/Discord, rendered in Rust.
- [ ] P8 Per-section privacy — each section: Everyone / Friends / Close Friends / Only me.
- [ ] P9 Close Friends list — used by privacy, Song Drops and notifications.
- [ ] P10 Taste Match — % match on someone's profile + "songs you both love" and "you'd like these from them".
- [ ] P11 Guestbook — friends leave a song + short note on your profile; you approve before it shows.
- [ ] P12 Pinned playlists with live cover mosaics (one pre-rendered bitmap each).
- [ ] P13 Rewind — monthly and yearly recap pages (top songs, minutes, new artists, biggest day), shareable.
- [ ] P14 Status line — text + emoji with an expiry (1 h … 7 days).
- [ ] P15 Profile looks — save frame/decoration/effect/theme combos and switch in one tap; synced.

## 2. Social system
- [ ] S1 Tap to Listen Along — from a friend's presence dot, follow their playback (drift-corrected); leaves when they stop.
- [ ] S2 Timestamped reactions — react / comment at a moment in a shared song ("1:23 🔥"), shown on the seek bar.
- [ ] S3 Room queue voting — guests up/down-vote the room queue; host sets rules.
- [ ] S4 Duo Mix — a daily playlist mixing your taste with one friend's, refreshed overnight.
- [ ] S5 Weekly challenges — a theme, friends submit one song, everyone votes, winner badge.
- [ ] S6 Send from a moment — share a song with a start point and a note.
- [ ] S7 Social inbox — drops, shares, guestbook, requests and invites in one place; optional read receipts.
- [ ] S8 Activity feed filters — by type, mute a friend without unfriending.
- [ ] S9 Collaborative playlist attribution — who added each song, likes on songs, batched change notifications.
- [ ] S10 Friend suggestions — friends-of-friends ranked by Taste Match (opt-in on both sides).
- [ ] S11 Share streaks — keep a streak alive by listening to each other's shares.
- [ ] S12 Close-friend alerts — when they start a room or drop a song (opt-in, batched, quiet hours).
- [ ] S13 Artist leaderboards among friends (opt-in, weekly).
- [ ] S14 Block / report / mute with server-side enforcement and text filtering.
- [ ] S15 Room Live Activity — a friend's room you're in shows on the Lock Screen / Dynamic Island.

## 3. Track downloading & converting
- [ ] D1 Quality upgrade watcher — when a better source appears, offer an in-place upgrade keeping plays, ratings, cues, playlists.
- [ ] D2 Prefer official audio — detect music-video versions (length + fingerprint) and pick the audio upload.
- [ ] D3 Resumable chunked downloads — HTTP ranges, state in core, survive app kills and network switches.
- [ ] D4 Integrity check — decode + fingerprint after every download; corrupt files retry automatically.
- [ ] D5 Analysis at download — loudness, peaks, tempo, key, hook stored straight away so the first play is already correct.
- [ ] D6 Offline-complete package — lyrics, artwork, chapters embedded at download time.
- [ ] D7 Conversion presets — your own targets (ALAC, FLAC, AAC 256, Opus 160, MP3 V0, LMS3 level) for export.
- [ ] D8 Device copies — small Opus copies made automatically for the Watch.
- [ ] D9 "You already have this" — title + fingerprint check before downloading, with which copy is better.
- [ ] D10 Export naming templates — `{artist}/{album}/{track} - {title}` etc.
- [ ] D11 Release Radar auto-download — new releases from chosen artists download overnight (schedule rules apply).
- [ ] D12 Bandwidth limits — Mbps cap, pause on Personal Hotspot / Low Data Mode.
- [ ] D13 Split a mix — turn a chaptered mix into separate songs (lossless cut).
- [ ] D14 Download history ledger — 30 days of what came from where, re-download or undo.
- [ ] D15 Conversion A/B — level-matched instant switch between original and converted, with a difference score.

## 4. Custom EQ
- [ ] E1 Parametric mode — up to 16 movable bands (type/freq/Q/gain), drag on the curve.
- [ ] E2 Hearing test — tones per ear → a personal ear profile, left/right separate EQ.
- [ ] E3 Dynamic EQ bands — only act above a threshold (tame harsh "s" only when it's loud).
- [ ] E4 Loudness compensation — equal-loudness contour that follows the volume level.
- [ ] E5 Live spectrum behind the curve — capped at 30 fps, off when not visible.
- [ ] E6 Level-matched A/B — so "louder" never fakes "better".
- [ ] E7 Import/export AutoEQ, Peace/EqualizerAPO and Wavelet presets (parser in Rust).
- [ ] E8 Preset sharing — send to friends, community gallery with ratings.
- [ ] E9 Mid/side EQ.
- [ ] E10 Target curves — Harman, diffuse field, flat or your own, on top of headphone correction.
- [ ] E11 Undo/redo + snapshots of EQ edits.
- [ ] E12 Headroom guard — automatic pre-gain with a headroom meter, so EQ never clips.
- [ ] E13 Speaker/room/car measurement — play a sweep, record with the iPhone mic, correct the response.
- [ ] E14 Auto EQ ↔ your EQ blend slider.
- [ ] E15 EQ that follows context — per playlist/album/genre/time of day (extends sound_rules.rs where it overlaps).

## 5. Custom Lumisound system (assumed: LMS3 format + audio engine)
- [ ] L1 LMS3 metadata blocks — loudness, hook, chapters, lyrics, analysis stored inside the file; never recomputed.
- [ ] L2 Layered LMS3 for cloud streaming — start on a small layer, upgrade mid-song without a gap.
- [ ] L3 Next-song pre-render — the next track's first seconds decoded and processed ahead (instant skips, perfect gapless).
- [ ] L4 Engine HUD — per-stage CPU, buffer underruns, latency (from engine/health.rs) in Advanced.
- [ ] L5 Album-aware leveling — album gain inside albums, track gain in shuffle, picked automatically.
- [ ] L6 Vocal balance — vocal up/down slider from stems cached in LMS3 (server-separated, opt-in).
- [ ] L7 LMS3 delta sync — only changed metadata blocks go to the cloud.
- [ ] L8 Bit-perfect mode — bypass DSP and match sample rate for external DACs.
- [ ] L9 Resampler quality tiers that step down with heat.
- [ ] L10 Block checksums + self-repair — bad blocks re-fetched from the cloud copy.
- [ ] L11 Sound Profiles — EQ + boost + space + crossfade bundled, one-tap switch, synced.
- [ ] L12 Low-latency mode for video/games on Bluetooth.
- [ ] L13 Battery-aware chain — trims the costliest stages with the least audible impact on Low Power.
- [ ] L14 Before/after preview of the whole processing chain on any song.
- [ ] L15 Engine watchdog — a stage that overruns its budget is bypassed and reported, never glitches playback.

## 6. LumiBoost 2.0
- [ ] B1 Hearing-safe boost — weekly sound-dose estimate; caps and warns (guardrail).
- [ ] B2 Adaptive boost to ambient noise — opt-in, mic level only, on device, nothing recorded.
- [ ] B3 Band-share editor — choose how much each of the 5 bands takes.
- [ ] B4 Speaker protection — excursion limiter under 200 Hz on the iPhone speaker.
- [ ] B5 Boost presets — Clarity, Bass, Vocal, Night.
- [ ] B6 Night mode — gentle compression for quiet listening.
- [ ] B7 Transient restore — brings back drum punch the saturation softens.
- [ ] B8 Boost meter — per-band push and saturation, live.
- [ ] B9 Speech-aware boost — vocal-focused when speech/podcast is detected.
- [ ] B10 Car profile — road-noise compensation curve.
- [ ] B11 Bluetooth headroom — keeps −1 dBTP on BT/AirPlay so the codec never clips.
- [ ] B12 4× oversampled true-peak limiter.
- [ ] B13 Level-matched "what boost adds" A/B.
- [ ] B14 Boost rules — e.g. off on headphones above a volume, on for the speaker.
- [ ] B15 Boost settings follow device types across iPhone, iPad and tvOS.

## 7. Account syncing
- [ ] A1 Live push sync over the bridge's WebSocket/SSE — no polling.
- [ ] A2 Delta sync with per-record versions instead of whole payloads.
- [ ] A3 Sync Center — last sync, pending changes, conflicts, per device.
- [ ] A4 Conflict review for playlists edited on two devices.
- [ ] A5 Handoff — continue queue, position and sound settings on another device.
- [ ] A6 Device list — rename, sign out remotely.
- [ ] A7 Selective sync — choose what syncs (EQ, history, downloads list, profile looks…).
- [ ] A8 End-to-end encrypted Vault and private data (server only sees ciphertext).
- [ ] A9 Account restore points — daily snapshots, 30-day restore.
- [ ] A10 Offline change journal — replayed with idempotency keys, never duplicated.
- [ ] A11 "Download on all my devices".
- [ ] A12 Cross-device listening history merge with dedupe.
- [ ] A13 Account export / import as one zip.
- [ ] A14 Background sync budget — coalesced, zstd-compressed, background refresh only.
- [ ] A15 Account security — new-device alerts, passkey sign-in.

## Guardrails (strict, apply to everything above)
- Every feature behind a core flag with a bridge kill switch; off-by-default for anything touching mic, notifications or public visibility.
- Privacy: friends-only defaults; Ghost mode and the Vault win everywhere (profile, feed, Listen Along, Discord, sync plaintext).
- Social abuse: server-side rate limits (shares, drops, guestbook, requests), block/report enforcement, text filter, size limits.
- Audio safety: hard −1 dBTP ceiling, max gain change rate (no sudden jumps), hearing-dose caps, automatic bypass when the engine watchdog trips.
- Downloads: 1.5 GB storage floor, heat/battery gating, only yt-dlp-supported public sources, no DRM circumvention.
- Sync: never push an empty library over a full one (existing `sync_should_push`), tombstones, schema versions, migration dry-run before deploy.
- FFI: `catch_unwind` at every uniffi boundary, typed errors, fallbacks instead of crashes.
- Performance budgets as tests: DSP chain < 25 % of buffer time, core calls from views < 1 ms, CI benchmark gate.

## Optimization & 60 Hz
- 16.6 ms frame budget; main thread only renders. Analysis, image work, merges, parsing all in Rust off-main.
- Engine → UI updates throttled (progress 10 Hz, meters 30 Hz), equatable views, no GeometryReader in cells.
- Images decoded + downsampled to exact pixel size off-main (media/artwork.rs), LRU memory cache sized by device.
- Hitch telemetry (perf.rs) per screen before/after; any screen over 1 % hitch rate is a blocker.

## Album artwork slide — back everywhere, cheaper
Today: `PanningArtwork` (Core Animation) pans grid covers; list rows < 100 pt were turned off in the 2026-11-14
60 fps pass; 3 places still use the SwiftUI fallback (`SwiftUIPanningArtwork`).
- Turn it back on in list rows, search, queue, profile, friends activity, Explore, Toolbox, hub collages and folder mosaics (the pre-rendered bitmap pans as one layer), tvOS cards.
- One shared clock: every pan uses the same CAMediaTiming phase, so no per-cell timers; `preferredFrameRateRange` 30–60 (slides move < 1 pt/frame).
- Pause automatically: off-screen (no window), fast scrolling (layer.speed = 0, resume when it settles), thermal serious, Low Power Mode, Reduce Motion.
- Only art that overflows by ≥ 4 pt pans; at most ~24 panning layers at once, the rest sit still.
- Overflow-axis downsampling in Rust so each layer's texture is the size on screen.
- Replace the 3 SwiftUI fallbacks with the Core Animation version where possible.
- Widgets/Live Activity stay static (iOS doesn't allow it).
