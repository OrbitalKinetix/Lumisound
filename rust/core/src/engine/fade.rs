//! Crossfade styles: how the outgoing and incoming tracks' gains move across
//! the overlap. Each style is a pair of curves over the fade's progress
//! `t` (0 → 1); the mixer, the tvOS player and the AVAudioEngine fallback all
//! read them from here so a style sounds the same everywhere.
//!
//! "Power" below is `out² + in²`, the combined loudness of two unrelated
//! songs (1 = steady). Two copies of the same audio add in amplitude instead,
//! which is why Linear exists.

use std::f32::consts::FRAC_PI_2;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Default, Hash)]
pub enum FadeCurve {
    /// Straight lines: steady amplitude, ~3 dB softer in the middle.
    Linear,
    /// Quarter sine/cosine: steady loudness the whole way.
    #[default]
    EqualPower,
    /// Equal power on an eased clock: gentle start and finish, quicker middle.
    SCurve,
    /// Each track plays alone longer; they trade places in the middle third.
    QuickSwap,
    /// The incoming track comes up fully before the outgoing one leaves:
    /// both at full level through the middle (a fuller, DJ-style overlap).
    Overlap,
    /// The outgoing track fades away first, then the next one fades in:
    /// a short breath between songs.
    OutThenIn,
    /// The incoming track swells up slowly under the outgoing one.
    Swell,
}

#[inline]
fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

#[inline]
fn up(x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * FRAC_PI_2).sin()
}

#[inline]
fn down(x: f32) -> f32 {
    (x.clamp(0.0, 1.0) * FRAC_PI_2).cos()
}

impl FadeCurve {
    pub const ALL: [FadeCurve; 7] =
        [Self::EqualPower, Self::Linear, Self::SCurve, Self::QuickSwap, Self::Overlap, Self::OutThenIn, Self::Swell];

    /// Incoming track's gain at progress `t`.
    #[inline]
    pub fn incoming(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EqualPower => up(t),
            Self::SCurve => up(smooth(t)),
            Self::QuickSwap => up(smooth((t - 0.35) / 0.3)),
            Self::Overlap => up(t / 0.6),
            Self::OutThenIn => up((t - 0.4) / 0.6),
            Self::Swell => {
                let s = up(t);
                s * s
            }
        }
    }

    /// Outgoing track's gain at progress `t`.
    #[inline]
    pub fn outgoing(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => 1.0 - t,
            Self::EqualPower | Self::Swell => down(t),
            Self::SCurve => down(smooth(t)),
            Self::QuickSwap => down(smooth((t - 0.35) / 0.3)),
            Self::Overlap => down((t - 0.4) / 0.6),
            Self::OutThenIn => down(t / 0.6),
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Linear => "linear",
            Self::EqualPower => "equalPower",
            Self::SCurve => "sCurve",
            Self::QuickSwap => "quickSwap",
            Self::Overlap => "overlap",
            Self::OutThenIn => "outThenIn",
            Self::Swell => "swell",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EqualPower => "Equal power",
            Self::SCurve => "Smooth S",
            Self::QuickSwap => "Quick swap",
            Self::Overlap => "Overlap",
            Self::OutThenIn => "Out, then in",
            Self::Swell => "Swell",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Self::Linear => "Straight fade; dips slightly in the middle.",
            Self::EqualPower => "Steady loudness through the whole fade.",
            Self::SCurve => "Steady loudness, eases in and out, quicker in the middle.",
            Self::QuickSwap => "Each song plays alone longer, then they trade places fast.",
            Self::Overlap => "The next song comes up fully before this one leaves.",
            Self::OutThenIn => "This song fades away first, then the next fades in.",
            Self::Swell => "The next song swells up slowly underneath.",
        }
    }

    pub fn from_name(name: &str) -> Self {
        Self::ALL.into_iter().find(|c| c.name().eq_ignore_ascii_case(name)).unwrap_or_default()
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FadeCurveInfo {
    pub curve: FadeCurve,
    /// Stored setting value (`audio.fadeStyle`).
    pub name: String,
    pub title: String,
    pub subtitle: String,
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq)]
pub struct FadeGains {
    pub outgoing: f32,
    pub incoming: f32,
}

/// Every style, in picker order.
#[uniffi::export]
pub fn fade_curve_options() -> Vec<FadeCurveInfo> {
    FadeCurve::ALL
        .into_iter()
        .map(|c| FadeCurveInfo { curve: c, name: c.name().into(), title: c.title().into(), subtitle: c.subtitle().into() })
        .collect()
}

/// A stored style name (unknown or empty = Equal power).
#[uniffi::export]
pub fn fade_curve_from_name(name: String) -> FadeCurve {
    FadeCurve::from_name(&name)
}

#[uniffi::export]
pub fn fade_curve_name(curve: FadeCurve) -> String {
    curve.name().into()
}

/// Both gains at `progress` (0…1), for players that ramp volumes themselves.
#[uniffi::export]
pub fn crossfade_gains(curve: FadeCurve, progress: f32) -> FadeGains {
    FadeGains { outgoing: curve.outgoing(progress), incoming: curve.incoming(progress) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep(c: FadeCurve) -> Vec<(f32, f32, f32)> {
        (0..=1000).map(|i| i as f32 / 1000.0).map(|t| (t, c.outgoing(t), c.incoming(t))).collect()
    }

    #[test]
    fn every_style_starts_on_the_old_song_and_ends_on_the_new_one() {
        for c in FadeCurve::ALL {
            assert!((c.outgoing(0.0) - 1.0).abs() < 1e-6 && c.incoming(0.0).abs() < 1e-6, "{c:?} start");
            assert!(c.outgoing(1.0).abs() < 1e-6 && (c.incoming(1.0) - 1.0).abs() < 1e-6, "{c:?} end");
            assert_eq!(FadeCurve::from_name(c.name()), c);
        }
        assert_eq!(FadeCurve::from_name("bogus"), FadeCurve::EqualPower);
    }

    #[test]
    fn gains_move_one_way_and_never_jump() {
        for c in FadeCurve::ALL {
            let s = sweep(c);
            for w in s.windows(2) {
                let ((_, o0, i0), (_, o1, i1)) = (w[0], w[1]);
                assert!(o1 <= o0 + 1e-6 && i1 >= i0 - 1e-6, "{c:?} not monotonic");
                // 1/1000 of the fade (48 samples of a 1 s fade at 48 kHz): no step jumps.
                assert!((o1 - o0).abs() < 0.01 && (i1 - i0).abs() < 0.01, "{c:?} jumps");
            }
        }
    }

    #[test]
    fn loudness_stays_where_each_style_says() {
        let power = |c: FadeCurve| sweep(c).iter().map(|(_, o, i)| o * o + i * i).fold((f32::MAX, 0f32), |(lo, hi), p| (lo.min(p), hi.max(p)));
        for c in [FadeCurve::EqualPower, FadeCurve::SCurve, FadeCurve::QuickSwap] {
            let (lo, hi) = power(c);
            assert!(lo > 0.999 && hi < 1.001, "{c:?} {lo}..{hi}");
        }
        let (lo, _) = power(FadeCurve::Linear);
        assert!((lo - 0.5).abs() < 0.01);
        let (lo, hi) = power(FadeCurve::Overlap);
        assert!(lo > 0.999 && hi <= 2.0 + 1e-4, "overlap {lo}..{hi}");
        let (lo, hi) = power(FadeCurve::OutThenIn);
        assert!(lo > 0.12 && lo < 0.2 && hi < 1.001, "out-then-in {lo}..{hi}");
        let (lo, hi) = power(FadeCurve::Swell);
        assert!(lo > 0.6 && hi < 1.001, "swell {lo}..{hi}");
    }

    #[test]
    fn styles_differ_where_they_should() {
        // Quick swap: each song alone for the first/last third.
        assert!(FadeCurve::QuickSwap.incoming(0.3).abs() < 1e-6 && (FadeCurve::QuickSwap.outgoing(0.3) - 1.0).abs() < 1e-6);
        assert!(FadeCurve::QuickSwap.outgoing(0.7).abs() < 1e-6 && (FadeCurve::QuickSwap.incoming(0.7) - 1.0).abs() < 1e-6);
        // Overlap: both at full level at the midpoint.
        assert!(FadeCurve::Overlap.incoming(0.5) > 0.96 && FadeCurve::Overlap.outgoing(0.5) > 0.96);
        // Swell: the new song is still quiet a third of the way in.
        assert!(FadeCurve::Swell.incoming(0.33) < FadeCurve::EqualPower.incoming(0.33) * 0.6);
    }
}
