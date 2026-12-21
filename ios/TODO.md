# ios — to do

## 2026-12-21 — Library/Profile revamp + Toolbox de-duplication (branch `revamp-library-profile-2026-12-21`)
- [x] Home (LibraryHubView + new LibraryHubHero.swift): one hero card (greeting, now playing/paused with play-pause,
      Customize), 2×2 quick actions, Quick Access as a compact 2-column grid (8 + Show all), new headers/filter bar/zone headings
- [x] Songs (SongsTab): header card in the list (count, time, shuffle, play, sort chip, List/2/3 switch), letter headings
- [x] Artists (ArtistsTab): header card, #1 spotlight + top 10 shelf, flat rows, A–Z from core `libindex`
- [x] Profile (PublicProfileView + Social/ProfileCover.swift): cover banner, identity, stat tiles, jump bar, one-page sections
- [x] Quick menu centred (`QuickMenuBar` in `.principal`): Library (incl. Folders layout), Playlist detail; duplicates removed
- [x] Toolbox duplicates folded into their baseline homes (see Views/Toolbox/TODO.md); help text + Strata links updated
- [x] Interaction simulator: Lumisound/UITests/InteractionSweepTests.swift (dispatch screenshots-ios.yml, tests: sweep-*)
- [x] Screenshot set `tests: revamp` (60–73) for Home, Songs, Artists, Folders quick menu, Profile
- [ ] Review gate: run `revamp` screenshots + `sweep-all` on the branch, review, fix, rerun; user OK before merging
- [x] Test account `lumi_uitest`: admin on the bridge (read-only except itself), secrets set; Admin Dashboard gate = core `account_is_admin`
- [ ] Queue (inline title, Edit + ⋯) and the Lumen/Strata editions keep their trailing buttons (2 items; not a quick menu)
- [ ] SwiftUI files only parse-checked on Linux (core calls type-checked against generated bindings); CI is the compile

## 2026-12-18 features
- [x] New screens (thin, all logic in Rust): Views/Toolbox/SoundStudioViews.swift (EQ Studio, measure, LumiBoost
      2.0, Lumisound Engine), Views/Toolbox/SocialSyncViews.swift (EQ gallery, My Profile, Rewind, QR, close
      friends, Social, Sync Center, Download Settings); linked from the Toolbox
- [x] Artwork slides back everywhere (PanningArtwork slot budget from devprofile, SlidingCollage, list rows)
- [x] PresenceService heartbeat now built by the core (`presence_heartbeat`)
- [x] SoundLabService.apply → SoundPlus.apply (Studio + boost shares); 5 s tick: dose + watchdog
- [x] Sync: device registration, vault key restore, sync2 pull on live sync_changed, device_revoked → sign out
- [ ] Folder grid tiles still don't slide (their badge is baked into the bitmap) — split badge into an overlay
- [ ] Fast-scroll pause for slides: today the slot budget bounds the cost; pausing during flings would save more
- [ ] Listen Along / Duo Mix / Moments / Handoff have core + bridge but no screens yet (Now Playing integration)
- [ ] Swift files were not type-checked locally (no swiftc here): CI is the first compile — read every error


## Written 2026-12-14 on the Gentoo PC — checked 2026-12-15 on Linux, CI build next
- [x] LiveActivityManager.swift: hung-executor watchdog (an ActivityKit call stuck > 15 s no longer blocks
      every later update; generation counter stops the old drain; counter `executor_stuck`)
- [x] AudioPlayerManager+RustEngine.swift: blend profiling not restarted by every settings change
      (`rustBlendKey`, stored in AudioPlayerManager.swift); "blend"/"gapless" log label; warning +
      `engine_unknown_deck_started` event when the engine starts a deck the app didn't queue
- [x] ArtworkService.swift: `artworkNoArtForget` calls (core export added the same day)
- [x] Rust core + bridge: release build clean; 417 tests pass (new: resends_are_spaced_and_bounded_in_the_background,
      stale_date_never_in_the_past, analyzer_correction_*, nan_gains_count_as_flat); clippy clean on changed lines.
      The one failure, lms3_systems on WebM, is in untouched code (see rust/core/TODO.md "Open (found 2026-12-15)").
- [x] Bindings regenerated (unstripped .so; `strip = true` hides UniFFI metadata on Linux) and type-checked with
      swift 6.3.3. LiveActivityManager.swift: 0 errors (real Shared/ files + ActivityKit/UIKit stubs). The changed
      AudioPlayerManager functions, verbatim with their real property types: 0 errors, and no new warnings under
      -strict-concurrency=complete. ArtworkService: `artworkNoArtForget(key: String)` matches the binding.
- [ ] Build via GitHub (signed IPA), then watch `live_activity_summary` (resend_bg / resend_gave_up /
      executor_stuck) and `dspRebuilds` in telemetry after release

## Done (2026-12-07/08) — Toolbox feature set (thin Swift over the core)
- `Services/FeatureTools.swift`: SongToolsCenter, DeviceConditions, HookPreviewPlayer (preview + Play from
  the Chorus), DownloadCenterRunner (core `dl_next` → normal download path, share inbox drain, playlist
  targets), ConversionGate, SongStartHooks (chapters, stream start points, party now-playing), PartyHost,
  StreamPlay. `OffloadService.swift`, `LibraryManager+PlaylistGuard.swift` (lock + history on every edit).
- `Views/Toolbox/`: ToolboxView (hub, Private Vault, Smart Offload, conversion report), DownloadCenterView,
  ExploreView (+ YtmPageView, Release Radar), PartyAndQueuesViews (party, tracklist import, saved queues),
  LibraryToolsViews (filters, tag editor, Flow Sort, playlist history), SongToolsSheet (rate, start/end,
  versions, insights, chapters, export). Reached from Settings (Classic), You + Library (Lumen), Strata
  settings; song menu → Song Tools.
- `LumisoundShare/` Share extension (`com.lumisound.ios.share`, App Group only, no core): drops shared
  text into `<group>/ShareInbox/*.txt`.
- Hooks: vault filter + versions index in `rebuildAllSongs`, cue start in `SilenceTrimService.openingOffset`,
  cue end in the SponsorBlock tick, chapter strip under the scrubber, lyrics romanize/translate, App Lock
  timer + blur + "Lock Lumisound" intent, conversion pass gated and reported.
- 2026-12-08 second round: version switch at the same point, `NowPlayingSnapshot.chapter` (Live Activity,
  widgets) + `chapter` in the playback push (Discord), queue rename, vault playlists (`VaultPlaylists.swift`:
  hidden while closed, still saved + synced via `everyPlaylist`), cloud retag in the Tag Editor, conversion
  free-space wait + kept originals / Restore, instant library search + cached online search, and the
  `tests: toolbox` screenshot run (`-LumisoundScreenshotTool <page>`).
- Open: SwiftUI views are only parsed on Linux; check the CI Xcode log (all errors) on every build.
  See TASKS-2026-12-07-features.md.

## Done (2026-12-07) — Auto EQ learns from the cloud library
- All logic in Rust (core `engine/eq.rs`, media `eqmodel.rs`, bridge `eqtrain.rs`); the core
  fetches the model by itself. Swift only shows `eqModelSummary()` under the Auto EQ
  toggle (Settings → Audio and the Settings home card); help topic and description updated.

## Done (2026-12-07) — SponsorBlock in the yt-dlp system
- `SponsorBlockPrefs.swift` (keys `sponsorblock_enabled` default on, `sponsorblock_categories` CSV, empty =
  recommended): `queryItem` adds `sponsorblock=` to `/api/download` (DownloadToLibrary), `/api/download/relay`
  (bridge answers 409 when it would have to cut, the app falls back to the job path) and quality upgrades
  (`QualityUpgradeService`, with `sponsorblock_match=<existing duration>` so the swap keeps the timeline).
- Streams: `AudioPlayerManager+SponsorBlock.swift` (track change → `sponsorblockTrackStarted` +
  `sponsorblockLoad`; `timerTick` → `sponsorblockSkip` → `seek`, toast). A part to the end seeks to
  `duration - 0.25` so the natural end handles crossfade/gapless/radio/repeat.
- Settings: classic/Lumen yt-dlp section (switch + per-category toggles from `sponsorblockCatalogue()`), Home
  "SponsorBlock" card (presets), Strata rows (`sponsorblock.enabled`, `sponsorblock.preset`), Help topic.
- tvOS: `TVPlayerView` load + tick, Settings → Playback "Skip Non-Music Parts".
- [ ] On device: a music video with a `music_offtopic` intro (e.g. YQHsXMglC9A, 75 s) skips at the start of a
      stream, and the toast shows; a download of 9bZkp7q19f0 is ~218 s (video 252 s).
- [ ] Optional: per-song "don't skip in this song" from the toast.

## Done (2026-12-06) — Live Activity: duplicates, not following the app, scrubbing
Owner report (many releases): "Live Activity cards spawning multiple and just in general not switching with the
app and tracks", plus "add scrubbing". 2.0.0.82 telemetry: 39,634 `update_sent` in 203 summaries, `resend_bg`
5,184, 880 "activity showed X, resending Y" (TELEMETRY-REVIEW-2026-12-06.md).
- Root causes (old `LiveActivityManager.swift`):
  - `publish` requested a new activity whenever none was listed as `.active`/`.stale`; the one it had just
    requested (not listed yet / pending) got a twin on the next publish of the same track change (title, art,
    play state publish within ~1 s). `primaryID` was never consulted before `request`.
  - Cards iOS had ended (8-hour limit, an earlier run) stay on the Lock Screen for hours; they were ignored and a
    second card was requested beside them. Extras were only ended inside `send()`, and only active/stale ones.
  - Resend storm: after each `update` the activity's `content` was read back and resent up to 6 rounds, plus every
    5 s from the player tick while it differed. In the background that read-back lags, so it never stopped; the
    update budget ran out and iOS dropped the real track changes (= "not following").
  - No end on quit (no `willTerminate`): a force-quit left a card with a running timer; with nothing restored at the
    next launch nothing ended it. A card the listener swiped away came straight back on the next foreground publish.
  - `end()` and the update queue were separate fire-and-forget Tasks (not serialized).
  - Blends: `rustTrackStarted` set the incoming start (`rustNextStart`, past the intro) after `trackChanged` had
    published position 0 with the catalogued length; the correction was a second update a second later (dropped in
    the background), and the card's own self-advance also started the next track at 0.
- Fix: decisions in the core, `rust/core/src/live_activity.rs` `LiveActivityPlanner` (UniFFI object): one primary
  (adopts an earlier run's card, newest revision wins), never `request` while one exists or a request is in flight
  (a fresh request counts as live for 10 s even if unlisted; Swift also feeds its own handles), ends duplicates and
  ended leftovers with immediate dismissal, starts a card only when playing and (foreground or inside an intent),
  60 s cooldown + orphan purge after a failed request, coalescing (40 ms), spacing per change kind (major 0/1 s,
  timeline 1/5 s, minor 2/20 s fg/bg; none inside an intent), budget 30/min fg, 10/6/3 per min bg, delivery check
  3 s after an update with at most 1 resend (2 in the foreground) and only for a wrong track/play state, a forced
  refresh on coming to the foreground, swiped-away card suppressed until the track changes or playback restarts,
  stale date/relevance. `LiveActivityManager.swift` is now a thin executor (decide → end ids → request/update →
  report), one ActivityKit call at a time; `didLaunch()` (adoption, `activityUpdates`, didBecomeActive,
  willTerminate ending).
- Blends/crossfades: `WidgetDataService.trackStarted` (called from `rustTrackStarted` and `beginRustCrossfade`)
  re-anchors at the engine's real start + probed length in the same run-loop turn as `trackChanged` (one update).
  `NowPlayingSnapshot.advanceFrom` carries the planned blend's entry point so `resolved(at:)` starts the next track
  there.
- Scrubbing: `NowPlayingScrubber` (timer ProgressView under 16 invisible `Button(intent: SeekToFractionIntent)`
  segments) + ±15 s `SeekByIntent` buttons on the Lock Screen card and expanded Dynamic Island. Both intents are
  `AudioPlaybackIntent + LiveActivityIntent` in the shared intents file, so they run in the app; the core's
  `live_activity_seek_target` checks the card's track id and clamps (≥1 s before the end), then `seek(to:)`.
  VoiceOver labels on every control ("Jump to 1:15", "Back 15 seconds", Play/Pause, Previous/Next, Favorites).
- Tests: 19 planner/seek tests in `live_activity.rs` (duplicates, fresh-request twin, relaunch adoption, ended
  leftovers, track switch, rapid skips, pause/resume spacing, background budget, bounded resends, foreground repair,
  start rules, cooldown/orphans, swiped-away, system-ended replacement, intent seek, stale date, seek targets).
- [ ] Build + bindings (not run in this session), Linux Swift type-check of LiveActivityManager, intents, views.
- [ ] Device check: Lock Screen + Dynamic Island after skip / pause / crossfade / Smart Crossfade with the phone
      locked; force-quit removes the card; relaunch with an old card shows one card; seek segments and ±15 s from
      the Lock Screen while paused and while playing; VoiceOver over the scrubber.
- [ ] Telemetry: after release compare `update_sent` per summary (expect single digits) and watch the new counters
      (`adopted`, `duplicate_ended`, `ended_leftover`, `throttled_*`, `resend_gave_up`, `skipped_paused`,
      `skipped_dismissed`, `end.terminated`, `intent.seekToFraction`, `intent.seekBy`, `seek_ignored`).
      `delivered_*` / `not_delivered_*` are gone (they came from the unreliable read-back).
- [ ] Open: the 16-segment bar can't show a draggable thumb (Live Activities have no gestures); if iOS adds
      interactive sliders to Live Activities, switch. Lock Screen card height with "Up next" is ~154 of 160 pt.


## Done (2026-12-06) — Your Audio Devices, bug reports with detail, help guide
- `SoundLabService`: reads `AVAudioSession.currentRoute` into `AudioOutputInfo` on every route change and
  again 2.5 s later (Bluetooth latency settles), keeps `outputProfile`; LumiBoost restore/remember and
  headphone correction are per device first, then per kind of output.
- `OutputDevicesView.swift`: list + detail (correction picker, lyrics timing, personalise, forget), linked
  from Advanced Sound Options → Your headphones.
- Lyrics use `outputHeardPosition` (Rust engine clock only); `applyRustSpatial` respects
  `outputAllowsSpatial()` and re-runs on route changes.
- Bug reports: `DeviceInfo.report()` (battery, heat, storage, network kind/Low Data from
  `NetworkPathMonitor`, engine, library, process uptime, phys_footprint) -> core `bug_report_device`;
  payload adds `device_detail` and "version (build)".
- Help & Feature Guide: Crossfade (7 fade styles), LumiBoost 2.0, Auto EQ default, Advanced Sound
  Options, Your Audio Devices, Report a Bug (what is sent).
- To do: tvOS port of the devices screen (tvOS outputs are mostly HDMI/AirPlay; low value).

## Done (2026-12-01) — Advanced Sound Options, Now Playing Advanced tab, LumiBoost 2.0 slider, Aria lyrics 502
- Sound Lab is now "Advanced Sound Options", its own section at the end of Settings → Sound (Lumen/Strata page:
  inline cards; classic list: its own section + page). Removed from the Account grids.
- Core `sound_rules.rs`: priority (8D Pro > 8D Audio, Spatial Surround > Spatial Audio, both > Mono, Lumi Pure >
  EQ/Bass Boost/Reverb/Night Mode/8D/Spatial) — `effective_basic` is what the engine gets
  (`applyRustSettings`, `applyRustSpatial`, `applyRustModulation`); held-off basic rows are greyed with a note.
  Requirements (Auto EQ learning ← Equalizer + Auto EQ; adaptive haptics / Watch taps ← Music Haptics;
  LumiBoost follow-each-track ← ReplayGain) — shown with a "Turn on" button; `advanced_effective` keeps them
  off in practice until then.
- Smart telemetry: `sound_settings` event only when the combination changes (or daily, debounced 3 s), and
  `advanced_sound_needs_basic` when someone turns one on before its basic setting.
- Now Playing: 6th panel "Advanced" (shortcut tiles for every advanced option, cycles for 8D Pro bars and
  auto-shuffle minutes, link to the full page). Volume slider is 0–100 %; LumiBoost 2.0 has its own slider
  (Off…+12 dB) with the track-aware amount, output profile, hold-back meter and its two toggles.
- Friends Recap (+ Ghost session) moved to the Friends hub quick actions ("Weekly Recap").
- Aria lyrics "couldn't start (HTTP 502)": the bridge restarted (a deploy / an OOM kill at 06:58 UTC with
  downloads running). Bridge memory checks now read the container's cgroup limit (they read the host's
  /proc/meminfo, which said 600 MB free while the container was at its 1.5 GB cap); a lyrics run waits for
  700 MB of room (up to 4 min) instead of tipping the bridge over; the app retries a 502/503/504 start four
  times (~40 s) before saying the server is restarting.
- [ ] Device check: Advanced tab tiles, LumiBoost 2.0 slider on headphones/speaker, "Turn on" buttons.


## Done (2026-11-30) — Sound Lab: 15 playback / social upgrades (owner: "do them all and optimize them")
All decisions in Rust; Swift binds settings, watches iOS state and draws.
- Core engine: `engine/pro.rs` (true-peak 4x detector only near the ceiling, loudness contour, per-ear
  correction stage designed off the audio thread), `engine/immersive.rs` (Spatial Surround 5-speaker
  upmix, 8D Pro binaural orbit with height/distance and vocal-only focus), LumiBoost 2.0 (five-band LR4
  tree + all-pass phase match; `boost_track_amount`, per-route memory), Lumi Pure (`pure_session_rate`,
  `track_sample_rate`, effects bypass), Bluetooth/AirPlay -1 dBTP ceiling, EQ glide between tracks
  (`set_track_eq`, re-sending the same curve no longer restarts a glide), "your ears" head/pinna model.
- Core: `listening.rs` (46 AutoEq headphone curves, name matching, Hearing Tune staircase + tone WAVs +
  partial-gain curve), `soundplus.rs` (Sound Lab settings record, EQ taste learning, timed reshuffle
  random/flow/discovery with artist separation, adaptive haptics scale, Watch taps, Smart offline play
  timeline + prediction), `sing.rs` (YIN pitch tracker, vocal contour, streaming stem mix),
  `social_plus.rs` (ghost requests, Weekly Friends Recap records, friends widget snapshot).
- Bridge: `routes/social_plus.rs` (GET/PUT /user/ghost, GET /api/social/recap/weekly), migration
  0010_ghost_sessions; ghost hides presence and skips /user/history (no taste/recs/streaks/scrobbles).
- iOS: SoundLabService + SoundLabView (Account grid), HearingTuneView, SingModeView (Now Playing menu
  "Sing Along"), FriendsRecapView (+ Ghost toggle), FriendsWidgetService + FriendsListeningWidget
  (Home + Lock Screen), Watch beat taps (PhoneWatchSync.sendTaps → WatchConnectivityManager).
  Hooks: applyRustSettings/applyRustVolume/scheduleWithRustEngine/handleRouteChange/applyAutoEQIfNeeded/
  MusicHaptics strength/play history/background download catch-up/scene phase.
- [ ] Check on device: native-rate switching on a USB DAC, Hearing Tune levels on AirPods, Watch taps
      latency, widget refresh. Streaks/badges already existed on profiles (kept).
- [ ] Strata (Rust-composed UI) doesn't list Sound Lab / Friends Recap yet; Classic + Lumen do.

## Done (2026-11-30) — passkeys, Discord desktop tab fix
- `AccountService+PasskeyLogin.swift` (sign-in sheet to the bridge's /app-auth, core does PKCE), Login "Sign in with a passkey", Account > Security "Set Up a Passkey".
- Settings > Discord on your computer: build fix (the `page(.discord)` call clashed in the switch; now `discordPage`).

## Done (2026-11-30) — pitch/speed jumps, Auto EQ, Discord on your computer
- [x] Pitch/speed "randomly" changing between songs (tempo_changed source=track_switch, 2.0.0.66-70): a
      playlist's audio override leaked into the global default on any edit, and overrides froze the tempo of
      the moment. Now decided in the core (`audiosettings.rs`: `resolve_track_audio`, `merge_audio_edit`)
- [x] Auto EQ: one core decision (`eq_auto_pick`): measured spectrum first (new `spectral_profile_cached` on
      every local file; default target learned from 484 tracks when there's no library target), then a real
      genre (YouTube categories like "Music"/"Gaming" ignored), title words, tempo last. 30 days of logs
      had 0 measured picks; 1,201 "genre" picks were really tempo guesses
- [x] Settings > Discord on your computer (`Views/Settings/DiscordDesktopView.swift`, core `rpc.rs`):
      Windows/Linux zips + setup code with countdown
- [ ] Release on the new OrbitalKinetix repo; check on device

## 2026-11-29 — Discord community card
- [x] Core `rust/core/src/community.rs`: `community_info`, `community_refresh` (async, 5 min cache),
      `community_invite_url`, `community_invite_qr` (qrcode crate), `community_count_label`
- [x] iPhone `Views/Community/CommunityCard.swift`: Settings home (Classic/Strata, after Quick switches) and Lumen's You
- [x] Apple TV `TVCommunityCard.swift` (QR of the invite) at the end of Home
- [x] Watch `WatchCommunityView.swift`: third page with the counts and a QR to scan with a phone
- [ ] Release (Build iOS auto-tags), check the TV/watch releases pick it up

Full history and decisions: [`../RUST-PORT.md`](../RUST-PORT.md). Swift is views + app shell only.

## Done (2026-11-23) — Aria Lyrics revamp + artwork/URL encoding
- Generate with Aria never worked: the Swift client treated the job's "running" status as an error
  ("unknown error" ~3 s in). The client is now the core `AriaLyricsJob` (core aria_lyrics.rs): upload, or
  `run_cloud` for a cloud-library track (nothing uploaded), progress callbacks, cancel, result preview,
  `aria_lyrics_save` (synced → .lrc, untimed → .txt only), `share` (POST /user/lyrics replace=true).
- iOS: new AriaLyricsSheet (orb, 3-step checklist, live "Aria hears" caption, line preview, Use / Discard /
  Try again). The Swift transcription client (StreamingService+LyricsTranscription.swift) is gone.
- Bridge: job reports stage + overall progress + recently heard words, `DELETE …/status` cancels, `path=`
  source for cloud files, status is owner-checked, real failure reasons, results cached only when the user
  accepts them. Dead Gemini lyrics path + prompts removed.
- tvOS artwork: `.urlQueryAllowed` left `&`, `+`, `#`, `=` raw, so 533/5792 cloud tracks ("L&L | …")
  404'd for artwork AND stream. Core `url_component` now encodes every bridge URL value on tvOS and iOS
  (also artist/album/search/admin queries, TV lyrics path segments).

## Open
- tvOS / Android: a "Generate with Aria" button (core `AriaLyricsJob.run_cloud` already supports them).

## Done (2026-11-23) — favourites follow the account across iPhone, Apple TV and Android
- Cause 1 (bridge): `DELETE /user/favorites/{song_id}` was a single-segment route; the iPhone's ids are
  library paths with slashes, so every un-favourite from the phone 404'd and came back. Now a catch-all
  route, and a delete removes every device's row for the same song (`lumi_fav_key`, migration 0007).
- Cause 2 (tvOS): favourites were compared by the server's content hash, so the phone's/Android's rows never
  matched, and the TV saved favourites under that hash, which no other device knows. tvOS now resolves rows
  with the core `TrackResolver` (same as iPhone/Android), saves under the cloud path, deletes every row on
  un-favourite, and refreshes on foreground and when Favorites opens. 3 old hash rows repaired in the DB.
- core `file_key` also drops a bare `local:` prefix ("local:Song.mp3").

## Done (2026-11-23) — tvOS redesign ("Stage")
- Themes (`TVTheme.swift`, Settings → Lighting): Afterglow (default), Prism, Neon Nocturne, Vinyl Noir,
  Aurora, Synthwave, Studio Mono — ground, two lights, lifted tints and display typeface; `TVPalette` /
  `TVType` read the active theme, the root injects `\.tvTheme` so views restyle live.
- Shell: top marquee bar (`TVShell.swift`) with an On Air pill for what's playing; the side rail and the
  Now Playing column are gone (content gets the full width).
- Home: programme guide (clock, Now Showing, channels whose programme widths are their lengths).
- Library: record crate (divider tabs; albums as a flip-through crate with liner notes; genre stickers).
- Collection details (album, genre, playlist, tempo mix): gatefold (sleeve + vinyl left, tracklist right).
- Playlists: tape wall of cassettes (reels spin on focus). Discover: radio dial (focus tunes stations).
- Search: signal header. Account: backstage pass + access zones. Stats: split-flap scoreboard.
- Settings: mixing desk (channel strips, LED switches) + lighting (themes) + Now Playing style chips.
- Now Playing: stage (curtains, spotlight, floor reflection, Aria intro) + 7 new artwork styles: Vinyl
  Spin, Neon Halo, Tape Glitch, Polaroid Stack, Aurora, Orbit, Film Strip (transform/opacity-only animation).
- Notifications: postcards; Sessions: equipment rack; Login: box office ticket.

## Open (tvOS redesign)
- Verify on the Apple TV: focus paths in the crate (overlapping sleeves), the dial, the guide rows, the
  marquee ↔ content moves; theme switching live; legibility of each theme at 10 feet.

## Done (2026-11-23) — render cost on Playing / Library
- 2.0.0.66 main-thread stacks by screen: Playing 45 % GPU command submission + 34 % view-graph updates,
  Library 24 % GPU submission + 11 % SwiftUI memmove; the owner's setup is Tape Glitch artwork, Neon Tube
  seeker, reactive gallery background.
- Animation stays locked at 60 fps (user, 2026-11-23: optimize, don't lower the rate). A brief 30 fps
  content-rate experiment was reverted.
- Reactive aura: no drawingGroup and no 40 pt blurs (wider gradients instead), not observing the analyzer
  (read per tick).
- Tape Glitch: RGB-split cover + scanlines are a static Equatable layer (re-rendered only when a tear
  starts/ends); the tracking band is a moving rectangle.
- Neon Tube seeker: static shadows, only glow opacity / spark scale animate.

## Open
- Read 2.0.0.68 perf_window stacks for Playing/Library; next suspects: Library memmove (large song arrays
  copied into views), other artwork styles still re-rendering blends/shadows per frame.

## Done (2026-11-23) — upgrade pass
- Streams: core stream cache (by source id; the ticket in the URL no longer changes the cache key),
  `downloadAndSchedule` / prefetch / gapless use it; streamed next tracks get gapless + Smart Crossfade
  (shared blend profiles); `engine=1` stream URLs (Opus / Premium 774); bridge URL prefetch for the track
  after next. Undecodable cached streams are evicted.
- Download retry queue: `downloads_retry` live event + launch check re-download walled tracks (toast).
- Incremental cloud metadata (`cloudMetadataFetch`), ETag cache cleared at sign-out.
- Main thread (2.0.0.66 stacks): library scan no longer lstat()s every file on the main actor
  (`URL(fileURLWithPath:isDirectory:)`), accent colors decoded once, visualizer publishes one value per buffer
  (and only when it moved), documents path standardized once.
- ArtworkService: lookup chain in core `artresolve.rs` (Swift keeps Media Library, AVFoundation fallback,
  video frames); ReplayGain via core `replaygain_db`.
- tvOS: Smart Crossfade via core `blend_plan` / `queueBlend` (TVAutoCrossfade.swift and the server
  transition-profile plumbing removed); `engine=1` streams; core bridge session set from TVBridge.

## Open (2026-11-23)
- Verify on device: streamed queue gapless + blend, Opus/WebM streams, retry toast, artwork for streamed and
  locked tracks, tvOS blend timing.
- Next main-thread target: SwiftUI/Metal render cost on Playing/Library (animated backdrops: LumenBackdrop,
  ReactiveAura drawingGroup, VHS glitch) — read the next perf_window stacks after this release.

## Done (2026-11-19) — Live Activity telemetry, main-thread sampling, pitch lock
- LiveActivityManager: counters via core `live_activity_count` for start, skips (disabled / background /
  cooldown, once per track), updates sent, delivered/not delivered fg/bg, resends, duplicates, orphans,
  end reasons, stale, dismissed/ended by app vs system; immediate events `live_activity_started`,
  `live_activity_start_failed`, `live_activity_dismissed` / `live_activity_ended` (outside the app),
  `live_activity_enablement`. `live_activity_summary` (category widget) goes out with each periodic
  diagnostics snapshot (enabled, frequentPushesEnabled, activity count, setting).
- Widget extension (no core, no network): `Shared/LiveActivity/LiveActivityMarks.swift` appends
  `group_newer` / `self_advance` / `finished` marks to the App Group; the app folds them in
  (`widget.<kind>` + `.distinct`). Intents: `intent.<command>` and `intent.darwin_fallback` counted by
  LumisoundPlaybackCommandRouter.
- MainThreadBacktrace.swift removed: hang monitor uses core `main_thread_stack`,
  `other_thread_stacks`, `main_thread_cpu_seconds` (rust/core/src/stack.rs).
- perf_window `mainThread`: busy samples + top 3 main-thread stacks (20 Hz while running, foreground).
- `bgtask_not_permitted` and the diagnostics snapshot carry `hosted` (executable outside the bundle =
  LiveContainer guest), plus bundlePath / executable on the bgtask event.
- Now Playing pitch slider is locked until its lock button is tapped; re-locks 6 s after the last change.

## Open (next telemetry read)
- Symbolicate perf_window `mainThread.stacks` (Lumisound 0x… frames) with the release dSYMs and fix the
  top main-thread cost; check `hosted` on the owner's phone; read the first `live_activity_summary`.

## Done (2026-11-19) — 2.0.0.64 telemetry fixes
- `processing` added to UIBackgroundModes: BGProcessingTaskRequest (downloads, trackvault) threw
  BGTaskScheduler error 3 on every submit (128x per task in two days).
- `BackgroundRefreshService.submit` (shared by the vault): `.notPermitted` is reported once per launch
  (warning + `bgtask_not_permitted` event with the bundle id) and not resubmitted.
- Automatic downloads (`downloadToLibrary(automatic: true)` from tracked playlists + subscriptions) skip
  tracks in the core's bot-wall/Premium back-off (`StreamingError.blockedBackingOff`, not a failure);
  a refusal records it, manual downloads always try, uploading cookies clears all.
- APNs registration failure logged once per launch (sideloaded builds never have aps-environment).
- AudioVisualizerService publishes `magnitudes` once per buffer instead of 24 element writes.
- New `tempo_changed` event (category audio): settled speed/pitch change, from/to, source
  (track_switch / effect / direct), per-track flag, screen.

## Open (2026-11-19)
- 2.0.0.65 telemetry (2026-11-19 18:00 UTC): `bgtask_not_permitted` for all three tasks on the owner's
  iPhone 13 (bundle com.lumisound.ios.2HB39W9VS3) even with `processing` present; background refresh
  runs fine for other sideloaded users (iPhone 14 Plus, 13 Pro Max, 17 Pro). Next: add the bundle path /
  process name to that event to tell LiveContainer apart (Bundle.main is the guest's there).
- CPU: main thread is the top user (iPhone 13 ~23–28 %, iPhone 15 ~16 %) on Library/Playing in the
  foreground; workers 1–8 % each. Next: periodic main-thread stack samples (hang monitor's mainStack is
  empty) to find the view work.
- Pitch: `tempo_changed` 18:01:52 UTC — 0 → −0.5 st, source direct, screen classic.1, while playing.
  If the owner didn't do it, the Now Playing pitch slider gets brushed; make it need a deliberate gesture.
- Live Activity telemetry gaps: only text logs from the app (delivered / NOT delivered / resend /
  duplicates / start failure). No structured events; nothing for start success, end, user dismissal
  (activityStateUpdates), Live Activities disabled (activityEnablementUpdates), the cooldown or
  not-active skips, the stale-date self-advance in the widget (`resolved(at:)`), widget/Live Activity
  view rendering (extension has no logging), or the Live Activity / Control intents (LumisoundAppIntents
  has none).
- Verify on device: background refresh still error 3 on the iPhone 13? Then it is LiveContainer (its
  Info.plist is the one iOS reads) — check the `bgtask_not_permitted` event's bundleID.
- High CPU on the iPhone 13 (44–84 % avg while playing, ~240 CPU-min in unnamed threads): read the
  next perf_window threads (now split into main / gcd <qos> / thread <qos>) and fix the top one.
- Pitch at −0.5 / −2 st on the owner's phone (2.0.0.62–64, reset at a later launch): read
  `tempo_changed` to see whether it is a slider brush, an effect or a per-track load.

## Done (2026-11-16) — last non-Rust pieces (see ../RUST-PORT.md)
- Lua gone: `Services/PresetEngine.swift` (ThemePresetEngine, EffectPresets, VisualizerPresetStore,
  PresetFeatureFlags) over core `presets_*`; one picker screen for all three kinds
  (`Views/PresetLibraryView.swift`: built-in + imported, Share as JSON, import with the core's error).
  Smart playlists: condition groups + more text conditions; a saved Lua rule shows a "remove" notice.
  Vault rule: `Documents/LumisoundTrackVaultRule.json` (smart rule format).
- Library Hub shelves (`LibraryManager+HubContent.swift`) → core `hub.rs`; Auto EQ matching →
  core `eq_spectral_match` (SpectralEQMatcher.swift deleted); dead-link match → `dup_best_match`;
  CryptoKit SHA-256 → core `sha256_hex`.

## Open (2026-11-16 port)
- Verify on device: preset pickers (14 themes now: Crimson Noir, Deep Ocean, Frosted Glass Pro and
  Solar Daylight were bundled but never listed), JSON share/import round trip, condition groups,
  Library Hub shelves and collages, Auto EQ picks.

## Done (2026-11-16) — Live Activity one track behind
- Report (2.0.0.61): widgets follow, the Lock Screen card stays a track behind. Logs: a seek moved the real
  switch 80 s earlier; that update (new `advanceAt`) never reached the activity, so it redrew at the old
  stale date with the next track already over, and with no later stale date stayed behind.
- `NSSupportsLiveActivitiesFrequentUpdates` on (bigger update budget).
- `LiveActivityManager` sends only changes the card shows (track, play state, favourite, art, up next,
  `advanceAt` > 1 s, position jump > 1.5 s); drift re-anchors no longer spend the budget.
- `verify()` retries in the background too, for wrong track / play state only, at most every 5 s.
- One log line per track change: "delivered"/"NOT delivered" + foreground/background — read these from the
  device logs if it still lags.

## Done (2026-11-16) — Live Activity switches tracks on time
- iOS drops the app's Live Activity updates while it plays in the background (logs: "activity showed X,
  resending Y" on return), and push updates need APNs, which sideloaded builds can't have. The snapshot now
  carries `advanceAt` (planned Smart Crossfade start from `plannedBlendStart`, plain crossfade trigger, else
  the track end; nil paused / repeat-one / nothing queued) and up-next lengths. The activity's stale date is
  `advanceAt`, and `NowPlayingSnapshot.resolved(at:)` turns a playing snapshot past it into the next queue
  track started at that instant (its art from `UpNextArt`), so the Lock Screen / Dynamic Island change track
  exactly when the audio does. Widgets get the same switch as a timeline entry. Real updates (higher
  revision) still win; `resync` republishes when a blend plan moves `advanceAt` by > 0.5 s.

## Done (2026-11-16) — widgets + Live Activity upgrade
- Control Center / Lock Screen / Action button controls (`LumisoundWidget/Sources/LumisoundControls.swift`):
  Play/Pause and Favorite toggles that show the real state (App Group snapshot via `ControlValueProvider`),
  Next and Previous buttons. Intents `SetPlayingIntent` / `SetFavoriteIntent` (SetValueIntent) run in the
  app's process like the other buttons; the app reloads controls with the widgets. With the system media
  player off (2.0.0.27) these are Lumisound's only Control Center controls.
- Up Next widget (medium/large, `UpNextWidget.swift`): playing track + next 2/3 queue tracks with art; a row
  tap skips to that track (`PlayUpNextIntent` → `AudioPlayerManager.playUpNext(trackID:)`), queue position.
- Snapshot carries `upNext` (≤ 3: id, title, artist, 160 px art in `UpNextArt/`, tint), `queueIndex`,
  `queueCount` (optional fields: older snapshots decode). `WidgetDataService` computes it on track change
  (wraps on repeat-all), on queue/index edits (debounced 0.6 s), fetches missing art after, prunes old thumbs.
- Live Activity: "Up next · title — artist" + queue position on the Lock Screen card (art 62 → 56 pt to stay
  under 160 pt) and in the expanded Dynamic Island; blurred track art behind the Lock Screen card.
- Widgets: blurred track art backdrop on small/medium/large; Smart Stack relevance (100 while playing).

## Open (widgets, 2026-11-16)
- Verify on device: controls in Control Center gallery, toggle state after app-side changes, Up Next row taps
  launching a suspended app, Lock Screen card height with the Up next line.

## Done (2026-11-16) — inventory after a reinstall
- `LibraryManager.hasCompletedLocalScan`: set when a Documents scan runs to the end; the inventory
  upload treats an empty library as loaded after that (was "library not loaded yet" forever on a fresh
  install, so the server kept the old install's 5,781 ids and refused every download). The first
  completed scan also sends the inventory, since the launch sync runs before it.

## Done (2026-11-16) — Lumi clip systems
- `Services/LumiClipService.swift`: clips read by the Rust core (LMS3 in place, no unlocked or decoded
  copy): lossless for AAC LMS3, else `LumiRender` PCM → AVAssetWriter AAC (`LumiAudioWriter`).
- Clip maker, clip export → LumiClipService. Song identify → `lumi_identify_clip` WAV (ext=wav).
  Lyric video → core duration/envelope/clip audio, mux of the app's own files only (streamed songs
  fetched once). AI DJ export → one LumiRender timeline: 1.5 s crossfades, Aria's speech as PCM,
  encoded once. `avFoundationURL` removed; BPM fallback back on the playable file.

## Done (2026-11-15) — LMS3 in the UI and every feature
- Format tags: "LMS3 OPUS/AAC/FLAC…" from the core's cached header badge; Now Playing shows codec +
  real bitrate and a PREMIUM chip; ALAC in LMS3 counts as lossless.
- Library conversion: ordered (library order, never random), ≤30 tracks / 150 s per 5-minute pass,
  thermal check before every track, never the playing/queued track; your own imports in Documents
  (audio-only) convert too; files in linked external folders never. Settings → Streaming & Downloads
  shows "Lumisound Audio: N of M tracks".

## Done (2026-11-15) — performance telemetry
- `Services/PerformanceTelemetryService.swift`: display-link frame probe (batched 1/s), thermal/battery/
  Low Power/foreground/screen into the core sampler; minute windows uploaded as `perf_window` when
  flagged, `perf_heartbeat` every 15 min, `perf_thermal` on serious/critical.
- `Views/PerformanceMonitorView.swift` (Settings → Help → Performance Monitor): live CPU/GPU/power/
  memory/fps/thermal, CPU by thread, last minute's window.
- MetricKit daily payload → `metrickit_daily` event (CPU/GPU time, scroll hitch rate, peak memory,
  launch/resume/hang histograms, disk writes). The 60 s Swift system-CPU logger was removed.

## Done (2026-11-16) — screen names, cloud LMS3, Delete All event
- `Views/ScreenTracking.swift`: every `.sheet`/`.fullScreenCover` is now `lumiSheet`/`lumiFullScreenCover`
  (102 sites): the presented view's type name ("UploadMusicView") is logged as `screen_entered` and becomes
  the telemetry screen while it's up; the screen below comes back on dismiss. Pushed screens tagged by
  hand with `.lumiScreen(_:)`: Cloud Backup & Upload, Backup History.
- Cloud "Delete All" logs one `cloud_delete_all` event with the count.
- Locked cloud tracks are fetched with `lms3=true` (raw LMS3; `lmsUnlock` exports it on the phone).

## Open (telemetry)
- Pushed (NavigationLink) screens other than the two above still report as their tab.
- metrickit_daily is not charted on the admin page yet (perf_window is).

## Done (2026-11-15) — Lumisound Audio (LMS3) + Premium
- Download format "Lumisound Audio (Best)" (`lumi`) is the new default (explicit choices kept).
- The 5-minute library pass converts every older `.lms` (plain/LMSLOCK1/2) to LMS3 in place
  (`relockLegacyFile` → `lms_relock_in_place`), then runs `QualityUpgradeService`.
- `Services/QualityUpgradeService.swift`: Premium status (`/user/ytdlp-cookies/premium`), up to 25
  YouTube tracks per 30 min re-fetched as `lumi` and swapped in place by the core (never the playing
  track, waits for thermal headroom). Settings → YouTube Cookies → Premium Audio card (status, toggle,
  progress, Upgrade Now).
- Search: "YT Music" source tab (`source=ytmusic`).

## Open (LMS3)
- Format Info sheet: show "Lumisound Audio", codec, kbps and Premium from `lmsInfo` (v3 fields exist).
- (done 2026-11-16) Cloud tracks opt in to `lms3=true` on `/user/music/stream`
  directly (today the bridge sends the LMSLOCK1 wrap of the export).

## Done (2026-11-15) — bridge security pass
- `StreamingService.makeRequest` sends `X-Account-Token` whenever signed in: the bridge's shared-key
  routes now require a session (the app key is public inside the IPA).
- Server-library stream/artwork URLs carry the cached stream ticket (`&ticket=`); the server-library
  search warms the ticket first.

## Done (2026-11-07)
- Library Health > Listening > Often Skipped (`Views/OftenSkippedView.swift`).
- Skip history sync on start / every 20 min / backgrounding (`Services/AccountService+SkipSync.swift`).

## Done (2026-11-08)
- `Services/MusicHapticsService.swift`: Core Haptics player for the core's haptic score; Settings feel picker.
- `Services/SilenceTrimAnalyzer.swift` / `SilenceTrimService.swift`: core intro detector, engine opens tracks at the music.
- `LumisoundTV/Sources/TVAudioSettings.swift`: TVSilenceTrim on the core detector.

## Open
- Phase H: delete superseded Swift (AVAudioEngine graph etc.).
- tvOS/watchOS: show Often Skipped / use Smart Shuffle there too.
- Verify Music Haptics feel and timing on device (AirPods vs speaker latency).
- 2026-12-01: MusicHapticsService restarts the Core Haptics engine after iOS stops it (interruption /
  background; telemetry showed ~300 failed patterns a minute, error -4805, haptics dead until toggled),
  logs a failure at most once a minute, and plays cloud/streamed tracks from their stream-cache copy
  (they had no haptics at all). HapticsBrainService observes streamed tracks the same way.
- Verify on device: haptics come back after locking the phone / a call / Siri; cloud tracks beat.
- 2026-12-02: Rust engine decks open at their known ReplayGain (`rustStartGainDB`, load / crossfade /
  gapless / blend / hand-over), the next track is measured while this one plays (`prewarmReplayGain`),
  `resetReplayGainForNewTrack(startGainDB:)` no longer pushes 0 dB over it.
- 2026-12-02: `stop()` marks the track for rescheduling (Resume after Stop played an empty node: 3 s
  of silence at 0:00 until the stall guard, 2.0.0.76 telemetry). Thumbnail backfill + upload artwork read
  through `artworkEmbeddedInfo` (no whole-track unlock); ArtworkService no longer unlocks locked audio for
  its AVFoundation fallback (videos still unlock for the first frame).

## Done (2026-11-09)
- `Services/RadioService.swift`: Lumisound Radio sessions (start/refill/feedback), mode picker on Auto-Radio long-press.
- `Services/HapticsBrainService.swift`: background observation of every track + global model sync.
- Smart Crossfade on the core Blend planner (`queueRustBlendNext`).
- `Views/Components/PanningArtwork.swift`: thumbnail slide no longer freezes.
- Aria lyrics poll deadline 15 min (server-side engine).

## Done (2026-11-11)
- Strata interface: `Views/Strata/` (StrataStore, StrataRenderer, StrataRootView, StrataNowView) on core `strata.rs`.

## Done (2026-11-12)
- Strata: Library crash fixed (rows play long lists by reference); playlists (create/rename/delete/add/remove),
  Library sorting, player Now/Lyrics/Queue tabs, Settings (8 pages), Account and Cloud composed in Rust
  (`StrataSettings.swift` adapter, `StrataLyrics.swift`).
- Interface picker: cards share the screen width equally; previews no longer set the width (page was wider than the phone).
- Sideload widgets: unsigned release IPAs are now ad-hoc signed with only the App Group (group.com.lumisound.ios) so SideStore/AltStore register it and widgets can read app data. PixelBoost and SwarmPanel IPAs have the same gap (no embedded App Group).

## Open
- Strata: verify on device; rare advanced settings (API keys, app lock, notifications) still open the classic Settings.
- tvOS has no Strata.

## Done (2026-11-11, widgets + Live Activity revamp)
- `Shared/NowPlaying/NowPlayingSnapshot.swift`: one atomic now-playing record (title, art file, timing, speed,
  tint, engine line) read by the widgets and carried as the Live Activity's ContentState.
- `Services/WidgetDataService.swift`: per-track artwork files (no more old art beside a new title), trailing
  reload throttle (bursts used to drop the last reload), per-tick resync re-anchors on drift > 1 s, duration,
  speed or play-state changes; 1 s grace after a track change while the engine loads.
- `Services/LiveActivityManager.swift`: publishes the snapshot with a stale date at track end.
- `LumisoundWidget/Sources/`: new `NowPlayingViews.swift`; widgets and Live Activity redesigned — live system
  progress bars (the widget bar used to be frozen), 16:9 art shown wide, artwork-tinted backdrop, engine/BPM
  line, speed-aware time labels, Watch Smart Stack / CarPlay (`.small`) layout.
- `engineSummary` ("Rust engine · LMS OPUS · 48 kHz") sent with playback state for Discord Rich Presence.

## Done (2026-11-11, widget fix in 2.0.0.25)
- Widgets were stuck on "Nothing Playing" after 2.0.0.24: `WidgetDataService.publish` only saved when the App
  Group *folder* was reachable, but on the sideloaded install only the shared *defaults* work (the old code
  saved to defaults unconditionally). Now always saves to defaults; artwork falls back to small JPEGs in the
  defaults (`now_playing_art.<file>`, current + previous track) when there is no folder.
- Snapshot numbers are sanitized before saving (NaN/inf made JSON encoding fail silently).

- 2.0.0.26: medium/large widgets and the Live Activity crashed (SIGTRAP, 6 MetricKit reports at 21:17 while
  browsing the widget gallery; small rendered fine). Only those used `Text(timerInterval:countsDown: true)` for
  the remaining time; replaced with `Text(endDate, style: .timer)`. BPM / time formatting guard Int conversions.

- 2.0.0.27: system media player turned off (`AudioPlayerManager.showsSystemNowPlaying = false`): no
  MPNowPlayingInfo, no remote command targets, so the Live Activity is the only Lock Screen card. Trade-off
  accepted by the user: AirPods/headphone buttons, car Bluetooth, CarPlay, Siri media commands, Control Center
  and the Watch's Now Playing no longer control Lumisound.

- Live Activity stuck on the previous track after auto-advance/crossfade (widgets were right). Each update was
  its own `Task`, so updates could land out of order, and steady playback sends no more. Now one serial sender
  (newest last) plus `LiveActivityManager.verify()` each tick: resends when the activity's actual
  `content.state` shows another track or play state.

- Button lag (Live Activity pause/like): intents returned before the Live Activity update landed, and iOS
  redraws when the intent returns, so the old state stayed until a later redraw. Intents now await
  `LiveActivityManager.flush()` (via `LumisoundPlaybackCommandRouter.settle`); play/pause and favourite reload
  widgets immediately instead of through the 1 s reload spacing.

- Stale username on Account/home/profile screens: `refreshMe()` (GET /auth/me) was never called, so the
  user saved at sign-in was shown forever. Now `refreshMeIfStale()` runs on launch and on returning to the
  app (max once a minute) and refetches the social profile when the name changed.
- New Shortcut/Siri action "Download Saved Playlists" (`DownloadSavedPlaylistsIntent`, 10th and last
  AppShortcut slot): runs the tracked-playlist auto-downloader now, ignoring the 5-minute spacing.
- Background refresh was reported "denied" in the 2026-11-12 diagnostics: BGTaskScheduler never runs then,
  so saved playlists only download while the app is open (Settings > General > Background App Refresh).

## Open (widgets)
- If iOS still shows a bare system player while audio plays, the remaining lever is the audio session's
  `.mixWithOthers` option (then Lumisound no longer pauses other apps' audio).
- 2.0.0.28: Live Activity never showed artwork (every song). Cause: `AppGroup.id` used a keychain probe for the
  team-suffixed group, and the keychain is unreadable while locked (Lock Screen rendering) → wrong group.
  Now reads the group from embedded.mobileprovision, caches it per process, keychain last. Confirm on device;
  this may also be why the app reported the App Group folder as unavailable.
- Confirm 2.0.0.26 on device: medium + large in the gallery show the song, Live Activity appears on the Lock Screen.
- Find out why `containerURL(forSecurityApplicationGroupIdentifier:)` is nil on the SideStore install while the
  shared defaults work (check Settings > About warning, and the suffixed group ID SideStore registered).
- Verify on device: widget sizes, Dynamic Island layout, Smart Stack, tinted/clear Home Screen modes.

## Done (2026-11-12, six-part Lumisound pass)
- Live Activity stuck on old tracks (crossfade, or pause → skip/rewind, worst in the background), all three
  presentations (Lock Screen, Dynamic Island, Watch/CarPlay small): `LiveActivityManager` now updates every
  live activity (ends duplicates left by crashes — the one updated wasn't always the one on screen), coalesces
  bursts, sends under a background-task assertion (a paused app was suspended before iOS got the update),
  confirms delivery by snapshot `revision` and resends, and runs its own 12 s watchdog after each change (the
  player timer stops while paused). The Live Activity view also reads the App Group snapshot and shows it when
  its revision is newer than the activity state, so the redraw after a button tap is right even if ActivityKit
  dropped the update.
- Duplicate Finder rebuilt on the Rust Duplicate Engine (`rust/core/src/dupes.rs`): exact-file / same-source /
  same-recording (LumiPrint) / likely evidence, variant guard (Live, Remix, Sped Up… are never duplicates),
  keeper scoring with reasons, "Not duplicates", safe one-tap clean-up, merge of favorites + playlist places,
  Recently Deleted + undo journal (`Views/DuplicateFilesView.swift`, `FolderDuplicatesSheet.swift`,
  `Services/LibraryManager+DuplicateResolution.swift`). Aria auto-removal and the server fpcalc check are gone
  from this screen (the engine decides on-device).
- Classic Account screen: `Views/ClassicAccountView.swift` (listener pass, sync strip, Profile / Listening /
  Connections / Security decks). Lumen and Strata keep `AccountView`'s standard body.
- LumiBoost (volume > 100 %): `applyRustVolume` keeps the master at unity and sends the boost + output route
  profile to the engine; Now Playing shows the profile and a live hold-back meter.
- LumiEQ: `EQPreset` is now an id into the engine catalogue (18 presets in 4 categories, legacy names migrate);
  Now Playing panel with the engine's real response curve, preset cards, loudness match toggle.
- LumiSpace: Spatial Audio rooms (Studio / Wide Stage / Concert Hall / Crossfeed) picker in Settings.

## Open (2026-11-12 pass)
- Verify on device: Live Activity after pause → skip in the background; crossfade with the phone locked.
- Tune LumiBoost / LumiSpace by ear on AirPods and the phone speaker (levels were set by measurement).
- Duplicate clean-up does not merge play counts (history lives server-side); the plan reports them only.
- tvOS: no LumiEQ/LumiBoost/LumiSpace UI (tvOS uses its own audio path).

## Live Activity in the background (2026-11-12, after 2.0.0.32)
- Root cause (from device telemetry): every automatic track change while backgrounded logged "activity showed
  <old>, resending <new>" — iOS silently drops local `Activity.update` calls from an app playing audio with the
  `.playback` session in the background (Apple forums 716458 / 724483; open since iOS 16). APNs push updates
  are the only supported background path and this sideloaded build has no aps-environment ("APNs registration
  failed"). So:
  - Transport intents are also `LiveActivityIntent` (updates from inside an intent are allowed).
  - staleDate = end of track + 0.75 s: the system redraws then and the view reads the newer App Group snapshot,
    so the first automatic advance/crossfade after the last update shows without opening the app.
  - Background resend loop removed (it could never succeed).
  - Settings > Playback > Lock Screen Player: Live Activity / System Player / Both (system player always follows).
- Open: a second automatic advance in a row while backgrounded still waits for the app/a button (no redraw trigger).

## Settings family redesign (2026-11-12, branch settings-redesign → main)
- `Views/Kit/LumiKit.swift`: shared kit (LKPage/LKHero, LKCard/LKSection, LKRow/LKLink/LKToggle/LKControlRow,
  LKTile/LKGrid, LKStat, LKChip/LKPill/LKSegmented, LKField, LKBanner, LKEmpty, LKPrimaryButton, LKScroll,
  LKRowLinkStyle). Colours from AppTheme, so it follows the edition, accent and Liquid Glass.
- Settings (Classic + Strata): `SettingsView+Home.swift` — control-room home (search over every setting,
  account card, quick switches, nine room tiles with live details) and pages: Sound, Library, Downloads,
  Look & Feel, Notifications, Sleep & Wake, Lock Screen & Car, Privacy & Security, Help & About.
  Lumen keeps its own settings pages (old section vars, untouched).
- Own layouts: Notifications, Subscriptions & Tracked Playlists (dashboard + smart add + channel cards +
  playlist grid), Profile editor (live header, Identity/Style/Showcase/Privacy tabs, unsaved-changes bar),
  Library Health (grade gauge + issue tiles), Storage (usage bar), Duplicate Finder, Corrupt Files, Backup &
  Restore, Backup History (timeline), Compare Playlists (Venn), Listening Stats (podium), Liquid Glass (lab),
  Appearance (four shelves), Gallery Background (source cards), Deleted Playlists (countdown rings),
  Sessions (device cards), Wake-Up Alarm (clock face), Change Password (strength meter), Delete Account,
  Listening Goal, 2FA, YouTube API Key (credential card), Cookies (health checklist), Discord Webhook
  (message mock), Channel Settings sheet.
- Converted onto kit sections: Lua Themes, Help & Guide, Bug Report, Discover, Admin, Scrobbling, Rich
  Presence, Podcasts, Achievements, Time Capsules, Constellation, Inbox, Scripted Visualizer. Swipe actions
  there became long-press context menus (no List to swipe in).
- Kept as-is (already bespoke): Interface picker, Rewind, Needle Drop; Heatmap and Hearing Health got the hero.
- Open: verify on device (dark/light, Liquid Glass on/off, Dynamic Type), Lumen settings pages still old style.

## Done in 2.0.0.35 (2026-11-13) — batch requested 2026-11-12
1. Background downloader: no run on every launch/foreground. Manual "Start" button in Settings (one pass),
   still runs on the iOS daily background task, plus an in-app timer every 15 h. Resume only an interrupted pass.
2. Find out why YouTube API key quotas run out so fast (bridge usage, per-call unit costs, repeat resolves) and
   optimize (caching, fewer list calls, ETag/If-None-Match, batching, skip unchanged playlists).
3. Audio effects remade for the Lumisound engine (custom catalogue in Rust).
4. Now Playing artwork styles and seeker styles: redesign every one with its own idea.
5. All app animations remade as custom Lumisound motion, every animation capped at 60 fps.
6. Loading (launch) screen remade.

- Batch shipped in 2.0.0.35. Quota root cause: Spotify playlist matching spent 100 units (a Data API search) per
  track, so one 100-song import used a whole day; plus 100-unit interactive searches and tracked playlists
  re-resolved every 5 min with durations refetched each time. Fixed in the bridge (deployed): see commit 9dd0a453.
- Open: verify on device — artwork styles/seekers look and feel, launch dial, LumiFX character effects by ear.

## Task list (requested 2026-11-12 22:26) — auto-continue armed for 01:25
- [x] 1. Auto EQ fully on LumiEQ (catalogue presets, eqAutoPreset, spectral matcher + analyzer correction).
- [x] 2. New app identity: "sound eclipse" icon (waveform corona round a dark disc, pulse line, spark) for iOS, in-app display, tvOS parallax layers + Top Shelf, and a new watch AppIcon catalogue. Source: ios/Branding (make_icon.py + render.sh regenerate every size). Widgets use the host app icon.
- [x] 3. README: only what users need (what it is, install via AltStore/SideStore source, features). No build internals.
- [x] 4. Fix the same track appearing twice in Favorites.
- [x] 5. Subscriptions: channels are compact ~56pt rows in one grouped card (avatar with auto-download badge, meta line, mute/check/menu icons). TrackedPlaylistDetailView rebuilt: blurred-art hero, downloaded vs missing split bar, Missing / In Library / All filter + search, lazy track card, Tracking settings card.
- [x] 6. Audit of Apple-system features: ios/SWIFT-AUDIT.md section 5. Replaced DSWaveformImage with Rust waveform peaks (RustWaveformView), library search, engine format gaps and the engine toggle; remaining Apple uses listed with reasons (system integrations, mic, TTS, video export; SharePlay is task 12).
- [x] 7. Engine format coverage: rust/media tests/format_matrix.rs encodes every importable format with ffmpeg and checks rate, channels, exact length and tones (plain + locked .lms). Fixed: ALAC in CAF (atom-wrapped cookie, media/src/alac.rs), MP1/MP2 and MKA added, gapless trimming (media/src/gapless.rs: MP4 iTunSMPB / edit list for AAC, WAV fact for ADPCM, Ogg Opus end trim). New AAC path (media/src/aac.rs, pure-Rust syom) for HE-AAC v1/v2, 5.1/7.1 folded to stereo, 960-sample and implicit-SBR streams (tests/aac_profiles.rs). Engine toggle removed: always on, system engine only as automatic fallback. Not importable (no decoder): AC-3, E-AC-3, WMA, WavPack.
       wav/ogg/webm/alac...); custom decoders where missing; then hide the "Lumisound Audio Engine" toggle.
- [x] 8. Library redesign: LibraryHeader (big title, live songs/artists/albums/hours counts over an accent glow, Shuffle All + Add Music) and LibraryTabBar as an icon strip where the chosen section opens to icon+label with a gliding highlight (all 11 sections in ~one width, auto-scrolls to the selection); unified Rust search screen replaces tab content while searching (task 11). Tabs themselves (Artists shelf/letter headers/grid modes, Albums, Songs card styles, Hub) were already redesigned earlier and keep their layouts.
- [x] 9. tvOS overhaul: playback on the Lumisound engine (TVLumisoundEngine: pull render via engineRenderInto → AVAudioSourceNode; TVTrackFiles cache, locked files decoded in place; engine gapless + crossfade; AVPlayer pair, unlock cache and stall watchdog removed); Settings → Sound and a Now Playing Sound panel (LumiEQ presets from the core, Night Mode, Room); Listen Together on TV (TVListenTogether: join by code, follows the host with the Rust TogetherSync, reactions; Account → Listen Together); new icon. Screens keep the existing TV design system (neon/glass, redesigned in earlier rounds); everything new already exists on iOS.
       must be ported to iOS too.
- [x] 10. Tests + release: rust/media (format matrix, AAC profiles incl. HE-AAC/5.1, gapless, ALAC cookie, blur) and rust/core (138 unit tests incl. search, TogetherSync, pull render, deck gapless) pass; engine_cloud + dupes::real pass on real tracks; only the old engine_quality pre-echo-at-speed failure remains. Released 2.0.0.36 → 2.0.0.40; every IPA downloaded and checked: app + widget signed with group.com.lumisound.ios, SharePlay entitlement gone, AltStore source at 2.0.0.40. tvOS compiles in CI.
- [x] 11. Library search engine in Rust (rust/core/src/search.rs, LibrarySearch): songs, artists (credits split on feat/&/,/x), albums, playlists and lyrics (Lyrics folder, LRC times kept); accent/case folding, prefix-as-you-type, OSA typo tolerance, every-word AND, phrase/exact/plays/favourite boosts, UTF-16 highlight ranges; ~7 ms on 20k songs (prefilter + parallel ranking). UI: LibrarySearchView (top result, songs, artist/album ribbons, playlists, lyric cards that play from the line, scope chips) replaces tab content while searching. LibrarySearchService reindexes on library changes and re-reads lyrics when the folder changes.
- [x] 12. Listen Together without GroupActivities: SharePlayCoordinator/ListenTogetherActivity and the group-session entitlement removed. Rooms (bridge /rooms + /ws/live) do everything: Rust TogetherSync (rust/core/src/together.rs) does NTP-style clock offset from heartbeat round trips and decides load / seek / play / pause / ±5% tempo nudge (pitch kept, AudioPlayerManager.togetherRate) — simulated follower converges within 40 ms. Track identity = together_track_key (source id or folded title|artist), resolved to the library copy or the stream. Host republishes on track / play-state / seek (1 s watch). Live reactions (new POST /rooms/{code}/react, bridge deployed), queue suggestions/votes in QueueView, Follow-the-host toggle + sync status in the room.
- [x] 13. Cloud-track tests (2026-11-13): engine_cloud on 13 real tracks (Opus, AAC M4A, FLAC; locked .lms decoded in place) — every effect, speed, pitch, spatial and gapless check passes. The spatial check was fixed to measure against the dry render with GCC-PHAT (yaw 0: 0.00 ms on all tracks) and the >3 kHz head-shadow ILD (yaw 60: −15 to −16 dB). dupes::real passes (re-encode matched, other track rejected). Full 101-track set takes ~9 h at ~18 renders per track; the subset covers every format in the library.
- [x] 14. Responsiveness: telemetry-led (MetricKit showed daily GPU time up ~20× between 2.0.0.6 and 2.0.0.35 on the same account; no hang reports). Gallery background stills now come pre-blurred from the core (gallery_blurred_still: 720 px + fast_blur, blur kept as a share of the screen) so the Ken Burns pan moves a plain image instead of re-blurring a full-screen photo every frame behind every screen. Smart Crossfade no longer holds the analyzer (2048-pt FFT + SwiftUI publish at 23 Hz) for the whole of every track: armed 20 s before the fade only. Re-upload storm seen in telemetry was a one-time first backup (recent builds upload ~1–2 files/day).
- [x] 15. Owner/admin email voxellickinetix@icloud.com: SwarmPanel .env SWARM_PANEL_SITE_OWNER_EMAIL (new first, old kept) + container recreated; Nyxframe SITE_OWNER_EMAILS list (pushed, redeployed); Lumisound admin is the operator account (id ca8a4c53…), its email set to voxellickinetix@icloud.com.
- [x] 16. Git: global identity VoxeliseStudios <voxellickinetix@icloud.com>; remotes moved to github.com/VoxeliseStudios.

## Done (2026-11-14, engine pass: boost + stalls)
- Volume boost: LumiBoost v2 in the core (see `rust/core/TODO.md`) — every step above 100 % is audible on
  loud masters now. No Swift change; the hold-back meter keeps its meaning.
- Stalls: device telemetry (2.0.0.40) shows a healthy audio thread (0 underruns, load ≤ 11 %) but main-thread
  hangs of 6–50 s, with no way to see where. `Services/MainThreadBacktrace.swift` samples the main thread's
  stack while it is stuck (1.5 s and 6 s into a hang); `main_thread_hang` events carry it as `mainStack`
  ("Image 0xoffset symbol", innermost first).
- Core-side causes removed in the same pass: per-song cache lookups no longer copy + parse whole documents,
  output start is bounded to 3 s, `slow_start` telemetry no longer counts queued decks.

## Open (2026-11-14)
- Read `mainStack` from the next `main_thread_hang` reports (table `ios_app_event_log`) and fix what it names.
- Tune LumiBoost v2 by ear on AirPods and the phone speaker.

## Done (2026-11-14, sync: removals reach every device)
- Favorites and playlists are a three-way merge now (core `syncmerge.rs`, bridge merge-mode push). A favorite
  or playlist removed on one device is removed on the others; a playlist made on Android opens with this
  library's songs (rows resolved through `TrackResolver`); playlist entries follow adds and removes both ways.
  A playlist deleted on another device lands in Recently Deleted here.
- `pullSync` computes the merge off the main thread and applies it in one write (`LibraryManager+SyncMerge`).
  `pushSync` sends `"merge": true` with what this device removed; songs not in the library right now stay in
  the pushed playlist instead of being dropped (which told the server they were removed).
- `mergeFavoritesFromServer` (union-only pull that also re-uploaded every local favorite the server lacked,
  which put back anything removed elsewhere) is gone; `pullSync` covers it.
- `toggleFavorite` removes every id that makes the song a favorite (its own and other devices'): a favorite
  made on the Apple TV / Android could not be removed here before.
- A burst of live `sync_changed` events is one pull (1.5 s debounce).

## Done (2026-11-14, hang reports that can be read)
- `main_thread_hang` now carries `probeTicks` (how many of the monitor's own 250 ms timer ticks fired during
  the stall) and `mainThreadCPUSeconds`. A "stall" during which the monitor's timer barely fired was the whole
  process being suspended, not a hang: it is logged as `process_suspended_gap` (info) instead. A real stall
  with near-zero main-thread CPU was waiting (lock, synchronous call, disk); CPU close to the stall length
  was computing. Together with `mainStack` the next reports say what and where.

## Open (2026-11-14)
- Playlist order: a reorder made elsewhere is followed when this device has not reordered (core `follow_order`); two devices reordering at once keep their own order until one syncs first.
- The first sync after this update is a union (no base yet): something removed elsewhere before the update
  can come back once.

## Stalls: what 2.0.0.42 reported (2026-11-15)
- Three `main_thread_hang` reports (8, 16 and 32 s), all real (the monitor's timer kept ticking) and all with
  0 s of main-thread CPU: the main thread was waiting, not working. Each began a few seconds after launch or
  after returning to the app, on the Classic library screen, with no scan running.
- `mainStack` is the same place every time: the run loop's update cycle → UIKit → Core Animation's
  transaction commit, blocked either in a `dispatch_sync` inside QuartzCore (waiting for another thread that is
  in the same commit path) or in a synchronous `mach_msg` to the render server. No app frame is on the stack.
- So the app's own main-thread code is not the stall; something else in the process (or the render server) is
  holding Core Animation's commit. The report could not say what, so 2.0.0.43 adds `otherStacks`: every other
  thread that is inside app code or the drawing / media frameworks, sampled 3 s into the stall.
- Next: read `otherStacks` from the next report. Symbolicate `Lumisound 0x…` frames with the release's dSYM.

## Stalls: what 2.0.0.44 reported (2026-11-15, first hour on the owner's iPhone 13 mini)
- 5 `main_thread_hang` reports, all short (1.5–2.9 s, warning level), none of the 8–32 s Core Animation
  commit hangs yet (too little time on 2.0.0.44 to call those gone). None reached 3 s, so `otherStacks` is
  still empty everywhere.
- Symbolicated with `Lumisound-v2.0.0.44-dSYMs.zip` (offset + 0x100000000 − 4, `llvm-symbolizer`):
  - 2.90 s and 1.56 s: `LumisoundTrackVaultService.runLegacyRelockPass` → `LumisoundLockFormat.isLocked(at:)`
    → core `lms_is_locked` → `lumisound_media::lock::read_header` (`open`/`read`). The relock work was moved
    off-main, but the candidate filter (`importedSongs.compactMap { … isLocked(at:) }`) still opens and
    reads the header of every converted track on the main actor, every pass. Fix: build the candidate list
    in `Task.detached` (or a core fn that takes all paths), only the tally on the main actor.
  - 1.60 s: SwiftUI text drawing in a commit while a library scan ran (`libraryScanInFlight`); no app frame.
- `disk_write_exception` (iOS "excessive disk writes"): 304 of the sampled writes are
  `CorruptFileFinderService.validateAudio` → core `validate_audio` → `readable` → `lms_playable_path` →
  `unlock_file`: the corrupt-file scan writes a decrypted copy of every `.lms` track to the cache to check it.
  Fix: validate from the locked bytes (decode through the lock reader / the new `fd:` source) with no copy.
- Playback on 2.0.0.44: no `playback_stall_recovered`, no `output_restarted`. One `stream_load_failed`:
  imported "Ocean Man.mp3" is not decodable (core: unsupported_format, duration 0; AVPlayer −11800/−17913),
  most likely a bad file, not a player bug.
- Elsewhere: an account on 1.9.0.111 logs "position frozen" 12× on 1–1.5 h tracks (old build); 2.0.0.6
  devices restart output in loops on `interruption_ended` while locked on Bluetooth (restartsLast30s up to 5).

## Done (2026-11-15, 2.0.0.45: the 2.0.0.44 telemetry fixes)
- Relock pass: the candidate filter (header read of every converted track) runs off the main actor through
  the core's `lmsLegacyUnlocked(paths:)`; only the path snapshot and the tally stay on the main actor. This was
  the 1.5–2.9 s `main_thread_hang`s in 2.0.0.44.
- Excessive disk writes (iOS `disk_write_exception`, 4.3 GB in the 2.0.0.44 report): the corrupt-file scan
  and every core analysis call (`validate_audio`, waveform, BPM, loudness, transition/spectral profile,
  `is_valid_audio`) decode `.lms` tracks in place instead of writing an unlocked copy per track.
- 2.0.0.42's 1.1 GB report was led by `library_snapshot_save`: an unchanged snapshot is no longer rewritten.

## Open (after 2.0.0.45)
- Watch for the 8–32 s Core Animation commit hangs (2.0.0.42) coming back; a report ≥ 3 s now carries
  `otherStacks`. Symbolicate with the release's dSYMs (offset + 0x100000000 − 4, `llvm-symbolizer`).
- Confirm `disk_write_exception` stops after a full corrupt-file scan on 2.0.0.45.
- Old builds in the field (1.9.0.111 "position frozen" on 1 h+ tracks, 2.0.0.6 output-restart loops on
  `interruption_ended`) are fixed in current builds; those devices need to update from the source.
- Core tests failing before this change too (not caused by it): `blend_cloud` blend_starts_on_cue_with_bass_swap
  (level hole, min_ratio), `pitch_cloud` pitch_keeps_sustained_notes_through_drum_hits; `store` background-write
  test is flaky under a parallel `cargo test`.

## Done (2026-11-15, Folders grid + folder view scroll)
- Screen recording 2026-11-14 20:49: flinging the Folders grid ran at 10–20 fps (frames 50–120 ms apart).
  Each tile was four `ArtworkThumbnail`s (UIKit `PanningArtwork` with an endless Core Animation slide for
  16:9 art, placeholder, shimmer, scrim, continuous-corner clip) in a GeometryReader under
  `.compositingGroup().shadow`, so ~48 animating, masked layers and a per-frame offscreen shadow pass.
- `Services/FolderMosaicService.swift`: each folder cover is one bitmap (collage / custom cover / single
  track, corners, badge or hairline, drop shadow baked in), rendered off-main, memory-cached (48 MB),
  concurrent requests share one render. `FoldersTab` tiles and the folder detail header (`.header` style)
  show it as a single `Image`; the grid measures its width once (`onGeometryChange`) instead of a
  GeometryReader per tile. Grid collage art is now a still, centered crop (no panning) — by design.
- `HeroArtworkBackdrop` (folder detail, Queue and 4 more headers): blurred once at 160 px off-main
  (`BackdropBlur`) instead of a live `.blur(radius: 50)` on full-size artwork every frame.

## Open (Folders)
- Check on device that a fling through the Folders grid holds 60/120 fps and that tiles fade in without
  placeholders flashing when scrolling back. The hub speed-dial folder tiles still use live thumbnails.

## Done (2026-11-15, Subscriptions grid + render-server hangs)
- Subscriptions → Playlists grid (screenshot): cards ran off the left edge and a playlist without art shrank to
  its icon. The aspect-fill 16:9 thumbnail was the sized view; now a square `Color.clear` box sizes the card and
  the thumbnail is an overlay on it.
- Telemetry after 2.0.0.45 (8 min on device): 11.9 s and 2.4 s hangs; 2.0.0.44 had 11.4 s and 3.7 s more. The
  long ones now carry `otherStacks`: main thread in Core Animation's commit, `dispatch_sync` onto a RenderBox
  queue whose thread is in a synchronous `mach_msg` to the render server; no app frames anywhere, ~0 s main CPU.
  Of every account reporting in 7 days, only the owner has the gallery background on (photos, 41 images,
  Ken Burns, Liquid Glass) and only the owner has hangs ≥ 5 s (16 of them).
- Ken Burns was a `TimelineView` committing a new transform for the full-screen image ~12×/s forever (main
  thread), with every glass control re-rendering against the moved backdrop. It is now a Core Animation
  transform animation on the image view's layer (`KenBurnsImageView` in `Utilities/AnimatedImageView.swift`):
  same framing (1.08→1.13, ±7/5 pt, 30 s legs, eased), paused/held when hot, Low Power, or tab not visible.

## Open (render-server hangs)
- If the CA-commit hangs continue on 2.0.0.47 with the gallery background on, try with it off for a day to
  confirm; next suspects are the Liquid Glass controls over the photo and the GIF live-blur path.

## Done (2026-11-15, 60 fps pass over the Library screen and its tabs)
Same causes as the Folders grid, removed everywhere they repeat per cell:
- Real Liquid Glass per cell (a live backdrop blur per card/row, re-rendered whenever the content under it
  moves): new `cellSurface(in:fallback:)` (Theme/GlassEffectCompat.swift) draws the pre-iOS 26 card look
  (fallback fill + user glass tint + hairline) as plain shapes. Used by SongGridCell, card-style SongRow,
  Album/Artist list rows, Hub Jump Back In + friends activity, search/cloud result rows (Server/Stream/User
  track rows, stream grid cell, trending rows, station cards). One-off chrome keeps real glass.
- `.shadow` on changing content (panning covers, fading artwork) = an offscreen pass per cell per frame: new
  `shadowBehind(shape:)` (Theme/ScrollPerformance.swift) casts it from a static shape behind the cover. Songs
  grid, album grid/list/Recently Added, artist grid/top shelf, hub speed dial + song carousel, mood cards,
  mini player cover, Lumen album/artist/playlist covers.
- `ShimmerOverlay` was a TimelineView re-running a SwiftUI body per loading cell (dozens during a fling): now a
  Core Animation gradient band (`ShimmerBandView`); `SwiftUIShimmerOverlay` remains for `.drawingGroup()`.
- `ArtworkThumbnail(pans:)`: covers under 100 pt (list rows) no longer pan — invisible at that size, but an
  endless layer animation per row. Grid-size and larger covers still pan.
- Hub: `HubArtworkCollage` (speed dial + top artists/decades/genres carousels) is one pre-rendered bitmap
  (`FolderMosaicService` `.collage` style); `HubParallaxCard` uses `.scrollTransition` instead of a
  GeometryReader reading the global frame (it re-ran every card's body on every frame of any scroll).
- Songs list: `ForEach(sortedSongs)` + the cached index instead of `Array(sortedSongs.enumerated())` (a
  full-library copy on every body pass).
- Library header glow: radial gradient instead of a 60 pt blur filter.

## Open (performance)
- Verify on device (Library tabs, hub, folder/album pages) that flings hold 60/120 fps; `main_thread_hitches`
  telemetry on the next build is the field check.
- Remaining per-item costs not touched: GeometryReader per grid cell (layout only), Lumen `LumenShelfCard` art
  shadow (shape unknown), `PlaylistRow` sums durations per render.

## Done (2026-11-15, social redesign + Library screens)
- Profile tab (`PublicProfileView`, building blocks in `Views/Social/ProfileStage.swift`): a stage instead of a
  column of identical cards — full-bleed banner hero with pull-to-stretch (`visualEffect`, no per-frame body),
  centred avatar/identity/status pill, action row (Edit / Send a Song / Share), stat strip (streak, best,
  badges, visits, member since), live "On air" card with Vibes, then sticky Showcase / Music / Wall tabs
  (record-sleeve pinned tracks that play, medal wall, top-artist portraits, genre chips, fingerprint, match +
  Blend, guestbook, visitors). Panels are `cellSurface`; the accent wash lost its 60 pt blur; `ProfileInfoCard`
  (editor, friend banners) is `cellSurface` too.
- Friends tab (`FriendsListView`): one hub instead of four pill tabs — big serif header with counts, requests
  banner, quick actions (Song Drops with unseen badge, Activity, All Friends, Find People), "Listening now"
  carousel with artwork + Vibe bar, latest drops, friends ordered by presence with a send-a-song button, weekly
  podium. Discover/Requests/Activity/All Friends are pushed pages (existing views).
- New social features (bridge `routes/social.rs`): Song Drops (send a friend a song + note; they play it —
  own copy if in the library, else the YouTube stream — and react with an emoji) and Vibes (emoji reaction to a
  friend's current track). `Services/SongDropsStore.swift`, `Views/Social/SongDropViews.swift`.
- Aria update notice: announcement `below_version 2.0.0.48` (14 days, download category) tells everyone on an
  older iOS build to update via AltStore/SideStore (gallery source) or GitHub releases.
- Library header: compact counts ("5.8K songs") that never truncate; stats drop from the end when tight.
- Genres: tile wall (per-genre colour, collage cover, count, play) + new `GenreDetailView`.
- Playlists: action tiles (New, Smart, Shared, Import M3U) + grid of collage covers (`CollageCover`).
- Add Music: hero + big Import from Files card with formats, Cloud card, computer transfer steps.
- Songs index rail: A–Z + "#" only (NFKC/case/width folding), no more 60-entry rail under the mini player.

## Open (social)
- Notification taps for `song_drop` / `vibe` / `song_drop_reaction` could open the Song Drops inbox.
- Drops unseen count on the Friends tab icon.

## Done (2026-11-15, speed/pitch "randomly" changing between songs)
Telemetry showed the owner's pitch at odd values (−0.45, −0.64, −0.90, −1.04, −1.79, −2.56 st) with speed 1.0, and
the synced default settings held pitch −0.6386; one track override held −2.5. Causes and fixes:
- Now Playing pitch/speed sliders were continuous (brushed while swiping between songs) and the pitch label
  rounded to whole semitones: now 0.5 st / 0.05× steps, `%+.1f st` label, reset buttons.
- `audioSettings.didSet` saves every write as the default or the current track's override, so temporary tempo
  changes became permanent: the sleep-timer wind-down and Workout Mode now use `transientRate` (never saved,
  multiplied in at the engines: Rust setSpeedPitch, AVAudioEngine timePitch, AVPlayer rate).
- Leaving a tempo/pitch effect (Slowed, Nightcore…) for a neutral one kept its speed/pitch forever:
  `AudioEffectsService.apply` restores the neutral value unless the listener changed it meanwhile.
- Listen Together: a sync nudge (±10%) stayed after a room ended without `leave`; reset whenever not following.
- `AudioSettings.withCleanTempo` resets values no control produces (off the 0.1 st / 0.01× grid) on load,
  server restore and per-track maps; the cleaned default syncs back.

## Done (2026-11-15, speed/pitch drift part 2)
- Speed/pitch always run on the Lumisound (Rust) engine's own stretcher/resampler; the
  native `AVAudioUnitTimePitch` graph is only the rare fallback (2 fallbacks/3 days, none on 2.0.0.5x).
- Remaining drift was Smart Crossfade's hard-wired beat-match: every auto-transition stretched the
  next song up to ±8 % and eased it back, and a blend that never started handed the stretched deck
  over gaplessly. Beat-match is now opt-in (`AudioSettings.beatMatchEnabled`, Settings > Sound >
  Smart Auto Crossfade > Beat-match tempo); off, the core planner never touches tempo and bar-locks
  only tempos within 2 % (≤60 ms drift). A missed blend drops the nudge (`DeckShared.nudge_off`).

## Open (audio)
- `core/tests/engine_quality.rs` fails pre-echo on drum hits at 1.25x/0.8x (-12/-16 dB vs -18 limit):
  stretcher transient smearing when speed != 1. Pre-existing; only heard with a non-1x speed.
- Phase H still pending: remove the AVAudioEngine graph once the fallbacks (output start failure,
  system-engine streams) also run on the core engine.
- [ ] (next build slot, 2026-12-02) Settings → Discord on your computer: macOS download row (was Windows + Linux
      only; the core already had `macosUrl`); settings blurb says "Windows, Mac or Linux computer". Type-check
      against bindings, then push (CI builds + releases).

## Done (2026-12-06, owner's report: tracked playlists, LumiBoost, fade styles, Auto EQ)
- [x] Tracked playlists: "Stop tracking" came back after sync. `tracked_merge` was a plain union and an
      empty list pushed `null` (bridge keeps the stored blob on null). Core now keeps removals
      (`tracked_playlists_removed`, by normalised URL / `list=` id, 1 year) and syncs a v2 blob
      `{v:2, playlists, removed}` (`tracked_sync_blob` / `tracked_merge_sync_blob`, reads the 1.x
      array too). `runAutoDownloads` checks `trackedContains` before each playlist and track.
- [x] LumiBoost hold-back: with ReplayGain on, the track amount was cut by up to 50 % for loud
      masters that ReplayGain had already turned down (double correction). Removed; band
      loudness follower 12 ms/300 ms → 45 ms/220 ms, ceilings +2 dB (`boost::TUNING`).
      Measure with `boost::tests::real_tracks_rg` (ignored; LUMI_BOOST_DIR).
- [x] Fade styles: `engine/fade.rs` `FadeCurve` (Linear, EqualPower, SCurve, QuickSwap, Overlap,
      OutThenIn, Swell) through mixer/session/tvOS; the AVAudioEngine fallback reads the core's
      `crossfadeGains`. Setting `AudioSettings.fadeStyle` (string, so older builds still decode
      synced settings; `crossfadeCurve` keeps the nearest legacy value). Test: tests/fade_cloud.rs.
- [x] Auto EQ: Warm Tape / Woodgrain need a genre or title hint (`NEEDS_EVIDENCE`), no-help
      fallback is Lumi Signature unless it pulls the track away (then Reference), tempo-only picks
      are Lumi Signature (Pulse Club ≥ 135 BPM), " live at" no longer means acoustic.

- [x] Auto EQ analyzer correction (telemetry: 189/189 corrections were bass cuts, some to -12 dB):
      measured bass-treble against 0 (typical music = +0.39, median of 527 log lines) and stacked on the
      current bands; the taste learner compared the final EQ with the bare preset, so the learned offset
      fed back into itself. Now `eq_analyzer_correction` (core) on the pick's own gains, learner sees
      what Auto EQ applied (`autoEQAdjusted`), Taste v2 resets the polluted offset once.

## Open (2026-12-06)
- [ ] tvOS: crossfade style picker (uses Equal power).
- [ ] Pending server downloads don't record which tracked playlist queued them, so jobs started
      before "Stop tracking" still land. Add a playlist id to ios_pending_downloads if it matters.
