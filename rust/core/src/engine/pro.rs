//! Lumi Pure and the engine's listening-correction stages.
//!
//! * [`TruePeak`]: the inter-sample peak of the signal (4x oversampled,
//!   ITU-R BS.1770-4 Annex 2 style polyphase interpolation). A sample can
//!   sit under full scale while the waveform between two samples goes over
//!   it; the DAC (or the AAC/LDAC encoder on a Bluetooth link) then clips.
//!   The master limiter uses it so nothing overshoots after conversion. It
//!   only runs when the signal is within 4 dB of the ceiling, so quiet
//!   passages cost nothing.
//! * [`Contour`]: loudness contour. The ear loses bass (and some treble)
//!   much faster than mids as the volume goes down (equal-loudness curves,
//!   ISO 226), so music played quietly sounds thin. Two gentle shelves give
//!   back what a lower listening level takes away, scaled by the system
//!   volume, and do nothing at full volume.
//! * [`Correction`]: a parametric stage, separate for each ear, used by
//!   headphone correction (a model's measured response flattened to the
//!   Harman target) and Hearing Tune (a personal hearing curve). Changes
//!   cross-fade between the old and new filters over 50 ms: no clicks.
//!
//! Everything here is allocation-free in `process`.

use super::boost::BoostRoute;
use super::dsp::{Biquad, Shape};

// ---------------------------------------------------------------------------
// Lumi Pure: output decisions
// ---------------------------------------------------------------------------

/// Master ceiling for an output route: Bluetooth/AirPlay links re-encode
/// (AAC/LDAC), and a full-scale signal comes out of the encoder with overs
/// it then clips; 1 dB of room avoids that. Wired/speaker keep -0.3 dB.
pub fn output_ceiling_db(route: BoostRoute) -> f32 {
    match route {
        BoostRoute::Wireless => -1.0,
        _ => -0.3,
    }
}

/// The sample rate to ask the audio session for: the track's own rate on
/// wired/USB outputs, so nothing is resampled (Lumi Pure); 48 kHz on
/// wireless and the speaker, which run at a fixed rate anyway (asking for
/// 44.1 there would just resample twice).
#[uniffi::export]
pub fn pure_session_rate(track_rate: u32, route: BoostRoute, pure: bool) -> u32 {
    let native = matches!(track_rate, 44_100 | 48_000 | 88_200 | 96_000 | 176_400 | 192_000);
    match route {
        BoostRoute::Headphones | BoostRoute::External if pure && native => track_rate,
        _ => 48_000,
    }
}

/// A file's sample rate as its decoder will produce it (0 if unreadable).
#[uniffi::export]
pub fn track_sample_rate(path: String) -> u32 {
    use symphonia::core::{codecs::DecoderOptions, formats::FormatOptions, meta::MetadataOptions};
    let p = std::path::Path::new(&path);
    let Ok((mss, hint)) = lumisound_media::decode::media_source(p) else { return 0 };
    let Ok(probed) = lumisound_media::decode::format_probe().format(&hint, mss, &FormatOptions::default(), &MetadataOptions::default()) else { return 0 };
    let Some(track) = lumisound_media::decode::audio_track(&*probed.format) else { return 0 };
    let rate = track.codec_params.sample_rate.unwrap_or(0);
    match lumisound_media::opus::codecs().make(&track.codec_params, &DecoderOptions::default()) {
        Ok(d) => d.codec_params().sample_rate.unwrap_or(rate),
        Err(_) => rate,
    }
}

// ---------------------------------------------------------------------------
// True peak
// ---------------------------------------------------------------------------

/// 4x polyphase interpolator, 12 taps per phase (48-tap windowed sinc).
const TP_TAPS: usize = 12;
const TP_PHASES: usize = 4;

fn tp_coeffs() -> [[f32; TP_TAPS]; TP_PHASES] {
    let n = TP_TAPS * TP_PHASES;
    let mut h = [0f64; TP_TAPS * TP_PHASES];
    for (i, v) in h.iter_mut().enumerate() {
        let t = (i as f64 - (n as f64 - 1.0) / 2.0) / TP_PHASES as f64;
        let sinc = if t.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * t).sin() / (std::f64::consts::PI * t) };
        // Kaiser-ish (Blackman) window.
        let w = 0.42 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n as f64 - 1.0)).cos() + 0.08 * (4.0 * std::f64::consts::PI * i as f64 / (n as f64 - 1.0)).cos();
        *v = sinc * w;
    }
    let mut out = [[0f32; TP_TAPS]; TP_PHASES];
    for p in 0..TP_PHASES {
        // Normalise each phase to unity DC gain.
        let sum: f64 = (0..TP_TAPS).map(|k| h[k * TP_PHASES + p]).sum();
        for k in 0..TP_TAPS {
            out[p][k] = (h[k * TP_PHASES + p] / sum) as f32;
        }
    }
    out
}

pub struct TruePeak {
    coef: [[f32; TP_TAPS]; TP_PHASES],
    hist: [[f32; TP_TAPS]; 2],
    w: usize,
}

impl Default for TruePeak {
    fn default() -> Self {
        Self::new()
    }
}

impl TruePeak {
    pub fn new() -> Self {
        Self { coef: tp_coeffs(), hist: [[0.0; TP_TAPS]; 2], w: 0 }
    }

    /// Push a frame; returns its true-peak estimate (max over the 4
    /// interpolated points around it, and the sample itself). `near`:
    /// whether the caller needs the interpolation at all (the sample peak is
    /// close to the ceiling); otherwise the history is just kept current.
    #[inline]
    pub fn push(&mut self, l: f32, r: f32, near: bool) -> f32 {
        self.hist[0][self.w] = l;
        self.hist[1][self.w] = r;
        self.w = (self.w + 1) % TP_TAPS;
        let sample = l.abs().max(r.abs());
        if !near {
            return sample;
        }
        let mut peak = sample;
        for ch in 0..2 {
            for ph in &self.coef {
                let mut acc = 0f32;
                for (k, c) in ph.iter().enumerate() {
                    acc += c * self.hist[ch][(self.w + k) % TP_TAPS];
                }
                peak = peak.max(acc.abs());
            }
        }
        peak
    }
}

// ---------------------------------------------------------------------------
// Loudness contour
// ---------------------------------------------------------------------------

/// Bass and treble lift (dB) for a system volume (0…1, the iPhone's volume
/// slider is roughly logarithmic: 0.5 ≈ -12 dB). Follows the slope of the
/// ISO 226 curves between ~80 and ~55 phon, capped so it never booms.
pub fn contour_gains(system_volume: f32) -> (f32, f32) {
    let v = system_volume.clamp(0.0, 1.0);
    if v >= 0.98 {
        return (0.0, 0.0);
    }
    let atten_db = -24.0 * (1.0 - v); // slider position -> approx level drop
    let bass = (-0.32 * atten_db).clamp(0.0, 8.0);
    let treble = (-0.10 * atten_db).clamp(0.0, 3.0);
    (bass, treble)
}

pub struct Contour {
    rate: f32,
    low: Biquad,
    high: Biquad,
    target: (f32, f32),
    current: (f32, f32),
    countdown: u32,
}

impl Contour {
    pub fn new(rate: f32) -> Self {
        Self { rate, low: Biquad::new(Shape::LowShelf, 110.0, 0.0, 0.707, rate), high: Biquad::new(Shape::HighShelf, 9000.0, 0.0, 0.707, rate), target: (0.0, 0.0), current: (0.0, 0.0), countdown: 0 }
    }

    /// Off (0, 0) or the gains for the current system volume.
    pub fn set(&mut self, enabled: bool, system_volume: f32) {
        self.target = if enabled { contour_gains(system_volume) } else { (0.0, 0.0) };
    }

    pub fn active(&self) -> bool {
        self.current.0 > 0.01 || self.current.1 > 0.01 || self.target != self.current
    }

    /// Glide toward the target in 0.25 dB steps every 256 frames (no zipper).
    fn glide(&mut self) {
        if self.countdown > 0 {
            self.countdown -= 1;
            return;
        }
        self.countdown = 256;
        if self.target == self.current {
            return;
        }
        let step = |c: f32, t: f32| if (t - c).abs() <= 0.25 { t } else { c + 0.25 * (t - c).signum() };
        self.current = (step(self.current.0, self.target.0), step(self.current.1, self.target.1));
        self.low.retune(&Biquad::new(Shape::LowShelf, 110.0, self.current.0, 0.707, self.rate));
        self.high.retune(&Biquad::new(Shape::HighShelf, 9000.0, self.current.1, 0.707, self.rate));
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        self.glide();
        if self.current.0 <= 0.01 && self.current.1 <= 0.01 {
            return (l, r);
        }
        (self.high.process(0, self.low.process(0, l)), self.high.process(1, self.low.process(1, r)))
    }
}

// ---------------------------------------------------------------------------
// Correction (headphone correction + Hearing Tune)
// ---------------------------------------------------------------------------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FilterKind {
    LowShelf,
    Peak,
    HighShelf,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PeqBand {
    pub kind: FilterKind,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
}

/// Most filters per ear (headphone correction uses up to 10, Hearing Tune 6;
/// both together fit).
pub const MAX_PEQ: usize = 16;

#[derive(Clone, Copy)]
struct Bank {
    f: [Biquad; MAX_PEQ],
    n: usize,
}

impl Bank {
    fn build(bands: &[PeqBand], rate: f32) -> Self {
        let mut f = [Biquad::default(); MAX_PEQ];
        let mut n = 0;
        for b in bands.iter().filter(|b| b.gain_db.abs() >= 0.05 && b.freq > 10.0).take(MAX_PEQ) {
            let shape = match b.kind {
                FilterKind::LowShelf => Shape::LowShelf,
                FilterKind::Peak => Shape::Peak,
                FilterKind::HighShelf => Shape::HighShelf,
            };
            f[n] = Biquad::new(shape, b.freq, b.gain_db.clamp(-18.0, 15.0), b.q.clamp(0.1, 10.0), rate);
            n += 1;
        }
        Self { f, n }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let mut y = x;
        for f in &mut self.f[..self.n] {
            y = f.process(0, y);
        }
        y
    }
}

/// A designed filter set, ready for `Correction::install`.
#[derive(Clone, Copy)]
pub struct CorrectionSet {
    banks: [Bank; 2],
    pre: f32,
}

pub struct Correction {
    rate: f32,
    /// [ear] current and incoming banks; incoming fades in over `xfade`.
    cur: [Bank; 2],
    next: Option<[Bank; 2]>,
    pre_cur: f32,
    pre_next: f32,
    xfade: u32,
    pos: u32,
}

impl Correction {
    pub fn new(rate: f32) -> Self {
        let empty = Bank { f: [Biquad::default(); MAX_PEQ], n: 0 };
        Self { rate, cur: [empty, empty], next: None, pre_cur: 1.0, pre_next: 1.0, xfade: (0.05 * rate) as u32, pos: 0 }
    }

    pub fn active(&self) -> bool {
        self.cur[0].n > 0 || self.cur[1].n > 0 || self.next.is_some()
    }

    /// Filters designed off the audio thread (no allocation there).
    pub fn prepare(left: &[PeqBand], right: &[PeqBand], preamp_db: f32, rate: f32) -> CorrectionSet {
        CorrectionSet { banks: [Bank::build(left, rate), Bank::build(right, rate)], pre: 10f32.powf(preamp_db.min(0.0) / 20.0) }
    }

    /// Cross-fade to a prepared set.
    pub fn install(&mut self, set: &CorrectionSet) {
        self.next = Some(set.banks);
        self.pre_next = set.pre;
        self.pos = 0;
    }

    /// New filters per ear plus a preamp (dB, ≤ 0: headroom for the boosts).
    pub fn set(&mut self, left: &[PeqBand], right: &[PeqBand], preamp_db: f32) {
        let set = Self::prepare(left, right, preamp_db, self.rate);
        self.install(&set);
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let a = (self.cur[0].run(l) * self.pre_cur, self.cur[1].run(r) * self.pre_cur);
        let Some(next) = self.next.as_mut() else { return if self.cur[0].n == 0 && self.cur[1].n == 0 && self.pre_cur == 1.0 { (l, r) } else { a } };
        let b = (next[0].run(l) * self.pre_next, next[1].run(r) * self.pre_next);
        let t = self.pos as f32 / self.xfade.max(1) as f32;
        self.pos += 1;
        if self.pos >= self.xfade {
            self.cur = self.next.take().unwrap();
            self.pre_cur = self.pre_next;
        }
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t)
    }

    /// Combined response (dB) of one ear's bands at `freq` (for drawing).
    pub fn response_db(bands: &[PeqBand], preamp_db: f32, freq: f32) -> f32 {
        let bank = Bank::build(bands, 48_000.0);
        let lin: f32 = bank.f[..bank.n].iter().map(|f| f.magnitude(freq, 48_000.0)).product();
        20.0 * lin.max(1e-9).log10() + preamp_db.min(0.0)
    }
}

/// Preamp (dB) that keeps the highest boost of a curve from clipping.
pub fn safe_preamp(bands: &[PeqBand]) -> f32 {
    let mut worst = 0f32;
    let mut f = 20.0f32;
    while f < 20_000.0 {
        worst = worst.max(Correction::response_db(bands, 0.0, f));
        f *= 1.06;
    }
    -worst.max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pure_rate_only_switches_on_wired_outputs() {
        assert_eq!(pure_session_rate(44_100, BoostRoute::Headphones, true), 44_100);
        assert_eq!(pure_session_rate(96_000, BoostRoute::External, true), 96_000);
        assert_eq!(pure_session_rate(44_100, BoostRoute::Wireless, true), 48_000);
        assert_eq!(pure_session_rate(44_100, BoostRoute::Headphones, false), 48_000);
        assert_eq!(pure_session_rate(22_050, BoostRoute::External, true), 48_000);
        assert_eq!(output_ceiling_db(BoostRoute::Wireless), -1.0);
    }

    #[test]
    fn true_peak_sees_the_overshoot_between_samples() {
        // fs/4 sine at 45° phase: samples at ±0.707, the waveform reaches 1.0.
        let mut tp = TruePeak::new();
        let mut best = 0f32;
        for i in 0..200 {
            let x = (std::f32::consts::FRAC_PI_2 * i as f32 + std::f32::consts::FRAC_PI_4).sin();
            best = best.max(tp.push(x, x, true));
        }
        assert!(best > 0.95 && best < 1.05, "true peak {best}");
    }

    #[test]
    fn contour_is_flat_at_full_volume_and_lifts_bass_when_quiet() {
        assert_eq!(contour_gains(1.0), (0.0, 0.0));
        let (b, t) = contour_gains(0.3);
        assert!(b > 4.0 && b <= 8.0 && t > 1.0 && t <= 3.0, "{b} {t}");
        assert!(contour_gains(0.6).0 < b);
    }

    #[test]
    fn correction_applies_per_ear_and_crossfades() {
        let mut c = Correction::new(48_000.0);
        assert_eq!(c.process(0.5, 0.5), (0.5, 0.5));
        let boost = [PeqBand { kind: FilterKind::Peak, freq: 1000.0, gain_db: 6.0, q: 1.0 }];
        c.set(&boost, &[], 0.0);
        let mut last = (0.0, 0.0);
        for i in 0..48_000 {
            let x = (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin() * 0.25;
            last = c.process(x, x).max_by_abs(last);
        }
        assert!(last.0 > 0.45 && last.1 < 0.27, "{last:?}");
        assert!((safe_preamp(&boost) + 6.0).abs() < 0.3);
    }

    trait MaxAbs {
        fn max_by_abs(self, o: (f32, f32)) -> (f32, f32);
    }
    impl MaxAbs for (f32, f32) {
        fn max_by_abs(self, o: (f32, f32)) -> (f32, f32) {
            (self.0.abs().max(o.0), self.1.abs().max(o.1))
        }
    }
}
