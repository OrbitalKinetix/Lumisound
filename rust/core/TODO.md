# rust/core — to do

## 2026-12-21 — admin.rs
- [x] `account_is_admin(user_id, server_says)`: the app's Admin Dashboard gate (bridge `is_admin`, else the operator id)

## 2026-12-21 (branch `revamp-library-profile-2026-12-21`)
- [x] sound_rules: "studio" row — EQ Studio holds the basic Equalizer (and Auto EQ) off; `effective_basic_with`
- [x] eqstudio: `effective_with` — Boost owns transient restore + speaker guard
- [x] boostplus: one boost amount per output (`merged_amount`; remote applies remember the route amount)
- [x] social2: `privacy_follow_switch`, `privacy_menu_sections`
- [x] libindex.rs (new): `index_letter` / `index_sections` (NFKD fold, "The " ignored, A–Z then #)
- [x] strata: Settings → Everything else links Advanced Sound Options + Sync & Devices
- [x] 392 tests (386 + 6 ignored) pass; clippy clean on changed files

## 2026-12-18 features (see /TASKS-2026-12-18-features.md for the full list)
- [x] devprofile.rs: per-iPhone class (iPhone10,1–18,4 table + future models) and a live budget (heat, Low Power,
      battery, memory): image cache, artwork slide slots, decode lead, resampler tier, true-peak, workers, sync delay
- [x] engine/studio.rs: EQ Studio stage (16 bands, L/R/mid/side, 4 dynamic bands, headroom guard, transient restore,
      speaker guard, vocal focus, level-matched compare, meters); in mixer.rs and chain.rs after correction
- [x] engine/boost.rs: listener band shares (`set_shares`) + per-band reduction meter (`boost_band_meter`)
- [x] engine/deck.rs: ring length from `decode_ahead_secs`, sinc length 256/128/64 from `dsp_quality`
- [x] eqstudio.rs, boostplus.rs, lumisys.rs, dlplus.rs, social2.rs, sync2.rs (+ tests)
- [x] client.rs: resumable GET downloads (Range + If-Range, 3 resumes) and the bandwidth cap
- [x] sync2: auto-flush after the budget's coalescing delay; eq/boost/sound_profile records applied on pull
- [ ] blend_cloud::blend_starts_on_cue_with_bass_swap is timing-sensitive: failed once under full load (clippy +
      Docker running), re-run alone — if it fails alone, check the bigger decode ring (deck.rs) first
- [ ] L2 layered streaming (start low bitrate, swap to full mid-song) — not started: needs two decks on one
      timeline and a bitrate-aware fetch on the bridge
- [ ] E5 spectrum behind the EQ Studio curve: the engine tap exists (`tele.tap`); draw it in StudioCurve
- [ ] B13 level-matched LumiBoost compare in the UI (`boost_compare_trim_db` exists; needs a volume trim command)
- [ ] dose meter: per-headphone sensitivity (uses 100 dB SPL @ 0 dBFS for wired, 98 for wireless today)


## Written 2026-12-14 on the Gentoo PC — NOT built or tested yet (do it on the main OS)
- [x] client.rs: 15 s connect timeout on the shared HTTP client
- [x] artresolve.rs: artwork misses saved across launches with growing cool-offs (1 h / 1 day / 1 week), only
      when the search services answered (offline misses stay 5 min in memory); `artwork_no_art_forget` (new
      UniFFI export, called from ArtworkService when art gets cached); test `miss_cooloff_grows`
- [x] logger.rs: panic hook (installed by logger_configure) turns core panics into error log lines (try_lock only)
- [x] every std Mutex/RwLock `.unwrap()` -> `unwrap_or_else(PoisonError::into_inner)` (one panic no longer makes
      every later call into that part of the core panic)
- [x] metadata.rs: session lookup cache capped at 4,000 entries
- [x] live_activity.rs: resends of a card stuck on the wrong track/play state on a schedule (bg 3/15/60/180 s,
      fg 3/10/30 s) instead of once then never; stale date never in the past (`stale_at_from`); tests
      `resends_are_spaced_and_bounded_in_the_background`, `stale_date_never_in_the_past`
- [x] engine: every float setting through `fin()` at the mixer's command intake (NaN slider/gain no longer
      poisons EQ/volume/boost/reverb/space); NaN/Inf out of the chain rebuilds the processors (max every 2 s,
      new health counter `dsp_rebuilds` / `dspRebuilds`); eq.rs NaN gains = flat; chain.rs volume/modulation
- [x] eq.rs `eq_analyzer_correction`: no correction from silence (bass+treble < 0.02), out-of-range or NaN
      input; `eq_response_curve` NaN-safe; tests `analyzer_correction_ignores_silence_and_bad_input`,
      `nan_gains_count_as_flat`
- [ ] Build: `cargo build --keep-going`, `cargo test --no-fail-fast`, `cargo clippy --keep-going`; regenerate the
      Swift bindings (artworkNoArtForget); type-check ArtworkService.swift; LumiMusic gets it at the next core sync


Full history and decisions: [`RUST-PORT.md`](../../RUST-PORT.md).


## Done (2026-12-07/08) — Toolbox feature set (see TASKS-2026-12-07-features.md)
- New modules: extras (ratings, cue points, saved queues, playlist locks, vault, version links, offload pins;
  synced in `/user/sync` as `core_extras_json`), musicfeat (chroma + RMS frames), hooks (chorus finder +
  `/api/hook` for streams), versions, romanize, chapters, flowsort, playlist_history, insights, tracklist,
  dlcenter, offload (records keep the song id: `offload_offloaded_ids`), libfilter, exporter (FLAC via flacenc,
  WAV, zip), ytm (Explore pages + Release Radar), party, shareinbox (classifies `.txt` drops from the Share
  extension), convqueue (conversion gate / report / ETA), tageditor (MusicBrainz suggestions, batch write, art).
- `applock.rs`: grace period + switcher-blur choice. `strata.rs`: Toolbox / Download Center / Explore links.
- 2026-12-08: `version_switch_to` (same point when switching versions), `tags_cloud_targets` /
  `tags_write_cloud`, convqueue free space (`conv_space_ok`, gate waits under 1.5 GB) + kept originals
  (`conv_backup_begin/finish`, `conv_backups`, `conv_restore`, `conv_backups_delete/prune`,
  `ConvSettings.keep_backup_days`), `searchcache.rs` (instant search: online results kept 15 min).
- Open: nothing from the Toolbox list; cloud retag can't change cover art yet.

## Done (2026-12-07) — Auto EQ learns from the cloud library (`engine/eq.rs`)
- `model_current` / `eq_model_refresh` / `eq_model_set`: downloads the bridge's
  tonal-family model (`GET /api/eq/model?have=<rev>`), at most every 6 h, in the
  background from inside a pick (no Swift needed); kept in the store (`eq_model_v1`).
- `eq_auto_pick` measured path: a track is placed in its family
  (`lumisound_media::eqmodel`), corrected toward family centre ⨉ confidence
  blended with the library median, and the family's voted preset is a hint
  (wins within 15% of the best; Spoken Word at confidence ≥ 0.5).
- Spoken titles now win on measured tracks (`podcast_clarity` was never a candidate).
- Bass guard: Vocal Spotlight / Crystal Air only when the low end is ≥ 3 dB over target.
- `eq_model_summary` / `eq_model_info` for Settings.
- Blind harness: `tests/eq_model_train.rs` (`LUMI_EQ_TRACKS=<tsv>`, 5-fold, titles hidden).
- Open: listener corrections (`eq_preset_changed`, SoundLab taste) as votes on the
  server once there is real telemetry (4 events so far); per-user family weights.

## Done (2026-12-07) — SponsorBlock (`sponsorblock.rs`)
- Catalogue (8 categories, 4 on by default), presets (music / standard / everything / custom), `sponsorblock_param`,
  `sponsorblock_toggle`, `sponsorblock_summary`; prefs synced (`sync.rs` EXTRA); Strata rows.
- Streams: `sponsorblock_video_for_url` (only `/api/stream[/proxy]?source=youtube` URLs; files never),
  `sponsorblock_track_started` (sync reset, so a late answer for an old track is dropped), `sponsorblock_load`
  (bridge `/api/sponsorblock`), `sponsorblock_skip` (once per part per play, not in its last 0.5 s, `end_of_track`).

## Done (2026-12-06) — Live Activity planner + seek targets (`live_activity.rs`)
- `LiveActivityPlanner` (UniFFI object): all Live Activity decisions for the iOS `LiveActivityManager` —
  one primary card (adopts an earlier run's, newest revision), never requests while one exists or a request is
  in flight, ends duplicates / ended leftovers / everything when nothing should show, start rules (playing, and
  foreground or intent; not after the listener swiped it away until the track changes), 60 s cooldown + orphan
  purge after a failed request, 40 ms coalescing, spacing + per-minute budget by change kind (major / timeline /
  minor, fg / bg), delivery check with at most 1 resend (2 in fg), forced refresh on coming to the foreground,
  stale date + relevance. Pure state machine (no I/O); telemetry comes back as `notes` for `live_activity_count`.
- `live_activity_seek_target` (tap-to-seek segments, ±15 s), `live_activity_elapsed`.
- 19 unit tests (duplicates, relaunch adoption, rapid skips, pause/resume, budget, bounded resends, …).
- [ ] Not built in this session: `cargo test -p lumisound-core --no-fail-fast live_activity`, then regenerate
      Swift bindings from the debug lib.

## Done (2026-12-06) — audio devices of every brand, bug-report device detail, Auto EQ default
- `devices.rs`: registry of outputs (key = hash of port type + iOS uid, max 40, LRU). Brand/kind from the
  name (Samsung, Sony, Bose, JBL, Anker, Jabra, Sennheiser, Nothing, hearing aids, ~50 car makes/head units,
  speakers, TVs), owner stripped ("Sam's X" / "X de Ana"), catalogue match via `listening::headphone_match`.
  Per device: LumiBoost level, correction model (chosen / none / auto), lyrics delay (smoothed outputLatency,
  >=40 ms applied, override -500..1000), personalise switch. `output_heard_position(pos, engine_clock)`
  (AVPlayer's clock already includes the delay), `output_allows_spatial()` (no rooms/crossfeed on
  speakers/cars/TVs), `output_device` telemetry once a day per device (model name only), breadcrumb on
  each new connection.
- `headphones.json`: 46 -> 140 AutoEq models (mostly non-Apple); `listening.rs` aliases (QC, NC, TW/TWS,
  '+' -> plus) and more brand words.
- `bugreport.rs`: `bug_report_device(DeviceFacts)` -> one-line summary + detail JSON (iPhone marketing
  names, output + correction + boost, other recent outputs, battery/heat, storage, network/Low Data,
  engine, account, library, session/memory).
- `logger.rs`: 40 breadcrumbs (was 12), 150 recent lines (was 50) with times.
- `engine/eq.rs`: Auto EQ never ends on "flat" (Reference): unknown/invalid -> Lumi Signature; a measured
  match must beat the house curve by 10% (or the house curve drift > 1.25x flat) to win.
- To do: learn the real heard delay from a tap-along calibration (Sing mode) instead of outputLatency alone.
- To do: per-device EQ preset memory (only boost/correction/delay are per device now).

## Done (2026-11-30) — passkey sign-in
- `src/signin.rs`: `app_signin_start(base_url, create_passkey)` / `app_signin_finish(base_url, callback_url, device_name)`; state + PKCE verifier kept in core.

## Done (2026-11-23) — upgrade pass
- `streamcache.rs`: played-stream cache by source id (`stream_source_key` drops the ticket), shared
  downloads, Content-Type naming, `.lms` kept for locked bytes, LRU cap; `stream_cache_prefetch`.
- `bridge.rs`: core bridge session (`bridge_session_set`), `stream_prefetch_urls`, download retry queue
  (`download_retry_pending/ack`, live `DownloadsRetry`), `blend_profile_for_stream` (shared profiles),
  `cloud_metadata_fetch` (incremental `?since=`), bridge search for artwork.
- `client.rs`: ETag revalidation cache for bridge GETs (memory + blob cache, `http_cache_clear`), gzip/brotli.
- `live.rs`: `server_restarting` waits out the restart; `downloads_retry` clears the back-off.
- `artresolve.rs`: the artwork chain (remote, embedded, LUMISOUND_THUMBNAIL, hqdefault, YouTube search with
  title guard, iTunes) + 5-minute no-art cache. `library::replaygain_db` (tag, else loudness).
- `engine/session.rs`: Smart Crossfade in `PlaySession` (`set_smart_crossfade`; plans 45 s ahead on a worker,
  fixed fade if a track can't be profiled).
- `perf.rs`: frame gaps ≥ 4 s are display-link pauses (`suspendedGaps`), not hitches (2.0.0.66 windows had
  "frames" of 28 min).

## Done (2026-11-19) — stacks, Live Activity counters
- `stack.rs`: frame-pointer walks of other threads (suspend → registers → vm_read_overwrite chain →
  resume, nothing allocated while suspended), `main_thread_stack`, `other_thread_stacks`,
  `main_thread_cpu_seconds`, `host_process_info` (`_dyld_get_image_name(0)` vs the bundle path).
- `perf.rs`: `lumisound-stacks` sampler, 20 Hz in the foreground while the main thread is running;
  `PerfWindow.main_busy_samples` + `main_stacks` (top 3, 12 frames, symbolized after resume).
- `live_activity.rs`: persisted counters, widget marks ingestion, `live_activity_take_summary`.
- Tests that configure the store take `store::test_store()` (a lock + fresh dir): parallel
  `core_configure` calls cleared each other's cache (the write-back test flake).

## Done (2026-11-19) — 2.0.0.64 telemetry fixes
- `downloads.rs`: soft blocks — `download_block_reason` (bot_check / premium_only), `blocked_record`,
  `blocked_should_skip` (6 h, 1 d, 3 d, then 7 d), `blocked_clear_all`; `ledger_record` clears one.
- `metadata.rs`: misses persisted (`metadata_misses`, 1 d / 3 d / 7 d) only when a source answered
  (offline lookups aren't misses); a hit clears it. Was 410 lookups of 14 titles in two days.
- `perf.rs`: unnamed threads labelled `main` (first in task_threads), `gcd <qos>` (on a dispatch
  queue) or `thread <qos>` from priority, so the "(unnamed)" bucket can be placed.
- `store.rs` test: dirty mark after both writes (the old order raced the writer).

## Done (2026-11-16) — time-stretch pre-echo, Lumi clips
- `engine/stretch.rs`: onset detector on the input; frames whose second half reaches an onset are
  gated just before it (overlap-add renormalised by received weight); while a hit sits in the first
  half the input is walked at ratio 1 (attack placed once) and the time repaid over later hops (≤ 25 %
  per hop). engine_quality pre-echo: 1.25x −12.0 → −18.1 dB, 0.8x −16.0 → −18.2 dB (metric floor of
  the unprocessed fixture −18.7); chord THD+N unchanged; real tracks keep exact 1.25x/0.8x timing.
  Trade-off: sustained-note low-band dip under hits 0.1 → ~1.3 dB (pitch_cloud still passes).
- `lumiclip.rs`: `LumiRender` (segments read in place incl. LMS3, sample-exact, fades/crossfades,
  PCM segments, 48 kHz stereo chunks), `lumi_clip_lossless` (AAC LMS3 → M4A packet cut + edit list,
  matches a continuous decode), `lumi_identify_clip` (11.025 kHz mono WAV), `lumi_envelope`,
  `lumi_duration`. `lms_avfoundation_path` (decoded copies) removed.
- LMS3 AAC/Vorbis seeks start a packet early (overlapped transform complete): mid-track AAC decode now
  bit-identical to a continuous decode (plain M4A reader: −26.5 dB).
- blend_cloud / pitch_cloud now pass.

## Done (2026-11-16) — reverb stereo, spatial symmetry
- Reverb: each side's tank input goes through its own pair of unity-gain Schroeder allpasses
  (`DIFFUSE_TUNING`). Freeverb's 23-sample spread left the low-mids nearly mono: a small room on Titan
  had wet L/R corr +0.37 and left the mix's correlation at 0.44 → 0.45; now wet −0.25, mix 0.44 → 0.28
  (large hall 0.44 → −0.03), level unchanged. Test `reverb_tests::wet_stereo_per_preset` (|corr| < 0.05
  on noise, level in range). engine_quality reverb click score 3.83 (≤ 8).
- Spatial: `symmetry_tests::yaw_zero_is_mirror_symmetric` — at yaw 0 every mode mirrors levels within
  0.5 dB and never reverses a lean. FFVII's −3 dB "vs dry" is the track: its bass (which bypasses the
  virtual speakers) leans the other way. engine_cloud's yaw-0 check now allows narrowing, not flips.

## Open (found 2026-12-15) — LMS3 WebM mid-track seek

- `tests/lms3_systems.rs` fails on the WebM fixture only (Opus/Ogg, AAC, FLAC, MP3 still agree) when the
  fixtures are made with ffmpeg 8.1.3 (Gentoo PC): `decode_mono` from 5 s on the LMS3 reads +2.4 dB vs
  -23.2 dB for the WebM source from a continuous decode, and `blend_profile` differs. It passed on
  2026-11-15 (older ffmpeg). The failing code (lumisound-media decode/lms3, core blend.rs) was not
  touched by the guardrails change, so this is the newer ffmpeg's WebM, not a regression from it.
  FIXED (2026-12-15). Two causes: (1) WebM/Opus packet times are whole milliseconds, which can't hold the
  6.5 ms pre-skip, so the reader's "drop pre-skip on the target packet" seek landed exactly 1 ms off
  (+2.4 dB on the test tones). `lms3::write` now re-times Opus that isn't on a 48 kHz clock as running
  sample counts (Ogg convention), time base 1/48000, n_frames rescaled: seek from 5 s is now -44.1 dB, the
  same as Ogg. (2) ffmpeg 8's first block at -7 ms wrapped to ~2^64 in symphonia's u64 math:
  `clamp_start_ts` on write and in `decode_index` (repairs old files). blend_profile's music_end may
  differ by one 20 ms frame on WebM (the SOURCE's own ms-rounded seek); the test allows that one frame.
  LMS3 files converted from WebM before this keep the ~1 ms seek offset until re-converted.

## Done (2026-11-15) — every system on LMS3
- `tests/lms3_systems.rs`: probe, decode, BPM, key, waveform, transition/spectral profiles, loudness,
  beat grid, pitch contour, fingerprint, validation, intro detection, haptics, blend profile, lyric
  sync, library scan, raw tags, Vorbis comments, artwork — same answer for LMS3 as for its source
  (Opus, WebM, AAC, FLAC, MP3). Opus mid-track starts: LMS3 −44 dB from a continuous decode vs −28 dB
  for the plain Ogg file (warm seek).
- `decode::start_at` trims to the exact requested time after a seek (readers land on a packet/page/
  reservoir frame): engine seeks and every mid-track analysis are sample-accurate for all formats.
- `lock.rs`: `lms_badge` (cached codec/kbps/Premium/lossless for the UI), `lms_convertible`, `lms_library_status`.
  `import::vorbis_comments_read` reads LMS3 metadata.

## Done (2026-11-15) — performance telemetry + LMS3 engine tests
- `perf.rs`: sampler thread (1 s fg / 5 s bg): per-thread CPU with names (Mach THREAD_EXTENDED_INFO),
  process + system CPU, phys footprint + `os_proc_available_memory`, process GPU time / energy (mW) /
  wakeups (TASK_POWER_INFO_V2); frames from the app (0.5 ms histogram: p50/p95/p99, dropped, hitches,
  ≥100 ms, frozen ≥700 ms, hitch ratio ms/s per screen); thermal time-in-state; battery drain.
  `perf_take_window` judges (`interesting` + reasons). Linux reads /proc (tests). iOS Mach code
  type-checked for aarch64-apple-ios in isolation (full core needs the Apple SDK).
- `tests/engine_lms3.rs`: LMS3 through the engine — identical output from the top (Opus/Ogg, Opus/WebM,
  AAC, FLAC, MP3), honest seeks (audio = continuous play at the reported position), effects, gapless +
  crossfade; `LUMI_LMS3_DIR` for real tracks (12 cloud tracks pass, decode 240–280x real time).
- LMS3 seeks: MP3 backs up over the bit reservoir like symphonia's reader; Opus decodes 80 ms of
  warm-up packets discarded (opus.rs honours a packet trim larger than the pre-skip) and drops the
  pre-skip on the target — post-seek residual −46…−66 dB vs ≈−30 dB for a cold decoder.

## Done (2026-11-15) — LMS3 + Premium upgrades
- `lock.rs`: `lms_convert` writes LMS3 (falls back to the LMSLOCK1 wrap for video/undecodable sources);
  `lms_relock_in_place` brings plain/LMSLOCK1/2 `.lms` up to LMS3 in place (vault xattr carried);
  `lms_legacy_unlocked` = everything not LMS3 yet (`lms_needs_upgrade`); `lms_info` v3 + codec/kbps/
  quality/premium; `lms_set_flags` rewrites the LMS3 header in place; `lms_effective_extension` and the
  playable cache use the LMS3 export container (cached per path+mtime).
- `quality.rs`: `quality_upgrade_candidates` (YouTube id from LMS3 meta / vault / tag; not Premium) and
  `quality_replace_audio` (→ `lms3::replace_audio`). Test: worse/different recording refused, Premium
  copy swapped in with tags kept.
- `downloads.rs`: format "lumi" → `.opus`.
- Engine deck probes with `decode::format_probe()` (LMS3 reader registered).

## Open (found 2026-11-15, not from LMS3)
- `tests/blend_cloud.rs` `blend_starts_on_cue_with_bass_swap` ("level hole in the blend: 0.02") and
  `tests/pitch_cloud.rs` `pitch_keeps_sustained_notes_through_drum_hits` fail on main without the LMS3
  changes too — DSP thresholds to look at.

## Done (2026-11-07)
- Engine: 60 ms start head-start before a deck's first frame (`mixer.rs` `start_prefill_samples`).
- Engine: decode threads at user-interactive QoS on Apple platforms (`deck.rs` `raise_decode_priority`).
- Engine tests: decoder-paced `pump` (debug builds no longer starve decks); `engine_quality`
  skips itself in debug builds (run it with `--release`).
- Skips: fading (60-day half-life), `skip_top`, `skip_clear_all`, cross-device sync
  (`skip_sync_batch` / `skip_sync_apply` / `skip_sync_reset`) in `stores.rs`.

## Done (2026-11-08)
- `haptics.rs`: custom Music Haptics analysis + scheduler (3 cloud passes, tests/haptics_cloud.rs).
- `intro.rs`: custom Skip Silent Intros detector (3 cloud passes over all tracks, tests/intro_cloud.rs).
- `engine::queue_next_at` (gapless start offset); decoder picks the audio track in video containers.

## Done (2026-12-02) — ReplayGain volume drop on the Rust engine
- Report: "a second into a track the volume drops; a seek brings full volume back". ReplayGain landed
  async after the deck opened at 0 dB (since 2026-11-23 untagged tracks are measured too, so nearly every
  track stepped down), and `Engine::seek` reopened at the load-time gain, dropping ReplayGain.
- `set_track_gain` now also updates the remembered gain (seeks keep it); decks glide to a new gain
  (~0.25 s) instead of stepping; `library::replaygain_db_cached` (tag or earlier measurement, never
  decodes) lets the app open each deck at its gain. Test: engine_quality `replaygain_glides_in_and_survives_seek`.

## Done (2026-12-02) — telemetry follow-ups (2.0.0.75–76)
- `lock::read_tags_with`: no unlocked export for LMS3 when a reader finds nothing (its metadata section is
  authoritative); `library::artwork_embedded_info` = embedded picture + `LUMISOUND_THUMBNAIL` URL in one call.
  Was behind the iOS "excessive disk writes" reports (whole-track exports just to look for a thumbnail).
- `perf.rs` busy-thread sampler: each stack-sampler tick also walks one other thread that is on a CPU
  (`stack::walk_running_other`, rotating), perf windows carry `busyThreads` (top 5 stacks by thread label).
  2.0.0.75–76 showed 45–110 % CPU on "gcd user-initiated" with no way to place it.
- Open: read the first `busyThreads` windows from 2.0.0.78+ and fix whatever burns the user-initiated pool.

## Done (2026-12-01) — Music Haptics training pass
- `haptics.rs` beat layer: Ellis DP beat tracking on the band onset signal; uncovered beats recover their own
  weak kick/snare (≥1 dB rise within ±50 ms), soft pulses fill gaps inside a steady groove (real hits on
  both sides), hits on the beat never play below 0.35, off-beat hits play at 0.9 when the beat is clear
  (half-beats spared), downbeat accent, density cap drops off-beat hits first. Cache `haptics_v2` / `LHS2`
  (stores beats, BPM, beat confidence, recovered/pulse counts; also in `HapticStats`).
- `Params` + `Features`: the analysis is parameterised and its features cached, so settings can be trained.
- `tests/haptics_train.rs`: training harness — independent reference (1024-pt STFT log-band flux onsets +
  Ellis DP beats; audible beat = reference beat with a reference onset ±40 ms), metrics (beats hit / felt
  ≥0.3 / beat-vs-offbeat contrast / on-onset / density), coordinate search on half the tracks, held-out
  report, single-knob ablations (`LUMI_SINGLE`), local-tempo A/B (`LUMI_TEMPO`).
  Result (87 tracks): felt beats 78.5 % → 86.5 % mean, p25 69.9 % → 84.5 %, on-onset 79.1 % → 78.6 %, 6.3/s;
  fresh 80-track set: 79.7 % → 87.3 %, p25 76.5 % → 83.7 %.
- `haptic_brain.rs` v2: uses the analyzer's beats (no double fill/drop on beat-layer scores), kick trust
  never below 1.0 (v1 learned 0.87), v1 models from the bridge are ignored (`MODEL_VERSION` 2).
- `soundplus::haptic_intensity_scale`: gentler, never zero (Low Power 0.85, battery<20 % 0.9, serious 0.85,
  critical 0.65; was 0.6 / 0.75 / 0.6 / mute).

## Open
- Engine: join the CoreAudio audio workgroup for deck threads (os_workgroup) instead of plain QoS.
- Skips: count a song played to the end after earlier skips as forgiveness (decrement).
- Haptics: tune on a real phone (feel can't be measured on a desktop); strength presets, `beat_floor`
  (0.35), `offbeat` (0.9) and the downbeat `accent` (0.12) are judgment calls the reference can't score.
- Haptics: a reference that follows tempo changes (the training reference assumes one tempo per track,
  so `Params::local_tempo` stays off until something can show it helps).
- Haptics: chunked analysis (tracks > 450 s) sets thresholds per 300 s piece; share global statistics
  across pieces so long mixes match a whole-track analysis more closely (~75-92 % identical now).
- Haptics: Opus/WebM played by the AVPlayer fallback still gets no haptics (MusicHapticsService skips the
  compatibility player; it has no sample-accurate position).
- Intros: optional "skip silent outros" (end the track at its last sound for crossfades).

## Done (2026-11-12)
- `dupes.rs`: Duplicate Engine — LumiPrint acoustic prints (33-band energy-gradient bits, 3 probes, offset
  search, on-disk cache), evidence graph, variant guard, keeper scoring, ignore list, merge plan, undo journal.
  Real-track check: MP3 re-encode shifted 1.3 s matches 3/3 probes at BER 0.19; another track 0/3 at 0.48
  (`cargo test --release -p lumisound-core --lib dupes::real -- --ignored` with LUMI_DUPE_DIR).
- `engine/eq.rs`: LumiEQ (proportional Q, 60 ms glide, true-peak headroom, loudness match) + preset catalogue,
  legacy-name resolver, Auto EQ rules, response curve export. Replaces `Eq10`.
- `engine/boost.rs`: LumiBoost — 3-band LR4 split, per-band ceilings, route profiles, harmonic bass on the
  speaker, soft saturation; meter via `boost_reduction()`.
- `engine/space.rs`: LumiSpace — stereo virtual speakers (4 ITD + head-shadow paths), pinna cue, early
  reflections per room, bass bypass, crossfeed mode, mode cross-fades. Replaces `binaural.rs`.

## Done (2026-11-13)
- `search.rs` LibrarySearch: library-wide search (songs / artists / albums / playlists / lyrics) with folding,
  typo tolerance, highlights and LRC times; 9 tests incl. a 20k-song speed bound.
- `engine/deck.rs`: gapless trim + decoder output rate (HE-AAC), deck gapless test.
- `together.rs` TogetherSync: Listen Together clock offset + follow decisions (load/seek/play/pause/tempo nudge), 6 tests incl. a convergence simulation.

## Open (2026-11-12)
- engine_quality: "hits speed 1.25x / 0.8x pre-echo" limits fail (also before this pass; stretch.rs).
- LumiPrint: probes only within ±4 s duration clusters; a version with a long extra intro isn't matched.

## Done (2026-11-14)
- `engine/boost.rs`: LumiBoost v2. The per-band *peak* ceilings gave an already-loud master ~1 dB whatever the
  slider said (peaks sit at 0 dBFS, so nothing "fit"). Now each band is held under a *loudness* (RMS) ceiling
  and its own soft shoulder rounds the peaks; never quieter than the input. Real tracks at +1/+2/+3.5/+6/+9/+12:
  loud masters (−9…−11.6 dBFS RMS) gain 0.5–0.8 / 1.0–1.6 / 1.6–2.8 / 2.1–4.2 / 2.2–4.6 / 2.2–4.6 dB,
  mid-level tracks up to 6.8 dB, quiet tracks the full amount.
  Measure: `LUMI_BOOST_DIR=<dir> cargo test --release -p lumisound-core --lib boost::tests::real_tracks -- --ignored --nocapture`.
- `engine/mixer.rs` + `deck.rs`: start latency counts from when the mixer first wants a deck's audio
  (`wanted_at`), not from when it was opened. Queued gapless / blend decks and tracks loaded while paused were
  being reported as 100–700 s "slow starts" (every `slow_start` in telemetry with phase `crossfade`).
- `engine/mod.rs`: `start_output` waits at most 3 s for CoreAudio (it is called on the main thread).
- `store.rs`: `load_shared` — parsed documents are shared until the next save; `load` parses from the cached
  value without copying it. Per-song lookups (tempo, intro offset, normalization, beat grid, download ledger,
  failures, skips, resume points) were a full copy + parse of a one-entry-per-song map on every call.
- `engine/chain.rs` `SoundChain`: the mixer's master section (LumiEQ → FX → reverb → night mode → mono →
  LumiSpace → 8D → tremolo → volume → LumiBoost → limiter) for audio the engine doesn't decode (Android).
- `crossdevice.rs` `TrackResolver`: which of this device's tracks a favorite / playlist row written by another
  device means (id → source → file name → title + artist → unique title).
- Android: builds for `*-linux-android` (rustls instead of native-tls there; pull output like tvOS with
  `engine_set_pull_rate`; decode threads at audio priority). Kotlin bindings: `[bindings.kotlin]` in `uniffi.toml`.

## Done (2026-11-14, second pass)
- `syncmerge.rs`: three-way merge for favorites and playlists. Each device keeps the state it last agreed on
  with the server (`sync_base`); `sync_merge_plan` says what to add *and remove* locally after a pull (playlist
  rows resolved to this device's songs through `TrackResolver`), `sync_build_merge_payload` builds a push that
  lists what this device removed, `sync_push_committed` / `sync_base_reset`. A pull that would remove most of
  the favorites is refused (wiped account). 7 tests.
- `engine/dsp.rs` `Vibrato`: the mixer's delay-line vibrato as its own type, now also in `SoundChain`
  (`set_vibrato`).
- `engine/session.rs` `PlaySession`: queue playback on the engine (order, shuffle, repeat, gapless successor,
  crossfade timer, skipping unplayable files, queue edits). Files are asked for by key (`need_source` /
  `provide_source`). 5 tests that decode and render real audio. The Android player is a shell over it.
- Pull output (`engine_render_into`) is the output on every target that isn't iOS / macOS, so desktop builds
  (the Android app's unit tests) can drive a whole engine.
- Re-ran `engine_quality` (release): unchanged, only the two known `hits speed` pre-echo limits fail.
  `engine_cloud` over 8 library tracks: 92 checks pass, 3 fail, all `spatial (yaw …)` ITD / ILD measurements on
  wide or very quiet material (LumiSpace itself was not touched in this pass).

## Open (2026-11-14)
- `engine_cloud`: the `spatial (yaw 0 / 60)` limits fail on 3 of 8 tracks (ITD estimate 0.27 ms off at yaw 0
  on low-correlation masters; too little high-band ILD on a −30 dB intro). Decide whether the estimator or
  LumiSpace is off.
- iOS could run its queue on `PlaySession` (it still does this bookkeeping in Swift).
- `PlaySession`: Smart Crossfade (`queue_blend` with a `blend_plan`) and Skip Silent Intros offsets are not
  wired in; it does fixed-length crossfades and plain gapless.

## Done (2026-11-15, for iOS 2.0.0.45)
- `analysis::readable` decodes `.lms` in place (no unlocked cache copy per call); `validate_audio` over the
  library was writing GBs (iOS excessive-disk-writes report).
- `lock::lms_legacy_unlocked(paths)`: batch "marked .lms but not locked" filter for the relock pass, run
  off the main thread by the app.
- `library_snapshot_save` skips a write when the bytes match the last save to that path.
- Pre-existing failures to look at: `tests/blend_cloud.rs` bass-swap level hole, `tests/pitch_cloud.rs`
  drum-hit sustain.

## 2026-12-20
- devprofile: `pan_timing()` (settle / wake delays per tier) and `disk_free_bytes(path)` (statvfs).
- `perf::tests::sampler_measures_a_busy_thread` is load-sensitive: it fails when other tests out-burn its thread in a parallel run (passes alone). Make it compare against its own process threads only, or mark it serial.

## Done (2026-12-21) — session.rs
- `unauthorized_ends_session`: a 401 ends the session only when the rejected token is the
  one still in use. A request sent signed out or with an older token used to wipe a
  fresh login (UI simulator: "Login success" then "JWT expired or invalid"). Used by
  `AccountService._makeRequest` and `refreshMe`. 3 tests.

## 2026-12-22 — session.rs: signed in with no token
- [x] `unauthorized_ends_session` gains `credentials_readable`: a 401 with no token sent
      and none held ends the session while the Keychain is readable (found when the
      revamp screenshot run's Profile tab showed "This profile isn't available": the
      unsigned simulator can't keep the token, every request went out without one).
      Tests: 4 in session::tests.

## 2026-12-22 — metadata.rs: Deezer "no photo" silhouette
- [x] Deezer returns a grey silhouette under image id 324a07b6… for artists without a
      photo (seen for the demo artist "Neon Harbor"); `deezer_artist` now skips it by id
      and by SHA-256 (1000/500/250/56 px) and falls through to MusicBrainz, else the app
      shows the initial. Test: metadata::tests::deezer_placeholder_pictures_are_skipped.
