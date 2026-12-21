//! How the regular sound settings and the Advanced Sound Options (the
//! former Sound Lab) fit together. One place decides, for every Apple
//! device:
//!
//! * **Priority** -- an advanced option that does the same job as a basic
//!   one wins while it's on, and the basic one is held off in the engine
//!   (8D Pro over 8D Audio, Spatial Surround over Spatial Audio, Lumi Pure
//!   over every effect, the spatial options over Mono, EQ Studio over the
//!   basic Equalizer so two EQs never stack). `effective_basic`
//!   is what the engine gets; the screen greys the held-off rows and says
//!   which option is in charge.
//! * **Requirements** -- an advanced option that builds on a basic one
//!   can't run without it (Auto EQ learning needs the Equalizer and Auto EQ;
//!   adaptive haptics and Watch beat taps need Music Haptics; LumiBoost
//!   following each track reads ReplayGain loudness). `advanced_rules`
//!   names what to turn on first, so the screen can say so -- and offer to
//!   turn it on -- instead of an option that silently does nothing.
//! * **Smart telemetry** -- `sound_settings_snapshot` describes the
//!   combination compactly with a stable key; the app sends it only when the
//!   key changes (at most once a day otherwise), plus one event when someone
//!   tries an advanced option before its basic one.

use crate::soundplus::SoundLabSettings;
use serde_json::json;

/// The regular sound settings that matter to the advanced ones.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct BasicSound {
    pub equalizer: bool,
    pub auto_eq: bool,
    pub bass_boost: bool,
    pub reverb: bool,
    pub night_mode: bool,
    pub replay_gain: bool,
    pub eight_d: bool,
    pub spatial: bool,
    pub mono: bool,
    pub music_haptics: bool,
}

/// Where an advanced option stands.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct AdvancedRule {
    /// The advanced option ("eq_learn", "surround", ...).
    pub key: String,
    pub title: String,
    /// Basic settings to turn on first (their keys), empty when ready.
    pub needs: Vec<String>,
    /// "Turn on Equalizer and Auto EQ first" -- None when ready.
    pub needs_message: Option<String>,
    /// Basic settings this option holds off while it's on (their keys).
    pub overrides: Vec<String>,
}

/// A basic setting held off by an advanced one, for the basic row.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct BasicOverride {
    pub basic: String,
    /// "8D Pro (Advanced Sound Options) is handling this."
    pub message: String,
}

/// Display names of the basic settings, as the Sound settings label them.
pub fn basic_title(key: &str) -> &'static str {
    match key {
        "equalizer" => "Equalizer",
        "auto_eq" => "Auto EQ",
        "bass_boost" => "Bass Boost",
        "reverb" => "Reverb",
        "night_mode" => "Night Mode",
        "replay_gain" => "ReplayGain",
        "eight_d" => "8D Audio",
        "spatial" => "Spatial Audio",
        "mono" => "Mono Audio",
        "music_haptics" => "Music Haptics",
        _ => "",
    }
}

fn on(b: &BasicSound, key: &str) -> bool {
    match key {
        "equalizer" => b.equalizer,
        "auto_eq" => b.auto_eq,
        "bass_boost" => b.bass_boost,
        "reverb" => b.reverb,
        "night_mode" => b.night_mode,
        "replay_gain" => b.replay_gain,
        "eight_d" => b.eight_d,
        "spatial" => b.spatial,
        "mono" => b.mono,
        "music_haptics" => b.music_haptics,
        _ => false,
    }
}

/// Whether EQ Studio is on (its own store). Lumi Pure keeps it off, so it
/// never counts as active while Pure is.
fn studio_on(lab: &SoundLabSettings) -> bool {
    !lab.pure && crate::eqstudio::studio_current().enabled
}

/// (advanced key, title, requires, holds off, active?)
type RuleRow = (&'static str, &'static str, &'static [&'static str], &'static [&'static str], bool);

fn table(lab: &SoundLabSettings) -> Vec<RuleRow> {
    table_with(lab, studio_on(lab))
}

fn table_with(lab: &SoundLabSettings, studio: bool) -> Vec<RuleRow> {
    vec![
        // One EQ at a time: EQ Studio replaces the basic Equalizer (and the
        // Auto EQ that rides on it) while it's on.
        ("studio", "EQ Studio", &[], &["equalizer"], studio),
        ("pure", "Lumi Pure", &[], &["equalizer", "bass_boost", "reverb", "night_mode", "eight_d", "spatial"], lab.pure),
        ("true_peak", "True-peak limiter", &[], &[], lab.true_peak),
        ("contour", "Loudness contour", &[], &[], lab.contour),
        ("boost_track_aware", "LumiBoost follows each track", &["replay_gain"], &[], lab.boost_track_aware),
        ("boost_route_memory", "LumiBoost per output", &[], &[], lab.boost_route_memory),
        ("headphone_auto", "Headphone correction", &[], &[], lab.headphone_auto || lab.headphone_model.as_deref().is_some_and(|m| !m.is_empty())),
        ("hearing_tune", "Hearing Tune", &[], &[], lab.hearing_tune),
        ("surround", "Spatial Surround", &[], &["spatial", "mono"], lab.surround),
        ("orbit", "8D Pro", &[], &["eight_d", "mono"], lab.orbit_bars > 0),
        ("eq_learn", "Auto EQ learns from you", &["equalizer", "auto_eq"], &[], lab.eq_learn),
        ("haptics_adaptive", "Adaptive haptics", &["music_haptics"], &[], lab.haptics_adaptive),
        ("watch_taps", "Beat taps on Apple Watch", &["music_haptics"], &[], lab.watch_taps),
        ("auto_shuffle", "Auto-shuffle", &[], &[], lab.auto_shuffle_minutes > 0),
        ("smart_offline", "Smart offline", &[], &[], lab.smart_offline),
    ]
}

fn join_names(keys: &[String]) -> String {
    let names: Vec<&str> = keys.iter().map(|k| basic_title(k)).collect();
    match names.len() {
        0 => String::new(),
        1 => names[0].to_string(),
        n => format!("{} and {}", names[..n - 1].join(", "), names[n - 1]),
    }
}

/// Every advanced option: what it still needs and what it holds off.
#[uniffi::export]
pub fn advanced_rules(basic: BasicSound, lab: SoundLabSettings) -> Vec<AdvancedRule> {
    table(&lab)
        .into_iter()
        .map(|(key, title, needs, holds, _)| {
            let missing: Vec<String> = needs.iter().filter(|k| !on(&basic, k)).map(|k| k.to_string()).collect();
            let needs_message = (!missing.is_empty()).then(|| format!("Turn on {} first (in Sound above).", join_names(&missing)));
            AdvancedRule { key: key.into(), title: title.into(), needs: missing, needs_message, overrides: holds.iter().map(|k| k.to_string()).collect() }
        })
        .collect()
}

/// One advanced option's rule (None for an unknown key).
#[uniffi::export]
pub fn advanced_rule(basic: BasicSound, lab: SoundLabSettings, key: String) -> Option<AdvancedRule> {
    advanced_rules(basic, lab).into_iter().find(|r| r.key == key)
}

/// Basic settings held off right now, and by what.
#[uniffi::export]
pub fn basic_overrides(basic: BasicSound, lab: SoundLabSettings) -> Vec<BasicOverride> {
    let studio = studio_on(&lab);
    basic_overrides_with(basic, &lab, studio)
}

fn basic_overrides_with(basic: BasicSound, lab: &SoundLabSettings, studio: bool) -> Vec<BasicOverride> {
    let mut out: Vec<BasicOverride> = Vec::new();
    for (_, title, _, holds, active) in table_with(lab, studio) {
        if !active {
            continue;
        }
        for k in holds {
            // Only worth saying for a basic setting that's on (or, for Pure,
            // always: the listener may wonder why nothing changes).
            if (on(&basic, k) || title == "Lumi Pure") && !out.iter().any(|o| o.basic == *k) {
                out.push(BasicOverride { basic: k.to_string(), message: format!("{title} (Advanced Sound Options) is in charge of this while it's on.") });
            }
        }
    }
    out
}

/// What the engine should actually run: the basic settings with the ones
/// an active advanced option holds off turned off. (Requirements don't
/// change the basic side: an advanced option without its basic one simply
/// has nothing to build on -- `advanced_effective` says which are live.)
#[uniffi::export]
pub fn effective_basic(basic: BasicSound, lab: SoundLabSettings) -> BasicSound {
    let studio = studio_on(&lab);
    effective_basic_with(basic, &lab, studio)
}

fn effective_basic_with(basic: BasicSound, lab: &SoundLabSettings, studio: bool) -> BasicSound {
    let mut b = basic;
    for (_, _, _, holds, active) in table_with(lab, studio) {
        if !active {
            continue;
        }
        for k in holds {
            match *k {
                "equalizer" => b.equalizer = false,
                "bass_boost" => b.bass_boost = false,
                "reverb" => b.reverb = false,
                "night_mode" => b.night_mode = false,
                "eight_d" => b.eight_d = false,
                "spatial" => b.spatial = false,
                "mono" => b.mono = false,
                _ => {}
            }
        }
    }
    b
}

/// Sound Lab settings with the options whose basic setting is off turned
/// off (so e.g. Watch taps don't run while Music Haptics is off).
#[uniffi::export]
pub fn advanced_effective(basic: BasicSound, lab: SoundLabSettings) -> SoundLabSettings {
    let mut l = lab.clone();
    for r in advanced_rules(basic, lab) {
        if r.needs.is_empty() {
            continue;
        }
        match r.key.as_str() {
            "boost_track_aware" => l.boost_track_aware = false,
            "eq_learn" => l.eq_learn = false,
            "haptics_adaptive" => l.haptics_adaptive = false,
            "watch_taps" => l.watch_taps = false,
            _ => {}
        }
    }
    l
}

/// Compact, privacy-free description of the sound setup for telemetry:
/// `key` changes only when the combination does; `detail` is a JSON object.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SoundSnapshot {
    pub key: String,
    pub detail: String,
}

#[uniffi::export]
pub fn sound_settings_snapshot(basic: BasicSound, lab: SoundLabSettings) -> SoundSnapshot {
    let basic_on: Vec<&str> = ["equalizer", "auto_eq", "bass_boost", "reverb", "night_mode", "replay_gain", "eight_d", "spatial", "mono", "music_haptics"].into_iter().filter(|k| on(&basic, k)).collect();
    let adv_on: Vec<&str> = table(&lab).into_iter().filter(|t| t.4).map(|t| t.0).collect();
    let rules = advanced_rules(basic.clone(), lab.clone());
    let blocked: Vec<&str> = rules.iter().filter(|r| !r.needs.is_empty() && adv_on.contains(&r.key.as_str())).map(|r| r.key.as_str()).collect();
    let held: Vec<String> = basic_overrides(basic, lab.clone()).into_iter().map(|o| o.basic).collect();
    let key = format!("b:{}|a:{}|o{}|s{}", basic_on.join(","), adv_on.join(","), lab.orbit_bars, lab.auto_shuffle_minutes);
    let detail = json!({
        "basic": basic_on, "advanced": adv_on, "blocked": blocked, "heldOff": held,
        "orbitBars": lab.orbit_bars, "shuffleMinutes": lab.auto_shuffle_minutes,
        "headphoneModel": lab.headphone_model.is_some(),
    });
    SoundSnapshot { key, detail: detail.to_string() }
}

/// Whether to send a snapshot now: the combination changed, or a day passed.
#[uniffi::export]
pub fn sound_snapshot_due(key: String, last_key: Option<String>, last_sent_epoch: f64, now_epoch: f64) -> bool {
    last_key.as_deref() != Some(key.as_str()) || now_epoch - last_sent_epoch >= 86_400.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lab() -> SoundLabSettings {
        SoundLabSettings { pure: false, orbit_bars: 0, surround: false, eq_learn: false, watch_taps: false, haptics_adaptive: false, boost_track_aware: false, ..SoundLabSettings::default() }
    }

    #[test]
    fn advanced_holds_basic_off() {
        let basic = BasicSound { eight_d: true, spatial: true, mono: true, equalizer: true, ..Default::default() };
        let mut l = lab();
        l.orbit_bars = 4;
        let e = effective_basic(basic.clone(), l.clone());
        assert!(!e.eight_d && !e.mono && e.spatial && e.equalizer);
        let o = basic_overrides(basic.clone(), l.clone());
        assert!(o.iter().any(|x| x.basic == "eight_d" && x.message.starts_with("8D Pro")));
        l.pure = true;
        let e = effective_basic(basic, l);
        assert!(!e.equalizer && !e.spatial);
    }

    #[test]
    fn eq_studio_and_the_basic_equalizer_never_stack() {
        let basic = BasicSound { equalizer: true, auto_eq: true, bass_boost: true, ..Default::default() };
        let e = effective_basic_with(basic.clone(), &lab(), true);
        assert!(!e.equalizer, "the basic EQ is held off while EQ Studio is on");
        assert!(e.bass_boost && e.auto_eq, "only the Equalizer itself is replaced");
        let o = basic_overrides_with(basic.clone(), &lab(), true);
        assert!(o.iter().any(|x| x.basic == "equalizer" && x.message.starts_with("EQ Studio")));
        // Studio off: the basic EQ runs as before.
        assert!(effective_basic_with(basic.clone(), &lab(), false).equalizer);
        assert!(basic_overrides_with(basic, &lab(), false).is_empty());
        // Pure keeps EQ Studio off (studio_on) and holds the EQ itself.
        let mut l = lab();
        l.pure = true;
        assert!(!studio_on(&l));
    }

    #[test]
    fn requirements_are_named() {
        let mut l = lab();
        l.eq_learn = true;
        l.watch_taps = true;
        let r = advanced_rule(BasicSound::default(), l.clone(), "eq_learn".into()).unwrap();
        assert_eq!(r.needs, vec!["equalizer", "auto_eq"]);
        assert_eq!(r.needs_message.as_deref(), Some("Turn on Equalizer and Auto EQ first (in Sound above)."));
        let eff = advanced_effective(BasicSound::default(), l.clone());
        assert!(!eff.eq_learn && !eff.watch_taps);
        let ready = BasicSound { equalizer: true, auto_eq: true, music_haptics: true, ..Default::default() };
        let eff = advanced_effective(ready.clone(), l.clone());
        assert!(eff.eq_learn && eff.watch_taps);
        assert!(advanced_rule(ready, l, "watch_taps".into()).unwrap().needs_message.is_none());
    }

    #[test]
    fn snapshot_key_follows_the_combination() {
        let a = sound_settings_snapshot(BasicSound { equalizer: true, ..Default::default() }, lab());
        let b = sound_settings_snapshot(BasicSound { equalizer: true, ..Default::default() }, lab());
        let mut l = lab();
        l.surround = true;
        let c = sound_settings_snapshot(BasicSound { equalizer: true, ..Default::default() }, l);
        assert_eq!(a.key, b.key);
        assert_ne!(a.key, c.key);
        assert!(c.detail.contains("\"surround\""));
        assert!(sound_snapshot_due(a.key.clone(), Some(a.key.clone()), 0.0, 90_000.0));
        assert!(!sound_snapshot_due(a.key.clone(), Some(a.key), 10.0, 100.0));
    }
}
