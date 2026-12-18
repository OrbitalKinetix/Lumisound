//! The Lumisound system, 2026-12-18 (L1–L15). Ties the engine to the
//! device budget (`devprofile`) and adds the pieces around playback:
//!
//! * L3/L9 decode lead and resampler tier by device: `engine::deck` reads
//!   the budget when a track opens.
//! * L4 engine HUD (`engine_hud`): load, underruns, rate, buffer, decode
//!   speed, the tier and why it is throttled — one line each.
//! * L5 album-aware leveling (`album_leveling`): an album played in order
//!   keeps its quiet and loud songs as mastered.
//! * L10 self-repair (`lms_verify`): Lumisound Audio files whose checksum no
//!   longer matches are listed for a fresh download.
//! * L11 Sound Profiles: every sound setting under one name, synced.
//! * L12 low-latency mode and L13 battery-aware chain (`chain_plan`).
//! * L15 watchdog (`watchdog_check`): a stalled or silent-while-playing
//!   engine is noticed and the app is told what to restart.

use crate::devprofile::{DeviceTier, DspQuality};
use crate::engine::health::EngineHealth;
use serde::{Deserialize, Serialize};

// ---- L4 HUD -----------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HudLine {
    pub label: String,
    pub value: String,
    /// "ok", "warn" or "bad".
    pub state: String,
}

#[uniffi::export]
pub fn engine_hud(health: EngineHealth) -> Vec<HudLine> {
    let b = crate::devprofile::device_budget();
    let c = crate::devprofile::device_class();
    let line = |l: &str, v: String, s: &str| HudLine { label: l.into(), value: v, state: s.into() };
    let load = health.callback_load_avg * 100.0;
    let peak = health.callback_load_max * 100.0;
    let mut v = vec![
        line("Output", format!("{} Hz · {} frames", health.sample_rate, health.buffer_frames), "ok"),
        line("Render load", format!("{load:.0}% (peak {peak:.0}%)"), if peak > 90.0 { "bad" } else if peak > 60.0 { "warn" } else { "ok" }),
        line("Dropouts", format!("{} ({:.0} ms)", health.underrun_events, health.underrun_ms), if health.underrun_events > 3 { "bad" } else if health.underrun_events > 0 { "warn" } else { "ok" }),
        line("Decoder", if health.decode_speed_min > 0.0 { format!("{:.0}× real time (slowest)", health.decode_speed_min) } else { "—".into() }, if health.decode_speed_min > 0.0 && health.decode_speed_min < 3.0 { "warn" } else { "ok" }),
        line("Clipped", format!("{} samples", health.clipped_samples), if health.clipped_samples > 0 { "warn" } else { "ok" }),
        line("Device", format!("{} · {:?}", c.chip, c.tier), "ok"),
        line("Quality", format!("{:?} · {}× true peak · {:.0} s lead", b.dsp_quality, b.limiter_oversample, (b.decode_ahead_secs / 2.0).clamp(1.5, 4.0)), if b.dsp_quality == DspQuality::Eco { "warn" } else { "ok" }),
    ];
    if !b.reasons.is_empty() {
        v.push(line("Saving power", b.reasons.join(", "), "warn"));
    }
    v
}

// ---- L5 album leveling ------------------------------------------------------------------------

/// Gain (dB) for every track of an album played in order: one gain for the
/// whole album (its loudest track reaches `target_lufs`), so a quiet
/// interlude stays quiet next to the single. Tracks with no measurement get
/// the album gain too. Clamped to ±12 dB.
#[uniffi::export]
pub fn album_leveling(track_lufs: Vec<Option<f32>>, target_lufs: f32) -> Vec<f32> {
    let loudest = track_lufs.iter().flatten().copied().filter(|l| l.is_finite()).fold(f32::NEG_INFINITY, f32::max);
    let g = if loudest.is_finite() { (target_lufs - loudest).clamp(-12.0, 12.0) } else { 0.0 };
    vec![g; track_lufs.len()]
}

/// Album leveling applies when the queue plays one album in its own order.
#[uniffi::export]
pub fn album_mode_applies(album_ids: Vec<Option<String>>, track_numbers: Vec<Option<u32>>, shuffled: bool) -> bool {
    if shuffled || album_ids.len() < 2 {
        return false;
    }
    let first = match album_ids.first() {
        Some(Some(a)) => a,
        _ => return false,
    };
    if !album_ids.iter().all(|a| a.as_ref() == Some(first)) {
        return false;
    }
    let n: Vec<u32> = track_numbers.iter().flatten().copied().collect();
    n.len() < 2 || n.windows(2).all(|w| w[1] > w[0])
}

// ---- L10 self-repair --------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VerifyReport {
    pub checked: u32,
    pub broken: Vec<String>,
    /// Stopped early: the phone needs its power (the rest is checked next time).
    pub deferred: u32,
}

/// Re-check Lumisound Audio files' checksums, at most `max_files` per run
/// and only when the device budget allows background analysis. Files that
/// fail are returned (the app re-downloads them through the Download Center).
#[uniffi::export]
pub fn lms_verify(paths: Vec<String>, max_files: u32) -> VerifyReport {
    let mut r = VerifyReport { checked: 0, broken: Vec::new(), deferred: 0 };
    let mut done: std::collections::HashMap<String, f64> = crate::store::load("lms_verified");
    let now = crate::store::now();
    let total = paths.len() as u32;
    for p in paths {
        if crate::devprofile::work_budget().analysis_workers == 0 || r.checked >= max_files.max(1) {
            break;
        }
        // Each file at most once a month.
        if done.get(&p).is_some_and(|t| now - t < 30.0 * 86_400.0) {
            continue;
        }
        let path = std::path::Path::new(&p);
        if !lumisound_media::lms3::is_lms3(path) {
            continue;
        }
        r.checked += 1;
        if lumisound_media::lms3::check_integrity(path) {
            done.insert(p, now);
        } else {
            done.remove(&p);
            r.broken.push(p);
        }
    }
    r.deferred = total.saturating_sub(r.checked + done.len() as u32).min(total);
    if done.len() > 50_000 {
        done.retain(|_, t| now - *t < 30.0 * 86_400.0);
    }
    crate::store::save("lms_verified", &done);
    r
}

/// Queue fresh downloads for damaged files (their source is stored inside
/// the file). Returns how many were queued; files with no known source
/// (imports) can't be repaired and are skipped.
#[uniffi::export]
pub fn lms_repair(paths: Vec<String>) -> u32 {
    let reqs: Vec<crate::dlcenter::DlRequest> = paths
        .iter()
        .filter_map(|p| {
            let m = lumisound_media::lms3::read_meta(std::path::Path::new(p))?;
            let id = m.youtube_id()?;
            Some(crate::dlcenter::DlRequest {
                kind: crate::dlcenter::DlKind::Upgrade,
                title: m.title.clone().unwrap_or_default(),
                artist: m.artist.clone().unwrap_or_default(),
                thumbnail_url: m.thumbnail.clone(),
                source: "youtube".into(),
                source_id: id,
                duration: 0.0,
                playlist_id: None,
                group: Some("Repair".into()),
            })
        })
        .collect();
    if reqs.is_empty() {
        return 0;
    }
    crate::dlcenter::dl_enqueue(reqs).len() as u32
}

// ---- L11 Sound Profiles -----------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SoundProfile {
    pub id: String,
    pub name: String,
    pub studio: crate::engine::studio::StudioSettings,
    /// LumiEQ / effects / everything else as the app stores it (JSON).
    pub app_json: String,
    pub boost_amount_db: f32,
    pub boost_shares: Vec<f32>,
    pub updated: f64,
}

#[uniffi::export]
pub fn sound_profiles() -> Vec<SoundProfile> {
    let mut v: Vec<SoundProfile> = crate::store::load("sound_profiles");
    v.sort_by_key(|p| p.name.to_lowercase());
    v
}

#[uniffi::export]
pub fn sound_profile_save(name: String, studio: crate::engine::studio::StudioSettings, app_json: String, boost_amount_db: f32, boost_shares: Vec<f32>) -> Option<SoundProfile> {
    let name: String = name.trim().chars().take(40).collect();
    if name.is_empty() || app_json.len() > 64 * 1024 || serde_json::from_str::<serde_json::Value>(&app_json).is_err() {
        return None;
    }
    let mut v: Vec<SoundProfile> = crate::store::load("sound_profiles");
    let id = v.iter().find(|p| p.name.eq_ignore_ascii_case(&name)).map(|p| p.id.clone()).unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    v.retain(|p| p.id != id);
    let p = SoundProfile { id: id.clone(), name, studio, app_json, boost_amount_db: boost_amount_db.clamp(0.0, 12.0), boost_shares: boost_shares.into_iter().take(5).collect(), updated: crate::store::now() };
    v.push(p.clone());
    if v.len() > 40 {
        return None;
    }
    crate::store::save("sound_profiles", &v);
    crate::sync2::sync2_record_change("sound_profile".into(), id, serde_json::to_string(&p).ok(), false);
    Some(p)
}

/// Save everything as it is now under `name`: Sound Lab, EQ Studio and
/// this output's LumiBoost.
#[uniffi::export]
pub fn sound_profile_capture(name: String, route: crate::engine::boost::BoostRoute) -> Option<SoundProfile> {
    let lab = serde_json::to_string(&crate::soundplus::sound_lab_settings()).ok()?;
    let b = crate::boostplus::boost_route_settings(route);
    sound_profile_save(name, crate::eqstudio::studio_current(), lab, b.amount_db, b.shares)
}

/// Put a profile back (Sound Lab, EQ Studio, this output's boost). The app
/// then re-applies its engine settings. False if it no longer exists.
#[uniffi::export]
pub fn sound_profile_apply(id: String, route: crate::engine::boost::BoostRoute) -> bool {
    let Some(p) = sound_profiles().into_iter().find(|p| p.id == id) else { return false };
    if let Ok(lab) = serde_json::from_str(&p.app_json) {
        crate::soundplus::sound_lab_save(lab);
    }
    crate::eqstudio::studio_edit(p.studio, false);
    let mut b = crate::boostplus::boost_route_settings(route);
    b.amount_db = p.boost_amount_db;
    if p.boost_shares.len() == 5 {
        b.shares = p.boost_shares;
    }
    crate::boostplus::boost_route_settings_set(route, b);
    true
}

/// Another device saved or deleted a profile (sync pull).
pub(crate) fn apply_remote(id: &str, body: Option<&str>, deleted: bool) {
    let mut v: Vec<SoundProfile> = crate::store::load("sound_profiles");
    v.retain(|p| p.id != id);
    if !deleted
        && let Some(p) = body.and_then(|b| serde_json::from_str::<SoundProfile>(b).ok())
        && p.id == id
        && v.len() < 40
    {
        v.push(p);
    }
    crate::store::save("sound_profiles", &v);
}

#[uniffi::export]
pub fn sound_profile_delete(id: String) {
    let mut v: Vec<SoundProfile> = crate::store::load("sound_profiles");
    v.retain(|p| p.id != id);
    crate::store::save("sound_profiles", &v);
    crate::sync2::sync2_record_change("sound_profile".into(), id, None, true);
}

// ---- L12/L13 chain plan -----------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ChainPlan {
    /// Output buffer the app asks for (frames at 48 kHz).
    pub io_buffer_frames: u32,
    pub true_peak: bool,
    /// Spatial Surround / 8D Pro allowed (the heaviest stages).
    pub immersive: bool,
    pub note: Option<String>,
}

/// What the sound chain may use now. `low_latency` (L12): a 128-frame
/// buffer for playing along / video sync (more CPU, so not on the Low tier
/// or when the phone is saving power).
#[uniffi::export]
pub fn chain_plan(low_latency: bool) -> ChainPlan {
    let b = crate::devprofile::device_budget();
    let tier = crate::devprofile::device_class().tier;
    let eco = b.dsp_quality == DspQuality::Eco;
    let ll = low_latency && !eco && tier != DeviceTier::Low;
    ChainPlan {
        io_buffer_frames: if ll { 128 } else if eco { 2048 } else { 1024 },
        true_peak: b.limiter_oversample >= 4,
        immersive: !eco || tier == DeviceTier::Ultra,
        note: if low_latency && !ll {
            Some("Low latency is paused while the iPhone saves power".into())
        } else if eco {
            Some("Lighter sound processing while the iPhone saves power".into())
        } else {
            None
        },
    }
}

// ---- L15 watchdog -----------------------------------------------------------------------------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum WatchdogAction {
    None,
    /// Restart the output stream (callbacks stopped or keep overrunning).
    RestartOutput,
    /// Reopen the track at the current position (decoder stuck).
    ReloadTrack,
}

#[derive(Serialize, Deserialize, Default)]
struct Wd {
    pos: f64,
    callbacks: u64,
    underruns: u64,
    stuck: u32,
    last_action: f64,
}

/// Call every ~2 s while the app believes it is playing. Two checks in a
/// row with no progress trigger an action, at most once every 10 s.
#[uniffi::export]
pub fn watchdog_check(playing: bool, position: f64, health: EngineHealth) -> WatchdogAction {
    static WD: std::sync::Mutex<Option<Wd>> = std::sync::Mutex::new(None);
    let mut g = WD.lock().unwrap_or_else(|e| e.into_inner());
    let w = g.get_or_insert_with(Wd::default);
    let now = crate::store::now();
    let (dpos, dcb, dur) = (position - w.pos, health.callbacks.saturating_sub(w.callbacks), health.underrun_events.saturating_sub(w.underruns));
    (w.pos, w.callbacks, w.underruns) = (position, health.callbacks, health.underrun_events);
    if !playing {
        w.stuck = 0;
        return WatchdogAction::None;
    }
    let action = if dcb == 0 {
        WatchdogAction::RestartOutput
    } else if dpos.abs() < 0.05 || dur >= 5 {
        WatchdogAction::ReloadTrack
    } else {
        WatchdogAction::None
    };
    if action == WatchdogAction::None {
        w.stuck = 0;
        return action;
    }
    w.stuck += 1;
    if w.stuck >= 2 && now - w.last_action >= 10.0 {
        w.stuck = 0;
        w.last_action = now;
        return action;
    }
    WatchdogAction::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_leveling_keeps_relative_levels() {
        let g = album_leveling(vec![Some(-8.0), Some(-20.0), None], -14.0);
        assert_eq!(g, vec![-6.0, -6.0, -6.0]);
        assert!(album_mode_applies(vec![Some("a".into()), Some("a".into())], vec![Some(1), Some(2)], false));
        assert!(!album_mode_applies(vec![Some("a".into()), Some("a".into())], vec![Some(2), Some(1)], false));
        assert!(!album_mode_applies(vec![Some("a".into()), Some("b".into())], vec![], false));
    }

    #[test]
    fn watchdog_needs_two_strikes() {
        let h = |cb| EngineHealth { callbacks: cb, ..Default::default() };
        assert_eq!(watchdog_check(true, 1.0, h(10)), WatchdogAction::None);
        assert_eq!(watchdog_check(true, 1.0, h(10)), WatchdogAction::None, "first strike");
        assert_eq!(watchdog_check(true, 1.0, h(10)), WatchdogAction::RestartOutput);
        assert_eq!(watchdog_check(true, 1.0, h(10)), WatchdogAction::None, "cool-down");
        assert_eq!(watchdog_check(false, 1.0, h(10)), WatchdogAction::None);
    }

    #[test]
    fn profiles_validate() {
        let (_g, _d) = crate::store::test_store();
        assert!(sound_profile_save("x".into(), Default::default(), "not json".into(), 3.0, vec![]).is_none());
        let p = sound_profile_save("Gym".into(), Default::default(), "{}".into(), 30.0, vec![1.0; 9]).unwrap();
        assert_eq!(p.boost_amount_db, 12.0);
        assert_eq!(p.boost_shares.len(), 5);
        let p2 = sound_profile_save("gym".into(), Default::default(), "{}".into(), 1.0, vec![]).unwrap();
        assert_eq!(p.id, p2.id, "same name replaces");
        assert_eq!(sound_profiles().len(), 1);
    }
}
