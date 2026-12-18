//! LumiBoost — the Lumisound engine's volume booster (2.0).
//!
//! Boosting by turning up one gain stage just drives the limiter: the
//! loudest band (usually the bass) hits the ceiling first and the whole mix
//! pumps and flattens. LumiBoost raises *loudness* instead:
//! 1. **Five bands** (sub < 120 Hz, low-mid, mid, presence, air > 6 kHz):
//!    a Linkwitz–Riley crossover tree (split at 2 kHz, then 500/120 Hz below
//!    and 6 kHz above), each branch given the all-pass of the splits it
//!    didn't go through, so the bands sum back flat and in phase.
//! 2. **Per-band gain against a loudness ceiling**: each band is boosted by
//!    its share of the amount. A slow RMS follower (not a peak follower)
//!    holds the band's *loudness* under a ceiling, and the band's own soft
//!    clipper rounds off the peaks that the gain pushes past full scale.
//!    Mastered music already peaks at 0 dBFS, so a peak ceiling left nothing
//!    to add; loudness comes from giving up crest factor, band by band, so
//!    one band saturating never ducks or distorts the others.
//! 3. **Route profile**: on headphones the bass shares the boost; on the
//!    phone's speaker the sub and low-mid barely move (the speaker can't move
//!    air below ~200 Hz and only distorts) and a harmonic bass enhancer adds
//!    the 2nd/3rd harmonics of the bass instead, which the ear hears as the
//!    fundamental. Bluetooth/AirPlay sits in between.
//! 4. **Per track** (`boost_track_amount`): a track's measured loudness
//!    scales the amount — a quiet master gets a little more, an already
//!    loud one less, so the boosted level stays even across a playlist.
//! 5. **Soft saturation** of the sum above −2.5 dBFS before the master
//!    look-ahead limiter, so the limiter only catches the rare true peak.
//!
//! Zero boost is a bit-exact bypass. Amount changes glide over ~80 ms.

use super::dsp::{Biquad, Shape};

pub const MAX_BOOST_DB: f32 = 12.0;

/// Band edges (Hz) of the five-band split.
pub const BOOST_SPLITS: [f32; 4] = [120.0, 500.0, 2000.0, 6000.0];
const BANDS: usize = 5;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BoostRoute {
    Headphones,
    Speaker,
    Wireless,
    External,
}

struct Lr4 {
    a: Biquad,
    b: Biquad,
}

impl Lr4 {
    fn new(shape: Shape, f: f32, rate: f32) -> Self {
        let q = std::f32::consts::FRAC_1_SQRT_2;
        Self { a: Biquad::new(shape, f, 0.0, q, rate), b: Biquad::new(shape, f, 0.0, q, rate) }
    }
    #[inline]
    fn process(&mut self, ch: usize, x: f32) -> f32 {
        self.b.process(ch, self.a.process(ch, x))
    }
}

#[derive(Clone, Copy)]
struct Band {
    /// Gain share of the boost amount (0…1).
    share: f32,
    /// Loudness ceiling for this band after gain (RMS, linear).
    ceiling: f32,
    /// Peak ceiling of the band's soft clipper (linear).
    peak: f32,
    /// Mean square of the band (slow follower).
    env: f32,
    gain: f32,
}

/// 2nd-order all-pass with Butterworth poles: what an LR4 low + high pass
/// at `f` sum to (phase match for branches that skip that split).
#[derive(Clone, Copy)]
struct AllPass2 {
    b0: f32,
    b1: f32,
    z1: [f32; 2],
    z2: [f32; 2],
}

impl AllPass2 {
    fn new(f: f32, rate: f32) -> Self {
        let w0 = 2.0 * std::f32::consts::PI * f.min(rate * 0.45) / rate;
        let alpha = w0.sin() / (2.0 * std::f32::consts::FRAC_1_SQRT_2);
        let a0 = 1.0 + alpha;
        // b = [1-α, -2cos, 1+α]/a0, a = [1, -2cos/a0, (1-α)/a0]: b2 = 1, b1 = a1, b0 = a2.
        Self { b0: (1.0 - alpha) / a0, b1: -2.0 * w0.cos() / a0, z1: [0.0; 2], z2: [0.0; 2] }
    }
    #[inline]
    fn process(&mut self, ch: usize, x: f32) -> f32 {
        let (b0, b1) = (self.b0, self.b1);
        let y = b0 * x + self.z1[ch];
        self.z1[ch] = b1 * x - b1 * y + self.z2[ch];
        self.z2[ch] = x - b0 * y;
        y
    }
}

/// One LR4 split point: low and high outputs.
struct Split {
    lp: Lr4,
    hp: Lr4,
}

impl Split {
    fn new(f: f32, rate: f32) -> Self {
        Self { lp: Lr4::new(Shape::LowPass, f, rate), hp: Lr4::new(Shape::HighPass, f, rate) }
    }
    #[inline]
    fn run(&mut self, ch: usize, x: f32) -> (f32, f32) {
        (self.lp.process(ch, x), self.hp.process(ch, x))
    }
}

/// Loudness follower timing and how far above the route profile the band
/// ceilings sit (see `LumiBoost::with_tuning`).
#[derive(Clone, Copy, Debug)]
pub struct BoostTuning {
    pub attack_ms: f32,
    pub release_ms: f32,
    pub ceiling_lift_db: f32,
}

/// 1.x: 12 ms / 300 ms / +0 dB. The 12 ms follower read every kick and snare
/// as "loud" and pulled the band down on each hit, so dynamic tracks (the
/// ones that need a boost most) lost most of it; see `real_tracks_rg`.
pub const TUNING: BoostTuning = BoostTuning { attack_ms: 45.0, release_ms: 220.0, ceiling_lift_db: 2.0 };

pub struct LumiBoost {
    rate: f32,
    lift: f32,
    /// Crossover tree: s2k first, then s500 and s120 below, s6k above.
    s2k: Split,
    s500: Split,
    s120: Split,
    s6k: Split,
    /// Phase matches: the low side gets 6 kHz's all-pass, b2 gets 120 Hz's,
    /// the high side 500 Hz's and 120 Hz's.
    ap6k_low: AllPass2,
    ap120_mid: AllPass2,
    ap500_high: AllPass2,
    ap120_high: AllPass2,
    /// Harmonic bass: shaped low bands, band-passed to 180–700 Hz.
    harm_hp: Biquad,
    harm_lp: Biquad,
    bands: [Band; BANDS],
    amount: f32,
    target: f32,
    step: f32,
    route: BoostRoute,
    /// Listener's band shares (× the route profile), LumiBoost 2.0.
    user_share: [f32; BANDS],
    harmonics: f32,
    attack: f32,
    release: f32,
    /// Smallest band gain reduction this buffer, dB (for the meter).
    pub reduction_db: f32,
    /// The same per band (LumiBoost 2.0 per-band meter).
    band_red: [f32; BANDS],
}

/// Per-band gain reduction of the last buffer (dB ≤ 0): sub, bass, mids,
/// presence, air.
static BAND_METER: [std::sync::atomic::AtomicU32; BANDS] = [const { std::sync::atomic::AtomicU32::new(0) }; BANDS];

/// LumiBoost 2.0 meter: how hard each band is being held back right now.
#[uniffi::export]
pub fn boost_band_meter() -> Vec<f32> {
    BAND_METER.iter().map(|a| f32::from_bits(a.load(std::sync::atomic::Ordering::Relaxed))).collect()
}

fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

/// Per route: (share, loudness ceiling dB, peak ceiling dB) for each band,
/// and the harmonic-bass amount.
fn route_profile(route: BoostRoute) -> ([(f32, f32, f32); BANDS], f32) {
    match route {
        BoostRoute::Headphones => ([(0.7, -5.0, -0.5), (0.85, -6.0, -1.0), (1.0, -5.0, -0.5), (1.0, -8.0, -2.0), (0.8, -12.0, -4.0)], 0.0),
        BoostRoute::External => ([(0.6, -6.0, -1.0), (0.8, -6.0, -1.0), (1.0, -5.0, -0.5), (1.0, -8.0, -2.0), (0.8, -12.0, -4.0)], 0.0),
        BoostRoute::Wireless => ([(0.6, -6.0, -1.0), (0.8, -6.0, -1.0), (1.0, -5.0, -0.5), (1.0, -8.0, -2.0), (0.75, -12.0, -4.5)], 0.15),
        BoostRoute::Speaker => ([(0.1, -14.0, -7.0), (0.45, -9.0, -3.0), (1.0, -5.0, -0.5), (1.0, -8.0, -2.0), (0.8, -12.0, -4.0)], 0.45),
    }
}

impl LumiBoost {
    pub fn new(rate: f32) -> Self {
        Self::with_tuning(rate, TUNING)
    }

    pub fn with_tuning(rate: f32, t: BoostTuning) -> Self {
        let mut b = Self {
            rate,
            lift: t.ceiling_lift_db,
            s2k: Split::new(BOOST_SPLITS[2], rate),
            s500: Split::new(BOOST_SPLITS[1], rate),
            s120: Split::new(BOOST_SPLITS[0], rate),
            s6k: Split::new(BOOST_SPLITS[3], rate),
            ap6k_low: AllPass2::new(BOOST_SPLITS[3], rate),
            ap120_mid: AllPass2::new(BOOST_SPLITS[0], rate),
            ap500_high: AllPass2::new(BOOST_SPLITS[1], rate),
            ap120_high: AllPass2::new(BOOST_SPLITS[0], rate),
            harm_hp: Biquad::new(Shape::HighPass, 180.0, 0.0, 0.707, rate),
            harm_lp: Biquad::new(Shape::LowPass, 700.0, 0.0, 0.707, rate),
            bands: [Band { share: 1.0, ceiling: 1.0, peak: 1.0, env: 0.0, gain: 1.0 }; BANDS],
            amount: 0.0,
            target: 0.0,
            step: 0.0,
            route: BoostRoute::Headphones,
            user_share: [1.0; BANDS],
            harmonics: 0.0,
            attack: 1.0 - (-1.0 / (t.attack_ms.max(1.0) / 1000.0 * rate)).exp(),
            release: 1.0 - (-1.0 / (t.release_ms.max(1.0) / 1000.0 * rate)).exp(),
            reduction_db: 0.0,
            band_red: [0.0; BANDS],
        };
        b.set_route(BoostRoute::Headphones);
        b
    }

    /// Band shares chosen by the listener (each × the route's own share).
    pub fn set_shares(&mut self, shares: [f32; BANDS]) {
        self.user_share = shares.map(|s| if s.is_finite() { s.clamp(0.0, 1.5) } else { 1.0 });
        self.set_route(self.route);
    }

    pub fn shares(&self) -> [f32; BANDS] {
        self.user_share
    }

    pub fn route(&self) -> BoostRoute {
        self.route
    }

    pub fn amount_target(&self) -> f32 {
        self.target
    }

    /// Boost amount in dB (0…12).
    pub fn set_amount(&mut self, db_amount: f32) {
        self.target = db_amount.clamp(0.0, MAX_BOOST_DB);
        self.step = (self.target - self.amount).abs() / (0.08 * self.rate);
    }

    pub fn set_route(&mut self, route: BoostRoute) {
        self.route = route;
        let (bands, harm) = route_profile(route);
        for ((b, (share, ceiling, peak)), u) in self.bands.iter_mut().zip(bands).zip(self.user_share) {
            b.share = (share * u).clamp(0.0, 1.2);
            b.ceiling = db(ceiling + self.lift);
            b.peak = db(peak);
        }
        self.harmonics = harm;
    }

    /// Gain for band `i` given this frame's mean square across channels.
    #[inline]
    fn band_gain(&mut self, i: usize, ms: f32) -> f32 {
        let a = self.amount;
        let b = &mut self.bands[i];
        let c = if ms > b.env { self.attack } else { self.release };
        b.env += (ms - b.env) * c;
        let want = db(a * b.share);
        let rms = b.env.sqrt();
        // Loud passages get what fits under the loudness ceiling (never
        // less than unity: the booster doesn't turn anything down).
        let fit = if rms > 1e-6 { b.ceiling / rms } else { want };
        let g = want.min(fit.max(1.0));
        b.gain += (g - b.gain) * if g < b.gain { self.attack } else { self.release };
        b.gain
    }

    /// `boosted` rounded off towards `ceiling`: linear up to `knee` (a share
    /// of the ceiling), then a tanh shoulder that never passes the ceiling.
    /// Never quieter than `dry`, the same sample before the boost — a peak
    /// that was already past the shoulder goes through as it came in.
    #[inline]
    fn shoulder(boosted: f32, dry: f32, ceiling: f32, knee: f32) -> f32 {
        let knee = ceiling * knee;
        let ax = boosted.abs();
        if ax <= knee {
            return boosted;
        }
        let room = ceiling - knee;
        let shaped = knee + room * ((ax - knee) / room).tanh();
        boosted.signum() * shaped.max(dry.abs().min(ax))
    }

    /// One stereo frame.
    #[inline]
    pub fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.amount != self.target {
            self.amount = if self.amount < self.target { (self.amount + self.step).min(self.target) } else { (self.amount - self.step).max(self.target) };
        }
        if self.amount <= 0.0 {
            return (l, r);
        }
        let mut band = [[0f32; 2]; BANDS];
        for (ch, x) in [l, r].into_iter().enumerate() {
            let (low, high) = self.s2k.run(ch, x);
            let low = self.ap6k_low.process(ch, low);
            let (lower, mid) = self.s500.run(ch, low);
            let (sub, lowmid) = self.s120.run(ch, lower);
            band[0][ch] = sub;
            band[1][ch] = lowmid;
            band[2][ch] = self.ap120_mid.process(ch, mid);
            let high = self.ap120_high.process(ch, self.ap500_high.process(ch, high));
            let (pres, air) = self.s6k.run(ch, high);
            band[3][ch] = pres;
            band[4][ch] = air;
        }
        let mut gains = [1f32; BANDS];
        for (k, g) in gains.iter_mut().enumerate() {
            *g = self.band_gain(k, (band[k][0] * band[k][0] + band[k][1] * band[k][1]) * 0.5);
        }
        let mut reduction = 0f32;
        for ((g, b), red) in gains.iter().zip(&self.bands).zip(&mut self.band_red) {
            let d = 20.0 * g.max(1e-6).log10() - self.amount * b.share;
            *red = red.min(d);
            reduction = reduction.min(d);
        }
        self.reduction_db = self.reduction_db.min(reduction);
        // Harmonic bass (speaker / wireless): asymmetric saturation of the
        // sub band makes 2nd and 3rd harmonics, band-passed into the range
        // the speaker can play, scaled with the boost.
        let harm_amt = self.harmonics * (self.amount / MAX_BOOST_DB);
        let mut out = [0f32; 2];
        for ch in 0..2 {
            let mut dry = 0f32;
            let mut y = 0f32;
            for k in 0..BANDS {
                dry += band[k][ch];
                y += Self::shoulder(band[k][ch] * gains[k], band[k][ch], self.bands[k].peak, 0.8);
            }
            if harm_amt > 0.0 {
                let d = band[0][ch] * 4.0;
                let shaped = d.tanh() + 0.3 * d * d.abs().min(1.0);
                let h = self.harm_lp.process(ch, self.harm_hp.process(ch, shaped));
                y += h * harm_amt;
            }
            out[ch] = Self::shoulder(y, if y * dry > 0.0 { dry } else { 0.0 }, 0.96, 0.85);
        }
        (out[0], out[1])
    }

    /// Read and reset the meter.
    pub fn take_reduction(&mut self) -> f32 {
        let r = self.reduction_db;
        self.reduction_db = 0.0;
        for (m, b) in BAND_METER.iter().zip(&mut self.band_red) {
            m.store(b.min(0.0).to_bits(), std::sync::atomic::Ordering::Relaxed);
            *b = 0.0;
        }
        r
    }
}

/// The boost for one track: the listener's setting, nudged by the track's
/// measured loudness (LUFS). The loudness only reaches here with ReplayGain
/// on, and ReplayGain has already brought the track to -18 LUFS ahead of the
/// booster, so a loud master is no longer loud by the time it gets here.
/// (1.x also cut the boost by up to half for masters above -9 LUFS: a second
/// correction on top of ReplayGain's, which left loud-mastered songs well
/// below where the listener set them.) A quiet master (below -16 LUFS) keeps
/// most of its crest after normalisation, which is what the loudness
/// ceilings hold back hardest, so it gets up to 3 dB more.
/// No measurement: the setting as is.
#[uniffi::export]
pub fn boost_track_amount(setting_db: f32, track_lufs: Option<f32>) -> f32 {
    if setting_db <= 0.0 {
        return 0.0;
    }
    let Some(lufs) = track_lufs.filter(|l| l.is_finite() && *l < 0.0) else { return setting_db.min(MAX_BOOST_DB) };
    let extra = ((-16.0 - lufs) * 0.5).clamp(0.0, 3.0) * (setting_db / MAX_BOOST_DB).sqrt();
    (setting_db + extra).clamp(0.0, MAX_BOOST_DB)
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct RouteMemory {
    amounts: std::collections::HashMap<String, f32>,
}

/// The boost the listener last used on this kind of output (headphones,
/// speaker, Bluetooth/AirPlay, car/USB), so switching outputs brings back
/// that output's level. None until one was set there.
#[uniffi::export]
pub fn boost_route_amount(route: BoostRoute) -> Option<f32> {
    crate::store::load::<RouteMemory>("boost_routes").amounts.get(&format!("{route:?}")).copied()
}

#[uniffi::export]
pub fn boost_remember_route_amount(route: BoostRoute, setting_db: f32) {
    let mut m = crate::store::load::<RouteMemory>("boost_routes");
    m.amounts.insert(format!("{route:?}"), setting_db.clamp(0.0, MAX_BOOST_DB));
    crate::store::save("boost_routes", &m);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn track_amount_evens_out_loudness() {
        assert_eq!(boost_track_amount(6.0, None), 6.0);
        assert_eq!(boost_track_amount(0.0, Some(-20.0)), 0.0);
        assert!(boost_track_amount(6.0, Some(-20.0)) > 6.5);
        // A loud master was already turned down by ReplayGain: no second cut.
        assert_eq!(boost_track_amount(6.0, Some(-6.0)), 6.0);
        assert!(boost_track_amount(12.0, Some(-25.0)) <= MAX_BOOST_DB);
    }

    fn run(b: &mut LumiBoost, freq: f32, amp: f32) -> (f32, f32) {
        let (mut acc, mut peak, mut n) = (0f32, 0f32, 0);
        for i in 0..48_000 {
            let x = (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin() * amp;
            let (l, _) = b.process(x, x);
            assert!(l.is_finite());
            if i > 24_000 {
                acc += l * l;
                peak = peak.max(l.abs());
                n += 1;
            }
        }
        ((acc / n as f32).sqrt(), peak)
    }

    #[test]
    fn zero_boost_is_bit_exact() {
        let mut b = LumiBoost::new(48_000.0);
        assert_eq!(b.process(0.25, -0.5), (0.25, -0.5));
    }

    #[test]
    fn quiet_material_gets_the_boost_loud_material_stays_under_full_scale() {
        let mut b = LumiBoost::new(48_000.0);
        b.set_amount(9.0);
        let quiet = 0.05;
        let (rms_q, _) = run(&mut b, 1000.0, quiet);
        let gain = 20.0 * (rms_q / (quiet / 2f32.sqrt())).log10();
        assert!(gain > 8.0 && gain < 9.5, "quiet gain {gain}");
        let (_, peak_l) = run(&mut b, 1000.0, 0.9);
        assert!(peak_l <= 1.0, "peak {peak_l}");
    }

    #[test]
    fn speaker_route_spares_the_bass() {
        let mut hp = LumiBoost::new(48_000.0);
        hp.set_amount(12.0);
        let (bass_hp, _) = run(&mut hp, 60.0, 0.05);
        let mut sp = LumiBoost::new(48_000.0);
        sp.set_route(BoostRoute::Speaker);
        sp.set_amount(12.0);
        let (bass_sp, _) = run(&mut sp, 60.0, 0.05);
        assert!(bass_hp > bass_sp * 1.8, "headphones {bass_hp} speaker {bass_sp}");
    }

    #[test]
    fn bands_sum_flat_at_tiny_boost() {
        // With a minimal boost, the five-band split must not colour the sound.
        let mut b = LumiBoost::new(48_000.0);
        b.set_amount(0.01);
        for f in [50.0, 120.0, 300.0, 500.0, 1000.0, 2000.0, 3200.0, 6000.0, 9000.0] {
            let (rms, _) = run(&mut b, f, 0.1);
            let dbv = 20.0 * (rms / (0.1 / 2f32.sqrt())).log10();
            assert!(dbv.abs() < 0.5, "{f} Hz: {dbv} dB");
        }
    }

    /// A dense, already-loud "master": bass, mids, hats and drum hits that
    /// peak at full scale (about −10 dBFS RMS), like most released music.
    fn master(n: usize) -> Vec<f32> {
        let mut seed = 0x2545_F491u32;
        let mut v: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let noise = (seed as f32 / u32::MAX as f32) * 2.0 - 1.0;
                let beat = (t * 2.0).fract();
                let kick = (-beat * 18.0).exp() * (std::f32::consts::TAU * 55.0 * t).sin();
                let snare = (-((t * 2.0 + 0.5).fract()) * 30.0).exp() * noise;
                let bass = (std::f32::consts::TAU * 82.0 * t).sin() * 0.5;
                let mids = (std::f32::consts::TAU * 440.0 * t).sin() * 0.3 + (std::f32::consts::TAU * 1320.0 * t).sin() * 0.22 + (std::f32::consts::TAU * 2100.0 * t).sin() * 0.15;
                bass + mids + kick * 0.9 + snare * 0.6 + noise * 0.08
            })
            .collect();
        let peak = v.iter().fold(0f32, |a, b| a.max(b.abs()));
        v.iter_mut().for_each(|x| *x /= peak);
        v
    }

    fn rms_db(v: &[f32]) -> f32 {
        10.0 * (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).log10()
    }

    /// Loudness gained on the loud master at `amount` dB, and the output peak.
    fn master_gain(amount: f32, route: BoostRoute) -> (f32, f32) {
        let src = master(48_000 * 4);
        let mut b = LumiBoost::new(48_000.0);
        b.set_route(route);
        b.set_amount(amount);
        let out: Vec<f32> = src.iter().map(|&x| b.process(x, x).0).collect();
        let half = src.len() / 2;
        let peak = out.iter().fold(0f32, |a, x| a.max(x.abs()));
        (rms_db(&out[half..]) - rms_db(&src[half..]), peak)
    }

    #[test]
    fn a_loud_master_gets_audibly_louder_at_every_step() {
        // The old peak-ceiling design gave this signal about 1 dB at any setting.
        let mut last = 0.0;
        for (amount, at_least) in [(1.0, 0.7), (2.0, 1.4), (3.5, 2.4), (6.0, 3.4), (9.0, 3.6), (12.0, 3.6)] {
            let (gain, _) = master_gain(amount, BoostRoute::Headphones);
            assert!(gain >= at_least, "+{amount} dB setting gave only {gain:.2} dB");
            assert!(gain <= amount + 0.3, "+{amount} dB setting gave {gain:.2} dB");
            assert!(gain >= last, "+{amount} dB ({gain:.2}) is quieter than the step before ({last:.2})");
            last = gain;
        }
    }

    #[test]
    fn boosted_peaks_stay_under_the_shoulder_unless_the_input_was_already_over() {
        // Peaks at 0.8: the input never reaches the shoulder, so the output mustn't pass it.
        let src: Vec<f32> = master(48_000 * 2).iter().map(|x| x * 0.6).collect();
        for amount in [3.0, 6.0, 12.0] {
            let mut b = LumiBoost::new(48_000.0);
            b.set_amount(amount);
            let peak = src.iter().map(|&x| b.process(x, -x)).fold(0f32, |a, (l, r)| a.max(l.abs()).max(r.abs()));
            assert!(peak <= 0.96 + 1e-4, "+{amount}: peak {peak}");
        }
    }

    #[test]
    fn quiet_tracks_get_the_whole_boost() {
        let src: Vec<f32> = master(48_000 * 3).iter().map(|x| x * 0.12).collect();
        let mut b = LumiBoost::new(48_000.0);
        b.set_amount(12.0);
        let out: Vec<f32> = src.iter().map(|&x| b.process(x, x).0).collect();
        let half = src.len() / 2;
        let gain = rms_db(&out[half..]) - rms_db(&src[half..]);
        // Headphone shares: sub 0.7 … mids 1.0, air 0.8 of the 12 dB.
        assert!(gain > 9.0 && gain < 12.2, "quiet track gain {gain}");
    }

    #[test]
    fn boost_never_turns_anything_down() {
        for route in [BoostRoute::Headphones, BoostRoute::Speaker, BoostRoute::Wireless, BoostRoute::External] {
            let (gain, _) = master_gain(0.5, route);
            assert!(gain > -0.1, "{route:?}: {gain}");
        }
    }

    #[test]
    fn hold_back_meter_reports_the_missing_gain() {
        let src = master(48_000 * 2);
        let mut b = LumiBoost::new(48_000.0);
        b.set_amount(12.0);
        for &x in &src {
            b.process(x, x);
        }
        let held = b.take_reduction();
        assert!(held < -2.0 && held >= -12.0, "held {held}");
        assert_eq!(b.take_reduction(), 0.0);
    }

    #[test]
    #[ignore]
    fn print_curve() {
        let src = master(48_000 * 4);
        println!("source rms {:.1} dBFS", rms_db(&src));
        for route in [BoostRoute::Headphones, BoostRoute::Speaker] {
            for a in [0.5, 1.0, 2.0, 3.0, 4.5, 6.0, 9.0, 12.0] {
                let (g, p) = master_gain(a, route);
                println!("{route:?} +{a}: {g:.2} dB peak {p:.3}");
            }
        }
    }

    /// The real chain on real tracks, both ways listeners run it:
    /// * ReplayGain on: track to -18 LUFS, LumiBoost at the track's amount
    ///   (1.x amount + 1.x tuning vs now), master limiter;
    /// * ReplayGain off (most listeners): the track as mastered, LumiBoost at
    ///   the setting (1.x tuning vs now), master limiter.
    /// Prints how much louder than the same chain without boost each got.
    /// `LUMI_BOOST_DIR=<dir, searched recursively> LUMI_BOOST_N=40 cargo test --release -p lumisound-core --lib boost::tests::real_tracks_rg -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_tracks_rg() {
        let Ok(dir) = std::env::var("LUMI_BOOST_DIR") else { return };
        let n_max: usize = std::env::var("LUMI_BOOST_N").ok().and_then(|v| v.parse().ok()).unwrap_or(40);
        let mut files = vec![];
        let mut stack = vec![std::path::PathBuf::from(dir)];
        while let Some(d) = stack.pop() {
            for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "lms" || x == "m4a" || x == "mp3" || x == "opus" || x == "flac") {
                    files.push(p);
                }
            }
        }
        files.sort();
        let step = (files.len() / n_max.max(1)).max(1);
        let old_amount = |setting: f32, lufs: f32| {
            let extra = ((-16.0 - lufs) * 0.5).clamp(0.0, 3.0) * (setting / MAX_BOOST_DB).sqrt();
            let scale = 1.0 - ((lufs + 9.0) / 6.0).clamp(0.0, 0.5);
            ((setting + extra) * scale).clamp(0.0, MAX_BOOST_DB)
        };
        let old_t = BoostTuning { attack_ms: 12.0, release_ms: 300.0, ceiling_lift_db: 0.0 };
        let settings = [3.0f32, 6.0, 9.0, 12.0];
        // (mode, lufs bucket) -> per setting (old gain sum, new gain sum, count)
        let mut table: std::collections::BTreeMap<(&str, &str), Vec<(f64, f64, usize)>> = Default::default();
        let render = |ch: &[Vec<f32>], rate: f32, pre: f32, amount: f32, t: BoostTuning| -> f32 {
            let mut b = LumiBoost::with_tuning(rate, t);
            b.set_amount(amount);
            b.amount = amount; // no glide in a measurement
            let mut lim = super::super::dsp::Limiter::new(rate);
            let out: Vec<f32> = (0..ch[0].len())
                .map(|i| {
                    let (bl, br) = b.process(ch[0][i] * pre, ch[1][i] * pre);
                    let (ol, or) = lim.process(bl, br);
                    (ol + or) * 0.5
                })
                .collect();
            rms_db(&out[out.len() / 4..])
        };
        let mut done = 0;
        for p in files.iter().step_by(step) {
            if done >= n_max {
                break;
            }
            let Some((rate, ch)) = lumisound_media::decode::planar(p, Some(40.0), Some(20.0)) else { continue };
            if ch.len() < 2 || ch[0].len() < rate as usize * 10 {
                continue;
            }
            let Some(lufs) = lumisound_media::analysis::integrated_lufs(rate, &ch[..2]) else { continue };
            let lufs = lufs as f32;
            let bucket = if lufs > -9.0 { "loud (> -9)" } else if lufs > -14.0 { "mid (-14..-9)" } else { "quiet (< -14)" };
            let mut line = format!("{lufs:>6.1} LUFS |");
            for (mode, pre) in [("RG on ", db((-18.0 - lufs).clamp(-20.0, 12.0))), ("RG off", 1.0)] {
                let base = render(&ch, rate as f32, pre, 0.0, TUNING);
                let row = table.entry((mode, bucket)).or_insert_with(|| vec![(0.0, 0.0, 0); settings.len()]);
                line += &format!(" {mode}:");
                for (k, &st) in settings.iter().enumerate() {
                    let (a_old, a_new) = if pre == 1.0 { (st, st) } else { (old_amount(st, lufs), boost_track_amount(st, Some(lufs))) };
                    let g_old = (render(&ch, rate as f32, pre, a_old, old_t) - base) as f64;
                    let g_new = (render(&ch, rate as f32, pre, a_new, TUNING) - base) as f64;
                    row[k].0 += g_old;
                    row[k].1 += g_new;
                    row[k].2 += 1;
                    line += &format!(" +{st}:{g_old:.1}->{g_new:.1}");
                }
                line += " |";
            }
            println!("{line} {}", p.file_name().unwrap().to_string_lossy().chars().take(30).collect::<String>());
            done += 1;
        }
        println!("\nAverage loudness gained by LumiBoost (dB), 1.x -> now:");
        for ((mode, bucket), row) in &table {
            let mut line = format!("{mode} {bucket:<14} n={:<3}|", row[0].2);
            for (k, &st) in settings.iter().enumerate() {
                let c = row[k].2.max(1) as f64;
                line += &format!(" +{st}: {:.1}->{:.1} |", row[k].0 / c, row[k].1 / c);
            }
            println!("{line}");
        }
        assert!(done > 0, "no decodable tracks");
    }

    /// Real tracks: `LUMI_BOOST_DIR=<dir> cargo test --release -p lumisound-core --lib boost::tests::real_tracks -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn real_tracks() {
        let Ok(dir) = std::env::var("LUMI_BOOST_DIR") else { return };
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let Some((rate, ch)) = lumisound_media::decode::planar(&e.path(), Some(45.0), Some(30.0)) else { continue };
            if ch.len() < 2 {
                continue;
            }
            let n = ch[0].len();
            let src: Vec<f32> = (0..n).map(|i| (ch[0][i] + ch[1][i]) * 0.5).collect();
            let peak = ch[0].iter().chain(&ch[1]).fold(0f32, |a, x| a.max(x.abs()));
            let mut line = format!("{:>5.1} dBFS rms, peak {:.2} |", rms_db(&src), peak);
            for route in [BoostRoute::Headphones, BoostRoute::Speaker] {
                for a in [1.0, 2.0, 3.5, 6.0, 9.0, 12.0] {
                    let mut b = LumiBoost::new(rate as f32);
                    b.set_route(route);
                    b.set_amount(a);
                    let out: Vec<f32> = (0..n).map(|i| { let (l, r) = b.process(ch[0][i], ch[1][i]); (l + r) * 0.5 }).collect();
                    line += &format!(" {:.1}", rms_db(&out[n / 3..]) - rms_db(&src[n / 3..]));
                }
                line += " |";
            }
            println!("{line} {}", e.file_name().to_string_lossy().chars().take(40).collect::<String>());
        }
    }
}
