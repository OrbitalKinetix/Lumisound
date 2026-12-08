#!/bin/sh
# Builds the Web Player's WASM into bridge/static/webplayer/ (the bridge
# embeds it and serves it at /web). Run from rust/ with the wasm32 target
# and wasm-bindgen-cli 0.2.100.
set -e
cargo build --release --target wasm32-unknown-unknown -p lumi-webplayer
wasm-bindgen --target web --no-typescript --out-dir bridge/static/webplayer "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/lumi_webplayer.wasm"
ls -la bridge/static/webplayer
