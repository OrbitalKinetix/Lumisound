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
