//! Immersive stages built on LumiSpace's ear model (`space::ear_path`):
//!
//! * [`Upmix`] — Spatial Surround. A stereo mix played through five virtual
//!   speakers: centre (0°), front left/right (±30°) and surrounds (±110°).
//!   What both channels share (vocals, lead, kick) is steered to the centre
//!   by a running inter-channel correlation; what differs between them
//!   (reverb tails, wide pads, crowd) goes to the surrounds through two
//!   different all-pass chains, so it spreads around the head instead of
//!   sitting between the ears. Head tracking turns the whole room.
//! * [`Orbit`] — 8D Pro. The sound circles the head through real ear
//!   paths (delay + head shadow) instead of a left/right balance swing,
//!   with height (the pinna notch rises as the source goes up) and distance
//!   (level and air absorption), and can lock its lap to the track's tempo.
//!   Focus "Vocals" circles only the vocal range of the centre (what a
//!   singer occupies) while bass and the stereo sides stay put.
//!
//! Costs: Upmix ≈ 10 one-pole shadows + 10 fractional reads per frame;
//! Orbit ≈ 2 + 4 biquads. Ear filters are re-aimed every 64 frames.

use super::dsp::{Biquad, Shape};
use super::space::{ear_path, read_ring, Shadow, HEAD_RADIUS, RING};

#[derive(Clone, Copy, Default)]
struct EarPath {
    shadow: Shadow,
    delay: f32,
    target: f32,
}

/// First-order all-pass (decorrelation).
#[derive(Clone, Copy)]
struct AllPass {
    a: f32,
    x1: f32,
    y1: f32,
}

impl AllPass {
    fn new(a: f32) -> Self {
        Self { a, x1: 0.0, y1: 0.0 }
    }
    #[inline]
    fn run(&mut self, x: f32) -> f32 {
        let y = -self.a * x + self.x1 + self.a * self.y1;
        self.x1 = x;
        self.y1 = y;
        y
    }
}

// ---------------------------------------------------------------------------
// Upmix
// ---------------------------------------------------------------------------

/// Speaker azimuths (degrees): C, L, R, Ls, Rs.
const SPEAKERS: [f32; 5] = [0.0, -30.0, 30.0, -110.0, 110.0];

pub struct Upmix {
    rate: f32,
    head: f32,
    yaw: f32,
    paths: [[EarPath; 2]; 5],
    rings: [[f32; RING]; 5],
    w: usize,
    /// Running powers for the centre estimate.
    pl: f32,
    pr: f32,
    plr: f32,
    smooth: f32,
    ap: [[AllPass; 3]; 2],
    surround_lp: Biquad,
    bass: [Biquad; 2],
    pinna: Biquad,
    enabled: bool,
    mix: f32,
}

impl Upmix {
    pub fn new(rate: f32) -> Self {
        let lp = |f: f32| Biquad::new(Shape::LowPass, f, 0.0, std::f32::consts::FRAC_1_SQRT_2, rate);
        let mut u = Self {
            rate,
            head: HEAD_RADIUS,
            yaw: 0.0,
            paths: [[EarPath::default(); 2]; 5],
            rings: [[0.0; RING]; 5],
            w: 0,
            pl: 0.0,
            pr: 0.0,
            plr: 0.0,
            smooth: 1.0 - (-1.0 / (0.08 * rate)).exp(),
            ap: [[AllPass::new(0.62), AllPass::new(-0.31), AllPass::new(0.45)], [AllPass::new(-0.57), AllPass::new(0.38), AllPass::new(-0.22)]],
            surround_lp: lp(7000.0),
            bass: [lp(120.0), lp(120.0)],
            pinna: Biquad::new(Shape::Peak, 8200.0, -3.5, 2.5, rate),
            enabled: false,
            mix: 0.0,
        };
        u.aim();
        for s in u.paths.iter_mut() {
            for p in s.iter_mut() {
                p.delay = p.target;
            }
        }
        u
    }

    pub fn set(&mut self, enabled: bool, yaw_deg: f32, head_m: f32, pinna_hz: f32) {
        self.enabled = enabled;
        self.yaw = yaw_deg;
        self.head = head_m.clamp(0.075, 0.10);
        self.pinna = Biquad::new(Shape::Peak, pinna_hz.clamp(6500.0, 10_000.0), -3.5, 2.5, self.rate);
        self.aim();
    }

    pub fn active(&self) -> bool {
        self.enabled || self.mix > 0.0
    }

    fn aim(&mut self) {
        for (spk, az) in SPEAKERS.iter().enumerate() {
            let a = (az + self.yaw).to_radians();
            for ear in 0..2 {
                let (sh, d) = ear_path(a, ear, self.rate, self.head);
                self.paths[spk][ear].shadow.retune(&sh);
                self.paths[spk][ear].target = d;
            }
        }
    }

    /// Centre share 0…1 from the running correlation of L and R.
    #[inline]
    fn centre_weight(&mut self, l: f32, r: f32) -> f32 {
        let k = self.smooth;
        self.pl += (l * l - self.pl) * k;
        self.pr += (r * r - self.pr) * k;
        self.plr += (l * r - self.plr) * k;
        let den = (self.pl * self.pr).sqrt();
        if den < 1e-9 {
            return 0.0;
        }
        (self.plr / den).clamp(0.0, 1.0).powi(2)
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let target = if self.enabled { 1.0 } else { 0.0 };
        if self.mix != target {
            let step = 1.0 / (0.15 * self.rate);
            self.mix = if self.mix < target { (self.mix + step).min(1.0) } else { (self.mix - step).max(0.0) };
        }
        if self.mix <= 0.0 {
            return (l, r);
        }
        let lo_l = self.bass[0].process(0, l);
        let lo_r = self.bass[1].process(0, r);
        let (hl, hr) = (l - lo_l, r - lo_r);
        let wc = self.centre_weight(hl, hr);
        let mid = (hl + hr) * 0.5;
        let side = (hl - hr) * 0.5;
        let c = mid * wc;
        let fl = hl - c;
        let fr = hr - c;
        // Ambience: the sides, decorrelated differently for each surround.
        let mut sl = side;
        let mut sr = -side;
        for a in &mut self.ap[0] {
            sl = a.run(sl);
        }
        for a in &mut self.ap[1] {
            sr = a.run(sr);
        }
        let sl = self.surround_lp.process(0, sl) * 0.8;
        let sr = self.surround_lp.process(1, sr) * 0.8;
        let feeds = [c, fl, fr, sl, sr];
        for (s, x) in feeds.iter().enumerate() {
            self.rings[s][self.w] = *x;
        }
        let mut ear = [0f32; 2];
        for s in 0..5 {
            for e in 0..2 {
                let p = &mut self.paths[s][e];
                p.delay += (p.target - p.delay) * 0.002;
                let x = read_ring(&self.rings[s], self.w, p.delay);
                ear[e] += p.shadow.process(x);
            }
        }
        self.w = (self.w + 1) % RING;
        // Level-match to the dry mix (a centred source arrives through the
        // centre speaker's two near-equal paths; wide material through more).
        let norm = 0.78 + 0.27 * wc;
        let wl = self.pinna.process(0, ear[0] * norm) + lo_l;
        let wr = self.pinna.process(1, ear[1] * norm) + lo_r;
        let m = self.mix;
        (l + (wl - l) * m, r + (wr - r) * m)
    }
}

// ---------------------------------------------------------------------------
// Orbit (8D Pro)
// ---------------------------------------------------------------------------

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrbitFocus {
    /// The whole mix circles (classic 8D, done binaurally).
    Full,
    /// Only the vocal range of the centre circles; beat and width stay.
    Vocals,
}

/// Seconds per lap so the orbit lands on the beat: `bars` bars of 4/4.
/// Falls back to 8 s with no tempo.
#[uniffi::export]
pub fn orbit_lap_secs(bpm: f64, bars: u32) -> f64 {
    if !(40.0..=240.0).contains(&bpm) {
        return 8.0;
    }
    (bars.clamp(1, 16) as f64 * 4.0 * 60.0 / bpm).clamp(2.0, 30.0)
}

pub struct Orbit {
    rate: f32,
    head: f32,
    hz: f32,
    focus: OrbitFocus,
    height: bool,
    phase: f32,
    paths: [EarPath; 2],
    ring: [f32; RING],
    w: usize,
    vox_hp: Biquad,
    vox_lp: Biquad,
    air: [Biquad; 2],
    pinna: [Biquad; 2],
    countdown: u32,
    dist_gain: f32,
    mix: f32,
}

impl Orbit {
    pub fn new(rate: f32) -> Self {
        Self {
            rate,
            head: HEAD_RADIUS,
            hz: 0.0,
            focus: OrbitFocus::Full,
            height: true,
            phase: 0.0,
            paths: [EarPath::default(); 2],
            ring: [0.0; RING],
            w: 0,
            vox_hp: Biquad::new(Shape::HighPass, 220.0, 0.0, 0.707, rate),
            vox_lp: Biquad::new(Shape::LowPass, 5200.0, 0.0, 0.707, rate),
            air: [Biquad::new(Shape::HighShelf, 7000.0, 0.0, 0.707, rate); 2],
            pinna: [Biquad::new(Shape::Peak, 8200.0, -4.0, 2.5, rate); 2],
            countdown: 0,
            dist_gain: 1.0,
            mix: 0.0,
        }
    }

    /// `lap_secs` 0 = off.
    pub fn set(&mut self, lap_secs: f32, focus: OrbitFocus, height: bool, head_m: f32) {
        self.hz = if lap_secs > 0.0 { 1.0 / lap_secs.clamp(1.0, 60.0) } else { 0.0 };
        self.focus = focus;
        self.height = height;
        self.head = head_m.clamp(0.075, 0.10);
    }

    pub fn active(&self) -> bool {
        self.hz > 0.0 || self.mix > 0.0
    }

    /// Re-aim the ear paths for the current angle (every 64 frames).
    fn aim(&mut self) {
        let az = self.phase;
        for ear in 0..2 {
            let (sh, d) = ear_path(az, ear, self.rate, self.head);
            self.paths[ear].shadow.retune(&sh);
            self.paths[ear].target = d;
        }
        // Height: up front-left and back-right, so each lap rises and dips.
        let elev = if self.height { (2.0 * az).sin() * 0.5 + 0.5 } else { 0.5 };
        let notch = 7000.0 + 3000.0 * elev;
        // Distance: a slight ellipse, farther at the sides.
        let dist = 1.0 + 0.35 * az.sin().abs();
        self.dist_gain = 1.0 / dist;
        let air_db = -4.0 * (dist - 1.0) / 0.35;
        for ch in 0..2 {
            self.pinna[ch].retune(&Biquad::new(Shape::Peak, notch, -4.0, 2.5, self.rate));
            self.air[ch].retune(&Biquad::new(Shape::HighShelf, 7000.0, air_db, 0.707, self.rate));
        }
    }

    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let target = if self.hz > 0.0 { 1.0 } else { 0.0 };
        if self.mix != target {
            let step = 1.0 / (0.25 * self.rate);
            self.mix = if self.mix < target { (self.mix + step).min(1.0) } else { (self.mix - step).max(0.0) };
        }
        if self.mix <= 0.0 {
            return (l, r);
        }
        if self.hz > 0.0 {
            self.phase = (self.phase + std::f32::consts::TAU * self.hz / self.rate) % std::f32::consts::TAU;
        }
        if self.countdown == 0 {
            self.aim();
            self.countdown = 64;
        }
        self.countdown -= 1;
        let mid = (l + r) * 0.5;
        let (src, rest_l, rest_r) = match self.focus {
            OrbitFocus::Full => (mid, (l - r) * 0.25, (r - l) * 0.25),
            OrbitFocus::Vocals => {
                let v = self.vox_lp.process(0, self.vox_hp.process(0, mid));
                (v, l - v, r - v)
            }
        };
        self.ring[self.w] = src;
        let mut ear = [0f32; 2];
        for e in 0..2 {
            let p = &mut self.paths[e];
            p.delay += (p.target - p.delay) * 0.01;
            let x = read_ring(&self.ring, self.w, p.delay);
            let y = p.shadow.process(x);
            ear[e] = self.pinna[e].process(0, self.air[e].process(0, y)) * self.dist_gain;
        }
        self.w = (self.w + 1) % RING;
        let gain = match self.focus {
            OrbitFocus::Full => 1.15,
            OrbitFocus::Vocals => 1.0,
        };
        let (wl, wr) = (rest_l + ear[0] * gain, rest_r + ear[1] * gain);
        let m = self.mix;
        (l + (wl - l) * m, r + (wr - r) * m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise(seed: &mut u32) -> f32 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 17;
        *seed ^= *seed << 5;
        (*seed as f32 / u32::MAX as f32 - 0.5) * 0.5
    }

    #[test]
    fn upmix_off_is_bit_exact_and_on_stays_level() {
        let mut u = Upmix::new(48_000.0);
        assert_eq!(u.process(0.3, -0.2), (0.3, -0.2));
        u.set(true, 0.0, HEAD_RADIUS, 8200.0);
        let (mut ein, mut eout) = (0f32, 0f32);
        let mut seed = 7u32;
        for i in 0..96_000 {
            let x = noise(&mut seed);
            let (l, r) = u.process(x, x * 0.8);
            assert!(l.is_finite() && r.is_finite());
            if i > 24_000 {
                ein += x * x + (x * 0.8) * (x * 0.8);
                eout += l * l + r * r;
            }
        }
        let db = 10.0 * (eout / ein).log10();
        assert!(db.abs() < 3.0, "level change {db} dB");
        // Wide (uncorrelated) material doesn't get louder either.
        let (mut ein, mut eout) = (0f32, 0f32);
        for i in 0..96_000 {
            let (a, b) = (noise(&mut seed), noise(&mut seed));
            let (l, r) = u.process(a, b);
            if i > 24_000 {
                ein += a * a + b * b;
                eout += l * l + r * r;
            }
        }
        let db = 10.0 * (eout / ein).log10();
        assert!(db.abs() < 3.0, "wide level change {db} dB");
    }

    #[test]
    fn orbit_moves_the_sound_between_ears() {
        let mut o = Orbit::new(48_000.0);
        o.set(2.0, OrbitFocus::Full, true, HEAD_RADIUS);
        let mut seed = 9u32;
        // Per quarter-lap (0.5 s): left/right energy ratio swings.
        let mut ratios = Vec::new();
        for _ in 0..8 {
            let (mut el, mut er) = (0f32, 0f32);
            for _ in 0..24_000 {
                let x = noise(&mut seed);
                let (l, r) = o.process(x, x);
                el += l * l;
                er += r * r;
            }
            ratios.push(el / er.max(1e-9));
        }
        let (lo, hi) = ratios.iter().fold((f32::MAX, 0f32), |(a, b), &x| (a.min(x), b.max(x)));
        assert!(hi / lo > 2.0, "ratios {ratios:?}");
        assert!((orbit_lap_secs(120.0, 4) - 8.0).abs() < 1e-9);
        assert_eq!(orbit_lap_secs(0.0, 4), 8.0);
    }

    #[test]
    fn vocal_orbit_leaves_the_bass_alone() {
        let mut o = Orbit::new(48_000.0);
        o.set(3.0, OrbitFocus::Vocals, false, HEAD_RADIUS);
        // 60 Hz sine: should pass ~unchanged on both sides.
        let mut maxdiff = 0f32;
        for i in 0..96_000 {
            let x = (2.0 * std::f32::consts::PI * 60.0 * i as f32 / 48_000.0).sin() * 0.5;
            let (l, r) = o.process(x, x);
            if i > 48_000 {
                maxdiff = maxdiff.max((l - r).abs());
            }
        }
        assert!(maxdiff < 0.06, "bass moved {maxdiff}");
    }
}
