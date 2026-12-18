//! Realtime-safe DSP blocks: RBJ biquads, click-free gain ramps, reverb,
//! night-mode compressor and the master limiter. (The EQ is `eq.rs`.)

use std::f32::consts::PI;

pub use super::eq::EQ_BANDS_HZ;

#[derive(Clone, Copy, Default)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    /// 2nd-order low-pass (Q 0.707 = Butterworth); gain ignored.
    LowPass,
    /// 2nd-order high-pass; gain ignored.
    HighPass,
    LowShelf,
    Peak,
    HighShelf,
}

impl Biquad {
    /// Silent, stateless (a placeholder in fixed-size banks).
    pub const ZERO: Biquad = Biquad { b0: 0.0, b1: 0.0, b2: 0.0, a1: 0.0, a2: 0.0, z1: [0.0; 2], z2: [0.0; 2] };

    /// RBJ cookbook filter at `freq` Hz with `gain_db`, Q≈1.0 (shelves S=1).
    pub fn new(shape: Shape, freq: f32, gain_db: f32, q: f32, rate: f32) -> Self {
        let f = freq.min(rate * 0.45);
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f / rate;
        let (cw, sw) = (w0.cos(), w0.sin());
        let alpha = sw / (2.0 * q);
        let (b0, b1, b2, a0, a1, a2) = match shape {
            Shape::Peak => (1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a),
            Shape::LowPass => ((1.0 - cw) / 2.0, 1.0 - cw, (1.0 - cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            Shape::HighPass => ((1.0 + cw) / 2.0, -(1.0 + cw), (1.0 + cw) / 2.0, 1.0 + alpha, -2.0 * cw, 1.0 - alpha),
            Shape::LowShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) - (a - 1.0) * cw + s),
                    2.0 * a * ((a - 1.0) - (a + 1.0) * cw),
                    a * ((a + 1.0) - (a - 1.0) * cw - s),
                    (a + 1.0) + (a - 1.0) * cw + s,
                    -2.0 * ((a - 1.0) + (a + 1.0) * cw),
                    (a + 1.0) + (a - 1.0) * cw - s,
                )
            }
            Shape::HighShelf => {
                let s = 2.0 * a.sqrt() * alpha;
                (
                    a * ((a + 1.0) + (a - 1.0) * cw + s),
                    -2.0 * a * ((a - 1.0) + (a + 1.0) * cw),
                    a * ((a + 1.0) + (a - 1.0) * cw - s),
                    (a + 1.0) - (a - 1.0) * cw + s,
                    2.0 * ((a - 1.0) - (a + 1.0) * cw),
                    (a + 1.0) - (a - 1.0) * cw - s,
                )
            }
        };
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0, z1: [0.0; 2], z2: [0.0; 2] }
    }

    /// |H(f)| (linear) of this filter at `freq` Hz.
    pub fn magnitude(&self, freq: f32, rate: f32) -> f32 {
        let w = 2.0 * PI * freq / rate;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (self.b0 + self.b1 * c1 + self.b2 * c2, -(self.b1 * s1 + self.b2 * s2));
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        ((nr * nr + ni * ni) / (dr * dr + di * di).max(1e-20)).sqrt()
    }

    /// Clear the filter's memory.
    pub fn reset(&mut self) {
        self.z1 = [0.0; 2];
        self.z2 = [0.0; 2];
    }

    /// Keep state, swap coefficients (no click on EQ moves).
    pub fn retune(&mut self, other: &Biquad) {
        (self.b0, self.b1, self.b2, self.a1, self.a2) = (other.b0, other.b1, other.b2, other.a1, other.a2);
    }

    #[inline]
    pub fn process(&mut self, ch: usize, x: f32) -> f32 {
        // Transposed direct form II.
        let y = self.b0 * x + self.z1[ch];
        self.z1[ch] = self.b1 * x - self.a1 * y + self.z2[ch];
        self.z2[ch] = self.b2 * x - self.a2 * y;
        y
    }
}


/// Linear gain ramp over a number of frames (fades, volume moves, crossfade).
#[derive(Clone, Copy)]
pub struct Ramp {
    pub value: f32,
    target: f32,
    step: f32,
    left: u64,
}

impl Ramp {
    pub fn new(v: f32) -> Self {
        Self { value: v, target: v, step: 0.0, left: 0 }
    }

    pub fn to(&mut self, target: f32, frames: u64) {
        if frames == 0 {
            self.value = target;
            self.target = target;
            self.left = 0;
            return;
        }
        self.target = target;
        self.step = (target - self.value) / frames as f32;
        self.left = frames;
    }

    #[inline]
    pub fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.value += self.step;
            self.left -= 1;
            if self.left == 0 {
                self.value = self.target;
            }
        }
        self.value
    }

    /// Where the ramp is heading.
    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn done(&self) -> bool {
        self.left == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ramp_reaches_target() {
        let mut r = Ramp::new(0.0);
        r.to(1.0, 4);
        let v: Vec<f32> = (0..5).map(|_| r.next()).collect();
        assert_eq!(v[3], 1.0);
        assert!(r.done());
    }
}

// ---- Freeverb (Jezar's public-domain design) --------------------------------------------------

const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;
/// Input diffusers per channel (samples at 44.1 kHz). The tanks differ by
/// only STEREO_SPREAD samples, which decorrelates highs but leaves low-mids
/// nearly mono; feeding each side through its own diffusion makes the two
/// tails differ at every frequency.
const DIFFUSE_TUNING: [[usize; 2]; 2] = [[142, 107], [379, 277]];

/// Schroeder allpass (unity gain at every frequency, unlike Freeverb's).
struct Diffuser {
    buf: Vec<f32>,
    idx: usize,
}

impl Diffuser {
    const G: f32 = 0.6;
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n.max(1)], idx: 0 }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let d = self.buf[self.idx];
        let v = x + Self::G * d;
        self.buf[self.idx] = v;
        self.idx = (self.idx + 1) % self.buf.len();
        d - Self::G * v
    }
}

struct Comb {
    buf: Vec<f32>,
    idx: usize,
    store: f32,
}

impl Comb {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n.max(1)], idx: 0, store: 0.0 }
    }
    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.idx];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.idx] = x + self.store * feedback;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

struct Allpass {
    buf: Vec<f32>,
    idx: usize,
}

impl Allpass {
    fn new(n: usize) -> Self {
        Self { buf: vec![0.0; n.max(1)], idx: 0 }
    }
    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.idx];
        let out = b - x;
        self.buf[self.idx] = x + b * 0.5;
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

pub struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<Allpass>; 2],
    /// Input diffusion (two short allpasses per side before the tank): a
    /// drum hit enters the combs already smeared, so a short room's first
    /// echoes don't stack into a peak, and the sides decorrelate.
    diffuse: [[Diffuser; 2]; 2],
    /// Mix, gliding to `wet_target` (~40 ms): slider moves don't zipper and
    /// switching off fades the tail instead of cutting it (a click + a jump
    /// in the dry level).
    wet: f32,
    wet_target: f32,
    wet_coef: f32,
    /// Fully off and cleared: turning it back on never replays old echoes.
    idle: bool,
    pub room: f32,
    pub damp: f32,
    pub width: f32,
    /// Pre-delay (per room size) so the dry sound lands before the room,
    /// like a real space; and a ~120 Hz low cut on what feeds the tank, so
    /// bass doesn't turn the tail to mud.
    pre: Vec<f32>,
    pre_w: usize,
    pre_len: usize,
    /// Previous pre-delay during a preset change (crossfaded out over 30 ms).
    pre_old: usize,
    pre_xf: f32,
    /// Tank input level, ramped 0 → 1 over 150 ms when the reverb starts:
    /// the music was already playing, so the room must fade in, not be
    /// "struck" by an abrupt onset (which rang broadband for ~1 s).
    feed: f32,
    rate: f32,
    hp_a: f32,
    hp_x1: f32,
    hp_y1: f32,
}

impl Reverb {
    pub fn new(rate: f32) -> Self {
        let scale = rate / 44_100.0;
        let mk = |spread: usize| -> (Vec<Comb>, Vec<Allpass>) {
            (
                COMB_TUNING.iter().map(|t| Comb::new(((t + spread) as f32 * scale) as usize)).collect(),
                ALLPASS_TUNING.iter().map(|t| Allpass::new(((t + spread) as f32 * scale) as usize)).collect(),
            )
        };
        let (cl, al) = mk(0);
        let (cr, ar) = mk(STEREO_SPREAD);
        let hp_rc = 1.0 / (std::f32::consts::TAU * 120.0);
        Self {
            combs: [cl, cr],
            allpasses: [al, ar],
            diffuse: DIFFUSE_TUNING.map(|t| t.map(|n| Diffuser::new((n as f32 * scale) as usize))),
            wet: 0.0,
            wet_target: 0.0,
            wet_coef: 1.0 - (-1.0 / (0.04 * rate)).exp(),
            idle: true,
            room: 0.5,
            damp: 0.5,
            width: 1.0,
            pre: vec![0.0; (rate * 0.06) as usize + 1],
            pre_w: 0,
            pre_len: (rate * 0.01) as usize,
            pre_old: 0,
            pre_xf: 1.0,
            feed: 0.0,
            rate,
            hp_a: hp_rc / (hp_rc + 1.0 / rate),
            hp_x1: 0.0,
            hp_y1: 0.0,
        }
    }

    pub fn wet_target(&self) -> f32 {
        self.wet_target
    }

    pub fn set_wet(&mut self, wet: f32) {
        self.wet_target = wet.clamp(0.0, 1.0);
    }

    fn clear(&mut self) {
        for ch in 0..2 {
            for c in self.combs[ch].iter_mut() {
                c.buf.fill(0.0);
                c.store = 0.0;
            }
            for a in self.allpasses[ch].iter_mut() {
                a.buf.fill(0.0);
            }
            for d in self.diffuse[ch].iter_mut() {
                d.buf.fill(0.0);
            }
        }
        self.pre.fill(0.0);
        self.hp_x1 = 0.0;
        self.hp_y1 = 0.0;
    }

    /// Room presets matching the app's ReverbRoomPreset names.
    pub fn set_preset(&mut self, name: &str) {
        // (room, damping, pre-delay ms)
        let (room, damp, pre_ms) = match name {
            "smallRoom" => (0.35, 0.6, 4.0),
            "mediumRoom" => (0.55, 0.5, 9.0),
            "largeRoom" | "largeRoom2" => (0.75, 0.4, 14.0),
            "mediumHall" | "mediumHall2" | "mediumHall3" => (0.8, 0.35, 22.0),
            "largeHall" | "largeHall2" => (0.88, 0.3, 30.0),
            "plate" => (0.7, 0.15, 1.0),
            "cathedral" => (0.95, 0.25, 45.0),
            "mediumChamber" | "largeChamber" => (0.65, 0.45, 12.0),
            _ => (0.55, 0.5, 9.0),
        };
        self.room = room;
        self.damp = damp;
        let len = ((pre_ms / 1000.0 * self.rate) as usize).min(self.pre.len() - 1);
        if len != self.pre_len {
            self.pre_old = self.pre_len;
            self.pre_len = len;
            self.pre_xf = 0.0;
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.wet_target <= 1e-4 && self.wet <= 1e-5 {
            if !self.idle {
                self.clear();
                self.idle = true;
                self.wet = 0.0;
                self.feed = 0.0;
            }
            return (l, r);
        }
        self.idle = false;
        self.wet += (self.wet_target - self.wet) * self.wet_coef;
        let x = (l + r) * 0.5;
        let y = self.hp_a * (self.hp_y1 + x - self.hp_x1);
        self.hp_x1 = x;
        self.hp_y1 = y;
        let n = self.pre.len();
        self.pre[self.pre_w] = y;
        let mut delayed = self.pre[(self.pre_w + n - self.pre_len) % n];
        if self.pre_xf < 1.0 {
            let old = self.pre[(self.pre_w + n - self.pre_old) % n];
            delayed = old + (delayed - old) * self.pre_xf;
            self.pre_xf = (self.pre_xf + 1.0 / (0.03 * self.rate)).min(1.0);
        }
        self.pre_w = (self.pre_w + 1) % n;
        if self.feed < 1.0 {
            self.feed = (self.feed + 1.0 / (0.15 * self.rate)).min(1.0);
        }
        // Raised-cosine shape: smooth at both ends of the ramp.
        let fg = 0.5 - 0.5 * (std::f32::consts::PI * self.feed).cos();
        let input = delayed * 0.03 * fg;
        let fb = self.room * 0.28 + 0.7;
        let damp = self.damp * 0.4;
        let mut out = [0f32; 2];
        for ch in 0..2 {
            let mut fed = input;
            for d in self.diffuse[ch].iter_mut() {
                fed = d.process(fed);
            }
            let mut acc = 0.0;
            for c in self.combs[ch].iter_mut() {
                acc += c.process(fed, fb, damp);
            }
            for a in self.allpasses[ch].iter_mut() {
                acc = a.process(acc);
            }
            out[ch] = acc;
        }
        let w1 = self.wet * (self.width / 2.0 + 0.5) * 3.0;
        let w2 = self.wet * ((1.0 - self.width) / 2.0) * 3.0;
        let dry = 1.0 - self.wet * 0.5;
        (l * dry + out[0] * w1 + out[1] * w2, r * dry + out[1] * w1 + out[0] * w2)
    }
}

/// Gentle feed-forward compressor for night mode (evens out loud/quiet).
pub struct Compressor {
    env: f32,
    attack: f32,
    release: f32,
    pub enabled: bool,
    /// 0..1 blend of the compressor's gain, glided over ~50 ms: switching
    /// night mode used to jump the level (up to +6 dB) in one sample.
    mix: f32,
    mix_step: f32,
}

impl Compressor {
    pub fn new(rate: f32) -> Self {
        let coef = |ms: f32| (-1.0 / (ms * 0.001 * rate)).exp();
        Self { env: 0.0, attack: coef(10.0), release: coef(200.0), enabled: false, mix: 0.0, mix_step: 1.0 / (0.05 * rate) }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        // The level detector always runs (cheap), so switching on starts
        // from the music's real level rather than from silence.
        let x = l.abs().max(r.abs());
        let c = if x > self.env { self.attack } else { self.release };
        self.env = c * self.env + (1.0 - c) * x;
        self.mix = if self.enabled { (self.mix + self.mix_step).min(1.0) } else { (self.mix - self.mix_step).max(0.0) };
        if self.mix <= 0.0 {
            return (l, r);
        }
        let db = 20.0 * self.env.max(1e-6).log10();
        // Threshold -24 dBFS, ratio 3:1, +6 dB make-up.
        let over = (db + 24.0).max(0.0);
        let gain_db = -over * (1.0 - 1.0 / 3.0) + 6.0;
        let g = 1.0 + (10f32.powf(gain_db / 20.0) - 1.0) * self.mix;
        (l * g, r * g)
    }
}

/// Transparent look-ahead peak limiter for the master output (replaces a
/// hard clip, which turned overloads from EQ boosts / crossfade overlap /
/// reverb into harsh distortion). Delays the signal by `LOOKAHEAD` samples
/// so gain reduction is fully in place before a peak arrives; the gain
/// follows a sliding-window minimum, ramps down over the look-ahead (no
/// instant steps) and releases smoothly. Below the threshold it's a pure
/// delay: bit-exact, no coloration.
pub struct Limiter {
    threshold: f32,
    delay: Vec<[f32; 2]>,
    pos: usize,
    /// Monotonic deque over the look-ahead window: (index, required gain).
    window: std::collections::VecDeque<(u64, f32)>,
    index: u64,
    gain: f32,
    attack_step: f32,
    release: f32,
    /// Inter-sample peak detection (Lumi Pure); None = sample peaks only.
    true_peak: Option<super::pro::TruePeak>,
}

pub const LOOKAHEAD_MS: f32 = 1.5;

impl Limiter {
    pub fn new(rate: f32) -> Self {
        let la = ((rate * LOOKAHEAD_MS / 1000.0) as usize).max(8);
        Self {
            threshold: 0.966, // -0.3 dBFS: headroom for inter-sample peaks
            delay: vec![[0.0; 2]; la],
            pos: 0,
            window: std::collections::VecDeque::with_capacity(la + 1),
            index: 0,
            gain: 1.0,
            attack_step: 1.0 / la as f32,
            release: 1.0 - (-1.0 / (rate * 0.08)).exp(), // ~80 ms
            true_peak: None,
        }
    }

    /// Output ceiling in dBFS (-0.3 normally; -1.0 on Bluetooth/AirPlay,
    /// whose lossy re-encode turns overs into distortion).
    pub fn set_ceiling_db(&mut self, db: f32) {
        self.threshold = 10f32.powf(db.clamp(-6.0, 0.0) / 20.0);
    }

    pub fn set_true_peak(&mut self, on: bool) {
        if on != self.true_peak.is_some() {
            self.true_peak = on.then(super::pro::TruePeak::new);
        }
    }

    pub fn latency(&self) -> usize {
        self.delay.len()
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let la = self.delay.len() as u64;
        let sample = l.abs().max(r.abs());
        // Interpolate only within ~4 dB of the ceiling: quiet passages
        // cost nothing extra.
        let peak = match self.true_peak.as_mut() {
            Some(tp) => tp.push(l, r, sample > self.threshold * 0.63),
            None => sample,
        };
        let need = if peak > self.threshold { self.threshold / peak } else { 1.0 };
        // Sliding minimum of the required gain over the look-ahead window.
        while self.window.back().is_some_and(|&(_, g)| g >= need) {
            self.window.pop_back();
        }
        self.window.push_back((self.index, need));
        while self.window.front().is_some_and(|&(i, _)| i + la <= self.index) {
            self.window.pop_front();
        }
        let target = self.window.front().map_or(1.0, |&(_, g)| g);
        if target < self.gain {
            // Reach the target by the time the peak leaves the delay line.
            self.gain = (self.gain - self.attack_step).max(target);
        } else {
            self.gain += (target - self.gain) * self.release;
        }
        let out = self.delay[self.pos];
        self.delay[self.pos] = [l, r];
        self.pos = (self.pos + 1) % self.delay.len();
        self.index += 1;
        let g = self.gain.min(1.0);
        (out[0] * g, out[1] * g)
    }
}

/// Delay-line vibrato (a pitch wobble): the read point swings around a
/// short delay, which raises and lowers the pitch.
///
/// Peak pitch ratio 2^(st/12) ≈ 1 + A·2πf, so the delay swing A (seconds)
/// is (2^(st/12) - 1) / (2πf). The swing glides to its target (~30 ms) so
/// depth changes never jump, and the effect cross-fades in and out (10 ms).
/// The line always records, so switching it on never reads stale audio.
pub struct Vibrato {
    rate: f32,
    hz: f32,
    semitones: f32,
    amp: f32,
    coef: f32,
    target: f32,
    wet: f32,
    phase: f32,
    buf: Vec<[f32; 2]>,
    w: usize,
}

impl Vibrato {
    pub fn new(rate: f32) -> Self {
        // Longest delay is 41 ms (20 ms swing each way + 1 ms).
        let len = ((rate * 0.045) as usize).max(4096).next_power_of_two();
        Self { rate, hz: 0.0, semitones: 0.0, amp: 0.0, coef: 1.0 - (-1.0 / (0.03 * rate)).exp(), target: 0.0, wet: 0.0, phase: 0.0, buf: vec![[0.0; 2]; len], w: 0 }
    }

    /// Rate in Hz (0 = off) and depth in semitones.
    pub fn set(&mut self, hz: f32, semitones: f32) {
        self.hz = hz.clamp(0.0, 20.0);
        self.semitones = semitones.abs().min(3.0);
        self.target = if self.hz > 0.0 { ((2f32.powf(self.semitones / 12.0) - 1.0) / (std::f32::consts::TAU * self.hz)).min(0.02) } else { 0.0 };
    }

    pub fn settings(&self) -> (f32, f32) {
        (self.hz, self.semitones)
    }

    #[inline]
    pub fn process(&mut self, mut l: f32, mut r: f32) -> (f32, f32) {
        let n = self.buf.len();
        self.buf[self.w] = [l, r];
        if self.target > 0.0 || self.wet > 0.0 {
            let tau = std::f32::consts::TAU;
            self.amp += (self.target - self.amp) * self.coef;
            let wet_to = if self.target > 0.0 || self.amp > 1e-6 { 1.0 } else { 0.0 };
            let step = 1.0 / (0.01 * self.rate);
            // Ramp toward the target and stay there (no flip-flopping around it).
            self.wet = if wet_to > self.wet { (self.wet + step).min(wet_to) } else { (self.wet - step).max(wet_to) };
            self.phase = (self.phase + tau * self.hz / self.rate) % tau;
            // Centre delay = swing + 1 ms so the read point never passes the write point.
            let delay = (self.amp * (1.0 + self.phase.sin()) + 0.001) * self.rate;
            let rp = self.w as f32 - delay;
            let rp = if rp < 0.0 { rp + n as f32 } else { rp };
            let i0 = rp as usize % n;
            let f = rp.fract();
            // 4-point cubic Hermite: linear interpolation dulls the highs
            // by a varying amount as the delay moves (a faint flutter).
            let at = |k: usize| self.buf[(i0 + n + k - 1) % n];
            let (xm1, x0, x1, x2) = (at(0), at(1), at(2), at(3));
            let mut y = [0.0f32; 2];
            for c in 0..2 {
                let c1 = 0.5 * (x1[c] - xm1[c]);
                let c2 = xm1[c] - 2.5 * x0[c] + 2.0 * x1[c] - 0.5 * x2[c];
                let c3 = 0.5 * (x2[c] - xm1[c]) + 1.5 * (x0[c] - x1[c]);
                y[c] = ((c3 * f + c2) * f + c1) * f + x0[c];
            }
            let w = self.wet;
            l = y[0] * w + l * (1.0 - w);
            r = y[1] * w + r * (1.0 - w);
        }
        self.w = (self.w + 1) % n;
        (l, r)
    }
}

#[cfg(test)]
mod reverb_tests {
    use super::Reverb;

    fn corr(a: &[f32], b: &[f32]) -> f64 {
        let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
        for (x, y) in a.iter().zip(b) {
            ab += (*x as f64) * (*y as f64);
            aa += (*x as f64).powi(2);
            bb += (*y as f64).powi(2);
        }
        ab / (aa * bb).sqrt().max(1e-12)
    }

    /// Every preset's tail is stereo (wet L/R uncorrelated on noise) and
    /// the diffusers add no level.
    #[test]
    fn wet_stereo_per_preset() {
        let rate = 48_000.0;
        for preset in ["smallRoom", "mediumRoom", "largeHall", "plate"] {
            let mut r = Reverb::new(rate);
            r.set_preset(preset);
            r.set_wet(1.0);
            let mut seed = 1u32;
            let mut noise = || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5
            };
            let (mut l, mut rr) = (Vec::new(), Vec::new());
            for i in 0..(rate as usize * 6) {
                let (a, b) = (noise(), noise());
                let (ol, or) = r.process(a, b);
                // wet = out - dry*0.5 (dry gain at wet 1.0 is 0.5)
                if i > rate as usize * 2 {
                    l.push(ol - a * 0.5);
                    rr.push(or - b * 0.5);
                }
            }
            let rms = |x: &[f32]| (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt();
            let (c, level) = (corr(&l, &rr), rms(&l));
            println!("{preset:10} wet corr {c:+.3}  wet rms {level:.4}");
            assert!(c.abs() < 0.05, "{preset}: wet L/R correlation {c:.3}");
            assert!(level > 0.2 && level < 0.8, "{preset}: wet level {level:.3}");
        }
    }
}
