# rust/partyweb — to do

Party Requests guest page (Rust → WASM, wasm-bindgen + web-sys). The bridge serves it at
`/party/{code}` and embeds the built files from `bridge/static/partyweb/`.

Build (from `rust/`, wasm32 target + wasm-bindgen-cli 0.2.100): `sh partyweb/build.sh`.

## Done (2026-12-07)
- Guest key in localStorage, search (only songs the bridge's own search offered can be requested),
  request, queue refresh every 15 s, now playing.

## Ideas
- Show the guest's own requests with their status (accepted / declined).
- Vote on queued requests.
