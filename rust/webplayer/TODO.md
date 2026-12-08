# rust/webplayer — to do

Web Player (Rust → WASM). The bridge serves it at `/web` and embeds the built files from
`bridge/static/webplayer/`. Build from `rust/`: `sh webplayer/build.sh`.

## Done (2026-12-07)
- Password + 2FA sign-in, cloud library, playlists, search, shuffle, queue, stream tickets
  (`/user/music/web-stream`, locked files served as plain cached copies), artwork, MediaSession, Space key.

## Ideas
- Passkey sign-in (the bridge already has passkeys).
- Lyrics panel, crossfade between tracks, keyboard shortcuts for next/previous.
