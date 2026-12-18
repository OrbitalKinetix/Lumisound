//! EQ Studio (2026-12-18, E1/E3/E9/E12 and LumiBoost 2.0 B4/B7/B10): the
//! listener's own parametric EQ, on top of LumiEQ's ten fixed bands.
//!
//! * Up to 16 bands: low/high shelf, peak, low/high pass, each placed on both
//!   channels, one channel, the mid (centre: vocals, kick, bass) or the side
//!   (width: reverb, wide guitars).
//! * Dynamic bands (up to 4): act only while their band is loud, e.g. pull
//!   2–6 kHz down only on harsh notes, so quiet parts keep their detail.
//! * Headroom guard: the strongest boost of the whole curve is taken off
//!   ahead of the filters, so a +8 dB band never meets the limiter.
//! * Transient restore: puts back the attack a hard-working limiter or boost
//!   flattens (drum hits stay sharp).
//! * Speaker guard: on the iPhone speaker, the lows are pulled down only while
//!   they are loud enough to rattle the driver.
//! * Level-matched compare (E6): "original" plays the dry signal at the
//!   curve's average level, so louder never sounds better by accident.
//!
//! Filters are designed off the audio thread (`Studio::prepare`); the audio
//! thread cross-fades to a new set over 50 ms. No allocation in `process`.

use super::dsp::{Biquad, Shape};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

pub const MAX_BANDS: usize = 16;
pub const MAX_DYN: usize = 4;
/// Speaker guard + 4 user dynamic bands.
const DYN_SLOTS: usize = MAX_DYN + 1;
/// Dynamic filters are redesigned every this many frames (~0.7 ms at 48 kHz).
const DYN_BLOCK: u32 = 32;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StudioFilter {
    LowShelf,
    Peak,
    HighShelf,
    LowPass,
    HighPass,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Placement {
    Stereo,
    Left,
    Right,
    Mid,
    Side,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioBand {
    pub enabled: bool,
    pub kind: StudioFilter,
    pub freq: f32,
    pub gain_db: f32,
    pub q: f32,
    pub placement: Placement,
    /// Act only above `threshold_db` (dBFS of the band). Peak/shelf only.
    pub dynamic: bool,
    pub threshold_db: f32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StudioSettings {
    pub enabled: bool,
    pub bands: Vec<StudioBand>,
    /// Take the curve's biggest boost off up front (E12).
    pub auto_headroom: bool,
    /// Extra pre-gain, dB (−24…0).
    pub preamp_db: f32,
    /// Transient restore, 0…1 (B7).
    pub transient: f32,
    /// Speaker excursion guard (B4); the app turns it on for the built-in speaker.
    pub speaker_guard: bool,
    /// Vocal focus on the centre, dB (−6…+6).
    pub vocal_db: f32,
    /// Level-matched compare: play the dry signal (E6).
    pub compare: bool,
}

impl Default for StudioSettings {
    fn default() -> Self {
        Self { enabled: false, bands: Vec::new(), auto_headroom: true, preamp_db: 0.0, transient: 0.0, speaker_guard: false, vocal_db: 0.0, compare: false }
    }
}

pub(crate) fn shape_of(k: StudioFilter) -> Shape {
    match k {
        StudioFilter::LowShelf => Shape::LowShelf,
        StudioFilter::Peak => Shape::Peak,
        StudioFilter::HighShelf => Shape::HighShelf,
        StudioFilter::LowPass => Shape::LowPass,
        StudioFilter::HighPass => Shape::HighPass,
    }
}

/// A band with every value forced into a safe range (any input, even NaN).
pub fn sanitize(b: &StudioBand, rate: f32) -> StudioBand {
    let fin = |x: f32, d: f32| if x.is_finite() { x } else { d };
    let nyq = rate * 0.45;
    StudioBand {
        enabled: b.enabled,
        kind: b.kind,
        freq: fin(b.freq, 1000.0).clamp(16.0, nyq.max(100.0)),
        gain_db: fin(b.gain_db, 0.0).clamp(-24.0, 15.0),
        q: fin(b.q, 0.707).clamp(0.1, 18.0),
        placement: b.placement,
        dynamic: b.dynamic && matches!(b.kind, StudioFilter::Peak | StudioFilter::LowShelf | StudioFilter::HighShelf),
        threshold_db: fin(b.threshold_db, -24.0).clamp(-60.0, 0.0),
    }
}

#[derive(Clone, Copy)]
struct Bank {
    f: [Biquad; MAX_BANDS],
    /// 0 both, 1 left, 2 right (left/right/stereo bank only).
    ch: [u8; MAX_BANDS],
    n: usize,
}

impl Bank {
    const EMPTY: Bank = Bank { f: [Biquad::ZERO; MAX_BANDS], ch: [0; MAX_BANDS], n: 0 };
    fn push(&mut self, f: Biquad, ch: u8) {
        if self.n < MAX_BANDS {
            self.f[self.n] = f;
            self.ch[self.n] = ch;
            self.n += 1;
        }
    }
}

#[derive(Clone, Copy)]
struct Dyn {
    shape: Shape,
    freq: f32,
    q: f32,
    /// Full gain (dB) once the band is 6 dB over the threshold.
    gain_db: f32,
    thr: f32,
    /// Detector: a +12 dB peak whose difference from the input is the band.
    det: Biquad,
    det_scale: f32,
    det_lowpass: bool,
    applied: Biquad,
    env: f32,
    amount: f32,
}

/// A designed set (Copy, built off the audio thread).
#[derive(Clone, Copy)]
pub struct StudioSet {
    lr: Bank,
    mid: Bank,
    side: Bank,
    dynb: [Option<Dyn>; DYN_SLOTS],
    pre: f32,
    transient: f32,
    compare: bool,
    /// Dry level in compare mode (the curve's average gain).
    match_gain: f32,
    active: bool,
}

impl StudioSet {
    pub const OFF: StudioSet = StudioSet { lr: Bank::EMPTY, mid: Bank::EMPTY, side: Bank::EMPTY, dynb: [None; DYN_SLOTS], pre: 1.0, transient: 0.0, compare: false, match_gain: 1.0, active: false };
}

fn lin(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Combined response (dB) at `f` of the static bands: worst case over the
/// stereo/left/right part plus the larger of mid and side.
pub fn response_db(s: &StudioSettings, f: f32, rate: f32) -> f32 {
    let mut lr = [0f32; 2];
    let (mut mid, mut side) = (0f32, 0f32);
    let mut add = |b: &StudioBand, g: f32| {
        let bq = Biquad::new(shape_of(b.kind), b.freq, g, b.q, rate);
        let d = 20.0 * bq.magnitude(f, rate).max(1e-6).log10();
        match b.placement {
            Placement::Stereo => {
                lr[0] += d;
                lr[1] += d;
            }
            Placement::Left => lr[0] += d,
            Placement::Right => lr[1] += d,
            Placement::Mid => mid += d,
            Placement::Side => side += d,
        }
    };
    for b in s.bands.iter().filter(|b| b.enabled).take(MAX_BANDS) {
        let b = sanitize(b, rate);
        // A dynamic band at full depth is the worst case.
        add(&b, b.gain_db);
    }
    if s.vocal_db.abs() >= 0.05 {
        let v = StudioBand { enabled: true, kind: StudioFilter::Peak, freq: 2800.0, gain_db: s.vocal_db.clamp(-6.0, 6.0), q: 0.9, placement: Placement::Mid, dynamic: false, threshold_db: 0.0 };
        add(&v, v.gain_db);
    }
    lr[0].max(lr[1]) + mid.max(side)
}

/// The pre-gain (dB ≤ 0) that keeps the curve's peak at 0 dB.
pub fn headroom_db(s: &StudioSettings, rate: f32) -> f32 {
    let mut worst = 0f32;
    let mut f = 20.0f32;
    while f < 20_000.0 {
        worst = worst.max(response_db(s, f, rate));
        f *= 1.08;
    }
    -worst.max(0.0)
}

/// Average gain (dB) of the curve over 50 Hz–12 kHz, log-spaced: what the
/// dry signal is turned to in compare mode.
pub fn average_db(s: &StudioSettings, rate: f32) -> f32 {
    let (mut sum, mut n) = (0f32, 0);
    let mut f = 50.0f32;
    while f < 12_000.0 {
        sum += response_db(s, f, rate);
        n += 1;
        f *= 1.12;
    }
    if n == 0 { 0.0 } else { sum / n as f32 }
}

pub struct Studio {
    rate: f32,
    cur: StudioSet,
    next: Option<StudioSet>,
    xfade: u32,
    pos: u32,
    tick: u32,
    fast: f32,
    slow: f32,
    a_fast: f32,
    r_fast: f32,
    a_slow: f32,
    r_slow: f32,
    env_a: f32,
    env_r: f32,
    rms_acc: f32,
    rms_n: u32,
}

/// Meter for the app (B10): output RMS dBFS and each dynamic slot's current
/// gain (dB). Slot 0 is the speaker guard.
static METER_RMS: AtomicU32 = AtomicU32::new(0);
static METER_DYN: [AtomicU32; DYN_SLOTS] = [const { AtomicU32::new(0) }; DYN_SLOTS];

/// Final output level (after the limiter, before the system volume), RMS
/// dBFS over the last ~0.5 s: the hearing-dose meter reads it.
static OUT_RMS: AtomicU32 = AtomicU32::new(0);
static OUT_ACC: std::sync::Mutex<(f32, u32)> = std::sync::Mutex::new((0.0, 0));

/// Called once per output buffer by the mixer (try_lock: never waits).
#[inline]
pub fn note_output(sum_sq: f32, n: u32) {
    if let Ok(mut a) = OUT_ACC.try_lock() {
        a.0 += sum_sq;
        a.1 += n;
        if a.1 >= 48_000 {
            let db = 10.0 * (a.0 / a.1 as f32).max(1e-10).log10();
            OUT_RMS.store(db.to_bits(), Relaxed);
            *a = (0.0, 0);
        }
    }
}

/// Output RMS (dBFS) for the dose meter; −100 before anything played.
pub fn output_rms_db() -> f32 {
    let v = f32::from_bits(OUT_RMS.load(Relaxed));
    if v == 0.0 { -100.0 } else { v }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct StudioMeter {
    pub rms_db: f32,
    /// Final output RMS (dBFS), whether or not the Studio is on.
    pub output_db: f32,
    pub speaker_guard_db: f32,
    pub dynamic_db: Vec<f32>,
}

pub fn meter() -> StudioMeter {
    let rd = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
    StudioMeter { rms_db: rd(&METER_RMS).min(0.0), output_db: output_rms_db(), speaker_guard_db: rd(&METER_DYN[0]), dynamic_db: METER_DYN[1..].iter().map(rd).collect() }
}

fn coef(ms: f32, rate: f32) -> f32 {
    1.0 - (-1.0 / (ms / 1000.0 * rate)).exp()
}

impl Studio {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            cur: StudioSet::OFF,
            next: None,
            xfade: (0.05 * rate) as u32,
            pos: 0,
            tick: 0,
            fast: 0.0,
            slow: 0.0,
            a_fast: coef(0.5, rate),
            r_fast: coef(40.0, rate),
            a_slow: coef(25.0, rate),
            r_slow: coef(250.0, rate),
            env_a: coef(5.0, rate),
            env_r: coef(120.0, rate),
            rms_acc: 0.0,
            rms_n: 0,
        }
    }

    pub fn active(&self) -> bool {
        self.cur.active || self.next.is_some_and(|n| n.active) || self.next.is_some()
    }

    /// Design a set off the audio thread.
    pub fn prepare(s: &StudioSettings, rate: f32) -> StudioSet {
        if !s.enabled {
            return StudioSet::OFF;
        }
        let mut set = StudioSet::OFF;
        let mut nd = 1;
        for b in s.bands.iter().filter(|b| b.enabled).take(MAX_BANDS) {
            let b = sanitize(b, rate);
            let shape = shape_of(b.kind);
            let has_gain = matches!(b.kind, StudioFilter::LowPass | StudioFilter::HighPass) || b.gain_db.abs() >= 0.05;
            if !has_gain {
                continue;
            }
            if b.dynamic && nd < DYN_SLOTS {
                let g = 3.981;
                set.dynb[nd] = Some(Dyn {
                    shape,
                    freq: b.freq,
                    q: b.q,
                    gain_db: b.gain_db,
                    thr: lin(b.threshold_db),
                    det: Biquad::new(Shape::Peak, b.freq, 12.0, b.q.max(0.5), rate),
                    det_scale: 1.0 / (g - 1.0),
                    det_lowpass: false,
                    applied: Biquad::new(shape, b.freq, 0.0, b.q, rate),
                    env: 0.0,
                    amount: 0.0,
                });
                nd += 1;
                continue;
            }
            let f = Biquad::new(shape, b.freq, b.gain_db, b.q, rate);
            match b.placement {
                Placement::Stereo => set.lr.push(f, 0),
                Placement::Left => set.lr.push(f, 1),
                Placement::Right => set.lr.push(f, 2),
                Placement::Mid => set.mid.push(f, 0),
                Placement::Side => set.side.push(f, 0),
            }
        }
        if s.vocal_db.abs() >= 0.05 {
            set.mid.push(Biquad::new(Shape::Peak, 2800.0, s.vocal_db.clamp(-6.0, 6.0), 0.9, rate), 0);
        }
        if s.speaker_guard {
            set.dynb[0] = Some(Dyn {
                shape: Shape::LowShelf,
                freq: 160.0,
                q: 0.707,
                gain_db: -9.0,
                thr: lin(-18.0),
                det: Biquad::new(Shape::LowPass, 160.0, 0.0, 0.707, rate),
                det_scale: 1.0,
                det_lowpass: true,
                applied: Biquad::new(Shape::LowShelf, 160.0, 0.0, 0.707, rate),
                env: 0.0,
                amount: 0.0,
            });
        }
        let pre_db = s.preamp_db.clamp(-24.0, 0.0) + if s.auto_headroom { headroom_db(s, rate) } else { 0.0 };
        set.pre = lin(pre_db.max(-30.0));
        set.transient = if s.transient.is_finite() { s.transient.clamp(0.0, 1.0) } else { 0.0 };
        set.compare = s.compare;
        set.match_gain = lin((average_db(s, rate) + pre_db).clamp(-30.0, 12.0));
        set.active = true;
        set
    }

    /// Cross-fade to a prepared set (no allocation).
    pub fn install(&mut self, set: &StudioSet) {
        self.next = Some(*set);
        self.pos = 0;
    }

    #[inline]
    fn run(set: &mut StudioSet, tick: bool, rate: f32, env_a: f32, env_r: f32, mut l: f32, mut r: f32) -> (f32, f32) {
        if !set.active {
            return (l, r);
        }
        if set.compare {
            return (l * set.match_gain, r * set.match_gain);
        }
        l *= set.pre;
        r *= set.pre;
        for i in 0..set.lr.n {
            match set.lr.ch[i] {
                0 => {
                    l = set.lr.f[i].process(0, l);
                    r = set.lr.f[i].process(1, r);
                }
                1 => l = set.lr.f[i].process(0, l),
                _ => r = set.lr.f[i].process(1, r),
            }
        }
        if set.mid.n > 0 || set.side.n > 0 {
            let (mut m, mut s) = ((l + r) * 0.5, (l - r) * 0.5);
            for f in &mut set.mid.f[..set.mid.n] {
                m = f.process(0, m);
            }
            for f in &mut set.side.f[..set.side.n] {
                s = f.process(0, s);
            }
            (l, r) = (m + s, m - s);
        }
        for d in set.dynb.iter_mut().flatten() {
            let x = (l + r) * 0.5;
            let y = d.det.process(0, x);
            let band = if d.det_lowpass { y } else { (y - x) * d.det_scale };
            let a = band.abs();
            d.env += (a - d.env) * if a > d.env { env_a } else { env_r };
            if tick {
                // 0 at the threshold, full depth 6 dB above it.
                let over = if d.env > d.thr { 20.0 * (d.env / d.thr).log10() } else { 0.0 };
                let want = (over / 6.0).clamp(0.0, 1.0);
                if (want - d.amount).abs() > 0.01 {
                    d.amount = want;
                    let nf = Biquad::new(d.shape, d.freq, d.gain_db * want, d.q, rate);
                    d.applied.retune(&nf);
                }
            }
            if d.amount > 0.005 {
                l = d.applied.process(0, l);
                r = d.applied.process(1, r);
            }
        }
        (l, r)
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        self.tick = (self.tick + 1) % DYN_BLOCK;
        let tick = self.tick == 0;
        // Transient restore: fast envelope over slow envelope = attack.
        let t = self.next.map(|n| n.transient).unwrap_or(self.cur.transient);
        let (mut l, mut r) = (l, r);
        if t > 0.0 && !self.cur.compare {
            let a = l.abs().max(r.abs());
            self.fast += (a - self.fast) * if a > self.fast { self.a_fast } else { self.r_fast };
            self.slow += (a - self.slow) * if a > self.slow { self.a_slow } else { self.r_slow };
            let ratio = if self.slow > 1e-5 { self.fast / self.slow } else { 1.0 };
            // Up to +4.5 dB on a hit, never a cut.
            let g = 1.0 + t * 0.68 * (ratio - 1.0).clamp(0.0, 1.0);
            l *= g;
            r *= g;
        }
        let out = Self::run(&mut self.cur, tick, self.rate, self.env_a, self.env_r, l, r);
        let out = if let Some(n) = self.next.as_mut() {
            let b = Self::run(n, tick, self.rate, self.env_a, self.env_r, l, r);
            let k = self.pos as f32 / self.xfade.max(1) as f32;
            self.pos += 1;
            let o = (out.0 + (b.0 - out.0) * k, out.1 + (b.1 - out.1) * k);
            if self.pos >= self.xfade {
                self.cur = *n;
                self.next = None;
            }
            o
        } else {
            out
        };
        self.rms_acc += out.0 * out.0 + out.1 * out.1;
        self.rms_n += 1;
        if self.rms_n >= 4096 {
            let db = 10.0 * (self.rms_acc / (2.0 * self.rms_n as f32)).max(1e-10).log10();
            METER_RMS.store(db.to_bits(), Relaxed);
            for (i, m) in METER_DYN.iter().enumerate() {
                let g = self.cur.dynb[i].map(|d| d.gain_db * d.amount).unwrap_or(0.0);
                m.store(g.to_bits(), Relaxed);
            }
            self.rms_acc = 0.0;
            self.rms_n = 0;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(kind: StudioFilter, f: f32, g: f32, p: Placement) -> StudioBand {
        StudioBand { enabled: true, kind, freq: f, gain_db: g, q: 1.0, placement: p, dynamic: false, threshold_db: -20.0 }
    }

    fn sine_rms(st: &mut Studio, f: f32, amp: f32, side: bool) -> (f32, f32) {
        let rate = 48_000.0;
        let (mut sl, mut sr) = (0f32, 0f32);
        for i in 0..48_000 {
            let x = amp * (std::f32::consts::TAU * f * i as f32 / rate).sin();
            let (l, r) = st.process(x, if side { -x } else { x });
            if i > 24_000 {
                sl += l * l;
                sr += r * r;
            }
        }
        ((sl / 24_000.0).sqrt(), (sr / 24_000.0).sqrt())
    }

    #[test]
    fn headroom_guard_keeps_peak_at_unity() {
        let s = StudioSettings { enabled: true, bands: vec![band(StudioFilter::Peak, 1000.0, 9.0, Placement::Stereo)], ..Default::default() };
        let h = headroom_db(&s, 48_000.0);
        assert!((h + 9.0).abs() < 0.6, "{h}");
        let mut st = Studio::new(48_000.0);
        st.install(&Studio::prepare(&s, 48_000.0));
        let (l, _) = sine_rms(&mut st, 1000.0, 0.5, false);
        assert!((l / (0.5 / 2f32.sqrt()) - 1.0).abs() < 0.08, "boosted band comes out at the input level: {l}");
    }

    #[test]
    fn mid_band_leaves_side_alone() {
        let s = StudioSettings { enabled: true, auto_headroom: false, bands: vec![band(StudioFilter::Peak, 1000.0, -12.0, Placement::Mid)], ..Default::default() };
        let mut st = Studio::new(48_000.0);
        st.install(&Studio::prepare(&s, 48_000.0));
        let (side, _) = sine_rms(&mut st, 1000.0, 0.3, true);
        let (mid, _) = sine_rms(&mut st, 1000.0, 0.3, false);
        let dry = 0.3 / 2f32.sqrt();
        assert!((side / dry - 1.0).abs() < 0.05, "side untouched {side}");
        assert!(mid / dry < 0.35, "mid cut {mid}");
    }

    #[test]
    fn dynamic_band_only_acts_when_loud() {
        let mut b = band(StudioFilter::Peak, 3000.0, -9.0, Placement::Stereo);
        b.dynamic = true;
        b.threshold_db = -20.0;
        let s = StudioSettings { enabled: true, auto_headroom: false, bands: vec![b], ..Default::default() };
        let mut st = Studio::new(48_000.0);
        st.install(&Studio::prepare(&s, 48_000.0));
        let (quiet, _) = sine_rms(&mut st, 3000.0, 0.02, false);
        assert!((quiet / (0.02 / 2f32.sqrt()) - 1.0).abs() < 0.1, "quiet passes {quiet}");
        let (loud, _) = sine_rms(&mut st, 3000.0, 0.6, false);
        assert!(loud / (0.6 / 2f32.sqrt()) < 0.6, "loud is pulled down {loud}");
    }

    #[test]
    fn compare_is_level_matched_and_garbage_is_safe() {
        let s = StudioSettings { enabled: true, auto_headroom: false, bands: vec![band(StudioFilter::LowShelf, 100.0, 6.0, Placement::Stereo)], compare: true, ..Default::default() };
        let set = Studio::prepare(&s, 48_000.0);
        assert!(set.match_gain > 1.0);
        let bad = StudioBand { enabled: true, kind: StudioFilter::Peak, freq: f32::NAN, gain_db: f32::INFINITY, q: -1.0, placement: Placement::Side, dynamic: true, threshold_db: f32::NAN };
        let s = StudioSettings { enabled: true, bands: vec![bad; 40], transient: f32::NAN, preamp_db: 99.0, ..Default::default() };
        let mut st = Studio::new(44_100.0);
        st.install(&Studio::prepare(&s, 44_100.0));
        for i in 0..20_000 {
            let x = ((i as f32) * 0.05).sin() * 0.9;
            let (l, r) = st.process(x, x);
            assert!(l.is_finite() && r.is_finite());
        }
    }
}
