# rust/bridge — to do

## 2026-12-21 — test admin for the UI simulators (branch `revamp-library-profile-2026-12-21`)
- [x] `TEST_ADMIN_USER_IDS` (config `test_admin_ids`): those accounts pass `auth::Admin` but only for GET/HEAD and
      for changes to themselves (`/admin/api/users/<own id>/<action>`); everything else is 403 (`test_admin_may`, tested).
      The web dashboard (`admin_check`, cookie) stays operator / ADMIN_TOKEN only.
- [x] Account JSON (`user_json`) carries `is_admin` (operator or test admin) for the app
- [x] Test account `lumi_uitest` (id dfaa87ab-b649-40df-9c06-f55b9c80ef07) registered on the live bridge; its id is
      in ios-bridge/.env; credentials in ~/.config/lumisound/uitest-account.env (600) and GitHub secrets
      LUMI_TEST_USER / LUMI_TEST_PASSWORD
- [x] Redeployed ios_bridge from this branch (web-stack `docker compose up -d --build ios-bridge`)

## 2026-12-18 features
- [x] migration 0016 (profiles, social, sync2, devices, handoff, restore points, EQ gallery tables)
- [x] routes/plus.rs: profile2, guestbook approval, close friends, listen-along, moments, challenge, inbox, mutes,
      reports, streaks, suggestions2, artist leaderboard, playlist credits/likes, room rules, devices, sync2,
      conflicts, snapshots/restore, handoff, export/import, EQ gallery (+ GET one preset: public / mine / sent to me)
- [x] guardrails: per-user rate limits, text cleaning (links, control chars, long runs, LUMI_TEXT_BLOCKLIST),
      privacy levels per section, block checks on every social path
- [x] `cargo check --tests` + `cargo test` in Docker (rust:1-bookworm + clang): 63 passed
- [ ] deploy: rebuild ios_bridge, dry-run migration 0016 on a copy first
- [ ] daily restore-point job: snapshots are made on demand and by the app; add a server-side daily sweep


## Written 2026-12-14 on the Gentoo PC — NOT built or tested yet (do it on the main OS)
- [x] /internal/logs: a missing `line` no longer drops the whole batch (all Android logs were lost); Android lines
      get extra.platform; a failed insert answers 503 so apps resend
- [x] /api/log-event: platform=android from OkHttp's User-Agent, appVersion lifted from detail.device
- [x] New accounts (< 15 days): shared cookie jars lent after a bot wall, LUMI_NEW_ACCOUNT_GRACE_PER_DAY (20);
      cookieless bot walls recorded ("none" in the jar report) + `cookieless_botwall` alert (6 h throttle)
- [x] Members-only videos are permanent failures (no more 10 retries)
- [x] Downloads: at most LUMI_DOWNLOADS_PER_USER per account at once (default 2/3 of YTDLP_MAX_CONCURRENT, min 2);
      jobs that expired while waiting are skipped
- [x] background::supervise: background + recovery loops restart 60 s after a panic
- [x] Poison-tolerant std locks
- [ ] Build/test/clippy (no fail-fast), deploy, then check: Android rows in ios_app_logs, grace log lines,
      jar report shows "none"
- [ ] Not done (needs testing first): a request time ceiling — some routes legitimately run for minutes


Full history and decisions: [`RUST-PORT.md`](../../RUST-PORT.md).


## Done (2026-12-08) — second round
- yt-dlp stable 2026.12.06 crashed on every video with `player_client=web,...` (UnboundLocalError
  `new_player_ytcfg` in `_extract_player_responses` when the client is the webpage client): every
  `/api/stream/proxy` 404'd and the app skipped every YouTube song. Live container got the nightly wheel
  (2026.12.07.232651); the Dockerfile now installs yt-dlp with `--pre` (nightly). If streams 404 again,
  `docker logs ios_bridge | grep raw_url` and test the nightly in /tmp with PYTHONPATH first.
- `PATCH /user/music/tags` (music.rs `retag_music`): retags a cloud file's row (always) and the file itself
  unless it's stored gzip-compressed; the row id stays (content hash of the upload).
- Playback state `chapter` (migration 0015, `PlaybackBody::chapter`, also in the `/ws/live` push and its
  change check; playback transfer clears it). The RPC shows it as the card's main line.

## Done (2026-12-07/08) — Toolbox feature set
- `routes/extras.rs`: `/api/hook` (YouTube most-replayed), `/api/chapters`, `/api/lyrics/translate` (Gemini,
  30/h, 7-day cache), `/api/tracklist/ocr` (20/h), `/api/musicbrainz/lookup` (1 req/s).
- `routes/explore.rs`: `/api/ytm/browse|search|charts|moods|new-releases` (30-min cache), `POST /api/radar`.
- `routes/party.rs` + `static/partyweb` (Rust→WASM guest page at `/party/{code}`), `routes/webplayer.rs` +
  `static/webplayer` (`/web`), `/user/music/web-stream` (ticket auth, plain copies cached 1 h).
- `lms3_cloud::convert_uploaded`: uploads become Lumisound Audio on the server. `media.rs`: `source=web` links.
- Migrations 0013 (core extras) and 0014 (radar + party).
- Open: rebuild the WASM pages with `sh partyweb/build.sh` / `sh webplayer/build.sh` from rust/ when their
  sources change (the bridge embeds the built files).

## Done (2026-12-07) — Auto EQ self-training (`eqtrain.rs`, `routes/eq.rs`)
- Background job: 2 min after start, then every 6 h; retrains when there's no model,
  ≥ 50 (or 3%) more/fewer measured tracks, or a week old with any change.
  Rejects invalid models and a library that shrank by more than half.
- `ios_eq_model` (migration 0012): one row, `revision` is the apps' cache key.
- `GET /api/eq/model?have=N` (signed in): `{revision, model|null}`.
  `POST /api/eq/model/retrain` (admin): retrain now, returns the families.
- Logs `eq/model_trained` / `eq/model_rejected` to the app event log.

## Done (2026-12-07) — SponsorBlock (`sponsorblock.rs`)
- Hash-prefix lookups (4 hex of SHA-256, k-anonymity) to sponsor.ajay.app, raw "skip" segments cached per video
  (6 h hits / 1 h misses, 4096 videos); per request: chosen categories, length check (3 s slack vs
  `videoDuration`), clip, merge. Never blocks: any failure = nothing to cut.
- `/api/download`: `sponsorblock=` → `--sponsorblock-remove <cats>` only when our lookup found parts; the
  integrity check expects `duration - removed`; tag `LUMISOUND_SPONSORBLOCK=<cats>:<secs>`.
  `sponsorblock_match=<secs>` (quality upgrades): cut only if the existing file is the cut length.
- `/api/download/relay`: 409 when there is something to cut. `/api/download/batch`: `sponsorblock=` too.
- `GET /api/sponsorblock?id=&categories=&duration=` for the players; `/api/stream/prefetch` warms the cache.
- Verified in the container (yt-dlp 2026.12.06): 9bZkp7q19f0 Opus 252.2 s → 218.6 s, stream copy.

## Done (2026-12-06) — bug reports reach Discord again, with logs and device detail
- Root cause: the bug-report webhook had been deleted (Discord 10015 "Unknown Webhook") and `post_discord`
  logged failures at debug, so every report since ~10-27 was stored but never posted. New webhook is in
  `ios-bridge/.env` (`BUG_REPORT_WEBHOOK_URL`, gitignored, never in code); `post_discord` now warns on any
  non-2xx with the body.
- `/bug-report`: answers first, posts in a task; Discord card shows `device_detail` fields (device, OS, app,
  audio output, engine, network, storage, battery, locale, account, library, session), the user's name,
  the last activity lines (code block, <=1000 chars), and attaches the full report as `bug-report-<id>.txt`
  (description, every detail field, the whole activity log, the account's server events for 2 h).
  Attachment refused -> the card alone is retried.
- Migration 0011: device_info TEXT (VARCHAR(255) would have failed a long one), app_version VARCHAR(40),
  `device_detail JSONB`; every field is truncated to its column before insert.
- To do: a separate `OPERATOR_ALERT_WEBHOOK_URL` for `recovery.rs` alerts (they share the bug channel now).
- To do: an admin view of `ios_bug_reports` with status (open/fixed) instead of only Discord.

## Done (2026-11-30) — passkeys
- `routes/passkeys.rs` (webauthn-rs 0.5, migration 0009 `ios_passkeys`, RP = BRIDGE_PUBLIC_URL host): `/auth/passkeys*` (list/add/remove/sign-in), `/app-auth` page (own CSP: self + wasm-unsafe-eval + init-script hash), `/auth/app-handoff`, `/auth/app-code` (PKCE). Redirect allowlist: `lumisound://auth`.
- Page behaviour is the `rust/authweb` crate (Rust/WASM, `authweb/build.sh` -> `bridge/static/authweb/`, embedded with include_bytes): passkey sign-in, or password (+2FA) then "Make a passkey".
- To do: no passkey list in the app yet (add/remove is on the page; deleting needs a bridge call from Settings).

## Done (2026-11-30) — Aria Lyrics, RPC setup codes
- [x] Aria Lyrics never got past "Separating the vocals": Demucs ran ~1.2x a song's length on 3 pinned cores
      and anything over ~8 min hit its 10-min timeout. Now (`vocalsep.rs`): with known lyrics, a Rust
      voice-band pass first (then a centre-weighted one if < 85 % of lines align); separation only below 45 %
      or without lyrics, via MDX-Net Voc_FT in ONNX Runtime (`ort`), 2 threads, nice 10 + SCHED_IDLE, progress
      per 6 s chunk. Measured: "Strategy" 97 % lines / 0.16 s median error in 306 s (was MDX 95 % / 0.19 s in
      427 s); Demucs only as fallback (timeout 30 min). Model fetched + sha256-checked in the Dockerfile
- [x] `POST /user/rpc/setup-code`, `POST /rpc/setup/redeem`, `GET /rpc/latest` (migration 0008)

## Done (2026-11-23) — upgrade pass (15 items)
- Streaming outage (2026-11-20 → 23: 70 failed / 3 ok): the shared jar was flagged stale on 11-19 and the
  refresher was never installed. Installed `lumisound-refresh-cookies` + the user units (timer + path), env in
  `~/.config/lumisound-youtube-cookies.env` (also refreshes musicsplit-bots' jar). A fresh export in ~/Downloads
  was adopted; streams resolve again.
- Cookie pool (`ytdlp.rs`): `cookie_candidates` = own jar → shared → `YTDLP_COOKIES_POOL_DIR/*.txt`
  (web-stack mounts `ios-bridge/cookie-pool/`, git-ignored). A bot wall benches that jar 20 min and moves on;
  every jar walled → the `tv` client. Shared-jar bot walls write `.cookies_stale` (refresher runs). Bot-wall
  marker matched as "not a bot" (yt-dlp prints a typographic apostrophe). `recovery.rs`: idle probe of the
  shared jar every 10 min when unused 45 min, operator alert (webhook + `cookies_botwall` event) once per 6 h.
  Admin: `GET /admin/api/cookies` + dashboard card.
- Stream auth: tickets persist in `ios_stream_tickets` (restart-proof); `stream_proxy_auth_rejected` carries
  `reason` (no_credentials / session_invalid / ticket_unknown); old builds sending only the shared key are
  let through when the same client IP made a signed-in request in the last 30 min (`session_ips`).
- Speed: stream URLs cached until 10 min before googlevideo's `expire=`; `POST /api/stream/prefetch`
  (≤3 tracks, 120/h); a CDN 403 re-resolves once through the fallback client inside the same request;
  `download_relay` shares the resolve cache. `engine=1` streams (apps on the Lumisound engine) get Opus 251,
  Premium accounts 774 through their Premium client (`stream_format`).
- ETag/304 on the polled JSON lists (`perf::etag`), zstd + brotli + gzip; `GET /user/music/metadata?since=`
  (`updated_at` + trigger, tombstones in `ios_user_music_deleted`) answers changed rows + deleted ids +
  `server_time`.
- `routestats.rs`: per-route count / 5xx / p50 / p95 / p99 (last hour + since start), `GET /admin/api/routes`,
  dashboard table. Slow SQL (>300 ms) logged by sqlx.
- `recovery.rs` retry queue: `ios_download_retry` keeps bot-wall / rate-limit failures; when the cause clears
  (a jar worked since, cookies uploaded, hold over) the app gets `/ws/live` `downloads_retry`;
  `GET /api/download/retry`, `POST /api/download/retry/ack`. Rows expire after 14 days.
- Migrations: `lumi_schema_migrations`; schema.sql re-runs only when its checksum changes; new schema in
  `migrations/000N_*.sql` (`db::MIGRATIONS`). Shutdown: `server_restarting` live notice, 20 s drain
  (compose `stop_grace_period: 30s`).
- Trash: `/admin/storage` page (no auto refresh) lists the trash with Restore buttons (file, metadata row from
  `.meta.json`, locked art), `GET /admin/api/trash`, `POST /admin/api/trash/restore`.
- `housekeeping.rs`: hourly LRU caps (rp-art-yt 150 MB, rp-artwork 100 MB, artwork-cache 400 MB, legacy
  wrap cache 2 GB, lyrics vocals 1.5 GB); storage report + "Delete the LMS3 backup" (type DELETE) on
  `/admin/storage`, `DELETE /admin/api/storage/lms3-backup?confirm=delete-lms3-backup`.
- Shared Smart Crossfade profiles: `GET/PUT /api/track/blend-profile?source&id&v` (`ios_track_blend_profiles`,
  first measurement wins, plausibility checked).
- Aria Lyrics: Demucs vocals cached per decoded-audio hash (`lyricsgen::vocals_cache_dir`).

## Open (2026-11-23)
- Watch the first days of `stream_log` / `cookies_botwall` after deploy; add a second account's jar to
  `ios-bridge/cookie-pool/` so rotation has somewhere to go.
- IP grace is a bridge for old builds; remove it once 1.9.x / 2.0.0.1-2 stop showing in telemetry.
- Premium 774 streaming still unverified with real Premium cookies (none on the server).

## Done (2026-11-16) — downloads after a reinstall, cloud trash, delisted tracks
- Single downloads (`/api/download`, `/api/download/relay`) are skipped only when the asking device's
  own `existing_ids` lists the track. The stored inventory (last install's snapshot) no longer vetoes
  them: after a reinstall every download came back 204 "already in your library" while the phone had
  nothing. Playlist resolves still trim with the inventory.
- `DELETE /user/music/*`: moved to `<root>/.trash/<user>/<YYYYMMDD>/<rel>` with the metadata row
  (`.meta.json`) and locked art (`.art.jpg`) beside it; day folders older than 30 days purged by the
  daily janitor (`music::purge_trash`). Previously erased on the spot.
- Delisted YouTube tracks ("Video unavailable", e.g. unlisted "- Topic" art tracks): one retry with the
  matching YouTube Music release (same title ignoring asides, length within 3 s / 3 %, else same
  artist). The file keeps the requested `LUMISOUND_ID`.
- LMS3 cloud migration skips files deleted since the folder was listed (was "write: No such file").

## Incident 2026-11-16 — cloud library delete-all
- A fresh install (v2.0.0.56, empty library) ran cloud "Delete All" (confirmed) and "Clear all backups";
  3,501 files were erased before the trash existed. The owner confirmed it was intended: no restore.

## Done (2026-11-16) — YouTube rate limits, fallback verified
- "Video unavailable. This content isn't available, try again later. The current session has been
  rate-limited by YouTube for up to an hour" was read as a removed video: marked permanent (the phone then
  suppresses the track for a day) and sent to the YouTube Music fallback. `ytdlp::is_rate_limited` now
  excludes it from both. A rate limit holds that cookie owner's downloads (15 min for the session limit,
  2 min for a 429): jobs end as retryable 503 and new `/api/download` / relay calls get 503 at once.
  52 tracks were hit on 2026-11-16 08:45–09:05.
- Fallback check (`delisted_replacements`, ignored network test): 53 of 62 genuinely delisted tracks get a
  YouTube Music replacement; 12 sampled replacements all play with the same title and length (±3 s). Misses:
  uploads/remixes that aren't on YouTube Music (No_Rush, Y&H Zeno, a Redfoo remix).

## Done (2026-11-16) — admin performance
- `GET /admin/api/perf?hours=` (1..720): hourly CPU / power / hitch / fps / peak memory / underruns from
  `perf_window` + `perf_heartbeat`, the 15 screens with the most hitching, per-version summary. The admin
  page charts it (inline SVG, no libraries) and escapes every table cell.
- The "Jobs completed (24h)" card counted status `completed`, which downloads never use (`success`), so
  it always read 0.

## Open (2026-11-16)
- Admin restore from the trash (move back + reinsert `.meta.json`), and a trash view in admin.html.
- Alternate-release fallback for SoundCloud/Bandcamp ids (YouTube only now).

## Done (2026-11-15) — LMS3 cloud, YouTube Premium, YouTube Music
- `premium.rs`: is an account's cookie file YouTube Premium? yt-dlp `-J` on YouTube Music tracks per
  client (web_music, web_creator, tv, web+default) until one lists 774/141 or ≥200 kbps; stored in
  `ios_ytdlp_premium` (per cookie hash, re-checked daily, re-probed on cookie put/delete/preference).
  `GET /user/ytdlp-cookies/premium[?refresh=true]`.
- Downloads: format `lumi` (best stream as is, `--audio-format best`), Premium accounts get `774` first
  (also for opus/best/mp3/flac/wav) through the client that served it; the chosen format is tagged
  `LUMISOUND_QUALITY=yt:<itag>` (the app's LMS3 meta keeps it).
- `ytmusic.rs`: `/api/search?source=ytmusic` straight from music.youtube.com's WEB_REMIX search (songs
  filter): every artist, album, length, 544 px square art; falls back to YouTube search.
- `lms3_cloud.rs`: cloud `.lms` → LMS3 in place (gzip too), proven identical, originals moved to
  `<root>/.lms3-backup/originals/<user>/<rel>`; then Premium accounts' YouTube tracks re-fetched as 774 and
  replaced (old copy in `.lms3-backup/upgrades/`), 150/user/pass, 20 s apart. Every 6 h; `LMS3_CLOUD=off`
  disables. `GET/POST /admin/api/lms3` (status / run now).
- `/user/music/stream`: LMS3 goes out as a cached LMSLOCK1 wrap of its export (current apps unlock it as
  before; 3 h cache) unless `lms3=true`; low/medium transcodes read the export.
- `storage::readable_copy` exports LMS3 (gzip or not) for ffprobe/ffmpeg.

## Open (LMS3 / Premium)
- Verify the 774 path with a real Premium cookie file (none on the server now: global cookies probe
  at 130 kbps). If no client lists 774, try `youtube:player_client=web_music;formats=...` per yt-dlp docs.
- Delete `<root>/.lms3-backup` once the converted cloud library has been played for a while (~22 GB).
- Streaming (not downloads) still uses the m4a stream; Premium streaming could use 774 via the engine.

## Done (2026-11-15) — repeating announcements
- `ios_announcements.repeat_hours` (NULL = once): shown again every N hours while the user is still
  eligible; `/seen` upserts `seen_at`. Admin create accepts `repeat_hours` (1..720).
- Live: the Aria "please update" notice (c071fa78…) targets below 2.0.0.52, repeats hourly, ends
  2026-12-15 23:59 local (2026-12-16 05:59 UTC).

## Done (2026-11-15) — security pass (see ~/Projects/SECURITY-AUDIT.md)
- Shared-key routes (`ApiKey`: search, stream, download*, track, resolve, playlist, radio, lyrics,
  trending/suggestions) now need a live signed-in session (`X-Account-Token`, or a user JWT as the
  bearer). The app key ships inside the public IPAs/APK, so alone it no longer authorizes anything.
- `/api/stream/proxy`: session (header, session-table checked) or stream ticket; key alone → 401.
- `/ws/live`: token must be a live session (logout/revocation ends live events).
- `/api/library/server`, `/stream`, `/artwork`: session or `?ticket=` (`SessionOrTicket`).
- Per-IP limits: `/bug-report` 10/h (429), `/internal/logs` 1800/h, `/api/log-event` 3600/h (over cap → 204, dropped).
  `PUT /api/lyrics` 60/h per account. Limiter: `AppState::rate_allow`.
- ADMIN_TOKEN compared in constant time (`auth::ct_eq`).
- Open: old app builds that call trending/suggestions without the session header get 401 until updated
  (iOS 2.0.x with `makeRequest` sending X-Account-Token fixes it; Android/tvOS already send it).

## Done (2026-11-12)
- `USER_MUSIC_EXTRA_DIRS`: user libraries can live on more drives (web-stack mounts the terabyte store at
  `/usermusic-terabyte`). A user's folder stays on the drive it's on; new users go to the emptiest drive.
- To do: moving an existing user's library between drives is manual (stop bridge, move folder, start).

## Done (2026-11-07)
- `POST /user/skip-history` + table `ios_user_skip_history` (schema.sql): cross-device skip sync.
- `/user/music`: per-file filesystem work moved off the async workers.

## Open
- Incremental `/user/music/metadata?since=` (low priority: table is tiny today).
- Prune zero-count skip rows older than ~1 year.

## 2026-11-09
- [x] routes/radio.rs (Lumisound Radio), routes/haptics.rs (Haptics Brain), lyricsgen.rs (Aria Lyrics), realness.rs.
- [x] 2026-12-01 routes/haptics.rs: model v2 (kick trust never below 1.0); a stored v1 model is replaced by
  a fresh one on first load (it had learned to weaken kicks and stop filling beats).
- [ ] Aria Lyrics: cache Demucs vocals per track hash (re-runs skip separation).

## 2026-11-11 (Rich Presence)
- [x] `GET /api/rp-art/yt/{id}.jpg`: YouTube thumbnail shaped for Discord's square slot (16:9 kept whole over a
      blurred fill), cached on disk under ytdlp_cache_dir/rp-art-yt.
- [x] `/user/rp-artwork-upload` shapes on upload; older unshaped files are shaped on first read.
- [x] `ios_playback_state.engine` column (schema.sql); playback handoff clears stale artwork/engine.
- [ ] Prune rp-art-yt / rp-artwork caches (unbounded today, ~40 KB per track).

## 2026-11-12: age-restricted downloads (403)
- YouTube now asks the cookie account to age-verify; `web_embedded` is UNPLAYABLE and the fallbacks
  (`web_creator`, `mweb`) hand out streams that 403 ("unable to download video data"). Cookies, PO token
  (bgutil 2.0.2) and yt-dlp 2026.10.26 were all fine.
- Fixed in config: `YTDLP_FALLBACK_CLIENT=tv` (web-stack docker-compose.yml). The `tv` client still serves
  these with the same cookies; output is .m4a. Verified on 4 previously failing videos.
- Done: a failed attempt whose output says age-restricted / age-verification switches the remaining attempts
  to `YTDLP_FALLBACK_CLIENT` (`ytdlp::needs_age_fallback`); "only available to Music Premium" is a permanent
  failure with its own message (no retries). Tested: Premium video stops after attempt 1. The age gate is
  intermittent: at 05:59 UTC every previously failing video downloaded on attempt 1, so the switch hasn't
  been seen live yet — look for "Age-restricted (...): retrying with the tv client" in the logs.
- Image build: the demucs model host's TLS cert expired (2026-11-12). The Dockerfile now copies the
  checkpoint from rust/models/demucs/hub/checkpoints/955717e8-8726e21a.th (git-ignored, 84 MB, sha256 starts
  8726e21a as its name says). On a fresh machine, extract it from a previous bridge image:
  `docker cp $(docker create <old image>):/app/cache/demucs/hub/checkpoints/955717e8-8726e21a.th rust/models/demucs/hub/checkpoints/`

## 2026-11-12: username changes
- Limit is now 3 per rolling 30 days (`MAX_USERNAME_CHANGES_PER_30_DAYS`, routes/account.rs).
- schema.sql: trigger `ios_users_username_changed` writes ios_username_change_log on every rename and
  rewrites each column registered in `username_sync_targets` (empty today: no table copies usernames).
  `resolve_username(name)` = current name, else a former name nobody holds now; used by friend requests
  and playlist collaborator adds. Login deliberately still needs the current name or email.
- Operator account renamed HeavenlyXenusVR -> Voxelise (Nyxframe user 8 HollowHeavenXR -> Voxelise too).

## 2026-11-14: merge-mode sync push
- `POST /user/sync` with `"merge": true` (routes/library.rs `merge_library`): favorites upserted,
  `removed_favorites` deleted; pushed playlists upserted, `removed_playlists` deleted, others untouched; a
  pushed playlist's rows become the pushed list followed by rows the device has not accounted for (`seen`,
  identities from `row_identity`, same function in core `syncmerge.rs`). Without the flag the push replaces
  the account as before (old app versions).
- Favorite and playlist endpoints now announce `sync_changed` on `/ws/live` (Android edits reach the iPhone at once).
- Playlist upserts never touch another account's playlist id (both push paths).

## Done (2026-11-15)
- Song drops & vibes: `ios_social_drops`, /api/social/drops (GET received+sent+unseen, POST send), /{id}/seen,
  /{id}/react, DELETE. Friends-only, block-aware, 40/hour, vibe dedupe within 10 min, notifications.
- `ios_announcements.below_version`: announcement only for users whose latest iOS telemetry version is lower.
  First use: "please update" notice, below 2.0.0.48, 14 days (2026-11-15).
- [ ] (next build slot) 2026-12-02: `/rpc/latest` now returns the gallery's hosthub-mirror URLs
      (`RPC_DOWNLOAD_BASE`) instead of GitHub asset URLs (dead once the repo is private). Build + deploy ios-bridge.

## 2026-12-15
- [x] yt-dlp runs with MALLOC_ARENA_MAX=2, no .pyc, nice 5 (not idle: a listener is waiting).


## 2026-12-18 — deno-jsc-cache (yt-dlp JS challenge, Rust)
- [x] `tools/deno-jsc-cache` (copy in musicsplit-bots/track-downloader/deno-jsc-cache; keep both the same) is installed
      as `deno`; the real one is /usr/local/lib/deno/deno. yt-dlp re-parses the 2.5-3.5 MB YouTube player on every
      run and ships its preprocessed-player cache switched off; the shim caches the preprocessed player per
      sha256(solver + player) (8 kept, ~4.5 MB each, /root/.cache/deno-jsc-cache) and sends
      `{"type":"preprocessed"}` on later runs. Per lookup: ~4.1 s CPU / ~335 MB peak -> ~1.0 s / ~132 MB; answers
      identical (checked against raw solves). A failing cached run drops the entry and solves from the raw player.
- [x] Hits are padded to the raw solve time (stored in the entry header): YouTube 403s a stream URL fetched too soon
      after its player request (hit + immediate fetch failed ~half the time; padded: 8/8 OK). `JSC_HIT_PAD=0` disables.
- [ ] When yt-dlp changes its EJS stdin format (`jsc.default({...})`), the shim falls back to plain deno by itself;
      check `deno-jsc-cache` still caches after a yt-dlp-ejs major update (look for files in the cache dir).

- 2026-12-18: the new device list and export/import routes live under `/user/sync2/devices*`, `/user/sync2/export` and `/user/sync2/import`. The older `/user/devices` (push tokens, playback transfer) and `/user/export` keep their routes and formats; axum panics at startup if two routes overlap.

## Account routes accept X-Account-Token beside the app key (2026-12-22)
- [x] `User` extractor: when the bearer is the shared app key (or missing), the session
  comes from `X-Account-Token` (same JWT + live-session checks). Released apps' Rust core
  sent key + header, so `/api/profile2/*` (profile listening stats) refused them. The app
  side now sends the account token as the bearer too (core `bridge.rs`, 0595657f).
  Docker tests: 65 passed. [x] Redeployed ios-bridge (user OK'd the server deploy).
