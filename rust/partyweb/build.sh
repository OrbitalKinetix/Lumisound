#!/bin/sh
# Builds the /party/<code> guest page's WASM into bridge/static/partyweb/
# (the bridge embeds it). Run from rust/ with the wasm32 target and
# wasm-bindgen-cli 0.2.100.
set -e
cargo build --release --target wasm32-unknown-unknown -p lumi-partyweb
wasm-bindgen --target web --no-typescript --out-dir bridge/static/partyweb "${CARGO_TARGET_DIR:-target}/wasm32-unknown-unknown/release/lumi_partyweb.wasm"
ls -la bridge/static/partyweb
