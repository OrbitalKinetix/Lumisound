//! LumiEQ — the Lumisound engine's equalizer and its preset catalogue.
//!
//! Ten bands (32 Hz…16 kHz: low shelf, eight peaks, high shelf), built for
//! this engine rather than copied from a generic graphic EQ:
//! - **Proportional Q**: a band narrows as it is pushed harder, the way an
//!   analog console's does, so big moves stay musical and small ones broad.
//! - **Glide**: band gains move to a new setting over ~60 ms, coefficients
//!   recomputed every 32 frames, so dragging a slider or switching presets
//!   never zippers or clicks.
//! - **True headroom**: the input is lowered by the real peak of the combined
//!   response (measured over 48 points, not "the largest slider"), so
//!   neighbouring boosts that stack are paid for, and a cut-only curve costs
//!   no level.
//! - **Loudness match**: presets are levelled by their loudness-weighted
//!   average change, so switching preset changes the tone, not the volume
//!   (louder always sounds "better", which made the old comparison unfair).
//!
//! Presets are designed against this filter bank (they sound as named here
//! and only here) and exported with names, taglines and categories so every
//! app surface reads the same list.

use super::dsp::{Biquad, Shape};

pub const EQ_BANDS_HZ: [f32; 10] = [32.0, 64.0, 125.0, 250.0, 500.0, 1000.0, 2000.0, 4000.0, 8000.0, 16000.0];
pub const EQ_MAX_DB: f32 = 12.0;
const GLIDE_BLOCK: u32 = 32;
const GLIDE_SECS: f32 = 0.06;

fn band_q(i: usize, gain_db: f32) -> f32 {
    match i {
        0 | 9 => 0.707,
        _ => 0.9 + gain_db.abs() * 0.07,
    }
}

fn design(i: usize, g: f32, rate: f32) -> Biquad {
    let shape = match i {
        0 => Shape::LowShelf,
        9 => Shape::HighShelf,
        _ => Shape::Peak,
    };
    Biquad::new(shape, EQ_BANDS_HZ[i], g, band_q(i, g), rate)
}

/// Combined response (dB) of `gains` at `freqs`.
fn response_db(gains: &[f32; 10], freqs: &[f32], rate: f32) -> Vec<f32> {
    let bank: Vec<Biquad> = (0..10).map(|i| design(i, gains[i], rate)).collect();
    freqs.iter().map(|&f| 20.0 * bank.iter().map(|b| b.magnitude(f, rate)).product::<f32>().max(1e-6).log10()).collect()
}

fn log_freqs(n: usize, lo: f32, hi: f32) -> Vec<f32> {
    let (a, b) = (lo.ln(), hi.ln());
    (0..n).map(|i| (a + (b - a) * i as f32 / (n.max(2) - 1) as f32).exp()).collect()
}

/// Loudness weight (rough equal-loudness at listening level: the ear is
/// least sensitive in the deep bass and above 10 kHz).
fn loudness_weight(f: f32) -> f32 {
    if f < 100.0 {
        0.25 + 0.75 * (f / 100.0)
    } else if f < 1000.0 {
        1.0
    } else if f < 5000.0 {
        1.3
    } else if f < 10_000.0 {
        1.0
    } else {
        0.5
    }
}

/// (headroom gain, loudness make-up gain), both linear.
fn level_plan(gains: &[f32; 10], rate: f32) -> (f32, f32) {
    let freqs = log_freqs(48, 20.0, (rate * 0.45).min(20_000.0));
    let db = response_db(gains, &freqs, rate);
    let peak = db.iter().cloned().fold(f32::MIN, f32::max).max(0.0);
    let (mut sum, mut wsum) = (0f32, 0f32);
    for (f, d) in freqs.iter().zip(&db) {
        let w = loudness_weight(*f);
        sum += d * w;
        wsum += w;
    }
    let avg = if wsum > 0.0 { sum / wsum } else { 0.0 };
    (10f32.powf(-peak / 20.0), 10f32.powf(-avg / 20.0))
}

/// Stereo ten-band equalizer with glide, headroom and loudness match.
pub struct LumiEq {
    bands: [Biquad; 10],
    /// Gains being played now (gliding toward `target`).
    now: [f32; 10],
    target: [f32; 10],
    step: [f32; 10],
    glide_left: u32,
    block: u32,
    pub enabled: bool,
    pub loudness_match: bool,
    rate: f32,
    pre: f32,
    pre_target: f32,
    pre_coef: f32,
    /// Bypass mix (0 = dry, 1 = EQ) so enabling/disabling glides too.
    mix: f32,
    mix_step: f32,
}

impl LumiEq {
    pub fn new(rate: f32) -> Self {
        let mut e = Self {
            bands: [Biquad::default(); 10],
            now: [0.0; 10],
            target: [0.0; 10],
            step: [0.0; 10],
            glide_left: 0,
            block: 0,
            enabled: false,
            loudness_match: true,
            rate,
            pre: 1.0,
            pre_target: 1.0,
            pre_coef: 1.0 - (-1.0 / (0.05 * rate)).exp(),
            mix: 0.0,
            mix_step: 1.0 / (0.03 * rate),
        };
        for i in 0..10 {
            e.bands[i] = design(i, 0.0, rate);
        }
        e
    }

    pub fn set_gains(&mut self, gains: &[f32]) {
        self.set_gains_over(gains, GLIDE_SECS);
    }

    /// Glide to `gains` over `secs` (60 ms for a slider; ~1.5 s when the
    /// next track's automatic EQ differs, so the change is never heard as a
    /// jump at the track boundary).
    pub fn set_gains_over(&mut self, gains: &[f32], secs: f32) {
        // Same curve again (the app re-sends settings often): keep any glide
        // in progress instead of restarting it at slider speed.
        if (0..10).all(|i| (gains.get(i).copied().unwrap_or(0.0).clamp(-EQ_MAX_DB, EQ_MAX_DB) - self.target[i]).abs() < 1e-4) {
            let (head, loud) = level_plan(&self.target, self.rate);
            self.pre_target = if self.loudness_match { head.min(loud) } else { head };
            return;
        }
        for i in 0..10 {
            self.target[i] = gains.get(i).copied().unwrap_or(0.0).clamp(-EQ_MAX_DB, EQ_MAX_DB);
        }
        let blocks = ((secs.clamp(0.01, 5.0) * self.rate) as u32 / GLIDE_BLOCK).max(1);
        for i in 0..10 {
            self.step[i] = (self.target[i] - self.now[i]) / blocks as f32;
        }
        self.glide_left = blocks;
        let (head, loud) = level_plan(&self.target, self.rate);
        self.pre_target = if self.loudness_match { head.min(loud) } else { head };
    }

    pub fn gains(&self) -> [f32; 10] {
        self.target
    }

    /// Current input gain (headroom × loudness match).
    pub fn pre_gain(&self) -> f32 {
        self.pre_target
    }

    fn flat(&self) -> bool {
        self.glide_left == 0 && self.target.iter().all(|g| g.abs() < 0.01)
    }

    #[inline]
    fn advance_glide(&mut self) {
        if self.glide_left == 0 {
            return;
        }
        self.glide_left -= 1;
        for i in 0..10 {
            self.now[i] = if self.glide_left == 0 { self.target[i] } else { self.now[i] + self.step[i] };
            let d = design(i, self.now[i], self.rate);
            self.bands[i].retune(&d);
        }
    }

    /// One stereo frame.
    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let want = if self.enabled && !self.flat() { 1.0 } else { 0.0 };
        if want == 0.0 && self.mix <= 0.0 {
            return (l, r);
        }
        self.mix = if want > self.mix { (self.mix + self.mix_step).min(1.0) } else { (self.mix - self.mix_step).max(0.0) };
        self.block += 1;
        if self.block >= GLIDE_BLOCK {
            self.block = 0;
            self.advance_glide();
        }
        self.pre += (self.pre_target - self.pre) * self.pre_coef;
        let (mut wl, mut wr) = (l * self.pre, r * self.pre);
        for b in self.bands.iter_mut() {
            wl = b.process(0, wl);
            wr = b.process(1, wr);
        }
        let m = self.mix;
        (l + (wl - l) * m, r + (wr - r) * m)
    }
}

// ---- presets -------------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug)]
pub struct EqPresetInfo {
    pub id: String,
    pub name: String,
    pub tagline: String,
    /// "Signature", "Genre", "Device" or "Utility".
    pub category: String,
    pub gains: Vec<f32>,
}

const PRESETS: &[(&str, &str, &str, &str, [f32; 10])] = &[
    ("flat", "Reference", "The engine's neutral voice — nothing added.", "Signature", [0.0; 10]),
    ("lumi_signature", "Lumi Signature", "A touch of weight and air; the house sound.", "Signature", [2.0, 1.5, 0.5, 0.0, -0.5, -0.5, 0.0, 1.0, 1.5, 2.0]),
    ("deep_current", "Deep Current", "Sub-bass that rolls under the mix, not over it.", "Signature", [7.0, 5.5, 3.0, 0.5, -1.0, -1.0, 0.0, 0.5, 1.0, 1.0]),
    ("crystal_air", "Crystal Air", "Opens the top end; cymbals and breath shimmer.", "Signature", [-1.5, -1.0, -0.5, 0.0, 0.0, 0.5, 1.5, 3.0, 4.5, 5.5]),
    ("vocal_spotlight", "Vocal Spotlight", "Pulls the voice forward and clears the low mud.", "Signature", [-3.0, -2.0, -1.0, 0.5, 1.5, 3.0, 3.5, 2.0, 0.5, -0.5]),
    ("warm_tape", "Warm Tape", "Soft highs and a round low-mid, like a cassette.", "Signature", [2.5, 2.0, 1.5, 1.0, 0.0, -0.5, -1.0, -1.5, -2.0, -3.0]),
    ("neon_pop", "Neon Pop", "Bright, punchy and vocal-forward.", "Genre", [1.5, 2.0, 1.0, -0.5, -1.5, -0.5, 1.0, 2.5, 3.5, 3.0]),
    ("pulse_club", "Pulse Club", "Kick and sub up front, sparkling hats.", "Genre", [5.0, 4.5, 1.5, -1.0, -2.0, -1.0, 0.5, 2.0, 3.5, 3.0]),
    ("808_engine", "808 Engine", "Long 808 tails and crisp, clear bars.", "Genre", [6.5, 5.0, 1.5, -1.5, -1.5, 0.0, 1.0, 1.5, 2.5, 2.0]),
    ("arena_rock", "Arena Rock", "Guitars bite, drums hit, room-filling.", "Genre", [3.5, 2.5, 0.0, -1.5, -1.0, 0.5, 2.0, 3.0, 2.5, 1.5]),
    ("concert_hall", "Concert Hall", "Natural strings and air for orchestral work.", "Genre", [1.5, 1.0, 0.0, -0.5, -0.5, 0.0, 0.5, 1.5, 2.5, 3.0]),
    ("late_lounge", "Late Lounge", "Warm upright bass and smooth horns.", "Genre", [2.0, 1.5, 1.0, 0.5, -0.5, -1.0, 0.0, 1.0, 1.5, 1.0]),
    ("woodgrain", "Woodgrain", "Acoustic body and finger detail.", "Genre", [1.0, 1.5, 2.0, 1.0, 0.0, 0.5, 1.5, 1.5, 1.0, 1.5]),
    ("night_shift", "Night Shift", "Full sound at low volume (bass and treble the ear loses quietly).", "Utility", [5.0, 3.5, 1.5, 0.0, -0.5, 0.0, 0.5, 1.5, 2.5, 3.0]),
    ("podcast_clarity", "Spoken Word", "Podcasts and audiobooks: clear voices, no boom.", "Utility", [-6.0, -4.5, -2.0, 0.0, 2.0, 3.0, 3.0, 1.5, -0.5, -2.0]),
    ("phone_speaker", "Phone Speaker", "Skips bass a phone can't play; lifts what it can.", "Device", [-6.0, -3.0, 2.0, 2.0, 1.0, 0.0, 1.0, 2.0, 1.5, 0.0]),
    ("earbud_lift", "Earbud Lift", "Fills in the low end small earbuds lose to a loose fit.", "Device", [4.0, 3.5, 2.0, 0.5, 0.0, 0.0, -0.5, 0.0, 1.0, 1.5]),
    ("car_cabin", "Car Cabin", "Cuts the cabin boom, lifts detail over road noise.", "Device", [-2.0, -1.0, -1.5, -1.0, 0.0, 1.0, 2.0, 2.5, 2.0, 1.0]),
];

/// Every built-in preset, in display order ("custom" isn't listed: it is the
/// listener's own curve).
#[uniffi::export]
pub fn eq_presets() -> Vec<EqPresetInfo> {
    PRESETS
        .iter()
        .map(|(id, name, tag, cat, g)| EqPresetInfo { id: id.to_string(), name: name.to_string(), tagline: tag.to_string(), category: cat.to_string(), gains: g.to_vec() })
        .collect()
}

/// Auto EQ by measurement: the Signature/Genre preset that brings a track's
/// ten-band tonal fingerprint (`spectrum`, relative to its own level) closest
/// to the library's median shape (`target`). When nothing helps by at least
/// 10% the track gets the house sound (Lumi Signature). Auto EQ never picks
/// Reference ("flat") itself: it is the engine's neutral voice, a manual
/// choice (2026-12-06: Reference had become what most tracks got).
/// The extreme bands are discounted: they carry the least perceptual
/// information and are where masters (and the measurement) vary most.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EqSpectralMatch {
    pub preset_id: String,
    /// How much closer to the target (0-1) the chosen preset gets the track.
    pub improvement: f64,
}

const SPECTRAL_WEIGHTS: [f64; 10] = [0.4, 0.7, 1.0, 1.0, 1.0, 1.0, 1.0, 0.9, 0.7, 0.4];
const SPECTRAL_MIN_IMPROVEMENT: f64 = 0.10;

/// Presets a measurement alone may not pick: they colour a track strongly in
/// one direction (Warm Tape rolls off the top end, Woodgrain thickens the
/// low mids), so a track that merely measures a little brighter or thinner
/// than the target ended up dull or boxy. They need a genre or title that
/// names them (lo-fi, acoustic...).
const NEEDS_EVIDENCE: &[&str] = &["warm_tape", "woodgrain"];

/// What a measured pick falls back to when no preset helps by at least
/// [`SPECTRAL_MIN_IMPROVEMENT`]: the house sound. Only when it would move a
/// track clearly further from the target ([`HOUSE_MAX_DRIFT`]) does the
/// gentlest sound preset for that track stand in.
const HOUSE: &str = "lumi_signature";
/// How much further from the target than the unchanged track (flat) the
/// house sound may take it before a gentler preset is chosen instead.
const HOUSE_MAX_DRIFT: f64 = 1.25;

fn spectral_deviation(spectrum: &[f64], gains: &[f32], target: &[f64]) -> f64 {
    (0..10)
        .map(|i| {
            let e = spectrum[i] + gains.get(i).copied().unwrap_or(0.0) as f64 - target[i];
            SPECTRAL_WEIGHTS[i] * e * e
        })
        .sum()
}

/// The measured match with an optional genre/title hint: the hint may be an
/// evidence-gated preset, and it wins any near-tie (within 5 %).
fn spectral_match_hinted(spectrum: &[f64], target: &[f64], hint: Option<&str>) -> EqSpectralMatch {
    let house_only = EqSpectralMatch { preset_id: HOUSE.into(), improvement: 0.0 };
    if spectrum.len() != 10 || target.len() != 10 || spectrum.iter().chain(target).any(|x| !x.is_finite()) {
        return house_only;
    }
    let flat_score = spectral_deviation(spectrum, &[0.0; 10], target);
    let house_score = PRESETS.iter().find(|p| p.0 == HOUSE).map(|p| spectral_deviation(spectrum, &p.4, target)).unwrap_or(f64::MAX);
    let mut best: Option<(&str, f64)> = None;
    let mut hinted: Option<f64> = None;
    for (id, _, _, cat, gains) in PRESETS.iter() {
        // Device presets describe the listener's gear and Utility ones a
        // situation; Auto EQ only chooses between sound presets.
        if (*cat != "Signature" && *cat != "Genre") || *id == "flat" {
            continue;
        }
        if NEEDS_EVIDENCE.contains(id) && hint != Some(*id) {
            continue;
        }
        let score = spectral_deviation(spectrum, gains, target);
        if hint == Some(*id) {
            hinted = Some(score);
        }
        if best.is_none_or(|b| score < b.1) {
            best = Some((id, score));
        }
    }
    let improvement = |score: f64| if flat_score > 0.0 { ((flat_score - score) / flat_score).max(0.0) } else { 0.0 };
    if let (Some(h), Some(hs), Some((_, bs))) = (hint, hinted, best) {
        if improvement(hs) >= SPECTRAL_MIN_IMPROVEMENT && hs <= bs + flat_score * 0.05 {
            return EqSpectralMatch { preset_id: h.to_string(), improvement: improvement(hs) };
        }
    }
    match best {
        Some((id, score)) if improvement(score) >= SPECTRAL_MIN_IMPROVEMENT => EqSpectralMatch { preset_id: id.to_string(), improvement: improvement(score) },
        // Nothing clearly better: the house sound, unless it drifts the track
        // well away from the target; then the gentlest sound preset (the
        // closest one, which still beats the house sound here).
        Some((id, score)) if house_score > flat_score * HOUSE_MAX_DRIFT + 1e-9 && score < house_score => EqSpectralMatch { preset_id: id.to_string(), improvement: improvement(score) },
        _ => EqSpectralMatch { preset_id: HOUSE.into(), improvement: improvement(house_score) },
    }
}

#[uniffi::export]
pub fn eq_spectral_match(spectrum: Vec<f64>, target: Vec<f64>) -> EqSpectralMatch {
    spectral_match_hinted(&spectrum, &target, None)
}

/// Gains for a preset id (zeros for "custom" or unknown ids).
#[uniffi::export]
pub fn eq_preset_gains(id: String) -> Vec<f32> {
    PRESETS.iter().find(|p| p.0 == id).map(|p| p.4.to_vec()).unwrap_or_else(|| vec![0.0; 10])
}

/// Current preset id for a stored value: ids pass through, names of the
/// presets before LumiEQ ("Bass Boost", "Hip-Hop"…) map to their successor.
#[uniffi::export]
pub fn eq_preset_resolve(stored: String) -> String {
    let id = match stored.as_str() {
        "Flat" => "flat",
        "Bass Boost" => "deep_current",
        "Treble Boost" => "crystal_air",
        "Vocal" => "vocal_spotlight",
        "Pop" => "neon_pop",
        "Electronic" => "pulse_club",
        "Rock" => "arena_rock",
        "Classical" => "concert_hall",
        "Jazz" => "late_lounge",
        "Hip-Hop" => "808_engine",
        "Acoustic" => "woodgrain",
        "Custom" => "custom",
        other => other,
    };
    if id == "custom" || PRESETS.iter().any(|p| p.0 == id) { id.to_string() } else { "flat".to_string() }
}

/// Auto EQ: the preset for a track from its genre tag, else its tempo.
#[uniffi::export]
pub fn eq_auto_preset(bpm: Option<f64>, genre: Option<String>) -> Option<String> {
    if let Some(g) = genre.map(|g| g.to_lowercase()).filter(|g| !g.trim().is_empty()) {
        let rules: &[(&[&str], &str)] = &[
            (&["podcast", "audiobook", "spoken", "talk", "comedy"], "podcast_clarity"),
            (&["hip hop", "hip-hop", "hiphop", "rap", "trap", "drill", "grime"], "808_engine"),
            (&["classical", "orchestra", "symphony", "baroque", "opera", "soundtrack", "score"], "concert_hall"),
            (&["acoustic", "folk", "singer-songwriter", "unplugged", "country"], "woodgrain"),
            (&["jazz", "blues", "swing", "bebop", "soul", "r&b", "rnb", "lounge"], "late_lounge"),
            (&["lo-fi", "lofi", "chillhop", "vaporwave", "tape"], "warm_tape"),
            (&["edm", "electronic", "house", "techno", "trance", "dubstep", "dance", "drum and bass", "dnb", "phonk"], "pulse_club"),
            (&["metal", "rock", "punk", "grunge", "alternative"], "arena_rock"),
            (&["pop", "k-pop", "j-pop", "synthpop", "indie pop"], "neon_pop"),
            (&["vocal", "a cappella", "acappella", "choir"], "vocal_spotlight"),
        ];
        for (needles, id) in rules {
            if needles.iter().any(|n| g.contains(n)) {
                return Some(id.to_string());
            }
        }
    }
    // Tempo says little about how a song sounds (a 90 BPM song is as likely
    // rap or pop as acoustic), so slower tempos get the house sound rather
    // than a genre colour; only clearly dance-fast tempos lean to the club curve.
    let bpm = bpm.filter(|b| *b > 0.0)?;
    Some(if bpm >= 135.0 { "pulse_club" } else { HOUSE }.to_string())
}

// ---- Auto EQ: one decision (2026-11-30) ----------------------------------------------------------

/// The ten-band tonal shape Auto EQ corrects toward when the listener has no
/// analysed cloud library yet: the median `spectral_profile` of 484 real
/// tracks (pop, hip-hop, rock, game/film scores, lo-fi, K-pop, ambient;
/// `tests/eq_train.rs`, 2026-11-30). Before this, Auto EQ had no target for
/// streamed songs and never measured anything (0 measured picks in 30 days of
/// telemetry): every pick was a tempo guess.
pub const DEFAULT_TARGET: [f64; 10] = [11.3, 18.9, 14.7, 10.3, 7.3, 3.3, -2.0, -8.0, -14.6, -24.2];

/// YouTube's video *categories* arrive in the genre field for streamed
/// songs ("Music", "Gaming", "Film & Animation"...). They say nothing about
/// how a song sounds, so they don't count as a genre.
const NOT_GENRES: &[&str] = &[
    "music", "gaming", "film & animation", "film and animation", "entertainment", "people & blogs", "people and blogs", "comedy",
    "education", "howto & style", "news & politics", "nonprofits & activism", "science & technology", "sports", "travel & events",
    "pets & animals", "autos & vehicles", "shows", "trailers", "unknown", "other", "none",
];

pub fn real_genre(g: Option<&str>) -> Option<String> {
    let g = g?.trim().to_lowercase();
    (!g.is_empty() && !NOT_GENRES.contains(&g.as_str())).then_some(g)
}

/// Words in a title/artist that say what kind of track it is.
fn title_hint(title: &str, artist: &str) -> Option<&'static str> {
    let t = format!(" {} {} ", title.to_lowercase(), artist.to_lowercase());
    let has = |w: &[&str]| w.iter().any(|x| t.contains(x));
    if has(&["podcast", "audiobook", "episode ", " interview", "sermon"]) {
        return Some("podcast_clarity");
    }
    if has(&["lofi", "lo-fi", "lo fi", "chillhop", "study beats", "vaporwave"]) {
        return Some("warm_tape");
    }
    if has(&["phonk", "nightcore", "edm", " remix", "techno", " house", "dubstep", "drum and bass", "dnb", "hardstyle"]) {
        return Some("pulse_club");
    }
    if has(&[" type beat", "freestyle", " rap", "drill", " trap", "808"]) {
        return Some("808_engine");
    }
    if has(&["piano", "orchestra", "symphony", " ost", "ost ", "soundtrack", " bgm", "score)", "theme)", " theme"]) {
        return Some("concert_hall");
    }
    if has(&["acoustic", "unplugged", "guitar cover"]) {
        return Some("woodgrain");
    }
    if has(&["acapella", "a cappella", "vocals only", "choir"]) {
        return Some("vocal_spotlight");
    }
    if has(&[" jazz", "blues", "bossa", "lounge"]) {
        return Some("late_lounge");
    }
    if has(&[" metal", " rock", "punk"]) {
        return Some("arena_rock");
    }
    None
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct EqAutoPick {
    pub preset_id: String,
    /// "measured", "genre", "title", "tempo" or "none" (keep the current preset).
    pub method: String,
    /// Shown in the equalizer as "why this pick".
    pub reason: String,
    pub improvement: f64,
}

/// Auto EQ in one call, best evidence first:
/// 1. the track's measured spectrum against the library target (or
///    [`DEFAULT_TARGET`]): how this recording actually sounds;
/// 2. a real genre tag (not a YouTube category);
/// 3. words in the title/artist ("lofi", "OST", "type beat", "acoustic"...);
/// 4. tempo, as the last resort.
#[uniffi::export]
pub fn eq_auto_pick(spectrum: Option<Vec<f64>>, target: Option<Vec<f64>>, genre: Option<String>, title: Option<String>, artist: Option<String>, bpm: Option<f64>) -> EqAutoPick {
    let name = |id: &str| PRESETS.iter().find(|p| p.0 == id).map(|p| p.1).unwrap_or("Reference").to_string();
    if let Some(sp) = spectrum.filter(|s| s.len() == 10 && s.iter().all(|x| x.is_finite())) {
        let (t, own) = match target.filter(|t| t.len() == 10 && t.iter().all(|x| x.is_finite())) {
            Some(t) => (t, true),
            None => (DEFAULT_TARGET.to_vec(), false),
        };
        // A genre or title hint can unlock (and break ties toward) the preset it names.
        let hint = real_genre(genre.as_deref())
            .and_then(|g| eq_auto_preset(None, Some(g)))
            .or_else(|| title_hint(title.as_deref().unwrap_or(""), artist.as_deref().unwrap_or("")).map(str::to_string));
        let m = spectral_match_hinted(&sp, &t, hint.as_deref());
        let whose = if own { "your library's typical tone" } else { "a typical well-mastered track" };
        let reason = if m.improvement < SPECTRAL_MIN_IMPROVEMENT && m.preset_id != HOUSE {
            format!("Measured from this track's own mix: it already sits close to {whose}; {} is the gentlest sound for it", name(&m.preset_id))
        } else if m.preset_id == HOUSE && m.improvement < SPECTRAL_MIN_IMPROVEMENT {
            format!("Measured from this track's own mix: it already sits close to {whose}, so it gets the house sound")
        } else {
            format!("Measured from this track's own mix: {} gets it {:.0}% closer to {whose}", name(&m.preset_id), m.improvement * 100.0)
        };
        return EqAutoPick { preset_id: m.preset_id, method: "measured".into(), reason, improvement: m.improvement };
    }
    let g = real_genre(genre.as_deref());
    if let Some(g) = &g {
        if let Some(id) = eq_auto_preset(None, Some(g.clone())) {
            return EqAutoPick { reason: format!("Picked for this track's genre ({g})"), preset_id: id, method: "genre".into(), improvement: 0.0 };
        }
    }
    if let Some(id) = title_hint(title.as_deref().unwrap_or(""), artist.as_deref().unwrap_or("")) {
        return EqAutoPick { preset_id: id.into(), method: "title".into(), reason: format!("Picked from the track's title ({})", name(id)), improvement: 0.0 };
    }
    match eq_auto_preset(bpm, None) {
        Some(id) => EqAutoPick { reason: format!("Picked from this track's tempo (~{} BPM); it hasn't been measured yet", bpm.unwrap_or(0.0).round()), preset_id: id, method: "tempo".into(), improvement: 0.0 },
        // Nothing known about the track yet: the house sound (never Reference).
        None => EqAutoPick { preset_id: HOUSE.into(), method: "default".into(), reason: "Nothing measured or known about this track yet, so it gets the house sound".into(), improvement: 0.0 },
    }
}

/// Bass-minus-treble balance (live analyzer, 0…1 levels) of typical music:
/// the median of 527 measurements in iOS telemetry (2026-11/12; 10th–90th
/// percentile 0.00–0.66). Music is bass-heavier than treble by nature, so
/// measuring against 0 cut the bass on nearly every track.
pub const ANALYZER_TYPICAL_BALANCE: f32 = 0.39;
const ANALYZER_TOLERANCE: f32 = 0.22;

/// The analyzer's small low-end correction on top of an Auto EQ pick, or
/// None when the track's balance is within the normal range. Applied to the
/// gains Auto EQ set (`auto_gains`), never stacked on an earlier correction.
#[uniffi::export]
pub fn eq_analyzer_correction(auto_gains: Vec<f32>, bass_level: f32, treble_level: f32) -> Option<Vec<f32>> {
    if auto_gains.len() != 10 || !bass_level.is_finite() || !treble_level.is_finite() {
        return None;
    }
    let dev = (bass_level - treble_level) - ANALYZER_TYPICAL_BALANCE;
    if dev.abs() <= ANALYZER_TOLERANCE {
        return None;
    }
    // Only the part past the tolerance counts, so the correction starts at 0.
    let excess = dev - ANALYZER_TOLERANCE.copysign(dev);
    let c = (-excess * 5.0).clamp(-2.5, 2.5);
    let mut g = auto_gains;
    g[0] = (g[0] + c).clamp(-EQ_MAX_DB, EQ_MAX_DB);
    g[1] = (g[1] + c * 0.7).clamp(-EQ_MAX_DB, EQ_MAX_DB);
    Some(g)
}

/// The curve `gains` produces, in dB at `points` log-spaced frequencies from
/// 20 Hz to 20 kHz (for drawing). Includes the level the engine applies.
#[uniffi::export]
pub fn eq_response_curve(gains: Vec<f32>, points: u32, loudness_match: bool) -> Vec<f32> {
    let rate = 48_000.0;
    let mut g = [0f32; 10];
    for (i, v) in gains.iter().take(10).enumerate() {
        g[i] = v.clamp(-EQ_MAX_DB, EQ_MAX_DB);
    }
    let freqs = log_freqs(points.clamp(2, 512) as usize, 20.0, 20_000.0);
    let (head, loud) = level_plan(&g, rate);
    let pre = 20.0 * (if loudness_match { head.min(loud) } else { head }).log10();
    response_db(&g, &freqs, rate).into_iter().map(|d| d + pre).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn auto_pick_prefers_measurement_and_ignores_youtube_categories() {
        // A measured track always uses the measurement (default target).
        let mut thin = super::DEFAULT_TARGET.to_vec();
        for v in thin.iter_mut().take(3) {
            *v -= 6.0;
        }
        let p = super::eq_auto_pick(Some(thin), None, Some("Music".into()), None, None, Some(140.0));
        assert_eq!(p.method, "measured");
        assert_ne!(p.preset_id, "flat");
        // "Music"/"Gaming" are YouTube categories, not genres.
        assert_eq!(super::real_genre(Some("Gaming")), None);
        let p = super::eq_auto_pick(None, None, Some("Gaming".into()), Some("Zelda Main Theme (OST)".into()), None, Some(150.0));
        assert_eq!((p.method.as_str(), p.preset_id.as_str()), ("title", "concert_hall"));
        let p = super::eq_auto_pick(None, None, Some("Hip-Hop/Rap".into()), Some("x".into()), None, None);
        assert_eq!((p.method.as_str(), p.preset_id.as_str()), ("genre", "808_engine"));
        let p = super::eq_auto_pick(None, None, Some("Music".into()), Some("Untitled".into()), None, Some(90.0));
        assert_eq!(p.method, "tempo");
        let p = super::eq_auto_pick(None, None, None, None, None, None);
        assert_eq!((p.method.as_str(), p.preset_id.as_str()), ("default", "lumi_signature"));
    }

    #[test]
    fn spectral_match_picks_the_closest_sound_preset() {
        let target = vec![0.0; 10];
        // A track that is exactly Deep Current's curve too thin.
        let gains = PRESETS.iter().find(|p| p.0 == "deep_current").unwrap().4;
        let thin: Vec<f64> = gains.iter().map(|g| -(*g as f64)).collect();
        let m = super::eq_spectral_match(thin, target.clone());
        assert_eq!(m.preset_id, "deep_current");
        assert!((m.improvement - 1.0).abs() < 1e-9);
        // Already on target: never Reference. The house curve pulls an exact
        // match away by its own shape, so the gentlest sound preset stands in.
        let on = super::eq_spectral_match(target.clone(), target.clone()).preset_id;
        assert_ne!(on, "flat");
        assert!(PRESETS.iter().any(|p| p.0 == on && (p.3 == "Signature" || p.3 == "Genre")), "{on}");
        // A little short of the house curve: the house sound, not Reference.
        let lumi = PRESETS.iter().find(|p| p.0 == "lumi_signature").unwrap().4;
        // Half the house curve short: no preset is clearly better, but the house
        // sound doesn't pull it away either -> not Reference.
        let near: Vec<f64> = lumi.iter().map(|g| -(*g as f64) * 0.5).collect();
        assert_ne!(super::eq_spectral_match(near, target.clone()).preset_id, "flat");
        assert_eq!(super::eq_spectral_match(vec![1.0; 3], target.clone()).preset_id, "lumi_signature", "bad input");
    }

    #[test]
    fn analyzer_correction_is_relative_to_typical_music() {
        let base = vec![2.0f32; 10];
        // A typical mix (bass 0.39 above treble) is left alone.
        assert_eq!(super::eq_analyzer_correction(base.clone(), 0.69, 0.30), None);
        assert_eq!(super::eq_analyzer_correction(base.clone(), 0.6, 0.3), None);
        // Even bass and treble is lighter than typical music: a small lift.
        assert!(super::eq_analyzer_correction(base.clone(), 0.5, 0.5).unwrap()[0] > 2.0);
        // Clearly bass-heavy: a cut, at most 2.5 dB, from the pick's own gains.
        let g = super::eq_analyzer_correction(base.clone(), 0.98, 0.02).unwrap();
        assert!(g[0] < 2.0 && g[0] >= -0.5 && g[2] == 2.0, "{g:?}");
        // Clearly bass-light: a lift.
        let g = super::eq_analyzer_correction(base.clone(), 0.1, 0.5).unwrap();
        assert!(g[0] > 2.0 && g[0] <= 4.5, "{g:?}");
        // Same input twice gives the same answer (nothing accumulates).
        assert_eq!(super::eq_analyzer_correction(base.clone(), 0.98, 0.02), super::eq_analyzer_correction(base, 0.98, 0.02));
    }

    #[test]
    fn colouring_presets_need_a_genre_or_title() {
        let target = vec![0.0; 10];
        // A track exactly Warm Tape's inverse (bright, thin low mids).
        let tape = PRESETS.iter().find(|p| p.0 == "warm_tape").unwrap().4;
        let bright: Vec<f64> = tape.iter().map(|g| -(*g as f64)).collect();
        let m = super::eq_spectral_match(bright.clone(), target.clone());
        assert!(m.preset_id != "warm_tape" && m.preset_id != "woodgrain", "{m:?}");
        // With a lo-fi title it may.
        let p = super::eq_auto_pick(Some(bright), Some(target.clone()), None, Some("late night lofi beats".into()), None, None);
        assert_eq!(p.preset_id, "warm_tape");
        let wood = PRESETS.iter().find(|p| p.0 == "woodgrain").unwrap().4;
        let thin: Vec<f64> = wood.iter().map(|g| -(*g as f64)).collect();
        assert_ne!(super::eq_spectral_match(thin.clone(), target.clone()).preset_id, "woodgrain");
        let p = super::eq_auto_pick(Some(thin), Some(target), Some("Folk".into()), None, None, None);
        assert_eq!(p.preset_id, "woodgrain");
        // Live concert titles aren't acoustic.
        assert_eq!(super::title_hint("Song (Live at Wembley)", "Band"), None);
    }

    use super::*;

    fn rms(eq: &mut LumiEq, freq: f32) -> f32 {
        let (mut acc, mut n) = (0f32, 0);
        for i in 0..48_000 {
            let x = (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin() * 0.5;
            let (l, _) = eq.process(x, x);
            if i > 24_000 {
                acc += l * l;
                n += 1;
            }
        }
        (acc / n as f32).sqrt()
    }

    #[test]
    fn flat_is_bit_exact_and_boost_lands_after_glide() {
        let mut eq = LumiEq::new(48_000.0);
        eq.enabled = true;
        assert_eq!(eq.process(0.3, -0.2), (0.3, -0.2));
        eq.loudness_match = false;
        let mut g = [0f32; 10];
        g[5] = 6.0;
        eq.set_gains(&g);
        let at = rms(&mut eq, 1000.0) / (0.5 / 2f32.sqrt());
        // +6 dB band, minus the 6 dB headroom = unity at the centre.
        assert!((20.0 * at.log10()).abs() < 0.5, "{}", 20.0 * at.log10());
        let side = rms(&mut eq, 100.0) / (0.5 / 2f32.sqrt());
        assert!(20.0 * side.log10() < -4.0);
    }

    #[test]
    fn presets_are_loudness_matched_and_resolve_legacy_names() {
        for p in eq_presets() {
            assert_eq!(p.gains.len(), 10);
            assert!(p.gains.iter().all(|g| g.abs() <= EQ_MAX_DB));
            let curve = eq_response_curve(p.gains.clone(), 64, true);
            assert!(curve.iter().all(|d| *d <= 0.3), "{} clips: {:?}", p.id, curve.iter().cloned().fold(f32::MIN, f32::max));
        }
        assert_eq!(eq_preset_resolve("Hip-Hop".into()), "808_engine");
        assert_eq!(eq_preset_resolve("neon_pop".into()), "neon_pop");
        assert_eq!(eq_preset_resolve("nonsense".into()), "flat");
        assert_eq!(eq_preset_resolve("Custom".into()), "custom");
        assert_eq!(eq_auto_preset(None, Some("UK Drill".into())).as_deref(), Some("808_engine"));
        assert_eq!(eq_auto_preset(Some(140.0), None).as_deref(), Some("pulse_club"));
        assert_eq!(eq_auto_preset(Some(90.0), None).as_deref(), Some("lumi_signature"));
        assert_eq!(eq_auto_preset(None, None), None);
    }

    #[test]
    fn no_nonfinite_under_extreme_moves() {
        let mut eq = LumiEq::new(44_100.0);
        eq.enabled = true;
        for k in 0..20 {
            let g: Vec<f32> = (0..10).map(|i| if (i + k) % 2 == 0 { 12.0 } else { -12.0 }).collect();
            eq.set_gains(&g);
            for i in 0..2000 {
                let (l, r) = eq.process((i as f32 * 0.3).sin(), (i as f32 * 0.7).cos());
                assert!(l.is_finite() && r.is_finite() && l.abs() < 4.0);
            }
        }
    }
}
