# Views/Toolbox — to do

Thin SwiftUI screens for the 2026-12-07 feature set; all logic is in the Rust core (see
`../../../../../TASKS-2026-12-07-features.md` and `ios/TODO.md`).

## Open
- Saved Queues: rename (core `queue_rename`).
- Private Vault: playlists (core `vault_set_playlist` / `vault_playlist_contains`).
- Other Versions: start the other version at the same point (needs a core switch-point API).
- Tag editor: retag the cloud copy too.
- These views were only parsed on Linux; the first CI Xcode build is their type-check.
