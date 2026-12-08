//! Lumisound Audio conversion queue: when the background conversion may run
//! (not while paused, hot, in Low Power Mode, or low on battery unplugged;
//! optionally only while charging), how long the rest will take, and the
//! conversion report — songs that didn't convert, why, with Retry and Keep
//! as is. The conversion itself stays where it was (the app's pass + the
//! core's `lms_convert`); this decides and remembers.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const NS: &str = "conv_queue_v1";
const MAX_FAILURES: usize = 500;
/// A failure is retried by the pass after this long on its own.
const AUTO_RETRY_SECS: f64 = 3.0 * 86400.0;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConvSettings {
    pub paused: bool,
    pub only_while_charging: bool,
    /// Unplugged below this battery level (0-100) it waits.
    pub min_battery: u8,
}

impl Default for ConvSettings {
    fn default() -> Self {
        Self { paused: false, only_while_charging: false, min_battery: 30 }
    }
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq)]
pub struct ConvConditions {
    /// ProcessInfo thermal state serious or critical.
    pub hot: bool,
    pub low_power_mode: bool,
    pub charging: bool,
    /// 0-100, or a negative number when unknown.
    pub battery_level: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ConvGate {
    pub run: bool,
    /// Why it's waiting, for Settings ("Paused", "Waiting for charging", …).
    pub reason: String,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConvFailure {
    pub song_id: String,
    pub title: String,
    pub reason: String,
    pub at: f64,
    pub attempts: u32,
    /// The listener chose to keep it in its current format.
    pub kept: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ConvReport {
    pub failures: Vec<ConvFailure>,
    pub kept: u32,
    /// Seconds a song takes on this device (recent average), 0 if unknown.
    pub seconds_per_song: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    settings: ConvSettings,
    failures: HashMap<String, ConvFailure>,
    /// Recent conversion times (seconds), newest last.
    timings: Vec<f64>,
}

#[uniffi::export]
pub fn conv_settings() -> ConvSettings {
    store::load_shared::<State>(NS).settings.clone()
}

#[uniffi::export]
pub fn conv_settings_set(settings: ConvSettings) {
    let mut s: State = store::load(NS);
    s.settings = ConvSettings { min_battery: settings.min_battery.min(90), ..settings };
    store::save(NS, &s);
}

/// May the conversion pass run now?
#[uniffi::export]
pub fn conv_gate(conditions: ConvConditions) -> ConvGate {
    let s = conv_settings();
    let wait = |r: &str| ConvGate { run: false, reason: r.into() };
    if s.paused {
        return wait("Paused");
    }
    if conditions.hot {
        return wait("Waiting for the iPhone to cool down");
    }
    if s.only_while_charging && !conditions.charging {
        return wait("Waiting for charging");
    }
    if !conditions.charging {
        if conditions.low_power_mode {
            return wait("Waiting — Low Power Mode is on");
        }
        if conditions.battery_level >= 0.0 && conditions.battery_level < s.min_battery as f64 {
            return wait("Waiting for more battery");
        }
    }
    ConvGate { run: true, reason: String::new() }
}

/// A song converted (clears its failure; `seconds` feeds the estimate).
#[uniffi::export]
pub fn conv_record_success(song_id: String, seconds: f64) {
    let mut s: State = store::load(NS);
    s.failures.remove(&song_id);
    if seconds.is_finite() && seconds > 0.0 && seconds < 3600.0 {
        s.timings.push(seconds);
        let n = s.timings.len();
        if n > 40 {
            s.timings.drain(..n - 40);
        }
    }
    store::save(NS, &s);
}

/// A song didn't convert, and why (in words for the report).
#[uniffi::export]
pub fn conv_record_failure(song_id: String, title: String, reason: String) {
    let mut s: State = store::load(NS);
    let now = store::now();
    let e = s.failures.entry(song_id.clone()).or_insert(ConvFailure { song_id, title: title.clone(), reason: reason.clone(), at: now, attempts: 0, kept: false });
    e.title = title;
    e.reason = reason;
    e.at = now;
    e.attempts += 1;
    if s.failures.len() > MAX_FAILURES {
        let mut v: Vec<(String, f64)> = s.failures.iter().filter(|(_, f)| !f.kept).map(|(k, f)| (k.clone(), f.at)).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (k, _) in v.into_iter().take(s.failures.len() - MAX_FAILURES) {
            s.failures.remove(&k);
        }
    }
    store::save(NS, &s);
}

/// Should the pass try this song (not kept as is, not failed recently)?
#[uniffi::export]
pub fn conv_should_try(song_id: String) -> bool {
    let s = store::load_shared::<State>(NS);
    match s.failures.get(&song_id) {
        None => true,
        Some(f) if f.kept => false,
        Some(f) => store::now() - f.at > AUTO_RETRY_SECS * f.attempts.min(4) as f64,
    }
}

/// Retry: the next pass tries these again.
#[uniffi::export]
pub fn conv_retry(song_ids: Vec<String>) {
    let mut s: State = store::load(NS);
    for id in song_ids {
        s.failures.remove(&id);
    }
    store::save(NS, &s);
}

/// Keep as is: never convert these (until Retry).
#[uniffi::export]
pub fn conv_keep_as_is(song_ids: Vec<String>) {
    let mut s: State = store::load(NS);
    for id in song_ids {
        if let Some(f) = s.failures.get_mut(&id) {
            f.kept = true;
        }
    }
    store::save(NS, &s);
}

/// The song's id changed (it converted under a new name elsewhere).
#[uniffi::export]
pub fn conv_forget(song_ids: Vec<String>) {
    conv_retry(song_ids);
}

#[uniffi::export]
pub fn conv_report() -> ConvReport {
    let s = store::load_shared::<State>(NS);
    let mut failures: Vec<ConvFailure> = s.failures.values().cloned().collect();
    failures.sort_by(|a, b| a.kept.cmp(&b.kept).then(b.at.total_cmp(&a.at)));
    let kept = failures.iter().filter(|f| f.kept).count() as u32;
    let secs = if s.timings.is_empty() { 0.0 } else { s.timings.iter().sum::<f64>() / s.timings.len() as f64 };
    ConvReport { failures, kept, seconds_per_song: secs }
}

/// "About 25 minutes left" for `pending` songs (the pass converts in
/// batches, so this is working time, not wall time).
#[uniffi::export]
pub fn conv_eta_text(pending: u32) -> String {
    if pending == 0 {
        return "All done".into();
    }
    let per = conv_report().seconds_per_song;
    if per <= 0.0 {
        return format!("{pending} to go");
    }
    let mins = (per * pending as f64 / 60.0).ceil() as u64;
    match mins {
        0..=1 => format!("{pending} to go · about a minute of work"),
        2..=89 => format!("{pending} to go · about {mins} minutes of work"),
        _ => format!("{pending} to go · about {:.1} hours of work", mins as f64 / 60.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_rules() {
        let (_g, _d) = store::test_store();
        let c = |hot, lpm, charging, level| ConvConditions { hot, low_power_mode: lpm, charging, battery_level: level };
        assert!(conv_gate(c(false, false, false, 80.0)).run);
        assert_eq!(conv_gate(c(true, false, true, 80.0)).reason, "Waiting for the iPhone to cool down");
        assert!(!conv_gate(c(false, true, false, 80.0)).run);
        assert!(conv_gate(c(false, true, true, 80.0)).run, "plugged in: Low Power Mode doesn't matter");
        assert!(!conv_gate(c(false, false, false, 10.0)).run);
        assert!(conv_gate(c(false, false, false, -1.0)).run, "unknown battery (simulator)");
        conv_settings_set(ConvSettings { paused: false, only_while_charging: true, min_battery: 30 });
        assert_eq!(conv_gate(c(false, false, false, 90.0)).reason, "Waiting for charging");
        conv_settings_set(ConvSettings { paused: true, only_while_charging: false, min_battery: 30 });
        assert_eq!(conv_gate(c(false, false, true, 90.0)).reason, "Paused");
    }

    #[test]
    fn report_retry_and_keep() {
        let (_g, _d) = store::test_store();
        conv_record_failure("a".into(), "Song A".into(), "Couldn't read the audio".into());
        conv_record_failure("b".into(), "Song B".into(), "Not enough space".into());
        assert!(!conv_should_try("a".into()));
        assert!(conv_should_try("c".into()));
        conv_keep_as_is(vec!["b".into()]);
        let r = conv_report();
        assert_eq!((r.failures.len(), r.kept), (2, 1));
        assert!(!r.failures[0].kept, "open failures first");
        conv_retry(vec!["a".into()]);
        assert!(conv_should_try("a".into()));
        conv_record_success("b".into(), 12.0);
        conv_record_success("x".into(), 18.0);
        assert_eq!(conv_report().failures.len(), 0);
        assert_eq!(conv_eta_text(100), "100 to go · about 25 minutes of work");
        assert_eq!(conv_eta_text(0), "All done");
    }
}
