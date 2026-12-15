//! Music Haptics: a tactile score for a track, built from a full-track
//! analysis, and a scheduler that plays it in step with what the listener
//! hears.
//!
//! Analysis (mono, 22.05 kHz) splits the signal into three bands and finds
//! onsets in each with a threshold that adapts to the track:
//!
//! - low  (< 150 Hz: kick, bass)        → deep, soft thump  (low sharpness)
//! - mid  (180 Hz – 1.8 kHz: snare, toms) → firm tap
//! - high (> 3.5 kHz: hats, claps, crack) → light, crisp tick (high sharpness)
//!
//! Hits that land together merge into one event (kick + clap feels like one
//! hit with both characters). Sustained bass (808s, bass drops) becomes a
//! continuous rumble that follows the bass envelope. Every event is scaled
//! by the local loudness of the mix, so breakdowns feel softer than drops,
//! and the density is capped so busy hi-hat patterns never turn into buzz.
//!
//! Swift only turns scheduled cues into Core Haptics events
//! (MusicHapticsService.swift).

use crate::analysis::cache_key;
use lumisound_media::decode;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Analysis sample rate.
pub const RATE: u32 = 22_050;
/// Envelope hop: 5 ms.
const HOP: usize = 110;
const HOP_SECS: f64 = HOP as f64 / RATE as f64;
/// Continuous events carry an intensity envelope sampled at this step and
/// are at most this long (Core Haptics curves take 16 control points).
pub const ENVELOPE_STEP: f64 = 0.05;
const MAX_CONTINUOUS: f64 = 0.75;
/// Cache format version (bump when the analysis changes).
const CACHE_NS: &str = "haptics_v2";

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HapticEvent {
    /// Track time (seconds).
    pub time: f64,
    /// 0 for a transient; length of a continuous rumble.
    pub duration: f64,
    pub intensity: f32,
    pub sharpness: f32,
    pub continuous: bool,
    /// Continuous only: intensity multipliers every ENVELOPE_STEP seconds.
    pub envelope: Vec<f32>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct HapticStats {
    pub duration: f64,
    pub transients: u32,
    pub low_hits: u32,
    pub mid_hits: u32,
    pub high_hits: u32,
    pub continuous_secs: f64,
    /// Analysis time over track length (only set when freshly analysed).
    pub analysis_x_realtime: f64,
    /// Beats tracked where music plays, the tempo, and the share of those
    /// beats that carried a hit before the beat layer filled them in.
    pub beats: u32,
    pub bpm: f32,
    pub beat_confidence: f32,
    /// Beats whose own weak kick/snare the beat layer recovered, and beats
    /// with no onset at all that got a soft pulse inside a steady groove.
    pub recovered_hits: u32,
    pub pulse_fills: u32,
}

/// A track's haptic score (events sorted by time).
#[derive(uniffi::Object, Debug)]
pub struct HapticScore {
    events: Vec<HapticEvent>,
    stats: HapticStats,
    /// Tracked beats (seconds) where music plays.
    beats: Vec<f64>,
}

#[uniffi::export]
impl HapticScore {
    pub fn stats(&self) -> HapticStats {
        self.stats.clone()
    }
    pub fn event_count(&self) -> u32 {
        self.events.len() as u32
    }
    /// Events starting in [from, to).
    pub fn events_between(&self, from: f64, to: f64) -> Vec<HapticEvent> {
        self.range(from, to).to_vec()
    }
}

impl HapticScore {
    pub fn events(&self) -> &[HapticEvent] {
        &self.events
    }
    /// Tracked beats (seconds), empty when the track has no steady pulse.
    pub fn beats(&self) -> &[f64] {
        &self.beats
    }
    /// A score from already-built events (tests, other systems).
    pub fn from_events(events: Vec<HapticEvent>, stats: HapticStats) -> Self {
        Self { events, stats, beats: vec![] }
    }
    /// The same score with corrected events (the Haptics Brain).
    pub fn with_events(&self, events: Vec<HapticEvent>) -> Self {
        Self { events, stats: self.stats.clone(), beats: self.beats.clone() }
    }
    fn range(&self, from: f64, to: f64) -> &[HapticEvent] {
        let a = self.events.partition_point(|e| e.time < from);
        let b = self.events.partition_point(|e| e.time < to);
        &self.events[a..b.max(a)]
    }
}

// ---- entry points ------------------------------------------------------------------------------

/// The haptic score for a file (`.lms` read in place), from the cache or
/// freshly analysed. `pcm` = mono i16 at RATE for files the core can't
/// decode (decoded by AVFoundation). None when nothing could be decoded.
#[uniffi::export]
pub fn haptic_score(path: String, pcm: Option<Vec<i16>>) -> Option<Arc<HapticScore>> {
    let key = cache_key(&path);
    if let Some(s) = crate::blobcache::blob_cache_get(CACHE_NS.into(), key.clone()).and_then(|b| decode_score(&b)) {
        return Some(Arc::new(s));
    }
    let t = std::time::Instant::now();
    let mut score = match pcm {
        Some(s) => analyze(&s, RATE as f64),
        None => analyze_file(Path::new(&path), CHUNK_SECS)?,
    };
    if score.stats.duration > 0.0 {
        score.stats.analysis_x_realtime = score.stats.duration / t.elapsed().as_secs_f64().max(1e-6);
    }
    crate::blobcache::blob_cache_put(CACHE_NS.into(), key, encode_score(&score));
    Some(Arc::new(score))
}

/// Long tracks (DJ mixes, hour-long sets) are analysed in chunks of this
/// many seconds, so memory stays ~40 MB whatever the length.
pub const CHUNK_SECS: f64 = 300.0;
/// Context decoded on each side of a chunk (thresholds and envelopes settle).
const CHUNK_PAD: f64 = 3.0;

/// Analyse a file in `chunk`-second pieces (one piece when it's shorter).
/// The file is decoded once, front to back; each piece is analysed with
/// CHUNK_PAD seconds of context on both sides and keeps only its own events.
pub fn analyze_file(path: &Path, chunk: f64) -> Option<HapticScore> {
    let total = decode::probe(path).map(|p| p.duration).unwrap_or(0.0);
    if total <= chunk * 1.5 {
        return decode::mono_pcm(path, RATE, None, None).map(|s| analyze(&s, RATE as f64));
    }
    let sr = RATE as usize;
    let (chunk_n, pad_n) = ((chunk * RATE as f64) as usize, (CHUNK_PAD * RATE as f64) as usize);
    let mut events = Vec::new();
    let mut beats: Vec<f64> = Vec::new();
    let mut stats = HapticStats::default();
    // Tempo and confidence: weighted by each piece's beats.
    let (mut bpm_w, mut conf_w) = (0.0f64, 0.0f64);
    // `buf` holds samples from `buf_at`; the next piece starts at `start`.
    let mut buf: Vec<i16> = Vec::new();
    let (mut buf_at, mut start) = (0usize, 0usize);
    let mut piece = |buf: &[i16], buf_at: usize, start: usize, end: usize, events: &mut Vec<HapticEvent>, stats: &mut HapticStats, beats: &mut Vec<f64>| {
        let from = start.saturating_sub(pad_n);
        let to = (end + pad_n).min(buf_at + buf.len());
        let part = analyze(&buf[from - buf_at..to - buf_at], RATE as f64);
        let offset = from as f64 / sr as f64;
        let (s0, s1) = (start as f64 / sr as f64, end as f64 / sr as f64);
        for mut e in part.events {
            e.time += offset;
            if e.time >= s0 && e.time < s1 {
                if e.continuous {
                    stats.continuous_secs += e.duration;
                } else {
                    stats.transients += 1;
                }
                events.push(e);
            }
        }
        stats.low_hits += part.stats.low_hits;
        stats.mid_hits += part.stats.mid_hits;
        stats.high_hits += part.stats.high_hits;
        let before = beats.len();
        beats.extend(part.beats.iter().map(|b| b + offset).filter(|b| *b >= s0 && *b < s1));
        let k = (beats.len() - before) as f64;
        stats.beats += k as u32;
        bpm_w += part.stats.bpm as f64 * k;
        conf_w += part.stats.beat_confidence as f64 * k;
        stats.recovered_hits += part.stats.recovered_hits;
        stats.pulse_fills += part.stats.pulse_fills;
    };
    let ok = decode::mono_pcm_blocks(path, RATE, sr * 10, |block| {
        buf.extend_from_slice(&block);
        while buf_at + buf.len() >= start + chunk_n + pad_n {
            piece(&buf, buf_at, start, start + chunk_n, &mut events, &mut stats, &mut beats);
            start += chunk_n;
            let keep_from = start.saturating_sub(pad_n);
            if keep_from > buf_at {
                buf.drain(..keep_from - buf_at);
                buf_at = keep_from;
            }
        }
        true
    });
    if !ok {
        return None;
    }
    let end = buf_at + buf.len();
    if end > start {
        piece(&buf, buf_at, start, end, &mut events, &mut stats, &mut beats);
    }
    stats.duration = end as f64 / sr as f64;
    if stats.beats > 0 {
        stats.bpm = (bpm_w / stats.beats as f64) as f32;
        stats.beat_confidence = (conf_w / stats.beats as f64) as f32;
    }
    Some(HapticScore { events, stats, beats })
}

/// Cached score only (never decodes): instant, for the moment playback starts.
#[uniffi::export]
pub fn haptic_score_cached(path: String) -> Option<Arc<HapticScore>> {
    crate::blobcache::blob_cache_get(CACHE_NS.into(), cache_key(&path)).and_then(|b| decode_score(&b)).map(Arc::new)
}

// ---- analysis ----------------------------------------------------------------------------------

/// RBJ biquad (direct form I), f32.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    x: [f32; 2],
    y: [f32; 2],
}

impl Biquad {
    fn new(kind: u8, f0: f64, q: f64, sr: f64) -> Self {
        let w = std::f64::consts::TAU * f0 / sr;
        let (s, c) = w.sin_cos();
        let alpha = s / (2.0 * q);
        let (b0, b1, b2) = match kind {
            0 => ((1.0 - c) / 2.0, 1.0 - c, (1.0 - c) / 2.0),    // low-pass
            _ => ((1.0 + c) / 2.0, -(1.0 + c), (1.0 + c) / 2.0), // high-pass
        };
        let a0 = 1.0 + alpha;
        Self { b: [(b0 / a0) as f32, (b1 / a0) as f32, (b2 / a0) as f32], a: [(-2.0 * c / a0) as f32, ((1.0 - alpha) / a0) as f32], x: [0.0; 2], y: [0.0; 2] }
    }
    #[inline]
    fn run(&mut self, v: f32) -> f32 {
        let y = self.b[0] * v + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [v, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

fn lp(f: f64, sr: f64) -> Biquad {
    Biquad::new(0, f, std::f64::consts::FRAC_1_SQRT_2, sr)
}
fn hp(f: f64, sr: f64) -> Biquad {
    Biquad::new(1, f, std::f64::consts::FRAC_1_SQRT_2, sr)
}

/// Filter chains per band (two cascaded stages = 4th order edges).
fn band_filters(sr: f64) -> [Vec<Biquad>; 3] {
    [
        vec![lp(150.0, sr), lp(150.0, sr), hp(30.0, sr)],
        vec![hp(180.0, sr), hp(180.0, sr), lp(1800.0, sr), lp(1800.0, sr)],
        vec![hp(3500.0, sr), hp(3500.0, sr)],
    ]
}

fn db(power: f64) -> f32 {
    (10.0 * (power + 1e-12).log10()) as f32
}

fn percentile(v: &[f32], p: f64) -> f32 {
    if v.is_empty() {
        return -120.0;
    }
    let mut s = v.to_vec();
    let k = ((s.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    s.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    s[k]
}

/// Per-band level (dB per 5 ms hop) over `win` hops, plus the full-mix level.
fn envelopes(x: &[f32], sr: f64) -> ([Vec<f32>; 3], Vec<f32>) {
    let n = x.len() / HOP;
    let mut chains = band_filters(sr);
    let mut pow: [Vec<f64>; 3] = [vec![0.0; n], vec![0.0; n], vec![0.0; n]];
    let mut mix = vec![0.0f64; n];
    for (b, chain) in chains.iter_mut().enumerate() {
        for (i, v) in x[..n * HOP].iter().enumerate() {
            let mut y = *v;
            for f in chain.iter_mut() {
                y = f.run(y);
            }
            pow[b][i / HOP] += (y as f64) * (y as f64);
        }
    }
    for (i, v) in x[..n * HOP].iter().enumerate() {
        mix[i / HOP] += (*v as f64) * (*v as f64);
    }
    // Window lengths: low 20 ms (a 60 Hz cycle is 16 ms), others 10 ms, mix 50 ms.
    let smooth = |p: &[f64], w: usize| -> Vec<f32> {
        let mut out = Vec::with_capacity(p.len());
        let mut acc = 0.0;
        for i in 0..p.len() {
            acc += p[i];
            if i >= w {
                acc -= p[i - w];
            }
            let len = (i + 1).min(w) * HOP;
            out.push(db(acc.max(0.0) / len as f64));
        }
        out
    };
    ([smooth(&pow[0], 4), smooth(&pow[1], 2), smooth(&pow[2], 2)], smooth(&mix, 10))
}

/// Onset strength: rise (dB) over the recent maximum, `lag` hops back.
fn onset_function(e: &[f32], lag: usize) -> Vec<f32> {
    (0..e.len())
        .map(|i| {
            if i < lag + 2 {
                return 0.0;
            }
            let prev = e[i - lag - 2..=i - lag].iter().cloned().fold(f32::MIN, f32::max);
            (e[i] - prev).max(0.0)
        })
        .collect()
}

/// Running median of `v` over ±`half` hops, computed every `step` hops.
fn running_median(v: &[f32], half: usize, step: usize) -> Vec<f32> {
    let n = v.len();
    let mut grid = Vec::with_capacity(n / step + 2);
    let mut buf = Vec::with_capacity(2 * half + 1);
    let mut i = 0;
    while i < n + step {
        let c = i.min(n.saturating_sub(1));
        let (a, b) = (c.saturating_sub(half), (c + half + 1).min(n));
        buf.clear();
        buf.extend_from_slice(&v[a..b]);
        let k = buf.len() / 2;
        let m = if buf.is_empty() {
            0.0
        } else {
            *buf.select_nth_unstable_by(k, |x, y| x.total_cmp(y)).1
        };
        grid.push(m);
        i += step;
    }
    (0..n).map(|i| grid[i / step]).collect()
}

struct Onset {
    hop: usize,
    band: usize,
    /// 0..1 rank among this band's onsets.
    rank: f32,
}

/// Onset lag per band (hops back the rise is measured against).
const LAGS: [usize; 3] = [4, 2, 2];

/// Analysis settings. `Params::default()` is the trained set: the
/// `haptics_train` harness (tests/haptics_train.rs) searches these on real
/// library tracks against an independent reference beat tracker.
#[doc(hidden)]
#[derive(Clone, Debug, PartialEq)]
pub struct Params {
    /// Adaptive threshold: local median + this share of the band's strong rises.
    pub spread_k: f32,
    /// Fixed part of the threshold per band (dB of rise).
    pub floor_db: [f32; 3],
    /// Minimum gap between hits per band (5 ms hops).
    pub min_gap: [usize; 3],
    /// A hit must reach the band's median level minus this (dB)…
    pub level_below_p50: f32,
    /// …and be within this many dB of the mix.
    pub mix_rel_db: f32,
    /// A hit another band also rises with while this much louder belongs to that band.
    pub leak_db: f32,
    /// Transients per second (all bands) and hi-hat ticks per second, at most.
    pub max_per_sec: usize,
    pub max_high_per_sec: usize,
    /// Quiet passages are never scaled below this share of full strength.
    pub dyn_floor: f32,
    /// Beat layer: track the beat and make sure every beat is felt.
    pub beats: bool,
    /// How strongly the tracker holds a steady tempo (Ellis DP tightness).
    pub tightness: f32,
    /// A beat is covered by a transient within this many seconds.
    pub beat_tol: f64,
    /// Weakest rise (dB) recovered as a hit on an uncovered beat.
    pub recover_db: f32,
    /// Search window around a beat for that rise (5 ms hops).
    pub recover_win: usize,
    /// Hits on the beat never play weaker than this (felt, not lost).
    pub beat_floor: f32,
    /// Pulse on a rhythmic beat with no onset at all (intensity, 0 = never).
    pub fill: f32,
    /// Beat confidence (share of beats with a real hit) needed for pulses.
    pub fill_conf: f32,
    /// Downbeat accent (extra intensity share on the bar's strong beat).
    pub accent: f32,
    /// Hits off the beat play at this share when the beat is clear
    /// (confidence ≥ 0.6), so the pulse stands out from the melody.
    pub offbeat: f32,
    /// Follow tempo changes between sections (a tempo estimate every second).
    /// Off: the training reference assumes one tempo per track, so it can't
    /// show a gain yet (it scored slightly lower); kept for a better reference.
    pub local_tempo: bool,
}

impl Default for Params {
    fn default() -> Self {
        Self {
            spread_k: 0.28,
            floor_db: [3.0, 2.5, 3.5],
            min_gap: [22, 18, 15],
            level_below_p50: 6.0,
            mix_rel_db: 26.0,
            leak_db: 24.0,
            max_per_sec: 12,
            max_high_per_sec: 6,
            dyn_floor: 0.5,
            beats: true,
            tightness: 400.0,
            beat_tol: 0.04,
            recover_db: 1.0,
            recover_win: 10,
            beat_floor: 0.35,
            fill: 0.3,
            fill_conf: 0.55,
            accent: 0.12,
            offbeat: 0.9,
            local_tempo: false,
        }
    }
}

impl Params {
    /// The analyzer as it was before the beat layer (for comparisons).
    pub fn legacy() -> Self {
        Self { floor_db: [2.5, 2.5, 3.5], leak_db: 12.0, dyn_floor: 0.35, beats: false, beat_floor: 0.0, fill: 0.0, accent: 0.0, offbeat: 1.0, ..Self::default() }
    }
}

/// Everything the analysis derives from the audio before any decision:
/// computed once per track, so many `Params` can be scored cheaply.
#[doc(hidden)]
pub struct Features {
    duration: f64,
    bands: [Vec<f32>; 3],
    mix: Vec<f32>,
    odfs: [Vec<f32>; 3],
    med: [Vec<f32>; 3],
    spread: [f32; 3],
    band_p50: [f32; 3],
    gate: Vec<bool>,
    /// ~1 s average of the mix level (dB).
    mix_avg: Vec<f32>,
    mix_p90: f32,
}

impl Features {
    pub fn new(pcm: &[i16], sr: f64) -> Self {
        let duration = pcm.len() as f64 / sr;
        let x: Vec<f32> = pcm.iter().map(|v| *v as f32 / 32768.0).collect();
        let (bands, mix) = envelopes(&x, sr);
        let n = mix.len();
        let odfs: [Vec<f32>; 3] = std::array::from_fn(|b| onset_function(&bands[b], LAGS[b]));
        let med: [Vec<f32>; 3] = std::array::from_fn(|b| running_median(&odfs[b], 100, 10)); // ±0.5 s
        let spread: [f32; 3] = std::array::from_fn(|b| {
            let nonzero: Vec<f32> = odfs[b].iter().cloned().filter(|v| *v > 0.5).collect();
            percentile(&nonzero, 0.9)
        });
        let band_p50: [f32; 3] = std::array::from_fn(|b| percentile(&bands[b], 0.5));
        let mix_p50 = percentile(&mix, 0.5);
        let mix_p90 = percentile(&mix, 0.9);
        // Silence gate: nothing where the mix is far below the track's level.
        // Judged on the 50 ms right after each step (the level window trails,
        // so the step's own value still carries a sound that just ended).
        let gate_db = (mix_p50 - 30.0).max(-50.0);
        let gate: Vec<bool> = (0..n).map(|i| mix[(i + 10).min(n.saturating_sub(1))] > gate_db && mix[i].max(mix[(i + 5).min(n - 1)]) > gate_db - 6.0).collect();
        let mix_avg: Vec<f32> = {
            let w = 200usize;
            let mut acc = 0.0f64;
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                acc += mix[i] as f64;
                if i >= w {
                    acc -= mix[i - w] as f64;
                }
                out.push((acc / (i + 1).min(w) as f64) as f32);
            }
            out
        };
        Self { duration, bands, mix, odfs, med, spread, band_p50, gate, mix_avg, mix_p90 }
    }

    fn len(&self) -> usize {
        self.mix.len()
    }

    /// The band's level peak within the next 30 ms and the mix peak within 50 ms.
    fn levels_at(&self, band: usize, i: usize) -> (f32, f32) {
        let n = self.len();
        let peak = self.bands[band][i..(i + 6).min(n)].iter().cloned().fold(f32::MIN, f32::max);
        let mix_peak = self.mix[i..(i + 10).min(n)].iter().cloned().fold(f32::MIN, f32::max);
        (peak, mix_peak)
    }

    /// A hit is a real part of what's heard: the band reaches a real level
    /// (not a rise out of its noise floor) within `mix_rel_db` of the mix.
    fn audible(&self, band: usize, i: usize, p: &Params) -> Option<f32> {
        let (peak, mix_peak) = self.levels_at(band, i);
        let floor = self.band_p50[band] - p.level_below_p50;
        (peak >= floor && peak >= mix_peak - p.mix_rel_db).then_some(peak)
    }

    /// (hop, strength, peak level dB) per onset of `band`.
    fn pick_onsets(&self, band: usize, p: &Params) -> Vec<(usize, f32, f32)> {
        let odf = &self.odfs[band];
        let med = &self.med[band];
        let floor = self.band_p50[band] - p.level_below_p50;
        let mut peaks: Vec<(usize, f32, f32)> = Vec::new();
        let w = 5; // local max within ±25 ms
        for i in w..odf.len().saturating_sub(w) {
            let v = odf[i];
            let thr = (med[i] + p.spread_k * self.spread[band]).max(p.floor_db[band]);
            if v < thr || !self.gate[i] {
                continue;
            }
            if odf[i - w..=i + w].iter().any(|o| *o > v) {
                continue;
            }
            let Some(peak) = self.audible(band, i, p) else { continue };
            let strength = v + 0.5 * (peak - floor).max(0.0);
            if let Some(last) = peaks.last_mut()
                && i - last.0 < p.min_gap[band]
            {
                if strength > last.1 {
                    *last = (i, strength, peak);
                }
                continue;
            }
            peaks.push((i, strength, peak));
        }
        peaks
    }

    /// The haptic score under `p`.
    pub fn score(&self, p: &Params) -> HapticScore {
        let duration = self.duration;
        let n = self.len();
        if n < 40 {
            return HapticScore { events: vec![], stats: HapticStats { duration, ..Default::default() }, beats: vec![] };
        }
        let gate = &self.gate;
        let dynamics: Vec<f32> = self.mix_avg.iter().map(|a| (((a - self.mix_p90) / 18.0) + 1.0).clamp(p.dyn_floor, 1.0)).collect();

        let mut picked: Vec<Vec<(usize, f32, f32)>> = (0..3).map(|b| self.pick_onsets(b, p)).collect();
        // Leakage: a hit that another band also rises with at the same moment
        // (±15 ms) while being much louder belongs to that band (a hat's
        // attack in the mids, a kick's click in the mids): dropped here.
        for (b, peaks) in picked.iter_mut().enumerate() {
            peaks.retain(|&(hop, _, level)| {
                !(0..3).any(|ob| {
                    if ob == b {
                        return false;
                    }
                    let (a, z) = (hop.saturating_sub(3), (hop + 4).min(n));
                    let rose = self.odfs[ob][a..z].iter().any(|v| *v >= 3.0);
                    let louder = self.bands[ob][hop..(hop + 6).min(n)].iter().any(|v| *v > level + p.leak_db);
                    rose && louder
                })
            });
        }
        let mut onsets: Vec<Onset> = Vec::new();
        let mut counts = [0u32; 3];
        for (b, peaks) in picked.into_iter().enumerate() {
            let ranks = rank(&peaks);
            // Hi-hats: keep the strongest few per second.
            let keep = if b == 2 {
                let t: Vec<f64> = peaks.iter().map(|p| p.0 as f64 * HOP_SECS).collect();
                thin(&t, &ranks, p.max_high_per_sec)
            } else {
                vec![true; peaks.len()]
            };
            for (i, pk) in peaks.iter().enumerate() {
                if keep[i] {
                    onsets.push(Onset { hop: pk.0, band: b, rank: ranks[i] });
                    counts[b] += 1;
                }
            }
        }
        onsets.sort_by_key(|o| o.hop);

        // Beat layer.
        let tol = (p.beat_tol / HOP_SECS).round() as usize;
        let mut beat_hops: Vec<usize> = Vec::new();
        let (mut bpm, mut confidence, mut recovered, mut filled) = (0.0f32, 0.0f32, 0u32, 0u32);
        let mut fills: Vec<usize> = Vec::new();
        if p.beats {
            let sig: Vec<f32> = (0..n).map(|i| if gate[i] { self.odfs[0][i] + 0.8 * self.odfs[1][i] + 0.35 * self.odfs[2][i] } else { 0.0 }).collect();
            if let Some((beats, period)) = track_beats(&sig, p.tightness, p.local_tempo) {
                bpm = (60.0 / (period * HOP_SECS)) as f32;
                // Onto the onset itself (the tracker's score is smoothed).
                beat_hops = beats
                    .into_iter()
                    .filter(|b| gate[*b])
                    .map(|b| {
                        let (a, z) = (b.saturating_sub(4), (b + 5).min(n));
                        let (j, v) = (a..z).map(|j| (j, sig[j])).fold((b, 0.0f32), |m, x| if x.1 > m.1 { x } else { m });
                        if v > 0.0 { j } else { b }
                    })
                    .collect();
                beat_hops.dedup();
                let hops: Vec<usize> = onsets.iter().map(|o| o.hop).collect();
                let covered_by = |hops: &[usize], b: usize| {
                    let i = hops.partition_point(|h| *h + tol < b);
                    i < hops.len() && hops[i] <= b + tol
                };
                let covered: Vec<bool> = beat_hops.iter().map(|b| covered_by(&hops, *b)).collect();
                confidence = covered.iter().filter(|c| **c).count() as f32 / covered.len().max(1) as f32;
                let mut adds: Vec<Onset> = Vec::new();
                for (k, &b) in beat_hops.iter().enumerate() {
                    if covered[k] {
                        continue;
                    }
                    // Recover the beat's own weak kick or snare.
                    let (a, z) = (b.saturating_sub(p.recover_win).max(3), (b + p.recover_win + 1).min(n.saturating_sub(3)));
                    let mut best: Option<(usize, usize, f32)> = None;
                    for band in 0..2 {
                        let odf = &self.odfs[band];
                        for h in a..z {
                            let v = odf[h];
                            if v < p.recover_db || odf[h - 3..=h + 3].iter().any(|o| *o > v) {
                                continue;
                            }
                            let w = if band == 0 { v } else { v * 0.9 };
                            if best.is_none_or(|x| w > x.2) && self.audible(band, h, p).is_some() {
                                best = Some((h, band, w));
                            }
                        }
                    }
                    if let Some((h, band, _)) = best {
                        adds.push(Onset { hop: h, band, rank: 0.3 });
                        recovered += 1;
                        continue;
                    }
                    // No onset at all: a soft pulse, only inside a steady groove.
                    if p.fill > 0.0 && confidence >= p.fill_conf {
                        // Real hits on both sides: a gap inside the groove, never
                        // before it starts or after it ends.
                        let before = (k.saturating_sub(4)..k).filter(|j| covered[*j]).count();
                        let after = (k + 1..(k + 5).min(beat_hops.len())).filter(|j| covered[*j]).count();
                        if before >= 3 && after >= 3 {
                            fills.push(b);
                            filled += 1;
                        }
                    }
                }
                onsets.extend(adds);
                onsets.sort_by_key(|o| o.hop);
            }
        }

        // Merge hits within 30 ms into one event.
        struct Hit {
            hop: usize,
            intensity: f32,
            sharpness: f32,
            low: f32,
        }
        let feel = |o: &Onset| -> (f32, f32) {
            let r = o.rank;
            match o.band {
                0 => (0.45 + 0.55 * r, 0.18 + 0.15 * r),
                1 => (0.35 + 0.45 * r, 0.5 + 0.1 * r),
                _ => (0.2 + 0.3 * r, 0.82 + 0.15 * r),
            }
        };
        let mut hits: Vec<Hit> = Vec::new();
        let mut group: Vec<(f32, f32, bool)> = Vec::new();
        let mut group_hop = 0usize;
        let flush = |group: &mut Vec<(f32, f32, bool)>, hop: usize, hits: &mut Vec<Hit>| {
            if group.is_empty() {
                return;
            }
            group.sort_by(|a, b| b.0.total_cmp(&a.0));
            let main = group[0].0;
            let extra: f32 = group[1..].iter().map(|g| g.0 * 0.15).sum();
            let wsum: f32 = group.iter().map(|g| g.0).sum();
            let sharp = group.iter().map(|g| g.0 * g.1).sum::<f32>() / wsum.max(1e-6);
            let low = group.iter().filter(|g| g.2).map(|g| g.0).fold(0.0, f32::max);
            let dynv = dynamics[hop.min(dynamics.len() - 1)];
            hits.push(Hit { hop, intensity: ((main + extra).min(1.0) * dynv).clamp(0.08, 1.0), sharpness: sharp.clamp(0.0, 1.0), low });
            group.clear();
        };
        for o in &onsets {
            if !group.is_empty() && o.hop - group_hop > 6 {
                flush(&mut group, group_hop, &mut hits);
            }
            if group.is_empty() {
                group_hop = o.hop;
            }
            let (i, s) = feel(o);
            group.push((i, s, o.band == 0));
        }
        flush(&mut group, group_hop, &mut hits);
        for &b in &fills {
            let dynv = dynamics[b.min(dynamics.len() - 1)];
            hits.push(Hit { hop: b, intensity: (p.fill * dynv.sqrt()).clamp(0.08, 1.0), sharpness: 0.22, low: 0.0 });
        }
        hits.sort_by_key(|h| h.hop);

        // Which beat each hit sits on (index into beat_hops).
        let beat_of = |hop: usize| -> Option<usize> {
            if beat_hops.is_empty() {
                return None;
            }
            let i = beat_hops.partition_point(|b| *b < hop);
            [i.checked_sub(1), Some(i)].into_iter().flatten().filter(|j| *j < beat_hops.len()).min_by_key(|j| beat_hops[*j].abs_diff(hop)).filter(|j| beat_hops[*j].abs_diff(hop) <= tol)
        };
        let on: Vec<Option<usize>> = hits.iter().map(|h| beat_of(h.hop)).collect();
        // Half-way between two beats (eighth notes, off-beat hats): still the groove.
        let half_beat = |hop: usize| -> bool {
            let i = beat_hops.partition_point(|b| *b < hop);
            i > 0 && i < beat_hops.len() && ((beat_hops[i - 1] + beat_hops[i]) / 2).abs_diff(hop) <= tol
        };
        // Downbeats: the beat of the bar (every 4th) where the kicks land hardest.
        let mut accent_phase: Option<usize> = None;
        if p.accent > 0.0 && beat_hops.len() >= 32 {
            let mut sum = [0f32; 4];
            let mut cnt = [0u32; 4];
            for (h, b) in hits.iter().zip(&on) {
                if let Some(b) = b {
                    sum[b % 4] += h.low;
                    cnt[b % 4] += 1;
                }
            }
            let avg: Vec<f32> = (0..4).map(|k| sum[k] / cnt[k].max(1) as f32).collect();
            let (best, top) = avg.iter().cloned().enumerate().fold((0, f32::MIN), |m, x| if x.1 > m.1 { x } else { m });
            let others = (avg.iter().sum::<f32>() - top) / 3.0;
            if top > 0.0 && top >= others * 1.3 {
                accent_phase = Some(best);
            }
        }
        let clear = confidence >= 0.6;
        for (h, b) in hits.iter_mut().zip(&on) {
            if b.is_none() && clear && !half_beat(h.hop) {
                h.intensity = (h.intensity * p.offbeat).max(0.08);
            }
            if let Some(b) = b {
                h.intensity = h.intensity.max(p.beat_floor);
                if accent_phase == Some(b % 4) {
                    h.intensity = (h.intensity * (1.0 + p.accent)).min(1.0);
                }
            }
        }

        // Overall density cap: hits on the beat go last.
        let times: Vec<f64> = hits.iter().map(|h| h.hop as f64 * HOP_SECS).collect();
        let prio: Vec<f32> = hits.iter().zip(&on).map(|(h, b)| h.intensity + if b.is_some() { 1.0 } else { 0.0 }).collect();
        let keep = thin(&times, &prio, p.max_per_sec);
        let mut events: Vec<HapticEvent> = hits
            .iter()
            .zip(keep)
            .filter(|(_, k)| *k)
            .map(|(h, _)| HapticEvent { time: h.hop as f64 * HOP_SECS, duration: 0.0, intensity: h.intensity, sharpness: h.sharpness, continuous: false, envelope: vec![] })
            .collect();
        let transients = events.len() as u32;

        // Sustained bass → continuous rumble following the bass envelope.
        let low = &self.bands[0];
        let mid = &self.bands[1];
        let low_p50 = self.band_p50[0];
        let low_p70 = percentile(low, 0.7);
        let low_p98 = percentile(low, 0.98);
        let span = (low_p98 - low_p50).max(3.0);
        let sustained: Vec<bool> = (0..n).map(|i| gate[i] && low[i] >= low_p70 && low[i] >= mid[i] - 3.0).collect();
        let mut continuous_secs = 0.0;
        let mut i = 0;
        while i < n {
            if !sustained[i] {
                i += 1;
                continue;
            }
            // Run with gaps under 60 ms bridged.
            let start = i;
            let mut end = i;
            let mut gap = 0;
            while i < n {
                if sustained[i] {
                    end = i;
                    gap = 0;
                } else {
                    gap += 1;
                    if gap > 12 {
                        break;
                    }
                }
                i += 1;
            }
            let len = (end - start + 1) as f64 * HOP_SECS;
            if len < 0.25 {
                continue;
            }
            continuous_secs += len;
            let step_hops = (ENVELOPE_STEP / HOP_SECS).round() as usize;
            let mut t0 = start;
            while t0 <= end {
                let piece_end = (t0 + (MAX_CONTINUOUS / HOP_SECS) as usize).min(end + 1);
                let env: Vec<f32> = (t0..piece_end).step_by(step_hops).map(|h| ((low[h] - low_p50) / span).clamp(0.15, 1.0)).collect();
                let dynv = dynamics[t0];
                events.push(HapticEvent {
                    time: t0 as f64 * HOP_SECS,
                    duration: (piece_end - t0) as f64 * HOP_SECS,
                    intensity: (0.38 * dynv).clamp(0.1, 0.4),
                    sharpness: 0.08,
                    continuous: true,
                    envelope: env,
                });
                t0 = piece_end;
            }
        }
        events.sort_by(|a, b| a.time.total_cmp(&b.time));
        let beats: Vec<f64> = beat_hops.iter().map(|b| *b as f64 * HOP_SECS).collect();
        let stats = HapticStats {
            duration,
            transients,
            low_hits: counts[0],
            mid_hits: counts[1],
            high_hits: counts[2],
            continuous_secs,
            analysis_x_realtime: 0.0,
            beats: beats.len() as u32,
            bpm,
            beat_confidence: confidence,
            recovered_hits: recovered,
            pulse_fills: filled,
        };
        HapticScore { events, stats, beats }
    }
}

/// Track the beat in an onset-strength signal (5 ms hops): tempo from its
/// autocorrelation (weighted toward ~120 BPM, one octave either side), then
/// the best path of beats through it (Ellis 2007 dynamic programming:
/// strong onsets, steady spacing). Returns beat hops and the period (hops).
fn track_beats(o: &[f32], tightness: f32, local_tempo: bool) -> Option<(Vec<usize>, f64)> {
    let n = o.len();
    let hz = 1.0 / HOP_SECS;
    if n < (hz * 6.0) as usize {
        return None;
    }
    let mean = o.iter().map(|v| *v as f64).sum::<f64>() / n as f64;
    let sd = (o.iter().map(|v| (*v as f64 - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    if sd < 1e-6 {
        return None;
    }
    let x: Vec<f32> = o.iter().map(|v| ((*v as f64 - mean) / sd) as f32).collect();
    // 50..220 BPM.
    let lo = (hz * 60.0 / 220.0).floor() as usize;
    let hi = ((hz * 60.0 / 50.0).ceil() as usize).min(n / 3);
    if hi <= lo + 2 {
        return None;
    }
    let ac: Vec<f64> = (0..=hi + 1)
        .map(|lag| if lag < lo.saturating_sub(1) { 0.0 } else { x[..n - lag].iter().zip(&x[lag..]).map(|(a, b)| (*a * *b) as f64).sum::<f64>() / (n - lag) as f64 })
        .collect();
    let prior = |lag: f64| {
        let bpm = 60.0 * hz / lag;
        (-0.5 * ((bpm / 120.0).log2() / 0.9).powi(2)).exp()
    };
    let (best, best_v) = (lo..=hi).map(|lag| (lag, ac[lag] * prior(lag as f64))).fold((0usize, f64::MIN), |m, x| if x.1 > m.1 { x } else { m });
    if best_v <= 0.0 {
        return None;
    }
    // Sub-hop period from a parabola through the peak.
    let (a, b, c) = (ac[best - 1], ac[best], ac[best + 1]);
    let den = a - 2.0 * b + c;
    let period = best as f64 + if den.abs() > 1e-12 { (0.5 * (a - c) / den).clamp(-0.5, 0.5) } else { 0.0 };
    // Local score: onsets smoothed at period/32.
    let w = (period / 8.0).ceil() as isize;
    let g: Vec<f32> = (-w..=w).map(|k| (-0.5 * (k as f64 * 32.0 / period).powi(2)).exp() as f32).collect();
    let pos: Vec<f32> = o.iter().map(|v| (*v as f64 / sd) as f32).collect();
    let local: Vec<f32> = (0..n as isize)
        .map(|i| (-w..=w).map(|k| if (0..n as isize).contains(&(i + k)) { pos[(i + k) as usize] * g[(k + w) as usize] } else { 0.0 }).sum())
        .collect();
    // Tempo where each beat is: tracks change tempo between sections.
    let local_p: Vec<f64> = if local_tempo { local_periods(&x, period, hz) } else { vec![period] };
    let step = hz.round() as usize;
    let period_at = |t: usize| local_p[(t / step).min(local_p.len() - 1)];
    let p_max = local_p.iter().cloned().fold(period, f64::max);
    let mut cum = vec![0f32; n];
    let mut back = vec![usize::MAX; n];
    let local_max = local.iter().cloned().fold(0.0f32, f32::max);
    let mut started = false;
    let mut tx: Vec<f32> = Vec::with_capacity((p_max * 2.0) as usize + 2);
    let mut tx_for = f64::NAN;
    for t in 0..n {
        let pt = period_at(t);
        let (min_d, max_d) = ((pt * 0.5).round() as usize, (pt * 2.0).round() as usize);
        if pt != tx_for {
            tx.clear();
            tx.extend((min_d..=max_d).map(|d| -tightness * ((d as f64 / pt).ln().powi(2) as f32)));
            tx_for = pt;
        }
        let mut best = f32::MIN;
        let mut arg = usize::MAX;
        if t >= min_d {
            for d in min_d..=max_d.min(t) {
                let v = cum[t - d] + tx[d - min_d];
                if v > best {
                    best = v;
                    arg = t - d;
                }
            }
        }
        // The first beat starts the chain on its own.
        if !started && local[t] < 0.01 * local_max {
            arg = usize::MAX;
        } else {
            started = true;
        }
        cum[t] = local[t] + if arg != usize::MAX { best } else { 0.0 };
        back[t] = arg;
    }
    // Last beat: the last strong local maximum of the cumulative score.
    let maxima: Vec<usize> = (1..n - 1).filter(|&i| cum[i] > cum[i - 1] && cum[i] >= cum[i + 1]).collect();
    if maxima.is_empty() {
        return None;
    }
    let mut vals: Vec<f32> = maxima.iter().map(|i| cum[*i]).collect();
    let k = vals.len() / 2;
    let median = *vals.select_nth_unstable_by(k, |a, b| a.total_cmp(b)).1;
    let last = *maxima.iter().rev().find(|i| cum[**i] > 0.5 * median)?;
    let mut beats = vec![last];
    let mut b = last;
    while back[b] != usize::MAX {
        b = back[b];
        beats.push(b);
    }
    beats.reverse();
    // The tempo heard most: the median beat spacing.
    let mut ibi: Vec<usize> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    let typical = if ibi.is_empty() {
        period
    } else {
        let k = ibi.len() / 2;
        *ibi.select_nth_unstable(k).1 as f64
    };
    Some((beats, typical))
}

/// The beat period (hops) around every second of `x` (normalized onset
/// strength): autocorrelation over ±6 s, searched within ±30 % of the
/// track's period and drawn toward it (so a change has to be clear),
/// then median-smoothed over 5 s.
fn local_periods(x: &[f32], global: f64, hz: f64) -> Vec<f64> {
    let n = x.len();
    let step = hz.round() as usize;
    let half = (6.0 * hz) as usize;
    let (lo, hi) = (((global * 0.75).floor() as usize).max(2), (global * 1.33).ceil() as usize);
    let mut raw = Vec::with_capacity(n / step + 1);
    let mut c = 0;
    while c < n {
        let (a, z) = (c.saturating_sub(half), (c + half).min(n));
        let mut p = global;
        if z - a >= (4.0 * hz) as usize && z - a > hi + 2 {
            let ac = |lag: usize| x[a..z - lag].iter().zip(&x[a + lag..z]).map(|(u, v)| (*u * *v) as f64).sum::<f64>() / (z - a - lag) as f64;
            let vals: Vec<f64> = (lo - 1..=hi + 1).map(ac).collect();
            let (mut bi, mut bv) = (0usize, f64::MIN);
            for (k, lag) in (lo..=hi).enumerate() {
                let pull = (-0.5 * ((lag as f64 / global).ln() / 0.12).powi(2)).exp();
                let v = vals[k + 1] * (0.5 + 0.5 * pull);
                if v > bv {
                    bv = v;
                    bi = k + 1;
                }
            }
            if bv > 0.0 {
                let (u, m, w) = (vals[bi - 1], vals[bi], vals[bi + 1]);
                let den = u - 2.0 * m + w;
                p = (lo + bi - 1) as f64 + if den.abs() > 1e-12 { (0.5 * (u - w) / den).clamp(-0.5, 0.5) } else { 0.0 };
            }
        }
        raw.push(p);
        c += step;
    }
    (0..raw.len())
        .map(|i| {
            let mut w: Vec<f64> = raw[i.saturating_sub(2)..(i + 3).min(raw.len())].to_vec();
            w.sort_by(|a, b| a.total_cmp(b));
            w[w.len() / 2]
        })
        .collect()
}

fn rank(peaks: &[(usize, f32, f32)]) -> Vec<f32> {
    let mut idx: Vec<usize> = (0..peaks.len()).collect();
    idx.sort_by(|a, b| peaks[*a].1.total_cmp(&peaks[*b].1));
    let mut r = vec![0.0f32; peaks.len()];
    let n = (peaks.len().max(2) - 1) as f32;
    for (pos, i) in idx.into_iter().enumerate() {
        r[i] = pos as f32 / n;
    }
    r
}

/// Thin `items` (time, priority) so no 1 s window holds more than `cap`,
/// dropping the lowest priority first. Returns kept flags.
fn thin(times: &[f64], prio: &[f32], cap: usize) -> Vec<bool> {
    let mut keep = vec![true; times.len()];
    let mut order: Vec<usize> = (0..times.len()).collect();
    order.sort_by(|a, b| prio[*b].total_cmp(&prio[*a]));
    // Greedy: accept strongest first while every window stays within cap.
    let mut accepted: Vec<f64> = Vec::new();
    for i in order {
        let t = times[i];
        let lo = accepted.partition_point(|x| *x < t - 1.0);
        let hi = accepted.partition_point(|x| *x <= t + 1.0);
        // Worst-case window containing t: count accepted within ±1 s, then
        // check every 1 s window through t.
        let near = &accepted[lo..hi];
        let mut ok = true;
        for &start in near.iter().chain(std::iter::once(&t)) {
            let ws = start.min(t);
            if t - ws > 1.0 {
                continue;
            }
            let we = ws + 1.0;
            let n = near.iter().filter(|x| **x >= ws && **x < we).count() + 1;
            if n > cap {
                ok = false;
                break;
            }
        }
        if ok {
            let at = accepted.partition_point(|x| *x < t);
            accepted.insert(at, t);
        } else {
            keep[i] = false;
        }
    }
    keep
}

/// Build the score from mono PCM (trained settings).
pub fn analyze(pcm: &[i16], sr: f64) -> HapticScore {
    analyze_with(pcm, sr, &Params::default())
}

#[doc(hidden)]
pub fn analyze_with(pcm: &[i16], sr: f64, p: &Params) -> HapticScore {
    Features::new(pcm, sr).score(p)
}

// ---- cache encoding ----------------------------------------------------------------------------

const MAGIC: &[u8; 4] = b"LHS2";

fn encode_score(s: &HapticScore) -> Vec<u8> {
    let mut b = Vec::with_capacity(48 + s.events.len() * 12 + s.beats.len() * 4);
    b.extend_from_slice(MAGIC);
    b.extend_from_slice(&(s.stats.duration as f32).to_le_bytes());
    for v in [s.stats.low_hits, s.stats.mid_hits, s.stats.high_hits] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&(s.events.len() as u32).to_le_bytes());
    for e in &s.events {
        b.extend_from_slice(&(e.time as f32).to_le_bytes());
        b.extend_from_slice(&(e.duration as f32).to_le_bytes());
        b.push((e.intensity.clamp(0.0, 1.0) * 255.0).round() as u8);
        b.push((e.sharpness.clamp(0.0, 1.0) * 255.0).round() as u8);
        b.push(e.continuous as u8);
        b.push(e.envelope.len().min(255) as u8);
        b.extend(e.envelope.iter().take(255).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8));
    }
    // Beat layer: stats, then the beats.
    b.extend_from_slice(&s.stats.bpm.to_le_bytes());
    b.extend_from_slice(&s.stats.beat_confidence.to_le_bytes());
    b.extend_from_slice(&s.stats.recovered_hits.to_le_bytes());
    b.extend_from_slice(&s.stats.pulse_fills.to_le_bytes());
    b.extend_from_slice(&(s.beats.len() as u32).to_le_bytes());
    for t in &s.beats {
        b.extend_from_slice(&(*t as f32).to_le_bytes());
    }
    b
}

fn decode_score(b: &[u8]) -> Option<HapticScore> {
    if b.len() < 24 || &b[..4] != MAGIC {
        return None;
    }
    let f32_at = |i: usize| -> Option<f32> { Some(f32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let u32_at = |i: usize| -> Option<u32> { Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?)) };
    let duration = f32_at(4)? as f64;
    let (low_hits, mid_hits, high_hits) = (u32_at(8)?, u32_at(12)?, u32_at(16)?);
    let n = u32_at(20)? as usize;
    let mut events = Vec::with_capacity(n.min(1 << 20));
    let mut p = 24;
    let mut transients = 0;
    let mut continuous_secs = 0.0;
    for _ in 0..n {
        let time = f32_at(p)? as f64;
        let dur = f32_at(p + 4)? as f64;
        let head = b.get(p + 8..p + 12)?;
        let env_len = head[3] as usize;
        let env = b.get(p + 12..p + 12 + env_len)?.iter().map(|v| *v as f32 / 255.0).collect();
        p += 12 + env_len;
        let continuous = head[2] != 0;
        if continuous {
            continuous_secs += dur;
        } else {
            transients += 1;
        }
        events.push(HapticEvent { time, duration: dur, intensity: head[0] as f32 / 255.0, sharpness: head[1] as f32 / 255.0, continuous, envelope: env });
    }
    let (bpm, beat_confidence, recovered_hits, pulse_fills) = (f32_at(p)?, f32_at(p + 4)?, u32_at(p + 8)?, u32_at(p + 12)?);
    let nb = u32_at(p + 16)? as usize;
    p += 20;
    let mut beats = Vec::with_capacity(nb.min(1 << 20));
    for i in 0..nb {
        beats.push(f32_at(p + 4 * i)? as f64);
    }
    let stats = HapticStats { duration, transients, low_hits, mid_hits, high_hits, continuous_secs, analysis_x_realtime: 0.0, beats: nb as u32, bpm, beat_confidence, recovered_hits, pulse_fills };
    Some(HapticScore { events, stats, beats })
}

// ---- scheduling --------------------------------------------------------------------------------

/// A score event, timed relative to "now" for Core Haptics.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HapticCue {
    /// Seconds from now.
    pub at: f64,
    pub duration: f64,
    pub intensity: f32,
    pub sharpness: f32,
    pub continuous: bool,
    pub envelope: Vec<f32>,
    /// Seconds between envelope points (already scaled by playback speed).
    pub envelope_step: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HapticBatch {
    /// The listener jumped (seek, skip back, track restart): cancel cues
    /// already handed to Core Haptics before playing these.
    pub reset: bool,
    pub cues: Vec<HapticCue>,
}

#[derive(Default)]
struct Cursor {
    /// Track time scheduled up to.
    until: Option<f64>,
    last_heard: Option<f64>,
}

/// Plays a score in step with playback: call `next` a few times a second
/// with the engine position; it returns the cues for the next stretch.
#[derive(uniffi::Object)]
pub struct HapticScheduler {
    score: Arc<HapticScore>,
    cursor: Mutex<Cursor>,
}

#[uniffi::export]
impl HapticScheduler {
    #[uniffi::constructor]
    pub fn new(score: Arc<HapticScore>) -> Arc<Self> {
        Arc::new(Self { score, cursor: Mutex::new(Cursor::default()) })
    }

    /// `position`: track time the engine has rendered up to. `output_latency`:
    /// seconds from render to the listener's ears (device buffer + route,
    /// e.g. ~0.3 s on Bluetooth). `speed`: playback rate. `lookahead`:
    /// seconds of cues to hand over. `strength`: 0.3–1.5 user scale.
    pub fn next(&self, position: f64, output_latency: f64, speed: f64, lookahead: f64, strength: f32) -> HapticBatch {
        let speed = if speed.is_finite() && speed > 0.05 { speed } else { 1.0 };
        let heard = position - output_latency.max(0.0) * speed;
        let mut c = self.cursor.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut reset = false;
        if let Some(last) = c.last_heard {
            // Backwards, or forward much faster than playback: a jump.
            if heard < last - 0.15 || heard > last + 2.0 {
                reset = true;
                c.until = None;
            }
        }
        c.last_heard = Some(heard);
        let from = c.until.map_or(heard, |u| u.max(heard));
        let to = heard + lookahead.max(0.05) * speed;
        if to <= from {
            return HapticBatch { reset, cues: vec![] };
        }
        c.until = Some(to);
        let scale = strength.clamp(0.0, 2.0);
        let cues = self
            .score
            .range(from, to)
            .iter()
            .map(|e| HapticCue {
                at: (e.time - heard) / speed,
                duration: e.duration / speed,
                intensity: (e.intensity * scale).clamp(0.0, 1.0),
                sharpness: e.sharpness,
                continuous: e.continuous,
                envelope: e.envelope.clone(),
                envelope_step: ENVELOPE_STEP / speed,
            })
            .collect();
        HapticBatch { reset, cues }
    }

    /// Forget the schedule (pause / stop): the next call starts fresh.
    pub fn reset(&self) {
        *self.cursor.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Cursor::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f64 = RATE as f64;

    fn add_kick(x: &mut [f32], t: f64, amp: f32) {
        let s = (t * SR) as usize;
        for i in 0..(0.18 * SR) as usize {
            if s + i >= x.len() {
                break;
            }
            let tt = i as f64 / SR;
            let f = 55.0 + 90.0 * (-tt * 30.0).exp();
            x[s + i] += amp * (std::f64::consts::TAU * f * tt).sin() as f32 * (-tt * 18.0).exp() as f32;
        }
    }

    fn add_hat(x: &mut [f32], t: f64, amp: f32, seed: &mut u64) {
        let s = (t * SR) as usize;
        let mut hpf = hp(6000.0, SR);
        for i in 0..(0.04 * SR) as usize {
            if s + i >= x.len() {
                break;
            }
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            let n = (*seed as f64 / u64::MAX as f64 * 2.0 - 1.0) as f32;
            let tt = i as f64 / SR;
            x[s + i] += amp * hpf.run(n) * (-tt * 120.0).exp() as f32;
        }
    }

    fn pcm(x: &[f32]) -> Vec<i16> {
        x.iter().map(|v| (v.clamp(-1.0, 1.0) * 32767.0) as i16).collect()
    }

    /// 2 s silence, then 8 s of kicks on the beat (120 BPM) with hats on the off-beats.
    fn groove() -> (Vec<i16>, Vec<f64>, Vec<f64>) {
        let mut x = vec![0f32; (10.0 * SR) as usize];
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let (mut kicks, mut hats) = (vec![], vec![]);
        let mut t = 2.0;
        while t < 9.8 {
            add_kick(&mut x, t, 0.8);
            kicks.push(t);
            add_hat(&mut x, t + 0.25, 0.25, &mut seed);
            hats.push(t + 0.25);
            t += 0.5;
        }
        (pcm(&x), kicks, hats)
    }

    fn near(s: &HapticScore, t: f64, tol: f64) -> Option<&HapticEvent> {
        s.events().iter().filter(|e| !e.continuous).find(|e| (e.time - t).abs() <= tol)
    }

    #[test]
    fn kicks_are_deep_hats_are_crisp_and_silence_is_still() {
        let (p, kicks, hats) = groove();
        let s = analyze(&p, SR);
        let found = kicks.iter().filter(|k| near(&s, **k, 0.02).is_some()).count();
        assert!(found as f64 >= kicks.len() as f64 * 0.9, "kicks {found}/{}", kicks.len());
        let hat_found = hats.iter().filter(|h| near(&s, **h, 0.02).is_some()).count();
        assert!(hat_found as f64 >= hats.len() as f64 * 0.8, "hats {hat_found}/{}", hats.len());
        let kick_sharp: f32 = kicks.iter().filter_map(|k| near(&s, *k, 0.02)).map(|e| e.sharpness).sum::<f32>() / found as f32;
        let hat_sharp: f32 = hats.iter().filter_map(|h| near(&s, *h, 0.02)).map(|e| e.sharpness).sum::<f32>() / hat_found.max(1) as f32;
        assert!(kick_sharp < 0.45 && hat_sharp > 0.7, "sharpness kick {kick_sharp} hat {hat_sharp}");
        let kick_int: f32 = kicks.iter().filter_map(|k| near(&s, *k, 0.02)).map(|e| e.intensity).sum::<f32>() / found as f32;
        let hat_int: f32 = hats.iter().filter_map(|h| near(&s, *h, 0.02)).map(|e| e.intensity).sum::<f32>() / hat_found.max(1) as f32;
        assert!(kick_int > hat_int + 0.15, "kick {kick_int} vs hat {hat_int}");
        assert!(s.events().iter().all(|e| e.time > 1.95), "events in the silent lead-in");
        // Timing: every transient lands within 20 ms of a real hit.
        let all: Vec<f64> = kicks.iter().chain(hats.iter()).cloned().collect();
        for e in s.events().iter().filter(|e| !e.continuous) {
            assert!(all.iter().any(|t| (e.time - t).abs() <= 0.02), "stray event at {:.3}", e.time);
        }
    }

    #[test]
    fn sustained_bass_becomes_a_rumble_with_an_envelope() {
        let mut x = vec![0f32; (6.0 * SR) as usize];
        for (i, v) in x.iter_mut().enumerate().skip((1.0 * SR) as usize).take((3.0 * SR) as usize) {
            let t = i as f64 / SR;
            *v = 0.6 * (std::f64::consts::TAU * 50.0 * t).sin() as f32;
        }
        // Some quieter mid content around it so the bass level stands out.
        for (i, v) in x.iter_mut().enumerate() {
            let t = i as f64 / SR;
            *v += 0.02 * (std::f64::consts::TAU * 700.0 * t).sin() as f32;
        }
        let s = analyze(&pcm(&x), SR);
        let cont: Vec<_> = s.events().iter().filter(|e| e.continuous).collect();
        let secs: f64 = cont.iter().map(|e| e.duration).sum();
        assert!((2.5..=3.3).contains(&secs), "rumble {secs:.2}s");
        assert!(cont.iter().all(|e| e.duration <= MAX_CONTINUOUS + 1e-9 && e.envelope.len() <= 16 && !e.envelope.is_empty()));
        assert!(cont.first().unwrap().time > 0.9 && cont.first().unwrap().time < 1.15);
    }

    #[test]
    fn dense_hats_are_thinned_and_density_capped() {
        let mut x = vec![0f32; (6.0 * SR) as usize];
        let mut seed = 7u64;
        let mut t = 0.5;
        while t < 5.5 {
            add_hat(&mut x, t, 0.3, &mut seed);
            t += 1.0 / 16.0; // 16 ticks a second
        }
        let s = analyze(&pcm(&x), SR);
        for w in 0..5 {
            // Hat ticks (crisp) stay within the cap; the beat layer may add a soft pulse.
            let n = s.events().iter().filter(|e| e.time >= w as f64 + 0.5 && e.time < w as f64 + 1.5 && e.sharpness > 0.7).count();
            assert!(n <= Params::default().max_high_per_sec, "window {w}: {n} ticks");
            let all = s.events().iter().filter(|e| e.time >= w as f64 + 0.5 && e.time < w as f64 + 1.5).count();
            assert!(all <= Params::default().max_per_sec, "window {w}: {all} events");
        }
        assert!(s.stats.transients >= 20, "{}", s.stats.transients);
    }

    #[test]
    fn beat_layer_recovers_quiet_kicks_and_makes_them_felt() {
        // 120 BPM: loud kicks, every third one 22 dB down (a ghost kick the
        // fixed threshold misses), hats on the off-beats, a soft pad over all.
        let mut x = vec![0f32; (24.0 * SR) as usize];
        let mut seed = 11u64;
        let mut quiet = vec![];
        let mut beats = vec![];
        let (mut t, mut k) = (1.0, 0);
        while t < 23.5 {
            let q = k % 3 == 2;
            add_kick(&mut x, t, if q { 0.065 } else { 0.8 });
            if q {
                quiet.push(t);
            }
            beats.push(t);
            add_hat(&mut x, t + 0.25, 0.2, &mut seed);
            t += 0.5;
            k += 1;
        }
        for (i, v) in x.iter_mut().enumerate() {
            let tt = i as f64 / SR;
            *v += 0.03 * ((std::f64::consts::TAU * 330.0 * tt).sin() + (std::f64::consts::TAU * 440.0 * tt).sin()) as f32;
        }
        let p = pcm(&x);
        let felt = |s: &HapticScore, ts: &[f64]| ts.iter().filter(|b| near(s, **b, 0.04).is_some_and(|e| e.intensity >= 0.3)).count();
        let old = analyze_with(&p, SR, &Params::legacy());
        let new = analyze(&p, SR);
        let st = new.stats();
        eprintln!("quiet kicks felt: legacy {}/{} -> beat layer {}/{} ({st:?})", felt(&old, &quiet), quiet.len(), felt(&new, &quiet), quiet.len());
        assert!((st.bpm - 120.0).abs() < 3.0 || (st.bpm - 60.0).abs() < 2.0 || (st.bpm - 240.0).abs() < 5.0, "bpm {}", st.bpm);
        assert!(st.beats >= 20, "{st:?}");
        assert!(felt(&new, &beats) >= felt(&old, &beats), "felt beats {} -> {}", felt(&old, &beats), felt(&new, &beats));
        assert!(felt(&new, &quiet) as f64 >= quiet.len() as f64 * 0.8, "quiet kicks felt {}/{} (old {})", felt(&new, &quiet), quiet.len(), felt(&old, &quiet));
        // The beat layer adds no buzz: every transient is still on a hit.
        let hats: Vec<f64> = beats.iter().map(|b| b + 0.25).collect();
        for e in new.events().iter().filter(|e| !e.continuous) {
            assert!(beats.iter().chain(&hats).any(|t| (e.time - t).abs() <= 0.04), "stray event at {:.3}", e.time);
        }
    }

    #[test]
    fn cache_round_trip() {
        let (p, ..) = groove();
        let mut s = analyze(&p, SR);
        s.events.push(HapticEvent { time: 9.0, duration: 0.5, intensity: 0.3, sharpness: 0.1, continuous: true, envelope: vec![0.2, 0.6, 1.0] });
        assert!(!s.beats.is_empty(), "groove has a beat");
        let d = decode_score(&encode_score(&s)).unwrap();
        assert_eq!(d.events.len(), s.events.len());
        assert_eq!(d.beats.len(), s.beats.len());
        assert_eq!(d.stats.beats, s.stats.beats);
        assert!((d.stats.bpm - s.stats.bpm).abs() < 1e-3 && d.stats.recovered_hits == s.stats.recovered_hits);
        for (a, b) in d.events.iter().zip(&s.events) {
            assert!((a.time - b.time).abs() < 1e-4 && (a.intensity - b.intensity).abs() < 0.01 && a.continuous == b.continuous);
            assert_eq!(a.envelope.len(), b.envelope.len());
        }
        assert!(decode_score(b"junk").is_none());
        assert!(decode_score(&encode_score(&s)[..30]).is_none());
    }

    #[test]
    fn scheduler_follows_playback_latency_speed_and_seeks() {
        let ev = |t: f64| HapticEvent { time: t, duration: 0.0, intensity: 0.5, sharpness: 0.5, continuous: false, envelope: vec![] };
        let score = Arc::new(HapticScore::from_events((0..100).map(|i| ev(i as f64 * 0.1)).collect(), HapticStats::default()));
        let s = HapticScheduler::new(score);
        // Rendered to 2.3 s, 0.3 s latency: heard 2.0 s. Lookahead 0.5 s.
        let b = s.next(2.3, 0.3, 1.0, 0.5, 1.0);
        assert!(!b.reset);
        assert_eq!(b.cues.len(), 5); // 2.0 .. 2.4
        assert!(b.cues[0].at.abs() < 1e-9 && (b.cues[4].at - 0.4).abs() < 1e-9);
        // 0.2 s later: only new events (no repeats).
        let b = s.next(2.5, 0.3, 1.0, 0.5, 1.0);
        assert_eq!(b.cues.len(), 2); // 2.5, 2.6
        assert!((b.cues[0].at - 0.3).abs() < 1e-9);
        // Seek back: reset, events from the new spot.
        let b = s.next(1.3, 0.3, 1.0, 0.5, 2.0);
        assert!(b.reset);
        assert_eq!(b.cues.len(), 5);
        assert!(b.cues.iter().all(|c| c.intensity == 1.0)); // strength 2.0 clamps
        // Double speed: track time runs twice as fast; latency covers more track.
        s.reset();
        let b = s.next(5.0, 0.25, 2.0, 0.5, 1.0); // heard 4.5, covers 4.5..5.5
        assert_eq!(b.cues.len(), 10);
        assert!((b.cues[9].at - 0.45).abs() < 1e-9);
    }
}

/// Diagnostics for tests: why each band did or didn't fire around `times`.
#[doc(hidden)]
pub fn diagnose(pcm: &[i16], sr: f64, times: &[f64]) -> Vec<String> {
    let f = Features::new(pcm, sr);
    let p = Params::default();
    let n = f.len();
    if n == 0 {
        return vec![];
    }
    let gate_db = (percentile(&f.mix, 0.5) - 30.0).max(-50.0);
    times
        .iter()
        .map(|t| {
            let i = ((t / HOP_SECS) as usize).min(n - 1);
            let mut line = format!("{t:7.2}s mix {:.0}dB(gate {:.0}, fwd {:.0})", f.mix[i], gate_db, f.mix[(i + 10).min(n - 1)]);
            for b in 0..3 {
                let (a, z) = (i.saturating_sub(8), (i + 8).min(n));
                let (j, v) = (a..z).map(|j| (j, f.odfs[b][j])).max_by(|x, y| x.1.total_cmp(&y.1)).unwrap();
                let thr = (f.med[b][j] + p.spread_k * f.spread[b]).max(p.floor_db[b]);
                let (peak, mix_peak) = f.levels_at(b, j);
                line += &format!(
                    " | {} odf {:.1}/thr {:.1} @{:+}ms lvl {:.0}/floor {:.0}/mix {:.0}",
                    ["L", "M", "H"][b],
                    v,
                    thr,
                    (j as i64 - i as i64) * 5,
                    peak,
                    f.band_p50[b] - p.level_below_p50,
                    mix_peak
                );
            }
            line
        })
        .collect()
}
