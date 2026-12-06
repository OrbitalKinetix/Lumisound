# Lumisound telemetry review: 2026-12-06

This was a read-only review. No code, data, containers or services were changed. The window is the last 7 days (2026-11-29 to 2026-12-06 22:00 UTC) unless a row says otherwise. Code references are from the local checkout. That checkout is `792f7e98`, which is the code behind iOS 2.0.0.82 (remote `91a48753` only adds an altstore-source bump).

## Where telemetry lands (from the code)

| Part | What it emits | Where it lands |
|---|---|---|
| iOS app | Rust core `logger_event` → `POST /api/log-event` (platform/appVersion/build/deviceModel stamped). It also uploads buffered logs to `/internal/logs` every 15 s | `ios_app_event_log` (source `ios_client`), `ios_app_logs` |
| tvOS | Same core logger (`TVRemoteLogger`, `TVAppLogger`). Plus `track_started`, `crossfade_*`, `eq_preset_changed`, `playlist_*` events that only tvOS emits | same tables, `detail.platform='tvos'` |
| watchOS, widgets, Live Activity extension | **Nothing.** LumisoundWatch, LumisoundWidget and Shared have no telemetry code. Live Activity health comes only from the app's `live_activity_summary` | none |
| Desktop RPC (rust/rpc) | **Nothing.** It only polls `/user/discord-rpc-config` and `/user/playback-state`. Its User-Agent carries the version, but the bridge never records it | none |
| Android LumiMusic | Kotlin `RemoteLogger` (only a diagnostics `snapshot` and `previous_run_crashed`) and `TelemetryUploader` → `/internal/logs` | same tables, but `detail.platform` and `detail.appVersion` are **missing** (the version is nested in `detail.device`) |
| Bridge | `db::log_event` (auth, favorites, streaming, intelligence…), plus `ios_stream_log`, `ios_download_log`, `ios_search_log` (no user, status or latency) and `ios_sync_log` (push/pull only, no errors) | source `bridge` |

## Per platform

| Part | Newest seen | Devices / users (7 d) | Volume (7 d) | Status |
|---|---|---|---|---|
| iOS | 2.0.0.82 (11 devices, 4 signed-in users). 2.0.0.81: 2 devices, last seen 12-03 | 45 users and 117 device/version combos overall. About 15 devices are still on 1.9.0.x | about 7.3k events, about 93k log lines (20.5k of them from one iPhone14,5 on .82) | active |
| tvOS | 2.0.3 | 5 Apple TVs launched it, **1 signed in** (12-02) | 51 events | since 12-02 07:12 it has sent only `snapshot`, and every one is signed out |
| watchOS 2.0.4 | — | — | 0 | silent by design (no code) |
| Desktop RPC 2.4.2 | unknown | it polls about 12 config / 120 playback-state calls per hour; there is 1 "Discord RPC Bridge" session (11-24) | 0 | silent by design; adoption can't be measured |
| Android 0.18.0 (tagged 11-29) | 0.17.0 (24), TCL T767W | 0 | 0 | **silent since 2026-11-24 01:39**. 0.18.0 has never reported |
| Bridge | container started 12-05 05:23 | — | 542 events | no panics; details below |

## iOS: what changed in 2.0.0.82

**Performance (`perf_window`)**

| version | windows | devices | CPU avg | CPU p90 | main % | mem max | hitch ms/s | mW | "thermal serious" |
|---|---|---|---|---|---|---|---|---|---|
| .82 | 559 | 10 | 49 | 72 | 27 | 624 | 33 | 334 | 8% |
| .81 | 53 | 2 | 40 | 50 | 24 | 344 | 33 | 176 | 23% |
| .76 | 304 | 9 | 91 | 204 | 21 | 649 | 33 | 841 | 48% |
| .75 | 369 | 14 | 73 | 140 | 15 | 448 | 43 | 726 | 47% |

- .82 is much better than .75/.76 on CPU, power and heat. Compared with .81 the sample is too small to call a regression.
- The main thread still uses about 25% CPU on average. Its stacks are mostly RenderBox, CoreGraphics and ColorSync (`ColorSyncMakeProfile`), which means images are being decoded or drawn on the main thread.
- Library is the worst screen: 55 ms/s of hitching and a worst frame of 2.87 s. Playing is next at 31 ms/s, worst 1.0 s.

**Crashes and hangs**
- Since 2.0.0.76 there have been **0** `crash_diagnostic` reports.
- 2.0.0.75 had:
  - 5 SIGTRAPs on one iPhone15,3 within the same 4 seconds, in WidgetKit plus `libswift_Concurrency`.
  - 4 SIGSEGVs whose leaf frame is `Julb.dylib`. That is a third-party dylib a sideloading tool injected, not our code (3 devices).
  - 1 scene-update watchdog kill (`0x8BADF00D`, `Lumisound+0x81a358`).
- Hangs on .82: one main-thread stall of 2.27 s and one hang diagnostic.
- Background CPU-limit kills (`bg_cpuLimit`) fell from 47 on .70/.71 to 0 on .82.

**Live Activity is the worst regression on .82**
- Across 203 five-minute summaries, the app sent `update_sent` **39,634** updates, about 195 every 5 minutes. Only 314 were delivered in the foreground and 42 in the background.
- Other counters: `not_delivered_bg` 172, `resend_bg` 5,184.
- The app also logged 880 warnings of the form "activity showed X, resending Y".
- Cause: `LiveActivityManager.verify()` resends every 5 s while the card shows a different track, and each `send()` makes up to 6 `update` rounds. In the background, iOS rejects these updates and the app keeps resending.

**Widgets:** 381 errors of "App Group folder 'group.com.lumisound.ios[.TEAMID]' is unavailable" (26 different group IDs, about 16 users). Widgets on those installs get no artwork.

## Streams, downloads and search

- **`ios_stream_log`: 198 failed vs 154 succeeded.**
  - 109 failures are "YouTube is requiring sign-in to verify this isn't a bot…", spread over 7 users. **Every one of those accounts is under 15 days old** (oldest is 13 days; the average is 2.9). `MIN_ACCOUNT_AGE_DAYS_FOR_GLOBAL_COOKIES = 15` puts them on the cookieless jar ("jar none"), and that jar hits the bot wall.
  - 23 accounts registered this week.
  - `note_jar_botwall` ignores the "none" jar, so the `cookies_botwall` alert has not fired since 11-30, and `/admin/api/cookies` shows `last_botwall: null`. Meanwhile the bridge log has 206 lines of "spacing raised to 30 s (not a bot)".
  - 86 failures are "No stream URL found", mostly on 12-01/02.
- 149 `stream_proxy_auth_rejected` (`no_credentials` / `session_invalid`) and 85 client `stream_load_failed` errors (-1013). All of them come from **old builds** (1.9.0.x and 2.0.0.1–4). `checkForUpdates` also fails on those builds (87).
- Downloads: 6,087 succeeded (the owner's bulk run) and 83 failed.
  - 2 members-only videos were retried 10 times each.
  - Unavailable videos were retried 4 times each.
  - On 12-01 07:00 the bulk run caused 1,482 gateway 503s in one hour.
- Search: 1,198 searches in total.
  - **283 of them were the same filename, "Ash moan_1678819437".** `ArtworkService` retries every 5 minutes forever.
  - There were 151 bursts of 2–8 identical queries within one second.
  - YouTube Data API usage peaked at 5,056 of 10,000 units a day.
- `MetadataFetch` repeats "no results" about 100 times per title on one device.
- Bug reports: the last one is from **2026-10-27**. The pipeline has been silent for 40 days.

## Areas the owner reported

**Auto EQ.** Only 2 devices use it (the owner's iPhone14,5 and an iPhone15,3).

Preset picks in the last 7 days:

| preset | picks | method |
|---|---|---|
| pulse_club | 127 | — |
| concert_hall | 103 | — |
| warm_tape | 95 | all measured |
| Reference (`flat`) | 72 | all measured |
| woodgrain | 54 | **48 from the tempo fallback** (70–100 BPM) |
| vocal_spotlight | 38 | — |
| (others) | — | — |

The genre method never fired.

How often the user picked a different preset within 10 minutes of an Auto EQ pick:

| pick | overridden | rate |
|---|---|---|
| **Warm Tape** | **44 of 125** | **35%** (to 15 different presets) |
| Reference | 4 of 59 | 7% |
| neon_pop | 2 of 26 | 8% |
| Woodgrain | 1 of 33 | 3% |
| everything else | — | 0% |

**Analyzer correction bug:**
- Every one of the 189 corrections (189/189) was a **bass cut**. 85 hit the −3 dB clamp, and band 0 was driven to the −12 dB floor.
- Cause: `balance = bassLevel − trebleLevel` is compared with 0, but music always measures bass-heavy.
- The cut is also added on top of the current `eqBands`, so it compounds.
- This works directly against Warm Tape's +2.5 dB low end.

**LumiBoost / loudness**
- There is no LumiBoost telemetry at all. Its level is not in `sound_settings`, and nothing logs it.
- `boost_track_aware` ("LumiBoost follows each track") is **blocked on 10 of 11 devices**, because it needs ReplayGain and `replayGainEnabled` defaults to false.
- Clipping, measured per 10-second engine heartbeat:

  | version | heartbeats that clipped | worst |
  |---|---|---|
  | .75 | 28 of 40 | 121k samples |
  | .77 and newer | 6 of 108 | — |

  The ReplayGain fix (41aea081) worked.
- Reverb is turned on in the basic settings on 8 of 11 devices (`reverbEnabled` defaults to true, 18% wet).

**Crossfade**
- iOS sends no crossfade events (`crossfade_*` exists only in tvOS).
- On the owner's device on .82, the logs show 896 "Blend planned" and 251 "Rust engine: gapless →", but 0 "Rust engine: crossfade". On .75/.76 that line appeared 18 and 12 times.
- `rustTrackStarted` logs "gapless" even when `rustNextBlendSecs > 0`. So the telemetry **can't show whether blends actually play**.
- The same blend was re-planned up to 19 times an hour.

**Cloud playlist follow and tracking**
- Nothing is tracked. Tracked playlists live only on the device (`TrackedPlaylistStore`), and there are no follow or unfollow events.
- iOS never emits `playlist_*` events.
- `runAutoDownloads` retries members-only tracks on every cycle (7 warnings on .82) and skipped unavailable tracks 42 times.

## Telemetry that is broken or malformed

1. `metrickit_daily`: 55% of reports are empty (`periodStart == periodEnd`).
2. `perf_window` engine counters (`clippedSamples`, `playingSeconds`…) are totals since the process started, not per-window values. Summing them is wrong.
3. 610 log lines a week arrive before `loggerConfigure` runs, so they have no `app_version` or device.
4. Android events have no `platform` or `appVersion`.
5. `ios_search_log` has no user, status or latency.
6. The bridge uses the level `warn`; clients use `warning`.
7. `local_scan_deferred_background` (716) and `bgtask_not_permitted` (189 from 1 device) are about 12% of all iOS events.
8. 2 legacy events from 1.9.0.41 have no platform.

## Fixes, highest priority first

1. **Streaming for new accounts** in `rust/bridge/src/ytdlp.rs`:
   - In `cookie_candidates` / `may_use_global_cookies`, let accounts under 15 days use the pool or global jar after a cookieless bot wall, or lower the gate.
   - Make `note_jar_botwall("none")` record and alert instead of returning.
   - Don't tell gated users to "upload cookies".
2. **Live Activity resend storm**: in `ios/Lumisound/Sources/Services/LiveActivityManager.swift`, `verify()` and `send()` should:
   - allow at most N background resends per track, then wait for the app to return to the foreground;
   - make only 1 round per resend in the background;
   - log `update_sent` per track change, not per round.
3. **Auto EQ correction** in `AudioPlayerManager+Crossfade.swift` `scheduleAnalyzerEQCorrection`:
   - measure balance against the target tone (`DEFAULT_TARGET` or the library target);
   - apply the correction to the preset's base bands, not the cumulative `eqBands`;
   - move the logic into `rust/core/src/engine/eq.rs`.
   - Also review why `eq_spectral_match` picks Warm Tape, and replace the Woodgrain tempo fallback in `eq_auto_preset` (BPM < 100 → woodgrain) with Reference or keep.
4. **Widget App Group**: `WidgetDataService` lookup, and check that the adhoc entitlements carry the App Group (26 IDs fail).
5. **Negative caching**:
   - `ArtworkService.swift:352` (5-minute retry) and `MetadataFetchService.swift:38` should back off exponentially and persist.
   - Classify members-only and "Video unavailable" as permanent in the bridge (`is_permanent_failure`) and in `TrackedPlaylistStore.runAutoDownloads`.
6. **Missing telemetry**:
   - iOS: a crossfade-outcome event (fix the "gapless" label in `AudioPlayerManager+RustEngine.swift rustTrackStarted`), EQ change source (auto or user), LumiBoost gain and clip per output, tracked playlist add/remove.
   - Android: route events through the core `logger_event` or stamp platform/appVersion.
   - RPC: record the RPC version server-side, from the User-Agent on `/user/discord-rpc-config`.
   - tvOS: sign-in funnel events.
7. **Telemetry hygiene**:
   - skip empty MetricKit payloads (`PerformanceMonitorService.swift`);
   - send deltas from `PerformanceTelemetryService.swift`;
   - throttle the noisy background events to once a day;
   - configure the logger before any log line is written (`AppLogger.swift`).
8. **Library main-thread rendering**: move artwork decode and colour-profile work off the main thread.
9. **Old builds** (1.9.x, 2.0.0.1–4) fail stream auth: show an in-app or Discord nudge to update.

## Useful SQL

`docker exec -i postgres_local psql -U botuser -d discord_music_gws`

```sql
-- volume per platform/version
select source, detail->>'platform' plat, detail->>'appVersion' ver, count(*), count(distinct user_id) users, max(created_at)
from ios_app_event_log where created_at > now()-interval '7 days' group by 1,2,3 order by 1,2,max(created_at) desc;

-- event counts by version group
select event, level, count(*) n,
 count(*) filter (where detail->>'appVersion'='2.0.0.82') v82,
 count(*) filter (where detail->>'appVersion'='2.0.0.81') v81,
 count(*) filter (where detail->>'appVersion' in ('2.0.0.76','2.0.0.77','2.0.0.78')) v76_78
from ios_app_event_log where created_at > now()-interval '7 days' and detail->>'platform'='ios' group by 1,2 order by n desc;

-- perf per version
with w as (select detail d, detail->>'appVersion' v from ios_app_event_log where event='perf_window' and created_at > now()-interval '7 days')
select v, count(*), round(avg((d#>>'{cpu,avgPct}')::numeric),1) cpu, round(max((d#>>'{memory,maxMb}')::numeric)) mem,
 round(avg((d#>>'{frames,hitchRatio}')::numeric),1) hitch, round(avg((d#>>'{power,avgMw}')::numeric)) mw from w group by v order by v desc;

-- Live Activity counters
select detail->>'appVersion' v, k, sum(c::int) from ios_app_event_log, jsonb_each_text(detail->'counts') x(k,c)
where event='live_activity_summary' and created_at > now()-interval '7 days' group by 1,2 order by 1 desc,3 desc;

-- botwall vs account age
select case when s.error_message like 'YouTube is requiring%' then 'botwall' when s.status='failed' then 'other' else 'ok' end r,
 count(*), count(distinct s.user_id), max(extract(epoch from s.created_at-u.created_at)/86400)::int max_age_days
from ios_stream_log s left join ios_users u on u.id=s.user_id where s.created_at > now()-interval '7 days' group by 1;

-- Auto EQ picks
select substring(message from '-> (\S+) for') preset, substring(message from 'applyAutoEQIfNeeded: (\S+) ->') method, count(*)
from ios_app_logs where message like 'applyAutoEQIfNeeded:%->%' and created_at > now()-interval '7 days' group by 1,2 order by 3 desc;

-- Auto EQ overrides (user picks a different preset >3 s and <10 min after a pick)
with e as (select device_model dev, coalesce(timestamp,created_at) t,
  case when message like 'applyAutoEQIfNeeded:%->%' then 'pick' else 'set' end k,
  coalesce(substring(message from '-> (\S+) for'), substring(message from 'rawValue: "([^"]+)"'), substring(message from 'eqPreset -> (\S+)')) p
 from ios_app_logs where created_at > now()-interval '7 days' and (message like 'applyAutoEQIfNeeded:%->%' or message like '%Setting changed: eqPreset ->%')),
s as (select *, (select p from e e2 where e2.dev=e.dev and e2.k='pick' and e2.t<=e.t and e2.t>e.t-interval '10 minutes' order by e2.t desc limit 1) lp,
  (select t from e e2 where e2.dev=e.dev and e2.k='pick' and e2.t<=e.t and e2.t>e.t-interval '10 minutes' order by e2.t desc limit 1) lt from e where k='set')
select lp, count(*) filter (where p<>lp and t-lt>interval '3 seconds') overridden, count(*) filter (where p=lp) applied
from s where lp is not null and lp<>'keep' group by 1 order by 2 desc;

-- analyzer EQ correction sign
select (substring(message from 'correction=(-?[0-9.]+)dB'))::numeric > 0 positive, count(*) from ios_app_logs
where message like '%scheduleAnalyzerEQCorrection%correction=%' and created_at > now()-interval '7 days' group by 1;

-- clipping per 10 s engine window
select detail->>'appVersion', count(*), count(*) filter (where (detail->>'clippedSamples')::int>0) clipping
from ios_app_event_log where event='engine_heartbeat' and created_at > now()-interval '7 days' group by 1 order by 1 desc;

-- latest sound setup per device
with last as (select distinct on (coalesce(user_id,detail->>'deviceModel')) detail from ios_app_event_log where event='sound_settings'
 order by coalesce(user_id,detail->>'deviceModel'), created_at desc)
select 'blocked', x, count(*) from last, jsonb_array_elements_text(detail->'blocked') x group by 2;

-- crashes
select created_at, detail->>'appVersion', detail->>'deviceType', detail->>'signal', detail->'leafFrames'
from ios_app_event_log where event='crash_diagnostic' and created_at > now()-interval '14 days' order by 1 desc;

-- repeated searches (negative-cache misses)
select query, count(*) from ios_search_log where searched_at > now()-interval '7 days' group by 1 order by 2 desc limit 10;
```

Bridge logs: `docker logs --since 168h ios_bridge 2>&1 | sed -E 's/\x1b\[[0-9;]*m//g' | grep -E 'ERROR|WARN'`.
Route stats: `curl -H "Authorization: Bearer $(docker exec ios_bridge printenv ADMIN_TOKEN)" http://127.0.0.1:8002/admin/api/routes` (bridge uses host networking).
