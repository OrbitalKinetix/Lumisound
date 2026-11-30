#!/bin/sh
# Builds the /app-auth page's WASM into bridge/static/authweb/ (the bridge
# embeds it). Run from rust/ in the swarmpanel-rs-builder image (wasm32
# target + wasm-bindgen 0.2.100).
set -e
cargo build --release --target wasm32-unknown-unknown -p lumi-authweb
wasm-bindgen --target web --no-typescript --out-dir bridge/static/authweb target/wasm32-unknown-unknown/release/lumi_authweb.wasm
ls -la bridge/static/authweb
