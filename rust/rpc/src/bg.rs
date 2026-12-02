//! `lumisound-discord-rpc-bg`: the same Rich Presence program without a
//! console window (Windows' autostart task runs this one; a console
//! program opened a window at every log-on). Logs to rpc.log beside
//! config.json.
#![cfg_attr(windows, windows_subsystem = "windows")]

#[allow(dead_code)]
#[path = "main.rs"]
mod app;

fn main() {
    app::run_background();
}

// The shared modules name crate-root items (`crate::log`, `crate::login`...):
// in this binary they live in `app`.
#[allow(unused_imports)]
pub(crate) use app::{default_config_path, fit_text, log, login, write_config, DEFAULT_BRIDGE_URL, VERSION};
