//! LumiBoost 2.0, the app side (2026-12-18, B1–B15). The sound is
//! `engine::boost` (band shares, per-band meter) and `engine::studio`
//! (transient restore, speaker guard); this module decides how much boost,
//! where, and keeps the listener's hearing safe.
//!
//! * B1 hearing dose: a weekly exposure estimate (WHO: 80 dB for 40 h a week
//!   = 100 %), from the output level, the system volume and the output.
//! * B2 ambient adaptive: more boost in a loud place, never past the dose
//!   guard; the mic is only used where it can't degrade the audio
//!   (`ambient_allowed`: not on Bluetooth, which would drop to call quality).
//! * B3 band shares per output, B5 presets, B6 night schedule, B9 speech
//!   shares, B10 car preset, B12 true-peak by device, B13 level-matched
//!   compare, B14 rules, B15 settings per output synced to every device.

use crate::engine::boost::BoostRoute;
use serde::{Deserialize, Serialize};

// ---- B1 hearing dose --------------------------------------------------------------------------

const DOSE_NS: &str = "hearing_dose";
/// 100 % = 80 dB(A) for 40 hours (one week), 3 dB exchange rate.
const WEEK_REF_SECS: f64 = 40.0 * 3600.0;

#[derive(Serialize, Deserialize, Default, Clone)]
struct DoseState {
    /// (day number, dose fraction) for the last 7 days.
    days: Vec<(i64, f64)>,
    /// Recent (epoch, dB) samples for the last-hour average.
    recent: Vec<(f64, f32)>,
}

/// Estimated level at the ear (dB SPL). `rms_dbfs` = output RMS before the
/// system volume (engine meter); `system_volume` 0…1. Speakers aren't at the
/// ear: None.
pub(crate) fn ear_spl(rms_dbfs: f32, system_volume: f32, route: BoostRoute) -> Option<f32> {
    let max_spl = match route {
        BoostRoute::Headphones => 100.0,
        BoostRoute::Wireless => 98.0,
        BoostRoute::External | BoostRoute::Speaker => return None,
    };
    let v = system_volume.clamp(0.0, 1.0).max(1e-3);
    // iOS's volume steps are close to a square law (≈ 60 dB range).
    Some(rms_dbfs.min(0.0) + max_spl + 40.0 * v.log10() + 3.0)
}

fn day_of(t: f64) -> i64 {
    (t / 86_400.0).floor() as i64
}

/// Count `seconds` of listening at the current level. Call every ~10 s
/// while playing.
#[uniffi::export]
pub fn dose_note(seconds: f64, rms_dbfs: f32, system_volume: f32, route: BoostRoute) {
    let Some(spl) = ear_spl(rms_dbfs, system_volume, route) else { return };
    if !(seconds.is_finite() && seconds > 0.0 && spl.is_finite()) {
        return;
    }
    let secs = seconds.min(120.0);
    let frac = secs * 2f64.powf((spl as f64 - 80.0) / 3.0) / WEEK_REF_SECS;
    let now = crate::store::now();
    let mut st: DoseState = crate::store::load(DOSE_NS);
    let today = day_of(now);
    match st.days.iter_mut().find(|(d, _)| *d == today) {
        Some(d) => d.1 += frac,
        None => st.days.push((today, frac)),
    }
    st.days.retain(|(d, _)| today - d < 7);
    st.recent.push((now, spl));
    st.recent.retain(|(t, _)| now - t < 3600.0);
    if st.recent.len() > 400 {
        st.recent.remove(0);
    }
    crate::store::save(DOSE_NS, &st);
}

/// `dose_note` with the engine's own output level (call every ~10 s while
/// playing; the app only knows the system volume and the output).
#[uniffi::export]
pub fn dose_tick(seconds: f64, system_volume: f32, route: BoostRoute) {
    let db = crate::engine::studio::output_rms_db();
    if db > -90.0 {
        dose_note(seconds, db, system_volume, route);
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct DoseStatus {
    /// Share of the weekly safe amount used in the last 7 days (1.0 = 100 %).
    pub week: f64,
    pub today: f64,
    /// Average level at the ear in the last hour (dB), None if nothing played.
    pub last_hour_db: Option<f32>,
    /// "ok", "high" (≥ 80 %) or "over" (≥ 100 %).
    pub level: String,
    pub advice: String,
}

#[uniffi::export]
pub fn dose_status() -> DoseStatus {
    let st: DoseState = crate::store::load(DOSE_NS);
    let now = crate::store::now();
    let today = day_of(now);
    let week: f64 = st.days.iter().filter(|(d, _)| today - d < 7).map(|(_, f)| f).sum();
    let today_f = st.days.iter().find(|(d, _)| *d == today).map(|(_, f)| *f).unwrap_or(0.0);
    let recent: Vec<f32> = st.recent.iter().filter(|(t, _)| now - t < 3600.0).map(|(_, d)| *d).collect();
    // Energy average, not a plain mean of dB.
    let last_hour_db = (!recent.is_empty()).then(|| 10.0 * (recent.iter().map(|d| 10f32.powf(d / 10.0)).sum::<f32>() / recent.len() as f32).log10());
    let (level, advice) = if week >= 1.0 {
        ("over", "You've had a week's worth of loud listening. LumiBoost is capped until it recovers — turning the volume down a few steps helps a lot.")
    } else if week >= 0.8 {
        ("high", "Close to this week's safe amount. Every 3 dB quieter doubles how long you can listen.")
    } else {
        ("ok", "Within this week's safe amount.")
    };
    DoseStatus { week, today: today_f, last_hour_db, level: level.into(), advice: advice.into() }
}

/// The most boost the dose guard allows now (dB, 0…12): full under 80 %,
/// tapering to 3 dB at 100 % and above.
#[uniffi::export]
pub fn dose_boost_cap() -> f32 {
    let w = dose_status().week as f32;
    if w < 0.8 { 12.0 } else { (12.0 - (w - 0.8) / 0.2 * 9.0).clamp(3.0, 12.0) }
}

#[uniffi::export]
pub fn dose_reset() {
    crate::store::save(DOSE_NS, &DoseState::default());
}

// ---- B2 ambient adaptive ----------------------------------------------------------------------

/// The mic may be sampled for ambient noise on this output (not Bluetooth:
/// opening the mic there switches the headset to call-quality audio).
#[uniffi::export]
pub fn ambient_allowed(route: BoostRoute) -> bool {
    !matches!(route, BoostRoute::Wireless)
}

/// Boost for the surroundings: `ambient_db` is the mic's level (dBFS, as
/// AVAudioRecorder meters it; −50 quiet room, −20 train). Above −45 dBFS
/// every 3 dB adds 1 dB of boost, up to +6, smoothed against the previous
/// value so a passing car doesn't pump the level. Capped by the dose guard.
#[uniffi::export]
pub fn boost_ambient_amount(base_db: f32, ambient_db: f32, previous_db: f32) -> f32 {
    let base = if base_db.is_finite() { base_db.clamp(0.0, 12.0) } else { 0.0 };
    let amb = if ambient_db.is_finite() { ambient_db.clamp(-90.0, 0.0) } else { -90.0 };
    let extra = ((amb + 45.0) / 3.0).clamp(0.0, 6.0);
    let want = (base + extra).min(dose_boost_cap()).min(12.0);
    let prev = if previous_db.is_finite() { previous_db } else { want };
    // Rise slowly (0.5 dB a step), fall a little faster (1 dB).
    let step = if want > prev { 0.5 } else { 1.0 };
    let v = prev + (want - prev).clamp(-step, step);
    (v * 10.0).round() / 10.0
}

// ---- B3/B5/B9/B10/B15 shares and presets ------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoostPreset {
    pub id: String,
    pub name: String,
    pub amount_db: f32,
    /// sub, bass, mids, presence, air (× the output profile, 0…1.5).
    pub shares: Vec<f32>,
    /// Transient restore 0…1 (EQ Studio).
    pub transient: f32,
}

fn bp(id: &str, name: &str, amount: f32, shares: [f32; 5], transient: f32) -> BoostPreset {
    BoostPreset { id: format!("builtin:{id}"), name: name.into(), amount_db: amount, shares: shares.to_vec(), transient }
}

#[uniffi::export]
pub fn boost_presets() -> Vec<BoostPreset> {
    let mut v = vec![
        bp("even", "Even", 6.0, [1.0; 5], 0.2),
        bp("voices", "Clear voices", 6.0, [0.3, 0.6, 1.3, 1.2, 0.6], 0.0),
        bp("bass", "Bass lift", 6.0, [1.4, 1.3, 0.9, 0.8, 0.8], 0.3),
        bp("car", "Car", 7.0, [0.6, 0.9, 1.1, 1.2, 1.0], 0.4),
        bp("night", "Quiet night", 4.0, [0.5, 0.7, 1.1, 1.0, 0.6], 0.0),
    ];
    v.extend(crate::store::load::<Vec<BoostPreset>>("boost_presets"));
    v
}

#[uniffi::export]
pub fn boost_preset_save(name: String, amount_db: f32, shares: Vec<f32>, transient: f32) -> BoostPreset {
    let p = BoostPreset {
        id: format!("user:{}", uuid::Uuid::new_v4()),
        name: name.trim().chars().take(40).collect(),
        amount_db: if amount_db.is_finite() { amount_db.clamp(0.0, 12.0) } else { 6.0 },
        shares: clean_shares(shares),
        transient: if transient.is_finite() { transient.clamp(0.0, 1.0) } else { 0.0 },
    };
    let mut v: Vec<BoostPreset> = crate::store::load("boost_presets");
    v.push(p.clone());
    v.truncate(50);
    crate::store::save("boost_presets", &v);
    p
}

#[uniffi::export]
pub fn boost_preset_delete(id: String) {
    let mut v: Vec<BoostPreset> = crate::store::load("boost_presets");
    v.retain(|p| p.id != id);
    crate::store::save("boost_presets", &v);
}

fn clean_shares(s: Vec<f32>) -> Vec<f32> {
    let mut out = [1.0f32; 5];
    for (d, x) in out.iter_mut().zip(s) {
        *d = if x.is_finite() { x.clamp(0.0, 1.5) } else { 1.0 };
    }
    out.to_vec()
}

/// One output's boost settings (B15: kept per output kind and synced, so
/// the car, the AirPods and the speaker each come back as you left them).
#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RouteBoost {
    pub amount_db: f32,
    pub shares: Vec<f32>,
    pub transient: f32,
    pub ambient: bool,
}

impl Default for RouteBoost {
    fn default() -> Self {
        Self { amount_db: 0.0, shares: vec![1.0; 5], transient: 0.0, ambient: false }
    }
}

fn route_key(r: BoostRoute) -> String {
    format!("{r:?}").to_lowercase()
}

/// One output's boost. The amount has one home, the per-output level the
/// LumiBoost slider remembers (`boost_routes`), so the Now Playing slider
/// and the LumiBoost 2.0 screen can never hold two different amounts.
#[uniffi::export]
pub fn boost_route_settings(route: BoostRoute) -> RouteBoost {
    let m: std::collections::HashMap<String, RouteBoost> = crate::store::load("boost_route_settings");
    merged_amount(m.get(&route_key(route)).cloned(), crate::engine::boost::boost_route_amount(route))
}

fn merged_amount(stored: Option<RouteBoost>, remembered: Option<f32>) -> RouteBoost {
    let mut s = stored.unwrap_or_default();
    if let Some(a) = remembered.filter(|a| a.is_finite()) {
        s.amount_db = a.clamp(0.0, 12.0);
    }
    s
}

#[uniffi::export]
pub fn boost_route_settings_set(route: BoostRoute, settings: RouteBoost) -> RouteBoost {
    let s = RouteBoost {
        amount_db: if settings.amount_db.is_finite() { settings.amount_db.clamp(0.0, 12.0) } else { 0.0 },
        shares: clean_shares(settings.shares),
        transient: if settings.transient.is_finite() { settings.transient.clamp(0.0, 1.0) } else { 0.0 },
        ambient: settings.ambient,
    };
    let mut m: std::collections::HashMap<String, RouteBoost> = crate::store::load("boost_route_settings");
    m.insert(route_key(route), s.clone());
    crate::store::save("boost_route_settings", &m);
    crate::engine::boost::boost_remember_route_amount(route, s.amount_db);
    crate::sync2::sync2_record_change("boost".into(), route_key(route), serde_json::to_string(&s).ok(), false);
    s
}

/// Another device changed an output's boost (sync pull).
pub(crate) fn apply_remote(route_key: &str, body: &str) {
    let Ok(s) = serde_json::from_str::<RouteBoost>(body) else { return };
    if !["headphones", "speaker", "wireless", "external"].contains(&route_key) {
        return;
    }
    let s = RouteBoost { amount_db: s.amount_db.clamp(0.0, 12.0), shares: clean_shares(s.shares), transient: s.transient.clamp(0.0, 1.0), ambient: s.ambient };
    let amount = s.amount_db;
    let mut m: std::collections::HashMap<String, RouteBoost> = crate::store::load("boost_route_settings");
    m.insert(route_key.to_string(), s);
    crate::store::save("boost_route_settings", &m);
    // Keep the one amount in step (see `boost_route_settings`).
    let route = match route_key {
        "headphones" => BoostRoute::Headphones,
        "speaker" => BoostRoute::Speaker,
        "wireless" => BoostRoute::Wireless,
        _ => BoostRoute::External,
    };
    crate::engine::boost::boost_remember_route_amount(route, amount);
}

/// B9: shares for spoken content (podcasts, audiobooks): mids up, lows down.
#[uniffi::export]
pub fn boost_speech_shares(shares: Vec<f32>, is_speech: bool) -> Vec<f32> {
    let s = clean_shares(shares);
    if !is_speech {
        return s;
    }
    let tilt = [0.35, 0.6, 1.3, 1.25, 0.7];
    s.iter().zip(tilt).map(|(a, t)| (a * t).clamp(0.0, 1.5)).collect()
}

// ---- B6 night schedule, B12 true peak, B13 compare --------------------------------------------

/// Night mode by the clock: inside [from, to) (wraps past midnight).
#[uniffi::export]
pub fn night_due(hour: u32, from_hour: u32, to_hour: u32) -> bool {
    let (h, a, b) = (hour % 24, from_hour % 24, to_hour % 24);
    if a == b {
        return false;
    }
    if a < b { h >= a && h < b } else { h >= a || h < b }
}

/// True-peak limiting where the iPhone has the headroom for it (4× on
/// newer chips, off on older ones or when the phone is hot / low).
#[uniffi::export]
pub fn true_peak_recommended() -> bool {
    crate::devprofile::device_budget().limiter_oversample >= 4
}

/// Level-matched compare (B13): how much (dB) to turn the boosted side down
/// so on/off sound equally loud and only the shape is compared.
#[uniffi::export]
pub fn boost_compare_trim_db(amount_db: f32) -> f32 {
    let a = if amount_db.is_finite() { amount_db.clamp(0.0, 12.0) } else { 0.0 };
    // The limiter keeps ~75 % of the setting as loudness on typical masters.
    -(a * 0.75)
}

// ---- B14 rules --------------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct BoostRule {
    pub id: String,
    pub preset_id: String,
    /// "headphones", "speaker", "wireless", "external", "car"; None = any.
    pub output: Option<String>,
    pub hours: Option<Vec<u32>>,
    /// Only for spoken content (podcasts / audiobooks).
    pub speech_only: bool,
}

#[uniffi::export]
pub fn boost_rules() -> Vec<BoostRule> {
    crate::store::load("boost_rules")
}

#[uniffi::export]
pub fn boost_rules_set(rules: Vec<BoostRule>) {
    crate::store::save("boost_rules", &rules.into_iter().take(30).collect::<Vec<_>>());
}

#[uniffi::export]
pub fn boost_rule_pick(output: String, hour: u32, is_speech: bool) -> Option<BoostPreset> {
    let best = boost_rules()
        .into_iter()
        .filter_map(|r| {
            let mut score = 0;
            if let Some(o) = &r.output {
                if !o.eq_ignore_ascii_case(&output) {
                    return None;
                }
                score += 1;
            }
            if let Some(h) = r.hours.as_ref().filter(|h| h.len() == 2) {
                if !night_due(hour, h[0], h[1]) {
                    return None;
                }
                score += 1;
            }
            if r.speech_only {
                if !is_speech {
                    return None;
                }
                score += 2;
            }
            Some((score, r.preset_id))
        })
        .max_by_key(|(s, _)| *s)?;
    let mut p = boost_presets().into_iter().find(|p| p.id == best.1)?;
    p.amount_db = p.amount_db.min(dose_boost_cap());
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_boost_amount_per_output() {
        let stored = RouteBoost { amount_db: 9.0, transient: 0.4, ..Default::default() };
        // The slider's remembered level wins over an older stored amount.
        let s = merged_amount(Some(stored.clone()), Some(3.0));
        assert_eq!(s.amount_db, 3.0);
        assert!((s.transient - 0.4).abs() < 1e-6, "the rest of the settings stay");
        assert_eq!(merged_amount(Some(stored), None).amount_db, 9.0);
        assert_eq!(merged_amount(None, Some(f32::NAN)).amount_db, 0.0);
        assert_eq!(merged_amount(None, Some(40.0)).amount_db, 12.0);
    }

    #[test]
    fn dose_accumulates_and_caps_boost() {
        let (_g, _d) = crate::store::test_store();
        dose_reset();
        assert_eq!(dose_boost_cap(), 12.0);
        // Speakers don't count.
        dose_note(60.0, -10.0, 1.0, BoostRoute::Speaker);
        assert_eq!(dose_status().week, 0.0);
        // ~95 dB at the ear for 2 h: (2 h × 2^5) / 40 h = 1.6 weeks.
        let spl = ear_spl(-8.0, 1.0, BoostRoute::Headphones).unwrap();
        assert!((spl - 95.0).abs() < 0.01);
        for _ in 0..60 {
            dose_note(120.0, -8.0, 1.0, BoostRoute::Headphones);
        }
        let s = dose_status();
        assert!(s.week > 1.5 && s.week < 1.7, "{}", s.week);
        assert_eq!(s.level, "over");
        assert_eq!(dose_boost_cap(), 3.0);
        assert!(boost_ambient_amount(10.0, -10.0, 3.0) <= 3.0);
        dose_reset();
    }

    #[test]
    fn ambient_is_smoothed() {
        let (_g, _d) = crate::store::test_store();
        dose_reset();
        assert_eq!(boost_ambient_amount(4.0, -60.0, 4.0), 4.0);
        let up = boost_ambient_amount(4.0, -21.0, 4.0);
        assert_eq!(up, 4.5, "rises half a dB at a time");
        assert!(!ambient_allowed(BoostRoute::Wireless));
    }

    #[test]
    fn rules_and_schedule() {
        let (_g, _d) = crate::store::test_store();
        assert!(night_due(23, 22, 7) && night_due(3, 22, 7) && !night_due(12, 22, 7));
        boost_rules_set(vec![
            BoostRule { id: "1".into(), preset_id: "builtin:car".into(), output: Some("car".into()), hours: None, speech_only: false },
            BoostRule { id: "2".into(), preset_id: "builtin:voices".into(), output: None, hours: None, speech_only: true },
        ]);
        assert_eq!(boost_rule_pick("car".into(), 9, false).unwrap().id, "builtin:car");
        assert_eq!(boost_rule_pick("car".into(), 9, true).unwrap().id, "builtin:voices");
        assert!(boost_rule_pick("speaker".into(), 9, false).is_none());
        let s = boost_speech_shares(vec![1.0; 5], true);
        assert!(s[2] > 1.0 && s[0] < 0.5);
        let r = boost_route_settings_set(BoostRoute::Speaker, RouteBoost { amount_db: 40.0, shares: vec![f32::NAN], ..Default::default() });
        assert_eq!(r.amount_db, 12.0);
        assert_eq!(boost_route_settings(BoostRoute::Speaker).shares, vec![1.0; 5]);
    }
}
