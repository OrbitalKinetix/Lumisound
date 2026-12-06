//! Small decision makers behind the 2026-11-30 playback upgrades:
//!
//! * **EQ taste** — Auto EQ that learns: when the listener nudges the EQ
//!   after an automatic pick, the difference is learned (slowly, so one odd
//!   track doesn't swing it) and added to future automatic picks.
//! * **Timed auto-shuffle** — reshuffle what's coming up every few minutes:
//!   random, energy flow (waves that rise and fall) or discovery (slips in
//!   rarely played songs).
//! * **Haptics intensity** — follows the track's energy, and backs off on
//!   low battery, Low Power Mode or a hot phone; **Watch taps** — the
//!   strongest beats of the haptic score, thinned for the wrist.
//! * **Smart offline** — which songs to download ahead of time, from when
//!   the listener actually plays them (hour of day, weekday) and recency.

use crate::haptics::HapticScore;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

// ---------------------------------------------------------------------------
// Sound Lab settings (one record, owned by the core)
// ---------------------------------------------------------------------------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum OrbitFocusSetting {
    #[default]
    Full,
    Vocals,
}

/// Every 2026-11-30 playback option in one place. Defaults are what a new
/// listener gets: the safe quality wins on, the audible changes off.
#[derive(uniffi::Record, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoundLabSettings {
    /// Lumi Pure: bypass every effect, play at the file's own rate on wired outputs.
    pub pure: bool,
    /// Inter-sample peak limiting (always safe).
    pub true_peak: bool,
    /// Loudness contour at low volume.
    pub contour: bool,
    /// Headphone correction from the output's name.
    pub headphone_auto: bool,
    /// Chosen model (overrides auto); None = auto/off.
    pub headphone_model: Option<String>,
    pub hearing_tune: bool,
    pub surround: bool,
    /// 8D Pro: lap length in bars (0 = off).
    pub orbit_bars: u32,
    pub orbit_focus: OrbitFocusSetting,
    pub orbit_height: bool,
    /// Your ears.
    pub head_radius_cm: f32,
    pub pinna_hz: f32,
    /// Auto EQ learns from your EQ nudges.
    pub eq_learn: bool,
    /// LumiBoost follows each track's loudness.
    pub boost_track_aware: bool,
    /// LumiBoost remembers a level per output.
    pub boost_route_memory: bool,
    /// Haptics follow energy, battery and heat.
    pub haptics_adaptive: bool,
    /// Tap the beat on Apple Watch.
    pub watch_taps: bool,
    /// Reshuffle upcoming songs every N minutes (0 = off).
    pub auto_shuffle_minutes: u32,
    pub auto_shuffle_mode: ReshuffleMode,
    /// Download likely-next songs on Wi-Fi.
    pub smart_offline: bool,
    pub smart_offline_limit: u32,
}

impl Default for SoundLabSettings {
    fn default() -> Self {
        Self {
            pure: false,
            true_peak: true,
            contour: true,
            headphone_auto: false,
            headphone_model: None,
            hearing_tune: false,
            surround: false,
            orbit_bars: 0,
            orbit_focus: OrbitFocusSetting::Full,
            orbit_height: true,
            head_radius_cm: 8.75,
            pinna_hz: 8200.0,
            eq_learn: true,
            boost_track_aware: true,
            boost_route_memory: true,
            haptics_adaptive: true,
            watch_taps: false,
            auto_shuffle_minutes: 0,
            auto_shuffle_mode: ReshuffleMode::Random,
            smart_offline: false,
            smart_offline_limit: 25,
        }
    }
}

const LAB_NS: &str = "sound_lab";

#[uniffi::export]
pub fn sound_lab_settings() -> SoundLabSettings {
    crate::store::load(LAB_NS)
}

#[uniffi::export]
pub fn sound_lab_save(settings: SoundLabSettings) {
    let mut s = settings;
    s.head_radius_cm = s.head_radius_cm.clamp(7.5, 10.0);
    s.pinna_hz = s.pinna_hz.clamp(6500.0, 10_000.0);
    s.orbit_bars = s.orbit_bars.min(16);
    s.auto_shuffle_minutes = s.auto_shuffle_minutes.min(240);
    s.smart_offline_limit = s.smart_offline_limit.clamp(5, 200);
    crate::store::save(LAB_NS, &s);
}

/// "Your ears" presets: (label, head radius cm, pinna notch Hz).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EarPreset {
    pub label: String,
    pub head_radius_cm: f32,
    pub pinna_hz: f32,
}

#[uniffi::export]
pub fn ear_presets() -> Vec<EarPreset> {
    [("Smaller head", 8.0, 8800.0), ("Average", 8.75, 8200.0), ("Larger head", 9.5, 7600.0)]
        .iter()
        .map(|(l, r, p)| EarPreset { label: l.to_string(), head_radius_cm: *r, pinna_hz: *p })
        .collect()
}

// ---------------------------------------------------------------------------
// EQ taste
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default, Clone)]
struct Taste {
    offset: Vec<f32>,
    count: u32,
    /// 2 = learned only from the listener's own changes. Before (no version),
    /// the app compared the final EQ with the bare preset, so the learned
    /// offset fed back into itself and the analyzer's bass cuts were learned
    /// as if the listener made them: offsets drifted to the cap. Those are
    /// dropped once.
    #[serde(default)]
    version: u32,
}

const TASTE_VERSION: u32 = 2;

fn taste_load() -> Taste {
    let t: Taste = crate::store::load(TASTE_NS);
    if t.version < TASTE_VERSION {
        return Taste { offset: vec![0.0; 10], count: 0, version: TASTE_VERSION };
    }
    t
}

const TASTE_NS: &str = "eq_taste";
/// Per-band cap on what's learned (dB).
const TASTE_MAX: f32 = 6.0;

/// The listener settled on `final_gains` for a track whose automatic EQ was
/// `auto_gains` (ten bands, dB: everything Auto EQ applied, learned offset
/// and analyzer correction included): learn from the difference.
#[uniffi::export]
pub fn eq_taste_learn(auto_gains: Vec<f32>, final_gains: Vec<f32>) {
    if auto_gains.len() != 10 || final_gains.len() != 10 {
        return;
    }
    let mut t = taste_load();
    if t.offset.len() != 10 {
        t.offset = vec![0.0; 10];
    }
    // Faster at first, then settling (a running mean that becomes an EMA).
    let w = 1.0 / (t.count as f32 + 1.0).min(8.0);
    for i in 0..10 {
        let d = (final_gains[i] - auto_gains[i]).clamp(-12.0, 12.0);
        t.offset[i] = (t.offset[i] + (d - t.offset[i]) * w).clamp(-TASTE_MAX, TASTE_MAX);
    }
    t.count = t.count.saturating_add(1);
    crate::store::save(TASTE_NS, &t);
}

/// What's been learned (ten bands, dB) and from how many tracks.
#[uniffi::export]
pub fn eq_taste_offset() -> Vec<f32> {
    let t = taste_load();
    if t.offset.len() == 10 { t.offset } else { vec![0.0; 10] }
}

#[uniffi::export]
pub fn eq_taste_count() -> u32 {
    taste_load().count
}

/// An automatic pick with the learned taste on top. Confidence grows with
/// the number of tracks learned from (full after 4).
#[uniffi::export]
pub fn eq_taste_apply(auto_gains: Vec<f32>) -> Vec<f32> {
    let t = taste_load();
    if t.offset.len() != 10 || auto_gains.len() != 10 {
        return auto_gains;
    }
    let conf = (t.count as f32 / 4.0).min(1.0);
    auto_gains.iter().zip(&t.offset).map(|(g, o)| (g + o * conf).clamp(-12.0, 12.0)).collect()
}

#[uniffi::export]
pub fn eq_taste_reset() {
    crate::store::save(TASTE_NS, &Taste { offset: vec![0.0; 10], count: 0, version: TASTE_VERSION });
}

// ---------------------------------------------------------------------------
// Timed auto-shuffle
// ---------------------------------------------------------------------------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ReshuffleMode {
    #[default]
    Random,
    /// Waves of six that rise then fall in energy.
    Flow,
    /// Random, but rarely played songs come up sooner.
    Discovery,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct UpcomingItem {
    pub id: String,
    pub artist: String,
    /// 0…1 when known (tempo/loudness/onsets), else None.
    pub energy: Option<f32>,
    pub play_count: u32,
}

fn rng(seed: &mut u64) -> u64 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    *seed
}

/// New order (as indices into `items`) for the songs after the playing one.
/// The first `keep` stay where they are (the next song may already be
/// preloaded or announced). Artists are kept apart where possible.
#[uniffi::export]
pub fn timed_reshuffle(items: Vec<UpcomingItem>, keep: u32, mode: ReshuffleMode, seed: u64) -> Vec<u32> {
    let n = items.len();
    let keep = (keep as usize).min(n);
    let mut order: Vec<usize> = (keep..n).collect();
    let mut s = seed | 1;
    for i in (1..order.len()).rev() {
        let j = (rng(&mut s) % (i as u64 + 1)) as usize;
        order.swap(i, j);
    }
    match mode {
        ReshuffleMode::Random => {}
        ReshuffleMode::Discovery => {
            // Weighted toward low play counts: sort by a jittered key.
            let mut keyed: Vec<(f64, usize)> = order
                .iter()
                .map(|&i| {
                    let jitter = (rng(&mut s) % 1000) as f64 / 1000.0;
                    ((items[i].play_count as f64 + 1.0).ln() + jitter * 1.5, i)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
            order = keyed.into_iter().map(|k| k.1).collect();
        }
        ReshuffleMode::Flow => {
            let e = |i: usize| items[i].energy.unwrap_or(0.5);
            let mut waved = Vec::with_capacity(order.len());
            for (k, chunk) in order.chunks(6).enumerate() {
                let mut c = chunk.to_vec();
                c.sort_by(|a, b| e(*a).total_cmp(&e(*b)));
                if k % 2 == 1 {
                    c.reverse();
                }
                waved.extend(c);
            }
            order = waved;
        }
    }
    // Keep artists apart: for each back-to-back pair, swap the second song
    // with one elsewhere that fits both places.
    let same = |a: usize, b: usize| !items[a].artist.is_empty() && items[a].artist.eq_ignore_ascii_case(&items[b].artist);
    let fits = |o: &[usize], pos: usize, v: usize, skip: usize| {
        (pos == 0 || o[pos - 1] == skip || !same(o[pos - 1], v)) && (pos + 1 >= o.len() || o[pos + 1] == skip || !same(o[pos + 1], v))
    };
    // The kept songs stay put but count as neighbours of what follows them.
    let mut order: Vec<usize> = (0..keep).chain(order).collect();
    for _ in 0..3 {
        let mut changed = false;
        for i in keep.max(1)..order.len() {
            if !same(order[i - 1], order[i]) {
                continue;
            }
            // Nearest first, so the mode's order (flow waves, discovery) is kept.
            let n = order.len();
            let found = (1..n).flat_map(|d| [i + d, i.wrapping_sub(d)]).filter(|&j| j < n && j >= keep).find(|&j| j + 1 != i && fits(&order, i, order[j], order[i]) && fits(&order, j, order[i], order[j]));
            if let Some(j) = found {
                order.swap(i, j);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    order.into_iter().map(|i| i as u32).collect()
}

// ---------------------------------------------------------------------------
// Haptics intensity + Watch taps
// ---------------------------------------------------------------------------

/// Multiplier for the haptic strength: louder/denser tracks a little more,
/// calm ones less; and gentler when the battery is low, in Low Power Mode,
/// or when the phone is warm (thermal state 0 nominal … 3 critical).
/// Only ever gentler, never gone: the Taptic Engine costs little next to
/// playback, and below ~0.3 a hit is no longer felt (a 0.6 × 0.6 back-off
/// and a mute at "critical" made beats vanish on warm phones).
#[uniffi::export]
pub fn haptic_intensity_scale(energy: Option<f32>, battery: f32, low_power: bool, thermal_state: u8) -> f32 {
    let e = energy.map(|e| 0.8 + 0.4 * e.clamp(0.0, 1.0)).unwrap_or(1.0);
    let mut s = e;
    if low_power {
        s *= 0.85;
    } else if (0.0..0.2).contains(&battery) {
        s *= 0.9;
    }
    s *= match thermal_state {
        0 | 1 => 1.0,
        2 => 0.85,
        _ => 0.65,
    };
    s.clamp(0.0, 1.3)
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct WatchTap {
    /// Track time (seconds).
    pub time: f64,
    /// true = strong (downbeat-like), false = light.
    pub strong: bool,
}

/// The beats to tap on the wrist between `from` and `to` (track time): the
/// strongest transients of the score, at most `max_per_sec` a second and
/// never closer than 0.25 s (the Watch's taps blur together faster).
#[uniffi::export]
pub fn watch_taps(score: Arc<HapticScore>, from: f64, to: f64, max_per_sec: f32) -> Vec<WatchTap> {
    let evs: Vec<_> = score.events().iter().filter(|e| e.time >= from && e.time < to && !e.continuous).collect();
    if evs.is_empty() {
        return Vec::new();
    }
    let budget = (((to - from) as f32) * max_per_sec.clamp(0.25, 4.0)).ceil() as usize;
    let mut strongest: Vec<_> = evs.iter().map(|e| (e.intensity, e.time)).collect();
    strongest.sort_by(|a, b| b.0.total_cmp(&a.0));
    let cut = strongest.get(budget.saturating_sub(1).min(strongest.len() - 1)).map(|x| x.0).unwrap_or(0.0);
    let strong_cut = strongest.get(strongest.len() / 4).map(|x| x.0).unwrap_or(1.0);
    let mut out: Vec<WatchTap> = Vec::new();
    for e in evs {
        if e.intensity < cut {
            continue;
        }
        if out.last().is_some_and(|l| e.time - l.time < 0.25) {
            continue;
        }
        out.push(WatchTap { time: e.time, strong: e.intensity >= strong_cut });
    }
    out
}

// ---------------------------------------------------------------------------
// Smart offline
// ---------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug)]
pub struct PlayRecord {
    pub song_id: String,
    /// Unix seconds.
    pub played_at: f64,
    /// Played most of the way (not skipped).
    pub completed: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct OfflinePick {
    pub song_id: String,
    pub score: f64,
}

/// Songs worth having offline for the next `horizon_hours`, best first,
/// excluding ones already downloaded: songs played at this time of day and
/// on this kind of day (weekday/weekend) before, weighted by recency and
/// whether they were finished. `utc_offset_hours` = the phone's time zone.
#[uniffi::export]
pub fn offline_predict(history: Vec<PlayRecord>, downloaded: Vec<String>, now: f64, utc_offset_hours: f64, horizon_hours: f64, limit: u32) -> Vec<OfflinePick> {
    use std::collections::{HashMap, HashSet};
    let have: HashSet<&str> = downloaded.iter().map(String::as_str).collect();
    let local = |t: f64| t + utc_offset_hours * 3600.0;
    let hour_of = |t: f64| ((local(t) / 3600.0).rem_euclid(24.0)) as i64;
    // 1970-01-01 was a Thursday: day 0 = Thu, so Sat = 2, Sun = 3.
    let weekend = |t: f64| matches!(((local(t) / 86_400.0).floor() as i64).rem_euclid(7), 2 | 3);
    let now_hour = hour_of(now);
    let horizon = horizon_hours.clamp(1.0, 24.0) as i64;
    let now_weekend = weekend(now);
    let mut score: HashMap<&str, f64> = HashMap::new();
    for r in &history {
        if have.contains(r.song_id.as_str()) || r.played_at > now {
            continue;
        }
        let age_days = (now - r.played_at) / 86_400.0;
        if age_days > 120.0 {
            continue;
        }
        let dh = (hour_of(r.played_at) - now_hour).rem_euclid(24);
        let in_window = dh < horizon;
        let recency = (-age_days / 30.0).exp();
        let mut s = recency * if r.completed { 1.0 } else { 0.25 };
        if in_window {
            s *= 2.5;
        }
        if weekend(r.played_at) == now_weekend {
            s *= 1.4;
        }
        *score.entry(r.song_id.as_str()).or_default() += s;
    }
    let mut picks: Vec<OfflinePick> = score.into_iter().map(|(id, s)| OfflinePick { song_id: id.to_string(), score: s }).collect();
    picks.sort_by(|a, b| b.score.total_cmp(&a.score));
    picks.truncate(limit as usize);
    picks
}

#[derive(Serialize, Deserialize, Default)]
struct Timeline {
    plays: Vec<(String, f64, bool)>,
}

const TIMELINE_NS: &str = "play_timeline";
const TIMELINE_MAX: usize = 4000;

/// Remember one play (for Smart offline's time-of-day patterns). Cheap:
/// the store writes in the background.
#[uniffi::export]
pub fn offline_note_play(song_id: String, completed: bool) {
    let mut t: Timeline = crate::store::load(TIMELINE_NS);
    t.plays.push((song_id, crate::store::now(), completed));
    if t.plays.len() > TIMELINE_MAX {
        let cut = t.plays.len() - TIMELINE_MAX;
        t.plays.drain(..cut);
    }
    crate::store::save(TIMELINE_NS, &t);
}

/// `offline_predict` over the remembered plays, for the next few hours.
#[uniffi::export]
pub fn offline_predict_now(downloaded: Vec<String>, utc_offset_hours: f64, limit: u32) -> Vec<OfflinePick> {
    let t: Timeline = crate::store::load(TIMELINE_NS);
    let history = t.plays.into_iter().map(|(song_id, played_at, completed)| PlayRecord { song_id, played_at, completed }).collect();
    offline_predict(history, downloaded, crate::store::now(), utc_offset_hours, 4.0, limit)
}

/// Whether to run the downloads now: on Wi-Fi, not in Low Power Mode, and
/// charging or with enough battery.
#[uniffi::export]
pub fn offline_should_run(on_wifi: bool, low_power: bool, charging: bool, battery: f32) -> bool {
    on_wifi && !low_power && (charging || battery >= 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reshuffle_keeps_the_next_song_and_every_item() {
        let items: Vec<UpcomingItem> = (0..20).map(|i| UpcomingItem { id: format!("s{i}"), artist: format!("a{}", i % 4), energy: Some(i as f32 / 20.0), play_count: i }).collect();
        for mode in [ReshuffleMode::Random, ReshuffleMode::Flow, ReshuffleMode::Discovery] {
            let o = timed_reshuffle(items.clone(), 1, mode, 42);
            assert_eq!(o[0], 0);
            let mut s = o.clone();
            s.sort();
            assert_eq!(s, (0..20).collect::<Vec<u32>>());
            let clumps = o.windows(2).filter(|w| items[w[0] as usize].artist == items[w[1] as usize].artist).count();
            assert_eq!(clumps, 0, "{mode:?}: {clumps} back-to-back pairs");
        }
        // Discovery: low play counts tend to come first.
        let d = timed_reshuffle(items.clone(), 0, ReshuffleMode::Discovery, 7);
        let first: u32 = d[..5].iter().map(|&i| items[i as usize].play_count).sum();
        let last: u32 = d[15..].iter().map(|&i| items[i as usize].play_count).sum();
        assert!(first < last);
    }

    #[test]
    fn sound_lab_defaults_and_clamps() {
        let d = SoundLabSettings::default();
        assert!(d.true_peak && d.contour && !d.pure && d.orbit_bars == 0);
        // Older saved documents miss fields: they fill from the defaults.
        let old: SoundLabSettings = serde_json::from_str(r#"{"pure":true}"#).unwrap();
        assert!(old.pure && old.true_peak);
        assert_eq!(ear_presets().len(), 3);
    }

    #[test]
    fn haptics_back_off_when_the_phone_needs_it() {
        assert!((haptic_intensity_scale(None, 1.0, false, 0) - 1.0).abs() < 1e-6);
        assert!(haptic_intensity_scale(Some(1.0), 1.0, false, 0) > haptic_intensity_scale(Some(0.0), 1.0, false, 0));
        assert!(haptic_intensity_scale(None, 1.0, true, 0) < 1.0);
        assert!(haptic_intensity_scale(None, 1.0, false, 2) < 1.0);
        // Gentler, never gone: even Low Power on a critical phone still beats.
        let worst = haptic_intensity_scale(Some(0.0), 0.05, true, 3);
        assert!(worst > 0.4 && worst < 0.7, "{worst}");
    }

    #[test]
    fn watch_taps_are_thinned_and_spaced() {
        use crate::haptics::{HapticEvent, HapticStats};
        let events: Vec<HapticEvent> = (0..80)
            .map(|i| HapticEvent { time: i as f64 * 0.125, duration: 0.0, intensity: if i % 4 == 0 { 1.0 } else { 0.3 }, sharpness: 0.5, continuous: false, envelope: vec![] })
            .collect();
        let score = Arc::new(HapticScore::from_events(events, HapticStats::default()));
        let taps = watch_taps(score, 0.0, 10.0, 2.0);
        assert!(!taps.is_empty() && taps.len() <= 20, "{}", taps.len());
        assert!(taps.windows(2).all(|w| w[1].time - w[0].time >= 0.25));
        assert!(taps.iter().all(|t| (t.time / 0.5).fract() < 1e-9));
    }

    #[test]
    fn offline_prefers_songs_for_this_time_of_day() {
        let now = 1_796_100_000.0; // some instant
        let day = 86_400.0;
        let mut h = Vec::new();
        for d in 1..20 {
            // "gym" song every day 1 h after now's hour; "night" song 12 h off.
            h.push(PlayRecord { song_id: "gym".into(), played_at: now - d as f64 * day + 3600.0, completed: true });
            h.push(PlayRecord { song_id: "night".into(), played_at: now - d as f64 * day + 12.0 * 3600.0, completed: true });
        }
        let p = offline_predict(h.clone(), vec![], now, -6.0, 3.0, 5);
        assert_eq!(p[0].song_id, "gym");
        let p2 = offline_predict(h, vec!["gym".into()], now, -6.0, 3.0, 5);
        assert!(p2.iter().all(|x| x.song_id != "gym"));
        assert!(offline_should_run(true, false, false, 0.8));
        assert!(!offline_should_run(false, false, true, 1.0));
    }
}
