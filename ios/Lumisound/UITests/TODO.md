# Lumisound/UITests — to do

## 2026-12-21 (branch `revamp-library-profile-2026-12-21`)
- [x] InteractionSweepTests.swift: SweepLibraryTests (Home, Songs, Artists, Albums, Folders, Playlists) and
      SweepTabsTests (Playing, Queue, Cloud, Friends, Profile, Settings, Advanced Sound, Toolbox, Log Out last).
      Findings: crash, error, back, dead, toggle, overlap, cutoff → "<screen> sweep.json" + screenshots (SWEEP_DIR)
- [x] ScreenshotTests: `testCaptureRevampScreens` (60–73); seed wait now on `home.nowStrip` (the old "Paused" card is gone)
- [x] Sweep signs in `lumi_uitest` (secrets set 2026-12-21); the bridge refuses its admin changes to anyone but itself
- [ ] Tune the `dead` check after the first run (buttons that change only audio count as dead today)

## Changed (2026-12-22) — revamp shots split per screen
- `testRevamp1Home` … `testRevamp5Profile` replace `testCaptureRevampScreens`. On the Intel
  simulator one query timed out on Songs ("Failed to get matching snapshots"), which ends
  the test regardless of continueAfterFailure and lost every later shot. Home seeds the
  library; the rest reuse it (tests run in name order). All sign in as the test account.

## Sweep run 50902622114 (2026-12-22, Intel, signed in) — triage and fixes
41 findings over 7 screens; Home, Songs, Artists, Albums, Folders, Playlists, Playing and
Settings never wrote a report (slow Intel simulator: a UI query timeout ends a test).
- Fixed in the sweep: reports are now rewritten after every shot (`complete: false` until
  the end, shown as "stopped early"); file names drop `:` etc. (the artifact upload failed on
  "Now: Speaker"); switches are pressed at the control, not the row centre (all 6 "toggle
  didn't change"); no overlap check while a menu is open; skip/previous/repeat/shuffle count
  as in-place; no "back" after a destructive item (Clear Queue, Trash); iOS's "Close list"
  isn't a menu item; Sign Out opens `settings.account`; Toolbox opens by launch argument.
- Fixed in the app: `LKSegmented` segments take taps over the whole segment (`contentShape`);
  Settings room tiles and the account card got identifiers.
- Recheck next run: "Your ears" Smaller/Larger head and the EQ Studio row read as dead
  (both near the bottom of page 2); "Settings" title over the community card when scrolled
  (iOS 26 scroll-edge effect, likely fine); YT Music/SoundCloud chips identical when empty.
- Segment pickers the sweep changes aren't set back (8D Pro was left on 8 bars); harmless on
  the fresh simulator each run, but worth restoring the first option later.

## Added (2026-12-22) — playback and Live Activity check (`SweepPlaybackTests`)
- Workflow input `tests: sweep-playback` (also in `sweep-all`). Plays the demo library from
  Home's Shuffle All, then checks: playback starts; the position moves while playing and
  stops while paused; Play resumes; Next and Previous change the track; shuffle and repeat
  go round and back; seeking to the last second moves on to the next track by itself.
- Live Activity: Home screen (Dynamic Island, long-pressed to expand: must show the title),
  then the Lock Screen (card must show the title; its Next track button must move the card
  on; Pause must turn into Play), then back in the app, which must have paused too.
  Findings `playback` and `live`; screenshots of the island and the Lock Screen.
- App hooks it uses: `mini.title`, `mini.playPause`, `mini.next`, `np.title`,
  `np.playPause`, `np.previous`, `np.next`, `np.shuffle`, `np.repeat`, `np.scrubber`
  (value "m:ss of m:ss", adjustable ±15 s for VoiceOver).
- Unknowns until its first run: whether the unsigned simulator build shows the Live
  Activity at all (App Group container is NOT_CODESIGNED there), and whether Springboard
  exposes the card's text and buttons to XCUITest.

## Playback run 50940502715 (2026-12-22) — timed out before playing
- Failed at the first query (Home's Shuffle All): "Timed out while evaluating UI query".
  The shot shows the "Loading Your Library" cover with its animated backdrop still up.
  Intel simulators render in software; 60 fps TimelineView loops kept the main thread
  too busy to answer queries (likely also why earlier Home/Songs runs stopped early).
- Fix: `-LumisoundCalmMotion` (passed by both the sweep and the screenshot tests) drops
  `LumiMotion.fps` to 2 under screenshot mode; the playback check also waits for
  Shuffle All to be hittable (cover gone) before tapping.
- [ ] Rerun sweep-playback and check the Dynamic Island / Lock Screen shots.

## Revamp run 50935392399 (2026-12-22) — Profile "isn't available"
- Songs, Artists, Folders shots look right (quick menu centred at the top). Home and the
  first Songs attempt timed out on queries (calm-motion fix above should cover them).
- Profile showed "This profile isn't available.": the app's own logs (ios_app_logs) had
  every request for the test account failing "Session expired" with no bridge-side
  rejections. Cause: unsigned simulator builds can't write the Keychain, so the token
  vanished, the cached account still looked signed in, and `signInTestAccount` skipped
  because `isLoggedIn` was true. Fixed: in-memory token fallback in KeychainTokenStore,
  core ends a tokenless session on 401, and the test signs in again when the token is
  missing.
- Parallel runs share the test account; signing in doesn't revoke other sessions
  (checked the bridge), so concurrent runs are fine.
- [ ] Rerun revamp screenshots and check Home + Profile.

## Playback rerun 50951910474 (2026-12-22, Intel, calm motion) — app connection lost
- Calm motion worked: Home rendered and settled (shot 000). Then "Wait for app to idle"
  ran 80 s and XCTest lost the connection to the app (no crash report written).
- App logs for the test account: 4 fps, main thread stalls (1.5 s, earlier 49 s) while
  the first import read artwork out of all 24 demo files and seeded history. Intel simulators
  render in software and are too slow for this; the arm pools have been refusing jobs.
- Trying the arm pool again (run 50967378338, macos-latest).
- [ ] If arm keeps refusing: give the sweep a longer settle wait after launch (the
      artwork read is real first-import work the screenshots need, so it stays).
- Library sweep 50939291787 (old commit, before calm motion and the token fix): every
  screen timed out on its first query, no findings. Tabs sweep 50939303961 cancelled for
  the same reason; both redispatched on e57500bb (50962854048, 50962857961).

## Revamp rerun 50956170281 (2026-12-22, e57500bb) — Profile fixed
- Profile now shows the test account's real profile (showcase, listening, wall): the
  token fix works. Artists shots fine.
- Arm run 50967378338 never got a runner (cancelled after 73 min): arm pools still down.
- Home: seeding query timed out again. Songs/Folders: "Failed to terminate
  com.lumisound.ios:0" in relaunch(). And relaunch()/Favorites/tool launches replaced the
  launch arguments without `-LumisoundCalmMotion`, so calm motion only covered the first
  launch. Fixed: flag on every launch, no terminate() in relaunch (launch() replaces a
  running copy), 45 s import settle before the first query when seeding and in the
  playback sweep.
- [x] App: Profile's pinned section label ("Listening") scrolls up under the status bar
      and overlaps the clock (shots 72/73).
- [x] App: Neon Harbor shows a generic person picture where artists without a photo
      show their initial — Deezer's "no photo" silhouette under a real image id; the
      core now skips it (id + SHA-256), and the app's artist photo cache moved to
      ArtistImages2 so cached silhouettes go.
      Profile fix: the bar background comes back once scrolled 180 pt (past the banner).

## Library sweep 50962854048 (2026-12-22, e57500bb) — still slow, two real bugs
- Home/Songs: "Failed to terminate" in start() (app.launch() replacing a stuck copy);
  Folders/Playlists: query timeouts. Intel remains the bottleneck.
- Real: Folders layout menu showed a blank "✓" row (button label had a Label plus a
  separate checkmark Image; LumiMenu made it its own row). Same in Songs' sort menu.
  Fixed: one Label whose icon is the checkmark when chosen.
- Real: three-column folder tiles ran together. The tile bitmap carries a 20 pt shadow
  margin; right after a layout change the old-size bitmap showed with an unscaled
  margin. Fixed: margin scaled to the side it was drawn for; the decorative image is
  hidden from accessibility so its shadow doesn't widen the link frame (the sweep's
  16% overlap).
- Noise, sweep taught: refresh (arrow.clockwise) changing nothing; Library tab chips
  (libraryTab.*) switch pages without Back, the sweep now returns via its own chip.

## Revamp run 50980162580 (2026-12-22, 8a6c9a29)
- Verified: Neon Harbor shows its initial "N" (Deezer silhouette skipped); Profile scrolled
  keeps "Listening" below the bar (bar background back after the banner).
- Artists, Folders, Profile passed; Home (seed wait) and Songs (Two columns query) timed
  out again on Intel. Home's revamp was captured in run 50917840540 and the sweeps' shots.
- Holding new Intel jobs until Nyxframe's release build is done (agreed with that session).

## Tabs sweep 50962857961 (2026-12-22, e57500bb) — triage
- Profile: "Showcase" heading under the clock when scrolled: already fixed in 8a6c9a29
  (bar background after the banner), seen fixed in revamp run 50980162580.
- Noise, sweep taught (selection now part of what it compares; "Synced/Syncing" text
  ignored; profile.jump.* are scroll-only; pressing the already-chosen option isn't dead):
  Profile Week/Month/Year/All and jump bar, Playing photo.fill (already on), Settings
  menus that "couldn't reach U, UI Test…, Synced 0 sec ago".
- Cloud quick-menu pages "nothing brought cloud back": the pages have the system Back;
  likely Intel slowness (Back animation longer than the 2 s wait). Recheck on a faster pool.
- [ ] Lumi Pure switch "didn't change": code path looks right (binding writes the core
      setting); the advanced-sound sweep stopped after 3 presses on Intel. Recheck.
- [ ] Playing "Artwork style: Prism Bloom" chip "changed nothing": recheck (should open
      the style menu).
- Sign out "couldn't reach Log Out": the sign-out test ran after the Settings test timed
  out; recheck.
- macos-26 (arm) also not acquired: all arm pools full. Holding Intel dispatches until
  the Nyxframe session's release build is done (agreed 2026-12-22 ~07:00 UTC).

## Playback run 51000840499 (2026-12-22, bc62fe5d) — Home still too slow
- Same timeout at the first Home query (one accessibility snapshot of Home ~60 s on Intel).
- Changed: the playback check now starts on Now Playing (`-selected_tab 1`, screenshot
  mode's seeded paused track) and presses its Play; Home's Shuffle All is covered by the
  library sweep instead. Ends by pausing with Now Playing's own button.

## Revamp run 51000845687 (2026-12-22, bc62fe5d) — first full Home set
- Home 60–63 captured (retry pass): hero, quick actions, Made For You, Jump Back In,
  Recently Played, On Repeat, Top Artists all render.
- Profile showed the signed-out page: the test login hit "error sending request" at launch
  (simulator network not up yet) and never retried. Fixed: signInTestAccount retries 5×.
- Home showed Focus Flow / Late Night Drive twice ("Show all 16"): every fresh simulator
  created the demo playlists before the test account's sync pulled its copies, then
  pushed them (11 on the server). Fixed: seeding waits for sign-in + first sync; removed
  the 9 extra copies from the test account (kept the oldest of each).
- App: "Forgotten" mix with 0 songs showed as a card. Fixed: empty mixes are left off
  (and the shelf hides if all are empty; re-checked when songs/favourites change).
- Songs: some rows still had placeholder art in the scrolled shot: artwork still loading
  on Intel (noise).

## Library sweep 51000830591 (2026-12-22, bc62fe5d) — triage
- Albums/Artists/Folders: no findings before stopping (Songs test hit the query timeout
  after 21 min). Home: no presses (Home's tree too slow on Intel).
- Playlists, 8 "dead": noise. A tab-chip press scrolled the chip row and the page ended
  on Moods; the sweep kept pressing Playlists-page nodes that were no longer there.
  [x] Sweep: Library tab chips are now handled before menu detection (they were read as
      menus, so the return-to-own-tab step never ran).
- Songs "shuffle changed nothing": the earlier checkmark.circle press left Songs in
  select mode (read as a menu, not undone). [ ] Recheck; undo select mode after.
- Seen in passing (not a revamp screen): Moods shows "Analyzing…" twice (header pill
  and row) while mood analysis runs.
- Revamp screenshots rerun 51020054096 was never acquired (Intel capacity too, with only
  4 Lumisound jobs running); redispatched as 51025543765.

## Toolbox run 51008504258 (2026-12-22, bc62fe5d) — failed before any shot
- Both tries timed out reading Home (seeding waited on Home's "Recently Added").
  Changed: seeding launches on Now Playing and waits for its Play button (the seeded
  paused track); each tool sheet opens over Now Playing instead of Home.

## Playback run 51014025320 (2026-12-22, 31fee182) — first pass, 3 findings
- Play, position moving, Pause/Play, Next, seek near the end and auto-advance all
  worked (After Hours → Big Sky Radio → Blue Room).
- "Previous didn't go back": noise. The two taps landed seconds apart on Intel, so the
  second restarted the track again. Now one double tap.
- Dynamic Island / Lock Screen showed no Live Activity: the app started it (event log:
  live_activity_started) and the system dismissed it within seconds, every time. The CI
  app is unsigned and Intel's linker doesn't ad-hoc sign, so the widget extension can't
  load. Workflow now ad-hoc signs the built app + extensions (App Group) before testing.
  [ ] Recheck the island and Lock Screen on the next playback run.
- "back in the app" shot was still blurred (privacy blur while returning): shot taken
  too early; recheck.

## Tabs sweep 51000835681 (2026-12-22, bc62fe5d) — triage
- Account showed "Session expired. Please sign in again." while signed in: REAL. A
  request sent before a new sign-in got a 401; the session correctly stayed, but the
  error still landed in the Library sync row. Fixed: core `unauthorized_retry_with_current`
  + the request is sent once more with the current token.
- Lumi Pure / True-peak "didn't change": the first presses on the page just opened, the
  next two switches flipped and back fine. Sweep now presses a switch twice before
  reporting. [ ] Recheck.
- Playing "photo.fill" dead: pressing the mode already shown. App fix: the Artwork /
  Lyrics buttons now have names and the selected trait (VoiceOver), so the sweep skips it.
- Playing "Artwork style: Prism Bloom" dead: noise (lyrics mode, pressed before it, hides
  the chip).
- Profile "Week/Month/Year/All overlaps –": accessibility frames of the stat dashes; the
  screenshot shows no overlap. Noise. (Stats read "–" for the month: test account has no
  plays logged this month on the server yet.)
- Settings "Settings overlaps 20 members": content scrolled under the iOS 26 soft edge
  of the bar. Noise. "Join the server" opened Safari (left the app): not dead.
- Cloud "SoundCloud" dead: switched to SoundCloud whose trending is empty like YouTube's
  (same text). Noise.
- Sign out "couldn't reach Log Out": Log Out lives in Account → Security. Sweep now opens
  Security first.
- Toolbox / Sound Options tests hit the Intel query timeout before pressing anything.

## Playback run 51033773274 (2026-12-22, a5779cd8) — rerun with ad-hoc signing
- Ad-hoc signing worked (app + widget + share extension signed with the App Group), but
  the app still logged "App Group folder unavailable" and the system dismissed every Live
  Activity (dismissed_by_system 2): the simulator grants only entitlements linked into the
  binary at build time. Workflow now builds "Sign to Run Locally" (CODE_SIGN_IDENTITY=-)
  and falls back to unsigned if that fails. [ ] Recheck island + Lock Screen.
- Island/Lock Screen also looked for the whole Now Playing label ("…, Lumisound Audio
  Engine, MP3"): now only the title.
- Previous double tap: faster than the restart lands (position still > 4 s), so it
  restarted twice; the app never logged a Previous. Now one press, passing if it goes
  back a track or restarts the current one (position lower than just before).

## Toolbox run 51027630249 (2026-12-22, 0c5b991b) — first full set, passed
- All 21 tool screens captured (30 shots). Toolbox, Download Center, Saved Queues,
  Vault, Tag Editor, Flow Sort, Playlist History, Party, Tracklist, Offload, Radar,
  EQ Studio, LumiBoost 2.0, Engine, Download Settings, Close friends, Sync Center: fine.
- Lumisound Audio (conversion) and Sound Options: the first shot was Now Playing (sheet
  not up yet after 5 s; the scrolled shot shows them). Wait raised to 10 s.
- Filter Library still "Reading your library…" at the shot: slow on Intel (noise).
- Explore "Couldn't load": charts come straight from YouTube Music on the device; GitHub's
  data-centre Macs are likely refused. Not a revamp screen. [ ] Check on a device; a
  "Try again" button on that empty state would help.

## Revamp run 51027654984 (2026-12-22, 4686e154) — Home/Artists/Folders/Profile good
- Home: playlists once each ("Show all 9" after removing the duplicates), Forgotten mix
  now has a song so it shows. Profile signed in as the test account.
- Songs test hit the Intel query timeout again (shots from the earlier attempt are fine).
- Profile "Your listening" showed "–": the server has the numbers (97 plays this month),
  the card loads when scrolled into view and the shot came 2 s later. Card now shows "…"
  while loading (so a failure is distinguishable) and the shot waits 10 s. [ ] Recheck.

## Library sweep 51033442473 (2026-12-22, a189235d) — one REAL crash
- CRASH (open): EXC_BAD_ACCESS 7 s after a launch (11:40:20), main thread:
  AudioPlayerManager.init → configureEqualizer → AVAudioUnitEQFilterParameters
  setFilterType → AUInterfaceBaseV3::SetParameter (null parameter tree, AUAudioUnitV2Bridge).
  1 crash in ~10 runs today (none in the other 8). All engine observers are main-queue, so
  no race found in our code; may be an Intel-simulator AU bug. Not fixed: needs a look
  at device crash reports before changing launch audio setup. [ ] Investigate; option:
  build the legacy AVAudioEngine graph (EQ included) only when it is first used, since
  playback goes through the Rust engine. [x] Done after the 2nd crash (below).
- After that crash the app was back without screenshot mode (Lumen edition, its welcome
  sheet and the account prompt): the 37 Home "overlap" findings and "Sheet Grabber, no
  way back" are all that sheet. Noise from the crash.
- Home Quick Access showed Late Night Drive / Focus Flow twice: copies made at 10:09 by
  runs still on the old seeding code; removed again (server has one of each).
- Folders "overlap" 16% between tiles and with the chip bar: the screenshots show no
  overlap (accessibility frames incl. the expand chevron; page 2/3 tiles scrolled under
  the pinned header). Noise.
- Songs "shuffle changed nothing": [ ] still to recheck (select mode left on).

## Playback run 51047400254 (2026-12-22, 88af45ce) — signed build
- "Sign to Run Locally" build worked (no fallback); "App Group unavailable" is gone and the
  Live Activity now lived 3+ minutes (started 12:34:03, dismissed_by_system 12:37:26 once
  the app was in the background).
- Dynamic Island expanded shows an EMPTY black island; no compact pill on the Home Screen;
  no card on the Lock Screen. No crash report for LumisoundWidget (the workflow collects
  Lumisound*). The extension doesn't draw on the Intel simulator. [ ] Confirm on a device;
  if it draws there, mark the island/Lock Screen checks informational on Intel CI.
- Previous: "no change (7s -> 7s)"; the app logs nothing for Previous, so the restart and
  a dead press look the same here. Added "Skip previous" log lines (restart / back) to
  settle it next run. [ ] Recheck in the app log.

## Revamp run 51051126343 (2026-12-22, 076e0581) — REAL: core had no session
- Home, Songs (from the first attempt), Artists, Folders, Profile all captured and fine.
- Profile "Your listening" now showed "–" (= finished, failed) after 10 s: the core's
  bridge session (base, key, account token) was only handed over while StreamingService
  built a request, so after a fresh sign-in every core-side social call (stats,
  guestbook, …) went out with no session → Unauthorized → nothing. Fixed: the session is
  pushed at launch and whenever the sign-in token changes (cleared on sign-out).
  Type-checked + run against the bindings on Linux. [ ] Recheck the numbers on Profile.

## Tabs sweep 51047129172 (2026-12-22, 15329bdc)
- Lumi Pure / True-peak: no finding now (pressed twice) — fine.
- Profile Week/Year/All "dead" + "–": the core-session bug fixed in 7d95c85c.
- Sign out: reached Account → Security → Log Out and the confirmation showed, but the
  sweep re-read the page button after tapping (matched the dialog's Log Out) and ruled
  it out. Sweep now keeps the page button's position from before the tap.
- App: on iOS 26 the confirmation is a popover and it pointed at the stats card (dialog
  was attached to the whole page). Now attached to the Log Out button (both account
  pages).
- Queue: "Big Sky Radio" under the bar overlaps/dead: the Earlier row scrolled under the
  soft-edge nav bar, not pressable there. Noise.
- Playing "Prism Bloom" dead: the lyrics press before it hides the chip. Noise.
- Cloud SoundCloud / "(75)", Settings "Join the server" / overlap: noise as before.
- Toolbox / Sound Options: Intel query timeouts before any press.

## Library sweep 51057285009 + playback 51060857259 (2026-12-22)
- 2nd launch crash: SIGABRT, AudioPlayerManager.init → configureEngine →
  engine.mainMixerNode → AURemoteIO::Initialize → _ReportRPCTimeout (audio server RPC
  timed out). Same place as the first (both in building the system-engine graph in init).
  Fixed: the graph is built on first use (`ensureLegacyGraph()` before system-engine
  scheduling, engine start and the visualizer tap; applies EQ/effects after building).
  [ ] Recheck: no crash; a system-engine track (stream / non-Rust file) still plays with EQ.
- Playback: Previous now passes ("restarted 11s -> 7s"). Only the Live Activity checks
  remain (extension draws nothing on the Intel simulator; asked the user about devices).
- Library: Home/Playlists/Songs hit the Intel query timeouts; Folders 16% frame overlap
  is noise (as before).

## Live Activity on CI (decided 2026-12-22)
- The user confirmed the Live Activity shows on the Lock Screen of their iPhone (they have
  no Dynamic Island device). On CI's Intel simulator it starts but is never drawn, so the
  playback check now writes "not drawn" to the report's `notes` instead of a finding. If a
  card does show, the Next / Pause / resume checks on it still count as findings.

## Playback run 51079735811 (2026-12-22, 413c84b2) — passed
- Live Activity now reported as two notes (not drawn on the CI simulator), no findings.
- Previous: restarted (55s -> 5s). Next, Pause, shuffle, repeat, seek-to-end all fine.
- "Play didn't start playback": it did (position 19s -> 79s); the Pause label came after
  the 10 s wait during 1-2 s main-thread stalls. Only the Lumisound engine loaded tracks
  (no system-engine graph built). Wait raised to 20 s.
- Library sweep: refused by GitHub 4× (Intel capacity: 3 jobs at a time); started again
  once the playback run freed a Mac (51099711874).

## Revamp run 51077168952 (2026-12-22, 07afaa59)
- Profile listening tiles still "–" after the core-session fix. Real cause: the Rust core
  sent the shared app key as `Authorization: Bearer` + the account in `X-Account-Token`;
  `/api/profile2/*` (bridge `User` extractor) reads only the bearer, so it answered
  "Invalid or expired token". Same request with the account token as bearer returned
  plays 157 / 8 artists. Fixed in rust/core/src/bridge.rs `headers()` (account token is
  the bearer when signed in; key-only routes accept it too). [ ] Recheck Profile shots.
- Server-side option (not done, needs a bridge deploy = user's call): let the `User`
  extractor accept `X-Account-Token` when the bearer is the app key, so already
  released builds get stats too.
- Home: passed on retry (first try "Failed to get screenshot: Timed out"). Songs: snapshot
  timeouts both tries (Intel CI; old shots fine). Artists: passed, then "failed to
  terminate" on the retry pass (Intel). Folders + Profile pass. Screens look right.

## Tabs sweep 51073195506 (2026-12-22, 07afaa59) — 3 h, no new app bugs
- Sign out: passed end to end (Account → Security → Log Out → confirm).
- Profile "Week/Month/Year/All overlaps –": the tiles were still "–" (stats refused, fixed
  in 0595657f); nothing overlaps in the shot. [ ] Recheck once the tiles show numbers.
- Queue row 1 "back"/"dead" + page-2 overlaps: pressing an Up Next row plays it (queue
  reorders), and rows scroll under the pinned "Up Next" header. Noise.
- Settings "Join the server" opened Safari (◂ Safari in the next shot): not dead. Title
  over the scrolled Discord card: soft-edge nav bar. Noise.
- Cloud SoundCloud: chip switches, both sources' trending is empty. Noise (as before).
- Playing page 2: AirPlay (no route picker in the simulator) noise; A–B Repeat expands
  below the visible area. [ ] Save (playlist menu) and Customize (sheet) showed nothing
  right after the Share sheet closed: new this run, likely a presentation still closing
  on the slow Intel sim. Recheck next tabs run before treating as a bug.
- Toolbox / Sound Options: Intel snapshot timeouts again before any press.

## Revamp run 51178389390 (2026-12-22, c307a3cf, Intel) — passed, all 5 screens
- Profile listening tiles show numbers (15 min / 164 plays / 8 artists / 1 day + top
  artists): the stats fix (core bearer 0595657f + bridge b9152fc7) works. [x]
- Home, Songs (list + 2-column), Artists, Folders quick menu, Profile all look right; each
  demo playlist once in Quick Access.
- Songs 2-column: lower cards still drawing artwork when shot (Big Sky Radio showed the
  note placeholder; list view has its art). Lazy loading on the slow sim; watch next run.

## Library sweep 51178410981 (2026-12-22, c307a3cf, Intel)
- No crash (the launch fix holds). Home "failed to get launch progress", Playlists and
  Songs snapshot timeouts: Intel simulator. Albums/Artists incomplete for the same reason.
- Real: in select mode the "N selected" action bar sat behind the floating tab bar (the
  tab-bar room is kept by MiniPlayerBar, which select mode swaps out). Fixed with
  `clearsFloatingTabBar()` on the Library and folder selection bars. [ ] Recheck.
- Songs "shuffle changed nothing" in select mode: it did shuffle (the playing highlight
  left After Hours); noise.

## Round on 8ee7336f (2026-12-23, Intel)
- Revamp 51211707273: Home/Songs/Artists/Profile passed, Folders snapshot timeout (passed
  the round before); rerun on the same commit.
- Library sweep 51211721024: select-mode bar now above the tab bar (fix confirmed in the
  shot). Songs completed: 23 findings, all noise: rows/tiles scrolled under the pinned
  header (overlaps), Big Sky Radio did play, the 3-column switch changes in place. The
  run's failure ("nothing brought songs back") came from tapping a tile half-hidden
  under the chip row: the tap opened Genres. Sweep now skips elements whose tap point is
  covered by another control (`covered`). No crash.
- Playback 51223507192: passed, 0 findings (Live Activity notes only).
- Tabs 51221998472: sign out passed; Toolbox + Sound Options snapshot timeouts (Intel).
  Profile tiles show 16 min / 209 plays / 8 / 2 days; "Week overlaps 16" not visible in
  the shot (noise). Cloud: YouTube trending loaded; overlaps = rows under the pinned
  header, row presses start playback (noise). Queue/Settings/AirPlay/A–B: noise as before.
- [ ] OPEN (3rd run in a row, same order): Listen Together → its Close tapped ("back") →
  Share press showed Listen Together still open → Save (playlist menu) and Customize
  (sheet) did nothing. Possibly the Listen Together sheet doesn't close on its first
  Close, blocking the next presentations. Check on a device: open Listen Together, Close,
  then Save / Customize on Now Playing.

## Round on 5bfe8753 (2026-12-24, Intel; first Mac in ~23 h)
- Tabs 51498553100: sign out passed; Toolbox + Sound Options snapshot timeouts again, and
  Cloud / Now Playing / Advanced Sound stopped early on the same timeouts. 14 findings,
  all noise:
  - Profile "Week/Month/Year/All overlaps 18/222/8/3": frames read mid-animation, the
    shot shows the chips and tiles apart (stats 18 min / 222 plays / 8 / 3 days).
  - Queue: a row press plays that song (the list changes), rows under the pinned
    "Up Next" header (overlaps). Settings: "Join the server" opened Safari (the shot shows
    "◀ Safari"); the inline title over the scrolled Discord card.
  - Advanced Sound "Remember per output didn't change": pressing "Turn on" (Follow each
    track's note) removed the note and moved the switch up 35 pt, so the sweep pressed
    its old spot. Now Playing "Artwork style changed nothing": the lyrics button before it
    swaps the artwork (and its pill) out. Sweep fix: each control is looked up again just
    before its press and skipped if it has gone (`pressAndReturn`). Type-checked on Linux
    against XCTest stubs.
- Listen Together (OPEN item above): this time Close shut it ("opened, back by back") and
  the next press (sleep timer) opened fine. Still worth the device check.
- Test builds show "Lumisound 1.9.0.37" (project.yml); release-ios.yml stamps the real
  version, so not an app issue.
