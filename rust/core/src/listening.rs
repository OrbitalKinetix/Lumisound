//! Listening correction: headphone models (measured curves flattened to the
//! Harman target), Hearing Tune (a quick hearing check that becomes a
//! personal curve per ear), and how the two combine into the engine's
//! correction stage (`engine::pro::Correction`).
//!
//! Headphone curves come from the AutoEq project (MIT licence; measurements
//! by oratory1990, crinacle, Rtings and others, credited per model) and are
//! bundled, so nothing is fetched at playback time.

use crate::engine::pro::{safe_preamp, FilterKind, PeqBand};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

// ---------------------------------------------------------------------------
// Headphone models
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
struct Catalogue {
    models: Vec<RawModel>,
}

#[derive(Deserialize)]
struct RawModel {
    name: String,
    source: String,
    kind: String,
    preamp: f32,
    bands: Vec<(String, f32, f32, f32)>,
}

static CATALOGUE: LazyLock<Vec<RawModel>> = LazyLock::new(|| serde_json::from_str::<Catalogue>(include_str!("presets/headphones.json")).map(|c| c.models).unwrap_or_default());

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HeadphoneModel {
    /// Shown and stored as-is ("Apple AirPods Max").
    pub name: String,
    /// "over-ear", "in-ear" or "earbud".
    pub kind: String,
    /// Who measured it ("oratory1990", "Rtings on HMS II.3"...).
    pub source: String,
}

#[uniffi::export]
pub fn headphone_models() -> Vec<HeadphoneModel> {
    CATALOGUE.iter().map(|m| HeadphoneModel { name: m.name.clone(), kind: m.kind.clone(), source: m.source.clone() }).collect()
}

fn kind_of(s: &str) -> FilterKind {
    match s {
        "low_shelf" => FilterKind::LowShelf,
        "high_shelf" => FilterKind::HighShelf,
        _ => FilterKind::Peak,
    }
}

/// The correction filters for a model (same for both ears) and its preamp.
pub fn headphone_bands(name: &str) -> Option<(Vec<PeqBand>, f32)> {
    let m = CATALOGUE.iter().find(|m| m.name.eq_ignore_ascii_case(name))?;
    let bands = m.bands.iter().map(|(k, f, g, q)| PeqBand { kind: kind_of(k), freq: *f, gain_db: *g, q: *q }).collect();
    Some((bands, m.preamp))
}

fn tokens(s: &str) -> Vec<String> {
    s.to_lowercase()
        // "Buds+" / "Buds +" is a different model from "Buds".
        .replace('+', " plus ")
        .replace("’s", " ")
        .replace("'s", " ")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// The model an output's name most likely is ("Sam’s AirPods Pro" ->
/// "Apple AirPods Pro", "WH-1000XM5" -> "Sony WH-1000XM5"). Every word of
/// the model except the brand must appear in the output name, so a guess is
/// never a different model of the same brand. None when nothing fits.
#[uniffi::export]
pub fn headphone_match(port_name: String) -> Option<String> {
    const BRANDS: &[&str] = &["apple", "sony", "bose", "samsung", "google", "sennheiser", "beats", "audio", "technica", "beyerdynamic", "jabra", "jbl", "anker", "soundcore", "skullcandy", "hyperx", "logitech", "razer", "nothing", "wireless", "headphones", "generation", "xiaomi", "huawei", "oneplus", "edifier", "philips", "marshall", "bang", "olufsen", "koss", "shure", "tozo", "earfun", "jlab", "raycon", "soundpeats"];
    let mut port = tokens(&port_name);
    // Short forms Bluetooth names use for words in the model names
    // ("Bose QC45", "MOMENTUM TW 3", "Bose NC 700 HP").
    for (short, long) in [("qc", &["quietcomfort"][..]), ("tw", &["true", "wireless"][..]), ("tws", &["true", "wireless"][..]), ("nc", &["noise", "cancelling"][..]), ("anc", &["noise", "cancelling"][..])] {
        if port.iter().any(|t| t == short || (t.starts_with(short) && t[short.len()..].chars().all(|c| c.is_ascii_digit()) && t.len() > short.len())) {
            port.extend(long.iter().map(|w| w.to_string()));
        }
    }
    // "QC45" -> also "45".
    let digits: Vec<String> = port.iter().filter_map(|t| {
        let n = t.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        (n.len() < t.len() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) && matches!(&t[..t.len() - n.len()], "qc" | "nc" | "tw")).then(|| n.to_string())
    }).collect();
    port.extend(digits);
    let joined = port.concat();
    let mut best: Option<(usize, usize, &str)> = None;
    for m in CATALOGUE.iter() {
        // Measurement-condition notes in parentheses aren't part of the name.
        let base = m.name.split('(').next().unwrap_or(&m.name);
        let need: Vec<String> = tokens(base).into_iter().filter(|t| !BRANDS.contains(&t.as_str())).collect();
        if need.is_empty() {
            continue;
        }
        let ok = need.iter().all(|t| port.contains(t) || joined.contains(t.as_str()));
        if !ok {
            continue;
        }
        // ...unless the parentheses hold the model itself ("Nothing ear (a)",
        // "(2)", "(stick)"): every word of them in the output name counts.
        let paren: Vec<String> = m.name.split_once('(').map(|(_, p)| tokens(p)).unwrap_or_default();
        let paren_hit = if !paren.is_empty() && paren.iter().all(|t| port.contains(t)) { paren.len() } else { 0 };
        let extra = tokens(&m.name).len();
        let score = (need.len() + paren_hit, usize::MAX - extra);
        if best.is_none_or(|b| (b.0, b.1) < score) {
            best = Some((score.0, score.1, m.name.as_str()));
        }
    }
    best.map(|b| b.2.to_string())
}

// ---------------------------------------------------------------------------
// Hearing Tune
// ---------------------------------------------------------------------------

/// Test tones (Hz), both ears.
pub const HEARING_FREQS: [f32; 7] = [250.0, 500.0, 1000.0, 2000.0, 4000.0, 6000.0, 8000.0];
const START_DB: f32 = -40.0;
const FLOOR_DB: f32 = -90.0;
const CEIL_DB: f32 = -10.0;

#[derive(uniffi::Record, Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct HearingProfile {
    /// Threshold (dBFS of the test tone) per frequency, left ear.
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    /// When it was taken (Unix seconds) and with what (output name).
    pub taken_at: f64,
    pub output: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HearingStep {
    pub freq: f32,
    /// 0 left, 1 right.
    pub ear: u8,
    pub level_db: f32,
    /// Tone number (1-based) and how many there are.
    pub index: u32,
    pub total: u32,
}

#[derive(Default)]
struct Track {
    level: f32,
    reversals: Vec<f32>,
    last_heard: Option<bool>,
    done: Option<f32>,
}

/// A short up/down staircase per tone: 10 dB down after each "heard", 5 dB
/// up after each "not heard"; the threshold is the mean of the last levels
/// where the answer flipped (3 flips, or the floor/ceiling).
#[derive(uniffi::Object)]
pub struct HearingTest {
    steps: std::sync::Mutex<(usize, Vec<Track>)>,
    output: String,
}

#[uniffi::export]
impl HearingTest {
    #[uniffi::constructor]
    pub fn new(output: String) -> std::sync::Arc<Self> {
        let tracks = (0..HEARING_FREQS.len() * 2).map(|_| Track { level: START_DB, ..Default::default() }).collect();
        std::sync::Arc::new(Self { steps: std::sync::Mutex::new((0, tracks)), output })
    }

    /// The tone to play now; None when the test is finished.
    pub fn current(&self) -> Option<HearingStep> {
        let st = self.steps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (i, tracks) = (&st.0, &st.1);
        let t = tracks.get(*i)?;
        Some(HearingStep { freq: HEARING_FREQS[i % HEARING_FREQS.len()], ear: (i / HEARING_FREQS.len()) as u8, level_db: t.level, index: *i as u32 + 1, total: tracks.len() as u32 })
    }

    /// The listener heard (true) or didn't hear (false) the current tone.
    pub fn answer(&self, heard: bool) {
        let mut st = self.steps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let i = st.0;
        let Some(t) = st.1.get_mut(i) else { return };
        if t.last_heard.is_some_and(|h| h != heard) {
            t.reversals.push(t.level);
        }
        t.last_heard = Some(heard);
        t.level = if heard { t.level - 10.0 } else { t.level + 5.0 };
        let finished = if t.reversals.len() >= 3 {
            Some(t.reversals.iter().sum::<f32>() / t.reversals.len() as f32)
        } else if t.level < FLOOR_DB {
            Some(FLOOR_DB)
        } else if t.level > CEIL_DB {
            Some(CEIL_DB)
        } else {
            None
        };
        if let Some(th) = finished {
            t.done = Some(th);
            st.0 += 1;
        }
    }

    /// The finished profile (also saved); None until every tone is done.
    pub fn result(&self) -> Option<HearingProfile> {
        let st = self.steps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if st.1.iter().any(|t| t.done.is_none()) {
            return None;
        }
        let n = HEARING_FREQS.len();
        let th: Vec<f32> = st.1.iter().map(|t| t.done.unwrap_or(START_DB)).collect();
        let p = HearingProfile { left: th[..n].to_vec(), right: th[n..].to_vec(), taken_at: crate::store::now(), output: self.output.clone() };
        crate::store::save("hearing_profile", &p);
        Some(p)
    }
}

/// The saved Hearing Tune profile (None if never taken).
#[uniffi::export]
pub fn hearing_profile() -> Option<HearingProfile> {
    let p: HearingProfile = crate::store::load("hearing_profile");
    (!p.left.is_empty()).then_some(p)
}

#[uniffi::export]
pub fn hearing_profile_clear() {
    crate::store::save("hearing_profile", &HearingProfile::default());
}

/// One ear's personal curve. Thresholds are relative (no calibrated SPL):
/// the loss at a tone is how much louder it had to be than this ear's best
/// tone. Partial compensation (40% of the loss, the "partial gain" rule
/// hearing aids use), only above 5 dB of loss, at most +10 dB.
pub fn hearing_bands(thresholds: &[f32]) -> Vec<PeqBand> {
    let best = thresholds.iter().copied().fold(f32::INFINITY, f32::min);
    if !best.is_finite() {
        return Vec::new();
    }
    thresholds
        .iter()
        .zip(HEARING_FREQS.iter())
        .filter_map(|(&t, &f)| {
            let loss = t - best;
            (loss > 5.0).then(|| PeqBand { kind: if f >= 8000.0 { FilterKind::HighShelf } else { FilterKind::Peak }, freq: f, gain_db: (loss * 0.4).min(10.0), q: 1.2 })
        })
        .collect()
}

/// A test tone as a WAV file: `freq` Hz at `level_db` dBFS in one ear,
/// 1.2 s with 60 ms fades (no clicks), 48 kHz stereo 16-bit.
#[uniffi::export]
pub fn hearing_tone_wav(freq: f32, level_db: f32, ear: u8, path: String) -> bool {
    let rate = 48_000u32;
    let n = (rate as f32 * 1.2) as usize;
    let fade = (rate as f32 * 0.06) as usize;
    let amp = 10f32.powf(level_db.clamp(-100.0, 0.0) / 20.0);
    let mut data = Vec::with_capacity(44 + n * 4);
    let bytes = (n * 4) as u32;
    data.extend_from_slice(b"RIFF");
    data.extend_from_slice(&(36 + bytes).to_le_bytes());
    data.extend_from_slice(b"WAVEfmt ");
    data.extend_from_slice(&16u32.to_le_bytes());
    data.extend_from_slice(&1u16.to_le_bytes());
    data.extend_from_slice(&2u16.to_le_bytes());
    data.extend_from_slice(&rate.to_le_bytes());
    data.extend_from_slice(&(rate * 4).to_le_bytes());
    data.extend_from_slice(&4u16.to_le_bytes());
    data.extend_from_slice(&16u16.to_le_bytes());
    data.extend_from_slice(b"data");
    data.extend_from_slice(&bytes.to_le_bytes());
    for i in 0..n {
        let env = (i.min(n - 1 - i) as f32 / fade as f32).min(1.0);
        let s = (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin() * amp * env;
        let v = (s * 32767.0).round() as i16;
        let (l, r) = if ear == 0 { (v, 0) } else { (0, v) };
        data.extend_from_slice(&l.to_le_bytes());
        data.extend_from_slice(&r.to_le_bytes());
    }
    std::fs::write(path, data).is_ok()
}

// ---------------------------------------------------------------------------
// Combined
// ---------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ListeningFilters {
    pub left: Vec<PeqBand>,
    pub right: Vec<PeqBand>,
    pub preamp_db: f32,
}

/// What `AudioEngine::set_correction` should get for a headphone model
/// (None/empty = no correction) and whether Hearing Tune is on.
#[uniffi::export]
pub fn listening_filters(headphone: Option<String>, hearing_tune: bool) -> ListeningFilters {
    let (hp, hp_pre) = headphone.as_deref().and_then(headphone_bands).unwrap_or_default();
    let (mut left, mut right) = (hp.clone(), hp);
    if hearing_tune {
        if let Some(p) = hearing_profile() {
            left.extend(hearing_bands(&p.left));
            right.extend(hearing_bands(&p.right));
        }
    }
    let pre = safe_preamp(&left).min(safe_preamp(&right)).min(hp_pre.min(0.0));
    ListeningFilters { left, right, preamp_db: pre }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogue_loads_and_matches_output_names() {
        assert!(headphone_models().len() >= 40);
        assert_eq!(headphone_match("Sam’s AirPods Max".into()).as_deref(), Some("Apple AirPods Max"));
        assert!(headphone_match("Desmond's AirPods Pro".into()).unwrap().contains("AirPods Pro"));
        assert_eq!(headphone_match("WH-1000XM5".into()).as_deref(), Some("Sony WH-1000XM5"));
        assert_eq!(headphone_match("Galaxy Buds2 Pro (1A2B)".into()).as_deref(), Some("Samsung Galaxy Buds2 Pro"));
        // Non-Apple earbuds and headphones by the names they advertise over Bluetooth.
        for (port, model) in [
            ("Bose QC45", "Bose QuietComfort 45"),
            ("MOMENTUM TW 3", "Sennheiser Momentum True Wireless 3"),
            ("Beats Studio Buds+", "Beats Studio Buds+"),
            ("Beats Studio Buds", "Beats Studio Buds"),
            ("Pixel Buds A-Series", "Google Pixel Buds A-Series"),
            ("soundcore Life Q30", "Anker Soundcore Life Q30"),
            ("Jabra Elite 75t", "Jabra Elite 75t"),
            ("JBL TUNE510BT", "JBL Tune 510BT"),
            ("Galaxy Buds Live (A1B2)", "Samsung Galaxy Buds Live"),
            ("Nothing Ear (a)", "Nothing ear (a)"),
            ("Nothing Ear (2)", "Nothing ear (2)"),
            ("Nothing Ear", "Nothing ear"),
            ("WF-C700N", "Sony WF-C700N"),
            ("OnePlus Buds Pro 2", "OnePlus Buds Pro 2"),
            ("Bose NC 700 HP", "Bose Noise Cancelling Headphones 700"),
        ] {
            assert_eq!(headphone_match(port.into()).as_deref(), Some(model), "{port}");
        }
        assert!(headphone_models().len() >= 130);
        assert_eq!(headphone_match("Car Bluetooth".into()), None);
        assert_eq!(headphone_match("Speaker".into()), None);
        let (bands, pre) = headphone_bands("Apple AirPods Max").unwrap();
        assert!(!bands.is_empty() && pre <= 0.0);
    }

    #[test]
    fn staircase_finds_a_threshold_and_curve_compensates_partially() {
        let t = HearingTest::new("test".into());
        // Simulated listener: hears anything above -60 dB, except -45 dB at 4 kHz+.
        while let Some(step) = t.current() {
            let limit = if step.freq >= 4000.0 { -45.0 } else { -60.0 };
            t.answer(step.level_db >= limit);
        }
        let p = t.result().unwrap();
        assert_eq!(p.left.len(), HEARING_FREQS.len());
        assert!(p.left[0] < -55.0 && p.left[4] > -52.0, "{:?}", p.left);
        let bands = hearing_bands(&p.left);
        assert!(bands.iter().all(|b| b.freq >= 4000.0 && b.gain_db > 3.0 && b.gain_db <= 10.0), "{bands:?}");
    }

    #[test]
    fn tone_wav_is_well_formed() {
        let path = std::env::temp_dir().join(format!("lumi-tone-{}.wav", std::process::id()));
        assert!(hearing_tone_wav(1000.0, -30.0, 1, path.to_string_lossy().into()));
        let b = std::fs::read(&path).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(b.len(), 44 + 57_600 * 4);
        // Left channel silent.
        assert!(b[44..].chunks(4).all(|f| f[0] == 0 && f[1] == 0));
        let _ = std::fs::remove_file(path);
    }
}
