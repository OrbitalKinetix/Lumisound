# Views/Toolbox — to do

## 2026-12-18
- [x] SoundStudioViews.swift: EQStudioView, StudioCurve, StudioBandRow, SweepMeasureView, LumiBoost2View, LumiEngineView, SoundPlus glue
- [x] SocialSyncViews.swift: EQGalleryView, ProfilePlusView, RewindView, ProfileQRView, CloseFriendsView, SocialPlusView, SyncCenterView, DownloadsPlusView
- [x] Toolbox: Sound card, Friends & account card, Download Settings link
- [ ] Spectrum behind the EQ curve (E5); band drag handles on the curve itself
- [ ] Moments markers on the scrubber, Listen Along button on a friend's presence, Handoff prompt on launch


Thin SwiftUI screens for the 2026-12-07 feature set; all logic is in the Rust core (see
`../../../../../TASKS-2026-12-07-features.md` and `ios/TODO.md`).

## Done (2026-12-08, second round)
- Saved Queues: Rename in the long-press menu (core `queue_rename`).
- Private Vault: Playlists card (move in / take out; hidden playlists live in `VaultPlaylists.swift`).
- Other Versions: switching while playing starts at the same point (core `version_switch_to`) and keeps the queue.
- Tag editor: "Also update the Cloud Library copy" (core `tags_write_cloud` → bridge PATCH /user/music/tags).
- Conversion: Keep originals for (0/3/7/14/30 days), Originals kept with Restore / delete / delete all.
- `ToolboxPage` (SongToolsSheet.swift): opens one screen by name for the screenshot workflow.

## Open
- These views were only parsed on Linux; the CI Xcode build is their type-check.
- Look at the `tests: toolbox` screenshots (branch `screenshots`) after each redesign.
