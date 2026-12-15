# rust/tools — host-side tools

| Crate | Binary | Replaces | Run |
|---|---|---|---|
| `cookies` | `lumisound-refresh-cookies` | `ios-bridge/refresh_youtube_cookies.sh` | `cargo install --path rust/tools/cookies --root ~/.local`, then the systemd user units in `ios-bridge/`, or on OpenRC `ios-bridge/openrc/lumisound-youtube-cookies-refresh` (runs `--watch`: one ~2 MB process for the 6 h timer + the stale-jar trigger). Needs yt-dlp (nightly) on the host |
| `branding` | `lumisound-branding` | `ios/Branding/make_icon.py` + `render.sh` | `cargo run --release -p lumisound-branding` (`--svg-only` for just the SVGs) |

## To do
- [x] Cookie refresher installed 2026-11-23 (~/.local/bin, user units enabled, env
      ~/.config/lumisound-youtube-cookies.env). Drop a fresh `cookies.txt` export in ~/Downloads when the
      admin page or the alert says the shared jar is walled.
- [ ] Re-render the icons only when the design changes (the committed PNGs are current).
- [x] 2026-12-15: `--watch` mode + OpenRC user service (Gentoo PC); host yt-dlp is the nightly in ~/.local/bin, updated daily by cron (`yt-dlp --update-to nightly`).
