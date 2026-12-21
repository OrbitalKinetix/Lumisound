# Lumisound/UITests — to do

## 2026-12-21 (branch `revamp-library-profile-2026-12-21`)
- [x] InteractionSweepTests.swift: SweepLibraryTests (Home, Songs, Artists, Albums, Folders, Playlists) and
      SweepTabsTests (Playing, Queue, Cloud, Friends, Profile, Settings, Advanced Sound, Toolbox, Log Out last).
      Findings: crash, error, back, dead, toggle, overlap, cutoff → "<screen> sweep.json" + screenshots (SWEEP_DIR)
- [x] ScreenshotTests: `testCaptureRevampScreens` (60–73); seed wait now on `home.nowStrip` (the old "Paused" card is gone)
- [ ] Sweep signs in only when LUMI_TEST_USER / LUMI_TEST_PASSWORD secrets exist (admin test account still to be made)
- [ ] Tune the `dead` check after the first run (buttons that change only audio count as dead today)
