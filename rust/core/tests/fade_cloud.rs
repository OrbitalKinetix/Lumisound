//! Every crossfade style through the real engine (`crossfade_to` + offline render).
//!
//!   cargo test --release -p lumisound-core --test fade_cloud -- --nocapture --test-threads=1
//!   LUMI_CLOUD_DIR=<dir of .lms copies> (searched recursively) adds real track pairs;
//!   LUMI_FADE_PAIRS (default 6) sets how many.
//!
//! Checks per style: no clipping, non-finite samples or underruns through the
//! fade; on steady tones the level stays where the style says (no hole on the
//! steady styles, the intended dip on "Out, then in", a bounded bump on
//! "Overlap"); on real songs the fade's level follows what the style's curves
//! predict from each song on its own; the incoming track plays at full level
//! afterwards.

use lumisound_core::engine::fade::FadeCurve;
use lumisound_core::engine::{AudioEngine, EngineListener};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

struct Quiet;
impl EngineListener for Quiet {
    fn on_track_ended(&self, _: u64) {}
    fn on_track_started(&self, _: u64) {}
    fn on_track_failed(&self, _: u64) {}
}

const CHUNK: usize = 256;
const FADE: f64 = 4.0;

fn write_wav(path: &Path, secs: f64, f: impl Fn(f64) -> f64) {
    let rate = 48_000u32;
    let n = (secs * rate as f64) as u32;
    let mut b = Vec::with_capacity(44 + n as usize * 4);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n * 4).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(n * 4).to_le_bytes());
    for i in 0..n {
        let v = (f(i as f64 / rate as f64).clamp(-1.0, 1.0) * 30000.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

struct Outcome {
    /// 50 ms RMS windows through the fade, relative to the median of the
    /// second before it (outgoing) and after it (incoming), whichever is louder.
    min_ratio: f64,
    max_ratio: f64,
    clipped: usize,
    nonfinite: usize,
    underruns: u64,
    /// Level of the second after the fade relative to the incoming track's own level.
    after_ratio: f64,
    /// Per 50 ms window, the fade's level against the level predicted from
    /// each song on its own and the style's curves (dB): median and 90th
    /// percentile of |error|. This is what holds on real songs, whose own
    /// level moves through the fade.
    err_med_db: f64,
    err_p90_db: f64,
    /// Median |dB| between the second after the fade and song b alone.
    after_err_db: f64,
}

fn rms(v: &[f32]) -> f64 {
    (v.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / v.len().max(1) as f64).sqrt()
}

/// `secs` of one song alone from `from`, as mono 50 ms window levels.
fn solo_windows(path: &str, from: f64, secs: f64) -> (Vec<f64>, f64) {
    let e = AudioEngine::new(Arc::new(Quiet));
    e.load(path.into(), from, 0.0).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    e.play();
    let rate = e.output_rate() as f64;
    let mut s: Vec<f32> = Vec::new();
    for _ in 0..((secs * rate) as usize / CHUNK + 1) {
        s.extend(e.render_offline(CHUNK));
        std::thread::sleep(Duration::from_micros(500));
    }
    let mono: Vec<f32> = s.chunks(2).map(|c| (c[0] + c[1]) * 0.5).collect();
    let w = (rate * 0.05) as usize;
    (mono.chunks(w).filter(|c| c.len() == w).map(rms).collect(), rate)
}

fn run(a: &str, b: &str, a_from: f64, b_from: f64, curve: FadeCurve) -> Outcome {
    let e = AudioEngine::new(Arc::new(Quiet));
    e.load(a.into(), a_from, 0.0).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    e.play();
    let rate = e.output_rate() as f64;
    let mut out: Vec<f32> = Vec::new();
    // 2 s of the outgoing track alone.
    for _ in 0..((2.0 * rate) as usize / CHUNK) {
        out.extend(e.render_offline(CHUNK));
        std::thread::sleep(Duration::from_micros(500));
    }
    let fade_at = out.len() / 2;
    e.crossfade_to(b.into(), FADE, b_from, 0.0, curve, 1.0).unwrap();
    std::thread::sleep(Duration::from_millis(250));
    for _ in 0..(((FADE + 2.0) * rate) as usize / CHUNK) {
        out.extend(e.render_offline(CHUNK));
        std::thread::sleep(Duration::from_micros(500));
    }
    let frames = out.len() / 2;
    let mono: Vec<f32> = (0..frames).map(|i| (out[2 * i] + out[2 * i + 1]) * 0.5).collect();
    let sec = rate as usize;
    let fade_end = fade_at + (FADE * rate) as usize;
    let before = rms(&mono[fade_at.saturating_sub(sec)..fade_at]);
    let after = rms(&mono[(fade_end + sec / 4).min(frames)..(fade_end + sec + sec / 4).min(frames)]);
    let reference = before.max(after).max(1e-6);
    let w = (rate * 0.05) as usize;
    let windows: Vec<f64> = mono[fade_at..fade_end.min(frames)].chunks(w).filter(|c| c.len() == w).map(rms).collect();
    // Prediction from each song alone over the same stretch.
    let (sa, _) = solo_windows(a, a_from + fade_at as f64 / rate, FADE);
    // Song b alone covers the fade and the second after it.
    let (sb_all, _) = solo_windows(b, b_from, FADE + 1.5);
    let sb: Vec<f64> = sb_all.clone();
    let n = windows.len().min(sa.len()).min(sb.len());
    let mut errs: Vec<f64> = (0..n)
        .filter_map(|k| {
            let t = ((k as f64 + 0.5) * w as f64 / (FADE * rate)) as f32;
            let (o, i) = (curve.outgoing(t) as f64, curve.incoming(t) as f64);
            let pred = ((o * sa[k]).powi(2) + (i * sb[k]).powi(2)).sqrt();
            // Skip near-silence (a gap in a song says nothing about the curve).
            (pred > reference * 0.03 && windows[k] > 1e-6).then(|| (20.0 * (windows[k] / pred).log10()).abs())
        })
        .collect();
    errs.sort_by(|x, y| x.total_cmp(y));
    let pct = |q: f64| errs.get(((errs.len() as f64 * q) as usize).min(errs.len().saturating_sub(1))).copied().unwrap_or(f64::MAX);
    let (err_med_db, err_p90_db) = (pct(0.5), pct(0.9));
    // After the fade: the output against song b alone at the same moments.
    let nf = (FADE * rate) as usize / w;
    let tail: Vec<f32> = mono[fade_end.min(frames)..].to_vec();
    let mut after_errs: Vec<f64> = tail
        .chunks(w)
        .filter(|c| c.len() == w)
        .map(rms)
        .zip(sb_all.iter().skip(nf))
        .filter(|(o, b)| **b > 1e-5 && *o > 1e-6)
        .map(|(o, b)| (20.0 * (o / b).log10()).abs())
        .collect();
    after_errs.sort_by(|x, y| x.total_cmp(y));
    let after_err_db = after_errs.get(after_errs.len() / 2).copied().unwrap_or(f64::MAX);
    // The incoming track alone, from the same point, for its own level.
    let solo = {
        let e2 = AudioEngine::new(Arc::new(Quiet));
        e2.load(b.into(), b_from + FADE + 0.25, 0.0).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        e2.play();
        let mut s = Vec::new();
        for _ in 0..(sec / CHUNK) {
            s.extend(e2.render_offline(CHUNK));
            std::thread::sleep(Duration::from_micros(500));
        }
        rms(&s)
    };
    Outcome {
        min_ratio: windows.iter().cloned().fold(f64::MAX, f64::min) / reference,
        max_ratio: windows.iter().cloned().fold(0.0, f64::max) / reference,
        clipped: out.iter().filter(|v| v.abs() > 1.0).count(),
        nonfinite: out.iter().filter(|v| !v.is_finite()).count(),
        underruns: e.health().underrun_events,
        after_ratio: after / solo.max(1e-6),
        err_med_db,
        err_p90_db,
        after_err_db,
    }
}

/// What each style may do to the level through the fade (min, max ratio).
fn bounds(c: FadeCurve, real: bool) -> (f64, f64) {
    // Real songs aren't steady: a quiet bar inside the fade reads as a dip.
    let slack = if real { 0.45 } else { 1.0 };
    match c {
        FadeCurve::OutThenIn => (0.15 * slack, 1.35),
        FadeCurve::Linear | FadeCurve::Swell => (0.5 * slack, 1.35),
        FadeCurve::Overlap => (0.6 * slack, 1.9),
        _ => (0.6 * slack, 1.35),
    }
}

fn check(name: &str, a: &str, b: &str, a_from: f64, b_from: f64, real: bool) -> Vec<String> {
    let mut fails = vec![];
    for c in FadeCurve::ALL {
        let o = run(a, b, a_from, b_from, c);
        let (lo, hi) = bounds(c, real);
        // Steady tones: the level itself must stay in the style's range. Real
        // songs: the engine must follow the style's curves (two songs can
        // reinforce or cancel by up to ~3 dB in places, hence the p90 slack).
        // Overlap keeps both songs at full level, so the master limiter (rightly)
        // holds the sum below full scale and correlation swings are largest.
        let (med, p90) = if c == FadeCurve::Overlap { (2.5, 4.5) } else { (1.0, 3.0) };
        let level_ok = if real { o.err_med_db <= med && o.err_p90_db <= p90 } else { o.min_ratio >= lo && o.max_ratio <= hi };
        let after_ok = if real { o.after_err_db <= 1.0 } else { (0.8..1.25).contains(&o.after_ratio) };
        let ok = o.clipped + o.nonfinite == 0 && o.underruns == 0 && level_ok && after_ok;
        eprintln!(
            "{name:<34} {:<11} level {:.2}..{:.2} (tones allow {:.2}..{:.2}) curve err med {:.2} p90 {:.2} dB after {:.2} ({:.2} dB off b alone) clip {} underruns {}  {}",
            format!("{c:?}"),
            o.min_ratio,
            o.max_ratio,
            lo,
            hi,
            o.err_med_db,
            o.err_p90_db,
            o.after_ratio,
            o.after_err_db,
            o.clipped + o.nonfinite,
            o.underruns,
            if ok { "PASS" } else { "FAIL" }
        );
        if !ok {
            fails.push(format!("{name} {c:?}"));
        }
    }
    fails
}

#[test]
fn every_style_on_steady_tones() {
    let dir = std::env::temp_dir().join(format!("fade-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (a, b) = (dir.join("a.wav"), dir.join("b.wav"));
    // Unrelated material (different pitches) at the same level.
    write_wav(&a, 20.0, |t| 0.3 * (std::f64::consts::TAU * 220.0 * t).sin() + 0.2 * (std::f64::consts::TAU * 331.0 * t).sin());
    write_wav(&b, 20.0, |t| 0.3 * (std::f64::consts::TAU * 293.0 * t).sin() + 0.2 * (std::f64::consts::TAU * 415.0 * t).sin());
    let fails = check("tones", &a.to_string_lossy(), &b.to_string_lossy(), 2.0, 2.0, false);
    let _ = std::fs::remove_dir_all(&dir);
    assert!(fails.is_empty(), "{fails:?}");
}

#[test]
fn every_style_on_cloud_pairs() {
    let Ok(dir) = std::env::var("LUMI_CLOUD_DIR") else {
        eprintln!("LUMI_CLOUD_DIR not set; skipping");
        return;
    };
    let pairs: usize = std::env::var("LUMI_FADE_PAIRS").ok().and_then(|v| v.parse().ok()).unwrap_or(6);
    let mut files = vec![];
    let mut stack = vec![PathBuf::from(dir)];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) {
                stack.push(p);
            } else if p.extension().is_some_and(|x| x == "lms") {
                files.push(p);
            }
        }
    }
    files.sort();
    let step = (files.len() / (pairs * 2).max(1)).max(1);
    let pick: Vec<PathBuf> = files.iter().step_by(step).take(pairs * 2).cloned().collect();
    let mut fails = vec![];
    for pair in pick.chunks(2).filter(|c| c.len() == 2) {
        let name = pair[0].file_name().unwrap().to_string_lossy().chars().take(16).collect::<String>()
            + " > "
            + &pair[1].file_name().unwrap().to_string_lossy().chars().take(16).collect::<String>();
        // Mid-song on both sides, where real crossfades overlap full mixes.
        fails.extend(check(&name, &pair[0].to_string_lossy(), &pair[1].to_string_lossy(), 60.0, 45.0, true));
    }
    assert!(fails.is_empty(), "{fails:?}");
}
