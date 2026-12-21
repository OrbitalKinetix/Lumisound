//! EQ Studio, the app side (2026-12-18, E1–E15). The sound itself is
//! `engine::studio`; this keeps the listener's settings with undo/redo,
//! reads and writes other apps' EQ files, fits curves to bands, draws the
//! curve, measures speakers/headphones with a sweep, and picks a preset by
//! context (output, genre, time of day).

use crate::engine::dsp::Biquad;
use crate::engine::studio::{self, Placement, StudioBand, StudioFilter, StudioSettings, shape_of};
use serde::{Deserialize, Serialize};

const NS: &str = "eq_studio";
const HISTORY: usize = 50;
const RATE: f32 = 48_000.0;

#[derive(Serialize, Deserialize, Default)]
struct State {
    current: Option<StudioSettings>,
    undo: Vec<StudioSettings>,
    redo: Vec<StudioSettings>,
    presets: Vec<StudioPreset>,
    rules: Vec<StudioRule>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StudioPreset {
    pub id: String,
    pub name: String,
    pub settings: StudioSettings,
}

fn load() -> State {
    crate::store::load(NS)
}
fn save(s: &State) {
    crate::store::save(NS, s);
}

/// Every value made safe and the band list capped (16).
fn clean(mut s: StudioSettings) -> StudioSettings {
    s.bands = s.bands.iter().take(studio::MAX_BANDS).map(|b| studio::sanitize(b, RATE)).collect();
    let mut dynamic = 0;
    for b in &mut s.bands {
        if b.dynamic {
            dynamic += 1;
            b.dynamic = dynamic <= studio::MAX_DYN;
        }
    }
    let f = |x: f32, lo: f32, hi: f32, d: f32| if x.is_finite() { x.clamp(lo, hi) } else { d };
    s.preamp_db = f(s.preamp_db, -24.0, 0.0, 0.0);
    s.transient = f(s.transient, 0.0, 1.0, 0.0);
    s.vocal_db = f(s.vocal_db, -6.0, 6.0, 0.0);
    s
}

#[uniffi::export]
pub fn studio_current() -> StudioSettings {
    load().current.unwrap_or_default()
}

/// What the engine plays for this output: the listener's Studio, plus
/// LumiBoost 2.0's parts that live in the same stage (transient restore,
/// the speaker guard on the built-in speaker) even when the Studio is off.
/// Those two come only from the boost (see `effective_with`).
#[uniffi::export]
pub fn studio_effective(route: crate::engine::boost::BoostRoute) -> StudioSettings {
    let pure = crate::soundplus::sound_lab_settings().pure;
    effective_with(studio_current(), &crate::boostplus::boost_route_settings(route), route == crate::engine::boost::BoostRoute::Speaker, pure)
}

/// One owner per control: transient restore and the speaker guard belong to
/// LumiBoost 2.0 (per output), so a value left in an older Studio save can't
/// run beside the boost's own. Lumi Pure (no effects) keeps the Studio's
/// bands off; the boost's parts still follow the boost.
fn effective_with(mut s: StudioSettings, b: &crate::boostplus::RouteBoost, speaker: bool, pure: bool) -> StudioSettings {
    if !s.enabled || pure {
        s = StudioSettings { enabled: false, ..Default::default() };
    }
    s.transient = if b.transient.is_finite() { b.transient.clamp(0.0, 1.0) } else { 0.0 };
    s.speaker_guard = speaker && b.amount_db > 0.0;
    s.enabled = s.enabled || s.transient > 0.0 || s.speaker_guard;
    s
}

/// Save an edit (undoable). Returns what was stored (cleaned). Drags that
/// send many edits a second: pass `merge` for every step after the first so
/// one drag is one undo step.
#[uniffi::export]
pub fn studio_edit(settings: StudioSettings, merge: bool) -> StudioSettings {
    let mut st = load();
    let s = clean(settings);
    let prev = st.current.clone().unwrap_or_default();
    if prev == s {
        return s;
    }
    if !merge {
        st.undo.push(prev);
        if st.undo.len() > HISTORY {
            st.undo.remove(0);
        }
    }
    st.redo.clear();
    st.current = Some(s.clone());
    save(&st);
    crate::sync2::sync2_record_change("eq".into(), "studio".into(), serde_json::to_string(&s).ok(), false);
    s
}

/// Another device changed the Studio (sync pull): take it, no undo step,
/// no echo back to the server.
pub(crate) fn apply_remote(body: &str) {
    if let Ok(s) = serde_json::from_str::<StudioSettings>(body) {
        let mut st = load();
        st.current = Some(clean(s));
        save(&st);
    }
}

#[uniffi::export]
pub fn studio_undo() -> Option<StudioSettings> {
    let mut st = load();
    let prev = st.undo.pop()?;
    st.redo.push(st.current.clone().unwrap_or_default());
    st.current = Some(prev.clone());
    save(&st);
    Some(prev)
}

#[uniffi::export]
pub fn studio_redo() -> Option<StudioSettings> {
    let mut st = load();
    let next = st.redo.pop()?;
    st.undo.push(st.current.clone().unwrap_or_default());
    st.current = Some(next.clone());
    save(&st);
    Some(next)
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct UndoState {
    pub can_undo: bool,
    pub can_redo: bool,
}

#[uniffi::export]
pub fn studio_undo_state() -> UndoState {
    let st = load();
    UndoState { can_undo: !st.undo.is_empty(), can_redo: !st.redo.is_empty() }
}

#[uniffi::export]
pub fn studio_presets() -> Vec<StudioPreset> {
    let mut v = builtin_presets();
    v.extend(load().presets);
    v
}

#[uniffi::export]
pub fn studio_preset_save(name: String, settings: StudioSettings) -> StudioPreset {
    let mut st = load();
    let name: String = name.trim().chars().take(40).collect();
    let id = format!("user:{}", uuid::Uuid::new_v4());
    let p = StudioPreset { id, name: if name.is_empty() { "My EQ".into() } else { name }, settings: clean(settings) };
    st.presets.push(p.clone());
    st.presets.truncate(100);
    save(&st);
    p
}

#[uniffi::export]
pub fn studio_preset_delete(id: String) {
    let mut st = load();
    st.presets.retain(|p| p.id != id);
    st.rules.retain(|r| r.preset_id != id);
    save(&st);
}

fn pk(f: f32, g: f32, q: f32) -> StudioBand {
    StudioBand { enabled: true, kind: StudioFilter::Peak, freq: f, gain_db: g, q, placement: Placement::Stereo, dynamic: false, threshold_db: -24.0 }
}
fn shelf(kind: StudioFilter, f: f32, g: f32) -> StudioBand {
    StudioBand { kind, q: 0.707, ..pk(f, g, 0.707) }
}

fn builtin_presets() -> Vec<StudioPreset> {
    let mk = |id: &str, name: &str, bands: Vec<StudioBand>, f: &dyn Fn(&mut StudioSettings)| {
        let mut s = StudioSettings { enabled: true, bands, ..Default::default() };
        f(&mut s);
        StudioPreset { id: format!("builtin:{id}"), name: name.into(), settings: s }
    };
    vec![
        mk("car", "Car", vec![shelf(StudioFilter::LowShelf, 90.0, -3.0), pk(250.0, -2.5, 1.0), pk(3200.0, 2.0, 0.9), shelf(StudioFilter::HighShelf, 9000.0, 1.5)], &|s| s.transient = 0.3),
        mk("tame", "Tame harsh highs", vec![StudioBand { dynamic: true, threshold_db: -26.0, ..pk(3500.0, -6.0, 1.4) }, StudioBand { dynamic: true, threshold_db: -30.0, ..pk(7000.0, -5.0, 2.0) }], &|_| {}),
        mk("voice", "Voices up front", vec![shelf(StudioFilter::HighPass, 80.0, 0.0)], &|s| s.vocal_db = 3.5),
        mk("wide", "Wider", vec![StudioBand { placement: Placement::Side, ..shelf(StudioFilter::HighShelf, 2500.0, 3.0) }, StudioBand { placement: Placement::Side, ..shelf(StudioFilter::LowShelf, 150.0, -4.0) }], &|_| {}),
        mk("punch", "Punch", vec![StudioBand { placement: Placement::Mid, ..pk(70.0, 3.0, 1.1) }], &|s| s.transient = 0.6),
        mk("speaker", "iPhone speaker", vec![shelf(StudioFilter::HighPass, 110.0, 0.0), pk(900.0, -2.0, 1.2), pk(4000.0, 1.5, 1.0)], &|s| s.speaker_guard = true),
    ]
}

// ---- E8 community gallery --------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct GalleryPreset {
    pub id: String,
    pub name: String,
    pub by: String,
    pub rating: Option<f64>,
    pub ratings: i64,
    pub mine: bool,
    pub public: bool,
    pub settings: StudioSettings,
}

fn kind_word(k: StudioFilter) -> &'static str {
    match k {
        StudioFilter::Peak => "peak",
        StudioFilter::LowShelf => "lowshelf",
        StudioFilter::HighShelf => "highshelf",
        StudioFilter::LowPass => "lowpass",
        StudioFilter::HighPass => "highpass",
    }
}

/// The gallery's body: a plain band list any client can read, plus our full settings.
fn gallery_body(s: &StudioSettings) -> serde_json::Value {
    serde_json::json!({
        "bands": s.bands.iter().filter(|b| b.enabled).map(|b| serde_json::json!({"type": kind_word(b.kind), "freq": b.freq, "gain": b.gain_db, "q": b.q, "placement": format!("{:?}", b.placement).to_lowercase(), "dynamic": b.dynamic})).collect::<Vec<_>>(),
        "preamp": s.preamp_db,
        "studio": s,
    })
}

fn gallery_from(v: &serde_json::Value) -> Option<GalleryPreset> {
    let body = v.get("body")?;
    let settings = body.get("studio").and_then(|s| serde_json::from_value::<StudioSettings>(s.clone()).ok()).or_else(|| {
        let bands = body.get("bands")?.as_array()?.iter().filter_map(|b| {
            let kind = match b.get("type")?.as_str()? {
                "lowshelf" => StudioFilter::LowShelf,
                "highshelf" => StudioFilter::HighShelf,
                "lowpass" => StudioFilter::LowPass,
                "highpass" => StudioFilter::HighPass,
                _ => StudioFilter::Peak,
            };
            Some(StudioBand { kind, ..pk(b.get("freq")?.as_f64()? as f32, b.get("gain")?.as_f64()? as f32, b.get("q")?.as_f64()? as f32) })
        }).collect();
        Some(StudioSettings { enabled: true, bands, ..Default::default() })
    })?;
    let st = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    Some(GalleryPreset {
        id: st("id"),
        name: st("name"),
        by: st("by"),
        rating: v.get("rating").and_then(|x| x.as_f64()),
        ratings: v.get("ratings").and_then(|x| x.as_i64()).unwrap_or(0),
        mine: v.get("mine").and_then(|x| x.as_bool()).unwrap_or(false),
        public: v.get("public").and_then(|x| x.as_bool()).unwrap_or(false),
        settings: clean(settings),
    })
}

/// "top" (best rated) or "new"; "mine" lists your own.
#[uniffi::export]
pub async fn eq_gallery(sort: String) -> Vec<GalleryPreset> {
    let path = if sort == "mine" { "/api/eq/presets/mine".to_string() } else { format!("/api/eq/presets?sort={}", crate::social2::enc(&sort)) };
    let v: Vec<serde_json::Value> = crate::social2::call("GET", path, None).await.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    v.iter().filter_map(gallery_from).collect()
}

#[uniffi::export]
pub async fn eq_gallery_get(id: String) -> Option<GalleryPreset> {
    let b = crate::social2::call("GET", format!("/api/eq/presets/{}", crate::social2::enc(&id)), None).await.ok()?;
    gallery_from(&serde_json::from_slice(&b).ok()?)
}

/// Publish (or keep private, to send to friends). Returns an error message.
#[uniffi::export]
pub async fn eq_gallery_publish(name: String, settings: StudioSettings, public: bool) -> Option<String> {
    let s = clean(settings);
    if s.bands.iter().filter(|b| b.enabled).count() == 0 {
        return Some("Add at least one band first".into());
    }
    crate::social2::call("POST", "/api/eq/presets".into(), Some(serde_json::json!({"name": name, "body": gallery_body(&s), "public": public}))).await.err()
}

#[uniffi::export]
pub async fn eq_gallery_rate(id: String, stars: u32) -> Option<String> {
    crate::social2::call("POST", format!("/api/eq/presets/{}/rate", crate::social2::enc(&id)), Some(serde_json::json!({"stars": stars.clamp(1, 5)}))).await.err()
}

#[uniffi::export]
pub async fn eq_gallery_send(id: String, friend_id: String) -> Option<String> {
    crate::social2::call("POST", format!("/api/eq/presets/{}/send/{}", crate::social2::enc(&id), crate::social2::enc(&friend_id)), None).await.err()
}

#[uniffi::export]
pub async fn eq_gallery_delete(id: String) -> Option<String> {
    crate::social2::call("DELETE", format!("/api/eq/presets/{}", crate::social2::enc(&id)), None).await.err()
}

// ---- E7 import / export -----------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct StudioImport {
    pub settings: StudioSettings,
    /// What the file was ("EqualizerAPO / AutoEQ parametric", "GraphicEQ (Wavelet)", …).
    pub format: String,
    /// Lines that couldn't be read or bands left out (over 16).
    pub skipped: u32,
}

fn num_after(words: &[&str], key: &str) -> Option<f32> {
    let i = words.iter().position(|w| w.eq_ignore_ascii_case(key))?;
    words.get(i + 1)?.trim_end_matches(',').parse().ok()
}

/// EqualizerAPO / AutoEQ "ParametricEQ.txt", Wavelet/AutoEQ "GraphicEQ:"
/// lines, or a Lumisound JSON export.
#[uniffi::export]
pub fn studio_import(text: String) -> Option<StudioImport> {
    let text: String = text.chars().take(256 * 1024).collect();
    let t = text.trim();
    if t.starts_with('{') {
        let s: StudioSettings = serde_json::from_str(t).ok()?;
        return Some(StudioImport { settings: clean(s), format: "Lumisound".into(), skipped: 0 });
    }
    if let Some(line) = t.lines().find(|l| l.trim_start().to_lowercase().starts_with("graphiceq:")) {
        let pts: Vec<(f32, f32)> = line
            .split_once(':')?
            .1
            .split(';')
            .filter_map(|p| {
                let mut it = p.split_whitespace();
                Some((it.next()?.parse().ok()?, it.next()?.parse().ok()?))
            })
            .filter(|(f, g): &(f32, f32)| f.is_finite() && g.is_finite())
            .collect();
        if pts.len() < 2 {
            return None;
        }
        let bands = fit_curve(&pts, 10);
        let s = StudioSettings { enabled: true, bands, ..Default::default() };
        return Some(StudioImport { settings: clean(s), format: "GraphicEQ (Wavelet)".into(), skipped: 0 });
    }
    let mut s = StudioSettings { enabled: true, auto_headroom: true, ..Default::default() };
    let (mut found, mut skipped) = (false, 0u32);
    for line in t.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let words: Vec<&str> = line.split_whitespace().collect();
        let low = line.to_lowercase();
        if low.starts_with("preamp:") {
            if let Some(v) = words.get(1).and_then(|w| w.parse::<f32>().ok()) {
                s.preamp_db = v.min(0.0);
                s.auto_headroom = false;
                found = true;
            }
            continue;
        }
        if !low.starts_with("filter") {
            continue;
        }
        if words.iter().any(|w| w.eq_ignore_ascii_case("OFF")) {
            continue;
        }
        let kind_word = words.iter().find(|w| matches!(w.to_uppercase().as_str(), "PK" | "PEQ" | "LS" | "LSC" | "HS" | "HSC" | "LP" | "LPQ" | "HP" | "HPQ")).map(|w| w.to_uppercase());
        let (Some(kind), Some(fc)) = (kind_word, num_after(&words, "Fc")) else {
            skipped += 1;
            continue;
        };
        let kind = match kind.as_str() {
            "PK" | "PEQ" => StudioFilter::Peak,
            "LS" | "LSC" => StudioFilter::LowShelf,
            "HS" | "HSC" => StudioFilter::HighShelf,
            "LP" | "LPQ" => StudioFilter::LowPass,
            _ => StudioFilter::HighPass,
        };
        let gain = num_after(&words, "Gain").unwrap_or(0.0);
        let q = num_after(&words, "Q").unwrap_or(0.707);
        if s.bands.len() >= studio::MAX_BANDS {
            skipped += 1;
            continue;
        }
        s.bands.push(StudioBand { kind, ..pk(fc, gain, q) });
        found = true;
    }
    found.then(|| StudioImport { settings: clean(s), format: "EqualizerAPO / AutoEQ parametric".into(), skipped })
}

/// EqualizerAPO text (what AutoEQ, Wavelet's parametric mode, Peace and
/// most desktop EQs read). Mid/side/one-channel bands are written as both
/// channels (the format has no such thing) and noted in a comment.
#[uniffi::export]
pub fn studio_export_apo(settings: StudioSettings) -> String {
    let s = clean(settings);
    let pre = s.preamp_db + if s.auto_headroom { studio::headroom_db(&s, RATE) } else { 0.0 };
    let mut out = format!("# Lumisound EQ Studio\nPreamp: {pre:.1} dB\n");
    for (i, b) in s.bands.iter().filter(|b| b.enabled).enumerate() {
        let k = match b.kind {
            StudioFilter::Peak => "PK",
            StudioFilter::LowShelf => "LSC",
            StudioFilter::HighShelf => "HSC",
            StudioFilter::LowPass => "LPQ",
            StudioFilter::HighPass => "HPQ",
        };
        let note = match (b.placement, b.dynamic) {
            (Placement::Stereo, false) => String::new(),
            (p, d) => format!(" # Lumisound: {p:?}{}", if d { ", dynamic" } else { "" }),
        };
        out.push_str(&format!("Filter {}: ON {k} Fc {:.0} Hz Gain {:.1} dB Q {:.2}{note}\n", i + 1, b.freq, b.gain_db, b.q));
    }
    out
}

#[uniffi::export]
pub fn studio_export_json(settings: StudioSettings) -> String {
    serde_json::to_string_pretty(&clean(settings)).unwrap_or_default()
}

// ---- curve, fitting, targets ------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub freq: f32,
    pub db: f32,
}

/// `points` log-spaced points 20 Hz–20 kHz of the whole curve (dB, with the
/// headroom guard), for drawing.
#[uniffi::export]
pub fn studio_response(settings: StudioSettings, points: u32) -> Vec<CurvePoint> {
    let s = clean(settings);
    let n = points.clamp(8, 400) as usize;
    let pre = s.preamp_db + if s.auto_headroom { studio::headroom_db(&s, RATE) } else { 0.0 };
    (0..n)
        .map(|i| {
            let f = 20.0 * 1000f32.powf(i as f32 / (n - 1) as f32);
            CurvePoint { freq: f, db: if s.enabled { studio::response_db(&s, f, RATE) + pre } else { 0.0 } }
        })
        .collect()
}

/// Interpolated value (dB) of a point list at `f` (log frequency).
fn at(pts: &[(f32, f32)], f: f32) -> f32 {
    if pts.is_empty() {
        return 0.0;
    }
    if f <= pts[0].0 {
        return pts[0].1;
    }
    for w in pts.windows(2) {
        if f <= w[1].0 {
            let t = (f.ln() - w[0].0.ln()) / (w[1].0.ln() - w[0].0.ln()).max(1e-6);
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    pts[pts.len() - 1].1
}

/// Greedy fit: place a peak at the largest remaining error, `max_bands`
/// times (20 Hz–16 kHz, ±12 dB per band).
pub(crate) fn fit_curve(points: &[(f32, f32)], max_bands: usize) -> Vec<StudioBand> {
    let mut pts: Vec<(f32, f32)> = points.iter().copied().filter(|(f, g)| *f > 0.0 && f.is_finite() && g.is_finite()).collect();
    pts.sort_by(|a, b| a.0.total_cmp(&b.0));
    if pts.len() < 2 {
        return Vec::new();
    }
    // Normalise to 0 dB at 1 kHz.
    let off = at(&pts, 1000.0);
    for p in &mut pts {
        p.1 -= off;
    }
    let grid: Vec<f32> = (0..120).map(|i| 20.0 * 800f32.powf(i as f32 / 119.0)).collect();
    let target: Vec<f32> = grid.iter().map(|f| at(&pts, *f).clamp(-15.0, 12.0)).collect();
    let mut bands: Vec<StudioBand> = Vec::new();
    let mut cur = vec![0f32; grid.len()];
    for _ in 0..max_bands.min(studio::MAX_BANDS) {
        let (i, err) = grid.iter().enumerate().map(|(i, _)| (i, target[i] - cur[i])).max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap_or((0, 0.0));
        if err.abs() < 0.5 {
            break;
        }
        // Width: how far the error keeps its sign around the peak.
        let (mut lo, mut hi) = (i, i);
        while lo > 0 && (target[lo - 1] - cur[lo - 1]) * err > err * err * 0.5 {
            lo -= 1;
        }
        while hi + 1 < grid.len() && (target[hi + 1] - cur[hi + 1]) * err > err * err * 0.5 {
            hi += 1;
        }
        let octaves = (grid[hi] / grid[lo]).log2().max(0.15);
        let q = (2f32.powf(octaves).sqrt() / (2f32.powf(octaves) - 1.0)).clamp(0.3, 8.0);
        let b = pk(grid[i], err.clamp(-12.0, 12.0), q);
        let bq = Biquad::new(shape_of(b.kind), b.freq, b.gain_db, b.q, RATE);
        for (k, f) in grid.iter().enumerate() {
            cur[k] += 20.0 * bq.magnitude(*f, RATE).max(1e-6).log10();
        }
        bands.push(b);
    }
    bands
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetCurve {
    Flat,
    /// Harman over-ear 2018 (approximation).
    HarmanOverEar,
    /// Harman in-ear 2019 (approximation).
    HarmanInEar,
    Warm,
    Bright,
}

fn target_points(t: TargetCurve) -> Vec<(f32, f32)> {
    match t {
        TargetCurve::Flat => vec![(20.0, 0.0), (20_000.0, 0.0)],
        TargetCurve::HarmanOverEar => vec![(20.0, 6.0), (60.0, 5.5), (120.0, 3.0), (250.0, 0.5), (1000.0, 0.0), (2000.0, 2.0), (3000.0, 4.5), (5000.0, 2.0), (8000.0, -1.0), (12_000.0, -3.0), (20_000.0, -6.0)],
        TargetCurve::HarmanInEar => vec![(20.0, 9.0), (60.0, 8.0), (150.0, 4.0), (300.0, 1.0), (1000.0, 0.0), (2500.0, 4.0), (3200.0, 5.0), (6000.0, 1.0), (10_000.0, -2.0), (20_000.0, -5.0)],
        TargetCurve::Warm => vec![(20.0, 4.0), (100.0, 3.0), (400.0, 1.0), (1000.0, 0.0), (4000.0, -1.0), (10_000.0, -3.0), (20_000.0, -4.0)],
        TargetCurve::Bright => vec![(20.0, -1.0), (200.0, -0.5), (1000.0, 0.0), (3000.0, 1.0), (8000.0, 3.0), (16_000.0, 4.0), (20_000.0, 4.0)],
    }
}

/// Bands that move `measured` (a headphone/speaker response, e.g. from
/// `studio_measure_finish` or AutoEQ's raw data) toward `target`. With no
/// measurement the target itself becomes the curve (relative to flat).
#[uniffi::export]
pub fn studio_target_bands(target: TargetCurve, measured: Vec<CurvePoint>, max_bands: u32) -> Vec<StudioBand> {
    let t = target_points(target);
    let m: Vec<(f32, f32)> = measured.iter().map(|p| (p.freq, p.db)).collect();
    let mut grid: Vec<(f32, f32)> = (0..80).map(|i| 20.0 * 1000f32.powf(i as f32 / 79.0)).map(|f| (f, at(&t, f) - if m.len() >= 2 { at(&m, f) } else { 0.0 })).collect();
    // Don't chase the very top and bottom of a phone-mic measurement.
    if m.len() >= 2 {
        for p in &mut grid {
            if p.0 < 40.0 || p.0 > 14_000.0 {
                p.1 *= 0.3;
            }
        }
    }
    fit_curve(&grid, max_bands.clamp(1, 16) as usize)
}

/// Auto EQ blend (E14): the measured/target bands at `amount` (0…1) on top
/// of the listener's own bands.
#[uniffi::export]
pub fn studio_blend(own: Vec<StudioBand>, auto_bands: Vec<StudioBand>, amount: f32) -> Vec<StudioBand> {
    let a = if amount.is_finite() { amount.clamp(0.0, 1.0) } else { 1.0 };
    let mut v = own;
    for b in auto_bands {
        if v.len() >= studio::MAX_BANDS {
            break;
        }
        let scaled = matches!(b.kind, StudioFilter::Peak | StudioFilter::LowShelf | StudioFilter::HighShelf);
        if scaled && (b.gain_db * a).abs() < 0.05 {
            continue;
        }
        v.push(StudioBand { gain_db: if scaled { b.gain_db * a } else { b.gain_db }, ..b });
    }
    v
}

/// Loudness contour strength (E4): the system volume the contour should
/// act as if it saw (strength 0 = off, 1 = as designed, 1.5 = stronger).
#[uniffi::export]
pub fn contour_effective_volume(system_volume: f32, strength: f32) -> f32 {
    let v = if system_volume.is_finite() { system_volume.clamp(0.0, 1.0) } else { 1.0 };
    let k = if strength.is_finite() { strength.clamp(0.0, 1.5) } else { 1.0 };
    (1.0 - (1.0 - v) * k).clamp(0.0, 1.0)
}

// ---- E13 sweep measurement --------------------------------------------------------------------

/// A log sine sweep 20 Hz–20 kHz (mono, ±0.5) with 0.5 s of silence after
/// it, to play while the phone's mic records.
#[uniffi::export]
pub fn studio_sweep(rate: u32, secs: f32) -> Vec<f32> {
    let rate = rate.clamp(8_000, 192_000) as f32;
    let secs = if secs.is_finite() { secs.clamp(1.0, 20.0) } else { 6.0 };
    let n = (rate * secs) as usize;
    let (f1, f2) = (20f32, 20_000f32.min(rate * 0.45));
    let k = (f2 / f1).ln();
    let fade = (rate * 0.01) as usize;
    let mut v: Vec<f32> = (0..n)
        .map(|i| {
            let t = i as f32 / rate;
            let ph = std::f32::consts::TAU * f1 * secs / k * ((t / secs * k).exp() - 1.0);
            let g = (i.min(n - 1 - i) as f32 / fade as f32).min(1.0);
            0.5 * g * ph.sin()
        })
        .collect();
    v.extend(std::iter::repeat_n(0.0, (rate * 0.5) as usize));
    v
}

/// The response (1/6 octave, 0 dB at 1 kHz) from a recording of
/// `studio_sweep(rate, secs)`. The recording's start is found by its first
/// loud sample; each moment of the sweep is one frequency, so the level of
/// the recording at that moment is the response there.
#[uniffi::export]
pub fn studio_measure_finish(recorded: Vec<f32>, rate: u32, secs: f32) -> Vec<CurvePoint> {
    let rate_f = rate.clamp(8_000, 192_000) as f32;
    let secs = if secs.is_finite() { secs.clamp(1.0, 20.0) } else { 6.0 };
    let peak = recorded.iter().fold(0f32, |m, x| m.max(x.abs()));
    if peak < 1e-4 {
        return Vec::new();
    }
    let Some(start) = recorded.iter().position(|x| x.abs() > peak * 0.05) else { return Vec::new() };
    let (f1, f2) = (20f32, 20_000f32.min(rate_f * 0.45));
    let k = (f2 / f1).ln();
    let mut out = Vec::new();
    let mut f = 25f32;
    while f < f2 * 0.95 {
        // Sweep time for f and a window of ±1/12 octave around it.
        let t = |fr: f32| secs * (fr / f1).ln() / k;
        let (a, b) = (t(f * 2f32.powf(-1.0 / 12.0)), t(f * 2f32.powf(1.0 / 12.0)));
        let (ia, ib) = (start + (a * rate_f) as usize, start + (b * rate_f) as usize);
        if ib >= recorded.len() || ib <= ia {
            break;
        }
        let rms = (recorded[ia..ib].iter().map(|x| x * x).sum::<f32>() / (ib - ia) as f32).sqrt();
        out.push(CurvePoint { freq: f, db: 20.0 * rms.max(1e-7).log10() });
        f *= 2f32.powf(1.0 / 6.0);
    }
    let pts: Vec<(f32, f32)> = out.iter().map(|p| (p.freq, p.db)).collect();
    let off = at(&pts, 1000.0);
    for p in &mut out {
        p.db -= off;
    }
    out
}

// ---- E15 context rules ------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct StudioRule {
    pub id: String,
    pub preset_id: String,
    /// "headphones", "speaker", "wireless", "external", "car" or a device
    /// name ("AirPods Pro"); None = any.
    pub output: Option<String>,
    /// Genre word ("rock", "classical"); None = any.
    pub genre: Option<String>,
    /// Local hours [from, to) (wraps past midnight); None = all day.
    pub hours: Option<Vec<u32>>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct StudioContext {
    pub output_kind: String,
    pub output_name: String,
    pub genre: Option<String>,
    pub hour: u32,
}

#[uniffi::export]
pub fn studio_rules() -> Vec<StudioRule> {
    load().rules
}

#[uniffi::export]
pub fn studio_rules_set(rules: Vec<StudioRule>) {
    let mut st = load();
    st.rules = rules.into_iter().take(30).collect();
    save(&st);
}

/// The preset for this moment: the most specific matching rule (output +
/// genre + hours beat output alone), None = keep the current settings.
#[uniffi::export]
pub fn studio_rule_pick(ctx: StudioContext) -> Option<StudioPreset> {
    let st = load();
    let lc = |s: &str| s.to_lowercase();
    let best = st
        .rules
        .iter()
        .filter_map(|r| {
            let mut score = 0;
            if let Some(o) = &r.output {
                if lc(o) == lc(&ctx.output_kind) {
                    score += 1;
                } else if lc(o) == lc(&ctx.output_name) {
                    score += 2;
                } else {
                    return None;
                }
            }
            if let Some(g) = &r.genre {
                if !ctx.genre.as_deref().is_some_and(|cg| lc(cg).contains(&lc(g))) {
                    return None;
                }
                score += 2;
            }
            if let Some(h) = r.hours.as_ref().filter(|h| h.len() == 2) {
                let (a, b) = (h[0] % 24, h[1] % 24);
                let inside = if a <= b { ctx.hour >= a && ctx.hour < b } else { ctx.hour >= a || ctx.hour < b };
                if !inside {
                    return None;
                }
                score += 1;
            }
            Some((score, r.preset_id.clone()))
        })
        .max_by_key(|(s, _)| *s)?;
    studio_presets().into_iter().find(|p| p.id == best.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boost_owns_transient_and_speaker_guard() {
        use crate::boostplus::RouteBoost;
        let own = StudioSettings { enabled: true, transient: 0.9, speaker_guard: true, bands: vec![], ..Default::default() };
        // No boost: an old Studio value doesn't switch them on.
        let e = effective_with(own.clone(), &RouteBoost::default(), true, false);
        assert_eq!(e.transient, 0.0);
        assert!(!e.speaker_guard);
        assert!(e.enabled, "the Studio itself is still on");
        // The boost's own values are used as they are (never the larger of two).
        let b = RouteBoost { amount_db: 4.0, transient: 0.3, ..Default::default() };
        let e = effective_with(own.clone(), &b, true, false);
        assert!((e.transient - 0.3).abs() < 1e-6);
        assert!(e.speaker_guard);
        assert!(!effective_with(own.clone(), &b, false, false).speaker_guard, "guard only on the built-in speaker");
        // Lumi Pure: the Studio's bands are off, the boost's parts stay.
        let banded = StudioSettings { enabled: true, bands: vec![StudioBand { enabled: true, kind: StudioFilter::Peak, freq: 1000.0, gain_db: 6.0, q: 1.0, placement: Placement::Stereo, dynamic: false, threshold_db: -24.0 }], ..Default::default() };
        let e = effective_with(banded, &b, true, true);
        assert!(e.bands.is_empty());
        assert!(e.enabled && e.speaker_guard);
    }

    #[test]
    fn imports_apo_and_graphic_eq() {
        let apo = "Preamp: -6.4 dB\nFilter 1: ON LSC Fc 105 Hz Gain 6.0 dB Q 0.70\nFilter 2: ON PK Fc 2900 Hz Gain -3.1 dB Q 2.10\nFilter 3: OFF PK Fc 50 Hz Gain 2 dB Q 1\nFilter 4: ON XYZ\n";
        let r = studio_import(apo.into()).unwrap();
        assert_eq!(r.settings.bands.len(), 2);
        assert_eq!(r.settings.bands[0].kind, StudioFilter::LowShelf);
        assert!((r.settings.preamp_db + 6.4).abs() < 1e-4);
        assert_eq!(r.skipped, 1);
        // Round trip through our own export.
        let back = studio_import(studio_export_apo(r.settings.clone())).unwrap();
        assert_eq!(back.settings.bands.len(), 2);
        let g = "GraphicEQ: 20 6; 100 6; 300 0; 1000 0; 3000 -4; 6000 0; 20000 0";
        let r = studio_import(g.into()).unwrap();
        assert!(!r.settings.bands.is_empty());
        let resp = studio_response(StudioSettings { auto_headroom: false, ..r.settings }, 200);
        let near = |f: f32| resp.iter().min_by(|a, b| (a.freq - f).abs().total_cmp(&(b.freq - f).abs())).unwrap().db;
        assert!(near(3000.0) < -2.0, "dip found: {}", near(3000.0));
        assert!(near(40.0) > 3.0, "bass found: {}", near(40.0));
        assert!(studio_import("hello".into()).is_none());
    }

    #[test]
    fn undo_redo_and_merge() {
        let (_g, _d) = crate::store::test_store();
        let s1 = StudioSettings { enabled: true, bands: vec![pk(1000.0, 3.0, 1.0)], ..Default::default() };
        studio_edit(s1.clone(), false);
        let mut s2 = s1.clone();
        s2.bands[0].gain_db = 4.0;
        studio_edit(s2.clone(), false);
        s2.bands[0].gain_db = 5.0;
        studio_edit(s2.clone(), true);
        assert_eq!(studio_undo().unwrap(), s1, "the drag was one step");
        assert_eq!(studio_redo().unwrap().bands[0].gain_db, 5.0);
        assert!(studio_undo_state().can_undo);
    }

    #[test]
    fn sweep_measures_a_filter() {
        // Measure a "speaker" with a +6 dB bass shelf: the result shows it.
        let rate = 16_000;
        let sweep = studio_sweep(rate, 4.0);
        let mut bq = Biquad::new(crate::engine::dsp::Shape::LowShelf, 150.0, 6.0, 0.707, rate as f32);
        let mut rec = vec![0f32; 3000];
        rec.extend(sweep.iter().map(|x| bq.process(0, *x)));
        let m = studio_measure_finish(rec, rate, 4.0);
        assert!(m.len() > 20);
        let lo = m.iter().find(|p| p.freq > 40.0).unwrap().db;
        assert!(lo > 4.0, "bass shows up: {lo}");
    }

    #[test]
    fn gallery_body_round_trips() {
        let s = StudioSettings { enabled: true, bands: vec![pk(100.0, 3.0, 1.0), StudioBand { kind: StudioFilter::HighShelf, ..pk(8000.0, -2.0, 0.7) }], ..Default::default() };
        let v = serde_json::json!({"id": "x", "name": "N", "by": "me", "body": gallery_body(&s), "ratings": 2, "rating": 4.5});
        let g = gallery_from(&v).unwrap();
        assert_eq!(g.settings.bands, s.bands);
        // A client that only wrote the plain list.
        let v = serde_json::json!({"id": "y", "name": "N", "body": {"bands": [{"type": "lowshelf", "freq": 90, "gain": 4, "q": 0.7}]}});
        assert_eq!(gallery_from(&v).unwrap().settings.bands[0].kind, StudioFilter::LowShelf);
    }

    #[test]
    fn rules_pick_most_specific() {
        let (_g, _d) = crate::store::test_store();
        studio_rules_set(vec![
            StudioRule { id: "a".into(), preset_id: "builtin:car".into(), output: Some("car".into()), genre: None, hours: None },
            StudioRule { id: "b".into(), preset_id: "builtin:tame".into(), output: Some("car".into()), genre: Some("rock".into()), hours: Some(vec![20, 6]) },
        ]);
        let ctx = |g: &str, h| StudioContext { output_kind: "car".into(), output_name: "CarPlay".into(), genre: Some(g.into()), hour: h };
        assert_eq!(studio_rule_pick(ctx("Hard Rock", 23)).unwrap().id, "builtin:tame");
        assert_eq!(studio_rule_pick(ctx("Hard Rock", 12)).unwrap().id, "builtin:car");
        assert!(studio_rule_pick(StudioContext { output_kind: "speaker".into(), output_name: String::new(), genre: None, hour: 1 }).is_none());
        assert!((contour_effective_volume(0.2, 0.5) - 0.6).abs() < 1e-6);
    }
}
