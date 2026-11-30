//! Which audio settings apply when the track changes, and where a direct
//! edit is saved (moved out of the app's AudioPlayerManager, 2026-11-30).
//!
//! The app's AudioSettings travel as their JSON (Swift's Codable keys:
//! `speed`, `pitchSemitones`, EQ, effects, ...); this module only reasons
//! about keys, so new settings need no change here.
//!
//! Fixes "pitch and speed randomly change between songs":
//! * A playlist's saved audio override used to leak into the user's global
//!   default: any edit (an EQ tweak) while it was active saved the *whole*
//!   active settings -- the playlist's tempo included -- as the default, so
//!   every later song got that pitch. Now only the fields the user actually
//!   changed are written to the default ([`merge_audio_edit`]).
//! * Saving EQ/effects for one song or playlist also froze whatever speed and
//!   pitch happened to be on. An override now only sets the tempo when it was
//!   saved with a non-neutral one; otherwise the default's tempo stays
//!   ([`resolve_track_audio`]).

use serde_json::{Map, Value};

const SPEED: &str = "speed";
const PITCH: &str = "pitchSemitones";

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ResolvedAudio {
    /// The settings to play the new track with (AudioSettings JSON).
    pub settings_json: String,
    /// "track", "playlist" or "default".
    pub source: String,
    /// The tempo came from the override (else from the default).
    pub tempo_from_override: bool,
}

fn obj(s: &str) -> Map<String, Value> {
    serde_json::from_str::<Value>(s).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

fn num(m: &Map<String, Value>, k: &str, d: f64) -> f64 {
    m.get(k).and_then(Value::as_f64).unwrap_or(d)
}

/// Speed/pitch values no control produces (slider leftovers) -> neutral.
/// Same rule as the app's `withCleanTempo`: 0.1 st and 0.01x steps are kept.
fn clean_tempo(m: &mut Map<String, Value>) {
    let p = num(m, PITCH, 0.0);
    if ((p * 10.0) - (p * 10.0).round()).abs() > 0.001 {
        m.insert(PITCH.into(), Value::from(0.0));
    }
    let v = num(m, SPEED, 1.0);
    if ((v * 100.0) - (v * 100.0).round()).abs() > 0.001 || !(0.1..=8.0).contains(&v) {
        m.insert(SPEED.into(), Value::from(1.0));
    }
}

fn neutral_tempo(m: &Map<String, Value>) -> bool {
    (num(m, SPEED, 1.0) - 1.0).abs() < 1e-3 && num(m, PITCH, 0.0).abs() < 1e-3
}

/// Settings for the next track: its own override, else its playlist's, else
/// the default. An override whose tempo is neutral keeps the default's tempo.
#[uniffi::export]
pub fn resolve_track_audio(default_json: String, track_override_json: Option<String>, playlist_override_json: Option<String>) -> ResolvedAudio {
    let default = obj(&default_json);
    let (over, source) = match (track_override_json.filter(|s| !s.trim().is_empty()), playlist_override_json.filter(|s| !s.trim().is_empty())) {
        (Some(t), _) => (Some(obj(&t)), "track"),
        (None, Some(p)) => (Some(obj(&p)), "playlist"),
        _ => (None, "default"),
    };
    let (mut out, from_override) = match over {
        None => (default.clone(), false),
        Some(mut o) => {
            let pinned = !neutral_tempo(&o);
            if !pinned {
                for k in [SPEED, PITCH] {
                    match default.get(k) {
                        Some(v) => o.insert(k.into(), v.clone()),
                        None => o.remove(k),
                    };
                }
            }
            (o, pinned)
        }
    };
    clean_tempo(&mut out);
    ResolvedAudio { settings_json: Value::Object(out).to_string(), source: source.into(), tempo_from_override: from_override }
}

/// The new global default after a direct edit `old -> new` while no
/// per-track override is active: only the changed fields are taken over, so
/// a playlist override that's playing never becomes the default.
#[uniffi::export]
pub fn merge_audio_edit(default_json: String, old_json: String, new_json: String) -> String {
    let (mut d, old, new) = (obj(&default_json), obj(&old_json), obj(&new_json));
    for (k, v) in &new {
        if old.get(k) != Some(v) {
            d.insert(k.clone(), v.clone());
        }
    }
    for k in old.keys() {
        if !new.contains_key(k) {
            d.remove(k);
        }
    }
    clean_tempo(&mut d);
    Value::Object(d).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn get(s: &str, k: &str) -> f64 {
        obj(s)[k].as_f64().unwrap()
    }

    #[test]
    fn override_without_tempo_keeps_the_default_tempo() {
        let d = r#"{"speed":1.0,"pitchSemitones":0.0,"eqPreset":"flat"}"#.to_string();
        let pl = r#"{"speed":1.0,"pitchSemitones":0.0,"eqPreset":"bass"}"#.to_string();
        let r = resolve_track_audio(d.clone(), None, Some(pl));
        assert_eq!(r.source, "playlist");
        assert!(!r.tempo_from_override);
        assert_eq!(obj(&r.settings_json)["eqPreset"], "bass");
        // default with a deliberate tempo, override neutral: default tempo wins
        let d2 = r#"{"speed":1.25,"pitchSemitones":-1.0}"#.to_string();
        let r = resolve_track_audio(d2, Some(r#"{"speed":1.0,"pitchSemitones":0.0,"eqPreset":"x"}"#.into()), None);
        assert_eq!((get(&r.settings_json, "speed"), get(&r.settings_json, "pitchSemitones")), (1.25, -1.0));
    }

    #[test]
    fn override_with_tempo_pins_it_and_track_beats_playlist() {
        let d = r#"{"speed":1.0,"pitchSemitones":0.0}"#.to_string();
        let r = resolve_track_audio(d, Some(r#"{"speed":0.9,"pitchSemitones":-2.0}"#.into()), Some(r#"{"speed":1.5}"#.into()));
        assert_eq!(r.source, "track");
        assert!(r.tempo_from_override);
        assert_eq!(get(&r.settings_json, "speed"), 0.9);
    }

    #[test]
    fn edits_under_a_playlist_override_only_change_what_was_edited() {
        // playlist override active: pitch -0.5, eq "bass"; default is neutral/flat
        let default = r#"{"speed":1.0,"pitchSemitones":0.0,"eqPreset":"flat","volume":1.0}"#.to_string();
        let old = r#"{"speed":1.0,"pitchSemitones":-0.5,"eqPreset":"bass","volume":1.0}"#.to_string();
        let new = r#"{"speed":1.0,"pitchSemitones":-0.5,"eqPreset":"bass","volume":0.8}"#.to_string();
        let d = merge_audio_edit(default, old, new);
        assert_eq!(get(&d, "pitchSemitones"), 0.0, "the playlist's pitch must not leak into the default");
        assert_eq!(obj(&d)["eqPreset"], "flat");
        assert_eq!(get(&d, "volume"), 0.8);
    }

    #[test]
    fn slider_leftovers_are_cleaned() {
        let r = resolve_track_audio(r#"{"speed":1.0,"pitchSemitones":-0.64}"#.into(), None, None);
        assert_eq!(get(&r.settings_json, "pitchSemitones"), 0.0);
    }
}
