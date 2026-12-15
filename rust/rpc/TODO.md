# rust/rpc — to do

Discord Rich Presence daemon (`lumisound-discord-rpc`). History: [`RUST-PORT.md`](../../RUST-PORT.md).

## Done (2026-12-02) — v2.4.1: status line flipping between the app's name and the song
- [x] Cause in the daemon (all OSes): one refused card turned `status_display_type`/`details_url` off
      until restart, so the status said "Lumisound IOS (Shared Server)" instead of the song until the
      next restart, then back. Now (`RichFields`) a refusal costs only that card; 3 refusals in a row (card
      taken without them each time) turn them off for that connection only; every new connection
      starts with them on.
- [x] v2.4.0's CI failed on all 3 OSes: the -bg binary (src/bg.rs includes main.rs as `app`) didn't
      re-export `fit_text` for ipc.rs's test. Run `cargo test -p lumisound-rpc` (both bins), not `--bin`.
- [ ] Serein never forwards `status_display_type` (checked 912dba1, 2026-12-01): with Serein the status
      always shows the Discord app's name. Needs a Serein change (ActivityFields → Activity → gateway).

## Done (2026-12-02) — v2.4.0: third-party Discord clients (Serein)
- [x] Serein (native Rust client, github.com/ViceVerse-cz/Serein) serves the same `discord-ipc-N` socket
      once its Settings → activity sharing is on (off by default). Differences handled: text fields are
      limited to 128 **bytes** there (Discord: 128 characters), so `fit_text` cuts at 128 bytes on a char
      boundary (a Japanese title keeps ~42 chars instead of the whole card being refused); only `https`
      artwork ≤ 1024 bytes is proxied (else the app's logo asset); buttons / `status_display_type` /
      `details_url` are silently dropped, not refused. Serein drops the connection (no ERROR) when a card
      fails its checks, so the reconnect delay now only resets after a card is taken (1 s → 30 s).
- [x] Socket search also covers every Flatpak client folder (`$XDG_RUNTIME_DIR/app/*/discord-ipc-N`).
- [x] 15 s read/write timeout on the socket: Serein looks the application up online before replying.
- [x] Live check: `LUMI_RPC_LIVE_CLIENT_ID=<app id> cargo test -p lumisound-rpc live_client_takes_a_card -- --ignored`
      passed against Serein 1.0.0-nightly.20261201. Installed in ~/.local/bin on the PC (service restarted).

## Done (2026-11-30) — v2.3.0: zips, setup code, Windows without a console
- [x] Setup by code: the app (Settings > Discord on your computer) shows an 8-character code (bridge
      `POST /user/rpc/setup-code`, 15 min, single use); the program trades it at `POST /rpc/setup/redeem` for
      its 365-day token. Password sign-in still works (Enter at the code prompt); `login --code CODE`
- [x] Double-clicking it (no config yet) runs `setup`: code, copy itself to a permanent place
      (`%LOCALAPPDATA%\Programs\Lumisound RPC` / `~/.local/bin`; a zip opened in Explorer runs from a temp
      dir), register autostart, start, "press Enter to close"
- [x] Windows: autostart runs `lumisound-discord-rpc-bg.exe` (GUI subsystem, src/bg.rs, same code): no
      console window at every log-on any more; logs to `%APPDATA%\lumisound-discord-rpc\rpc.log`
- [x] CI (release-rpc.yml): tests + smoke test on Windows/Linux/macOS, checks the bg exe's PE subsystem,
      zips `Lumisound-RPC-Windows.zip` / `-Linux.zip` / `-macOS.zip` with a README; old bare binaries kept
- [ ] Tag rpc/v2.3.0 once Actions are on for OrbitalKinetix/Lumisound; try the zip on a real Windows PC

## Done (2026-11-16) — v2.2.0
- Live updates: `src/live.rs` listens on the bridge's `/ws/live` (same session token) for
  `playback_state` events, which the bridge sends when the phone's state visibly changes (track,
  play/pause, seek > 2 s, art/engine text). The card updates at once; HTTP polling drops to every 30 s
  (keeps `updated_at` fresh, catches misses) and goes back to `poll_interval_seconds` while the socket is
  down. Pings every 25 s, reconnect with backoff (2 s → 60 s), stops on close code 4401 (revoked).
- Discord card: `status_display_type` (member list shows "Listening to <song>"; config `status_display`
  = "title" | "artist" | "app") and `details_url` (title links to the track). If Discord answers ERROR
  the card is re-sent without them for the rest of the session (`discord_new_fields: false` forces it).
- SET_ACTIVITY replies are matched by nonce and errors reported; Discord's socket is retried with
  backoff (1 s → 30 s) instead of scanning every candidate path each second.
- `--version`; daily check for a newer `rpc/v*` release (`check_updates: false` turns it off).
- The app's engine line now carries LMS3 bitrate and "Premium" (card's third line).
- Own version (2.2.0) instead of the workspace's.

## Done (2026-11-11)
- Third card line (`large_text`) shows engine/format/BPM instead of repeating the title.
- YouTube art goes through the bridge's `/api/rp-art/yt/` copy so 16:9 frames aren't cropped to the middle.
- Start + end timestamps (ms): Discord draws the progress bar for the Listening card.
- Re-sends immediately on any text/art change or a seek (> 1.5 s jump); refresh every ~13.5 s otherwise.

## Done (2.4.3, 2026-12-08)
- Mix chapters: when the playback state has `chapter`, it is the card's main line and the second line is
  "from <mix> · <artist>" (test in `activity_shape`).

## Open
- 2026-11-19: running daemon is v2.2.0 (= latest rpc release; later commits only added `install`).
  Both Discord applications (owner's own client id: asset `lumisound_logo`; shared default: asset
  `lumisound`) and their app icons still show the OLD "S" logo, uploaded June/August — the
  sound-eclipse icon (2026-11-13) was never uploaded (Developer Portal only; no API). The default
  app also has no `playpause-small` asset although the bridge sends that key. Owner's
  ios_discord_rpc_config row has a custom client id with empty large/small images, so it gets no
  fallback logo or small icon at all.
- `state_url` (artist link) once playback state carries an artist URL.
- Windows/macOS: live socket verified on Linux only (same rustls/tungstenite code on all three).
- [ ] (next build slot, 2026-12-02) Update check asks the bridge's public `/rpc/latest` (mirror links) instead of
      the GitHub API, which fails once the repo is private; the log names this OS's hosthub-mirror zip. Test:
      `update_check_reads_the_bridge_and_links_the_mirror`. Needs a version bump (2.4.2) for auto-release:
      coordinate with the session working on rust/rpc.

## 2026-12-15 — OpenRC (2.4.4)
- [x] `install`/`setup`/`uninstall` on Linux pick OpenRC (`/run/openrc`, no systemd) or systemd; `LUMISOUND_RPC_INIT` overrides.
- [x] OpenRC: user service `~/.config/rc/init.d/lumisound-discord-rpc` (supervise-daemon, respawn 15 s, max 10 per 10 min, nice 10), `rc-update --user add … default`, log `~/.local/state/lumisound-discord-rpc.log` (rolled at 5 MB).
- [x] Set up on the Gentoo PC; Hyprland's keep-alive loop for it removed.
- [ ] The host-side YouTube cookie refresh is still systemd-only (`~/.config/systemd/user/lumisound-youtube-cookies-refresh.*`): give it an OpenRC/cron equivalent.

