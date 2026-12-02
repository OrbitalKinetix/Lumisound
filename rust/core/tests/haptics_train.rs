//! Music Haptics training (run by hand, ignored in CI):
//!
//!   LUMI_CLOUD_DIR=<dir of .lms / audio files> cargo test --release -p lumisound-core \
//!       --test haptics_train -- --ignored --nocapture --test-threads=1
//!
//! Scores the haptic analyzer against an independent reference on real
//! tracks and searches its settings (`haptics::Params`), training on half
//! of the tracks and reporting the other half.
//!
//! Reference (shares nothing with the analyzer but the idea of a beat):
//! - onsets: log-band spectral flux of a 1024-point STFT (40 log-spaced
//!   bands, 30 Hz–10 kHz) with mean+delta peak picking — what an ear-level
//!   onset detector hears, not the analyzer's three filter bands;
//! - beats: tempo from the flux autocorrelation, Ellis dynamic-programming
//!   beat tracking over the flux;
//! - an *audible beat* is a reference beat with a reference onset within
//!   ±40 ms (the beat is actually struck, not just implied).
//!
//! Metrics per track: share of audible beats felt (a transient within
//! ±40 ms, about where touch and sound stop feeling simultaneous), share of
//! transients on a reference onset (no stray buzz), transients per second.
//! LUMI_SEARCH=0 only evaluates the defaults (and the pre-beat-layer
//! analyzer for comparison).

use lumisound_core::haptics::{self, Features, HapticScore, Params};
use rustfft::{FftPlanner, num_complex::Complex};
use std::path::{Path, PathBuf};

const SR: f64 = haptics::RATE as f64;
const TOL: f64 = 0.04;

struct Track {
    name: String,
    feats: Features,
    ref_onsets: Vec<f64>,
    audible_beats: Vec<f64>,
}

/// Time of a reference frame: its centre (the window is 1024 samples, hop 220).
fn frame_time(f: usize) -> f64 {
    (f * 220 + 512) as f64 / SR
}

/// Reference onset strength at 10 ms frames.
fn ref_flux(pcm: &[i16]) -> Vec<f32> {
    let (nfft, hop) = (1024usize, 220usize);
    if pcm.len() < nfft {
        return vec![];
    }
    let win: Vec<f32> = (0..nfft).map(|i| (0.5 - 0.5 * (std::f64::consts::TAU * i as f64 / nfft as f64).cos()) as f32).collect();
    let fft = FftPlanner::<f32>::new().plan_fft_forward(nfft);
    // 40 log-spaced bands.
    let edges: Vec<usize> = (0..=40).map(|k| (30.0 * (10_000.0f64 / 30.0).powf(k as f64 / 40.0) / (SR / nfft as f64)).round() as usize).collect();
    let frames = (pcm.len() - nfft) / hop + 1;
    let mut prev = [0f32; 40];
    let mut out = Vec::with_capacity(frames);
    let mut buf = vec![Complex::new(0f32, 0f32); nfft];
    for f in 0..frames {
        for i in 0..nfft {
            buf[i] = Complex::new(pcm[f * hop + i] as f32 / 32768.0 * win[i], 0.0);
        }
        fft.process(&mut buf);
        let mut flux = 0f32;
        for k in 0..40 {
            let (a, b) = (edges[k].max(1), edges[k + 1].max(edges[k].max(1) + 1));
            let p: f32 = buf[a..b.min(nfft / 2)].iter().map(|c| c.norm_sqr()).sum::<f32>() / (b - a) as f32;
            let l = (1.0 + 1000.0 * p).ln();
            if f > 0 {
                flux += (l - prev[k]).max(0.0);
            }
            prev[k] = l;
        }
        out.push(flux / 40.0);
    }
    out
}

/// Peak picking: local max over ±30 ms, above the ±100 ms mean + delta.
fn ref_onsets(flux: &[f32]) -> Vec<f64> {
    let n = flux.len();
    let max = flux.iter().cloned().fold(0.0f32, f32::max);
    if max <= 0.0 {
        return vec![];
    }
    let x: Vec<f32> = flux.iter().map(|v| v / max).collect();
    let mut out = vec![];
    let mut last = 0usize;
    for i in 3..n.saturating_sub(3) {
        if x[i] < x[i - 3..=i + 3].iter().cloned().fold(0.0, f32::max) {
            continue;
        }
        let (a, z) = (i.saturating_sub(10), (i + 11).min(n));
        let mean = x[a..z].iter().sum::<f32>() / (z - a) as f32;
        if x[i] >= mean + 0.05 && (out.is_empty() || i - last >= 3) {
            out.push(frame_time(i));
            last = i;
        }
    }
    out
}

/// Ellis DP beat tracker over the reference flux (100 frames/s).
fn ref_beats(flux: &[f32]) -> Vec<f64> {
    let n = flux.len();
    if n < 600 {
        return vec![];
    }
    let mean = flux.iter().sum::<f32>() / n as f32;
    let sd = (flux.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / n as f32).sqrt().max(1e-9);
    let x: Vec<f32> = flux.iter().map(|v| (v - mean) / sd).collect();
    let (lo, hi) = (27usize, 120usize); // 222..50 BPM
    let ac = |lag: usize| x[..n - lag].iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f32>() / (n - lag) as f32;
    let mut best = (lo, f32::MIN);
    for lag in lo..=hi {
        let bpm = 6000.0 / lag as f32;
        let w = (-0.5 * ((bpm / 120.0).log2() / 1.0).powi(2)).exp();
        let v = ac(lag) * w;
        if v > best.1 {
            best = (lag, v);
        }
    }
    let period = best.0 as f32;
    let pos: Vec<f32> = flux.iter().map(|v| v / sd).collect();
    let w = (period / 8.0).ceil() as isize;
    let local: Vec<f32> = (0..n as isize)
        .map(|i| (-w..=w).filter(|k| (0..n as isize).contains(&(i + k))).map(|k| pos[(i + k) as usize] * (-0.5 * (k as f32 * 32.0 / period).powi(2)).exp()).sum())
        .collect();
    let (min_d, max_d) = ((period * 0.5).round() as usize, (period * 2.0).round() as usize);
    let mut cum = vec![0f32; n];
    let mut back = vec![usize::MAX; n];
    for t in 0..n {
        let mut b = (f32::MIN, usize::MAX);
        for d in min_d..=max_d.min(t) {
            if d == 0 {
                continue;
            }
            let v = cum[t - d] - 100.0 * (d as f32 / period).ln().powi(2);
            if v > b.0 {
                b = (v, t - d);
            }
        }
        cum[t] = local[t] + if b.1 != usize::MAX { b.0 } else { 0.0 };
        back[t] = b.1;
    }
    let maxima: Vec<usize> = (1..n - 1).filter(|&i| cum[i] > cum[i - 1] && cum[i] >= cum[i + 1]).collect();
    if maxima.is_empty() {
        return vec![];
    }
    let mut v: Vec<f32> = maxima.iter().map(|i| cum[*i]).collect();
    v.sort_by(|a, b| a.total_cmp(b));
    let med = v[v.len() / 2];
    let Some(&last) = maxima.iter().rev().find(|i| cum[**i] > 0.5 * med) else { return vec![] };
    let mut beats = vec![last];
    let mut b = last;
    while back[b] != usize::MAX {
        b = back[b];
        beats.push(b);
    }
    beats.reverse();
    beats.into_iter().map(frame_time).collect()
}

fn near(sorted: &[f64], t: f64, tol: f64) -> bool {
    let i = sorted.partition_point(|x| *x < t - tol);
    i < sorted.len() && sorted[i] <= t + tol
}

fn load(dir: &Path) -> Vec<Track> {
    let env = |k: &str, d: u64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
    let max_mb = env("LUMI_MAX_MB", 20) * 1_000_000;
    let limit = env("LUMI_SAMPLE", 200) as usize;
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() < max_mb))
        .collect();
    files.sort();
    files.truncate(limit);
    let mut out = vec![];
    for f in files {
        let Some(pcm) = lumisound_media::decode::mono_pcm(&f, haptics::RATE, None, None) else { continue };
        if pcm.len() < (SR * 20.0) as usize {
            continue;
        }
        let flux = ref_flux(&pcm);
        let onsets = ref_onsets(&flux);
        let beats = ref_beats(&flux);
        let audible: Vec<f64> = beats.into_iter().filter(|b| near(&onsets, *b, TOL)).collect();
        let name: String = f.file_name().unwrap().to_string_lossy().chars().skip(9).take(40).collect();
        out.push(Track { name, feats: Features::new(&pcm, SR), ref_onsets: onsets, audible_beats: audible });
    }
    out
}

/// A transient weaker than this is easy to miss on the Taptic Engine.
const FELT: f32 = 0.3;

#[derive(Clone, Copy, Default, Debug)]
struct Eval {
    /// Audible beats with any transient within ±40 ms.
    recall: f64,
    /// …with one strong enough to feel.
    felt: f64,
    precision: f64,
    rate: f64,
    /// Mean intensity on audible beats over mean intensity elsewhere.
    contrast: f64,
}

fn eval(t: &Track, s: &HapticScore) -> Eval {
    let tr: Vec<(f64, f32)> = s.events().iter().filter(|e| !e.continuous).map(|e| (e.time, e.intensity)).collect();
    let times: Vec<f64> = tr.iter().map(|x| x.0).collect();
    let strong: Vec<f64> = tr.iter().filter(|x| x.1 >= FELT).map(|x| x.0).collect();
    let nb = t.audible_beats.len();
    let share = |v: &[f64]| if nb == 0 { f64::NAN } else { t.audible_beats.iter().filter(|b| near(v, **b, TOL)).count() as f64 / nb as f64 };
    let precision = times.iter().filter(|e| near(&t.ref_onsets, **e, TOL)).count() as f64 / times.len().max(1) as f64;
    let (mut on, mut off) = ((0.0, 0usize), (0.0, 0usize));
    for (time, i) in &tr {
        if near(&t.audible_beats, *time, TOL) {
            on = (on.0 + *i as f64, on.1 + 1);
        } else {
            off = (off.0 + *i as f64, off.1 + 1);
        }
    }
    let contrast = if on.1 == 0 || off.1 == 0 { f64::NAN } else { (on.0 / on.1 as f64) / (off.0 / off.1 as f64).max(1e-6) };
    Eval { recall: share(&times), felt: share(&strong), precision, rate: times.len() as f64 / s.stats().duration.max(1.0), contrast }
}

fn pct(mut v: Vec<f64>, p: f64) -> f64 {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f64 * p).round() as usize]
}

fn mean(v: impl Iterator<Item = f64>) -> f64 {
    let v: Vec<f64> = v.filter(|x| x.is_finite()).collect();
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

struct Summary {
    mean_recall: f64,
    mean_felt: f64,
    p25_felt: f64,
    med_prec: f64,
    med_rate: f64,
    contrast: f64,
    objective: f64,
}

fn summarize(tracks: &[&Track], p: &Params) -> (Summary, Vec<Eval>) {
    let evals: Vec<Eval> = tracks.iter().map(|t| eval(t, &t.feats.score(p))).collect();
    let mean_recall = mean(evals.iter().map(|e| e.recall));
    let mean_felt = mean(evals.iter().map(|e| e.felt));
    let p25_felt = pct(evals.iter().map(|e| e.felt).collect(), 0.25);
    let med_prec = pct(evals.iter().map(|e| e.precision).collect(), 0.5);
    let med_rate = pct(evals.iter().map(|e| e.rate).collect(), 0.5);
    let contrast = pct(evals.iter().map(|e| e.contrast).collect(), 0.5);
    // Felt beats first, the weakest tracks count extra, beats standing out
    // from the rest helps; stray buzz and density are constraints.
    let objective = mean_felt + 0.5 * p25_felt + 0.3 * (contrast - 1.0).clamp(0.0, 0.5) - 3.0 * (0.785 - med_prec).max(0.0) - 0.2 * (med_rate - 8.0).max(0.0);
    (Summary { mean_recall, mean_felt, p25_felt, med_prec, med_rate, contrast, objective }, evals)
}

fn line(tag: &str, s: &Summary) {
    eprintln!(
        "{tag:<22} beats hit {:5.1}% | felt mean {:5.1}% p25 {:5.1}% | beat/offbeat {:4.2}x | on-onset {:5.1}% | {:4.1}/s | obj {:.4}",
        s.mean_recall * 100.0,
        s.mean_felt * 100.0,
        s.p25_felt * 100.0,
        s.contrast,
        s.med_prec * 100.0,
        s.med_rate,
        s.objective
    );
}

/// One knob of the search: name, candidates, setter.
type Knob = (&'static str, Vec<f64>, fn(&mut Params, f64));

fn knobs() -> Vec<Knob> {
    vec![
        ("spread_k", vec![0.12, 0.18, 0.22, 0.28, 0.35], |p, v| p.spread_k = v as f32),
        ("floor_low", vec![1.5, 2.0, 2.5, 3.0], |p, v| p.floor_db[0] = v as f32),
        ("floor_mid", vec![1.5, 2.0, 2.5, 3.0], |p, v| p.floor_db[1] = v as f32),
        ("floor_high", vec![2.5, 3.5, 4.5], |p, v| p.floor_db[2] = v as f32),
        ("level_below_p50", vec![6.0, 10.0, 14.0, 20.0], |p, v| p.level_below_p50 = v as f32),
        ("mix_rel_db", vec![20.0, 26.0, 32.0, 40.0], |p, v| p.mix_rel_db = v as f32),
        ("leak_db", vec![8.0, 12.0, 16.0, 24.0], |p, v| p.leak_db = v as f32),
        ("min_gap_low", vec![16.0, 22.0, 28.0], |p, v| p.min_gap[0] = v as usize),
        ("min_gap_mid", vec![14.0, 18.0, 24.0], |p, v| p.min_gap[1] = v as usize),
        ("tightness", vec![50.0, 100.0, 200.0, 400.0], |p, v| p.tightness = v as f32),
        ("recover_db", vec![0.5, 0.75, 1.0, 1.5, 2.0], |p, v| p.recover_db = v as f32),
        ("recover_win", vec![6.0, 8.0, 10.0, 12.0], |p, v| p.recover_win = v as usize),
        ("fill", vec![0.0, 0.3], |p, v| p.fill = v as f32),
        ("fill_conf", vec![0.4, 0.55, 0.7], |p, v| p.fill_conf = v as f32),
        ("max_per_sec", vec![10.0, 12.0], |p, v| p.max_per_sec = v as usize),
    ]
}

#[test]
#[ignore]
fn train_haptics() {
    let dir = std::env::var("LUMI_CLOUD_DIR").expect("LUMI_CLOUD_DIR");
    let t0 = std::time::Instant::now();
    let tracks = load(Path::new(&dir));
    eprintln!("{} tracks loaded in {:.0}s", tracks.len(), t0.elapsed().as_secs_f64());
    assert!(tracks.len() >= 10, "need at least 10 tracks");
    let train: Vec<&Track> = tracks.iter().step_by(2).collect();
    let test: Vec<&Track> = tracks.iter().skip(1).step_by(2).collect();
    let all: Vec<&Track> = tracks.iter().collect();

    let legacy = Params::legacy();
    let defaults = Params::default();
    line("legacy (all)", &summarize(&all, &legacy).0);
    line("defaults (all)", &summarize(&all, &defaults).0);

    let mut best = defaults.clone();
    if std::env::var("LUMI_SEARCH").map_or(true, |v| v != "0") {
        // Coordinate descent on the training half.
        let mut best_obj = summarize(&train, &best).0.objective;
        for round in 0..3 {
            let mut changed = false;
            for (name, cands, set) in knobs() {
                for v in cands {
                    let mut p = best.clone();
                    set(&mut p, v);
                    if p == best {
                        continue;
                    }
                    let s = summarize(&train, &p).0;
                    if s.objective > best_obj + 0.002 {
                        best_obj = s.objective;
                        best = p;
                        changed = true;
                        eprintln!("round {round}: {name} = {v} -> train objective {best_obj:.4}");
                    }
                }
            }
            if !changed {
                break;
            }
        }
        eprintln!("\nbest: {best:?}\n");
        line("legacy (train)", &summarize(&train, &legacy).0);
        line("best (train)", &summarize(&train, &best).0);
        line("legacy (held-out)", &summarize(&test, &legacy).0);
        line("defaults (held-out)", &summarize(&test, &defaults).0);
        line("best (held-out)", &summarize(&test, &best).0);
    }

    // Per-track view under the chosen settings (worst first).
    let (_, ev_old) = summarize(&all, &legacy);
    let (_, ev_new) = summarize(&all, &best);
    let mut rows: Vec<(usize, f64)> = ev_new.iter().enumerate().map(|(i, e)| (i, e.felt)).filter(|r| r.1.is_finite()).collect();
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    eprintln!("\n{:<40} {:>6} {:>6} {:>6} {:>6} {:>5} {:>5} {:>6} {:>5}", "track (worst felt first)", "old%", "new%", "onset%", "/s", "bpm", "conf", "recov", "fills");
    for (i, _) in rows.iter().take(25) {
        let s = tracks[*i].feats.score(&best).stats();
        eprintln!(
            "{:<40} {:>5.0}% {:>5.0}% {:>5.0}% {:>6.1} {:>5.0} {:>5.2} {:>6} {:>5}",
            tracks[*i].name,
            ev_old[*i].felt * 100.0,
            ev_new[*i].felt * 100.0,
            ev_new[*i].precision * 100.0,
            ev_new[*i].rate,
            s.bpm,
            s.beat_confidence,
            s.recovered_hits,
            s.pulse_fills
        );
    }
}

/// Hand-picked sets compared on every split (LUMI_SEARCH=0 shows only these).
fn candidates() -> Vec<(&'static str, Params)> {
    let d = Params::default();
    let single: Vec<(&'static str, Params)> = vec![
        ("+tightness 400", Params { tightness: 400.0, ..d.clone() }),
        ("+recover_win 8", Params { recover_win: 8, ..d.clone() }),
        ("+low floor 3", Params { floor_db: [3.0, 2.5, 3.5], ..d.clone() }),
        ("+mid floor 2", Params { floor_db: [2.5, 2.0, 3.5], ..d.clone() }),
        ("+level 10", Params { level_below_p50: 10.0, ..d.clone() }),
        ("+leak 24", Params { leak_db: 24.0, ..d.clone() }),
        ("+offbeat 1.0", Params { offbeat: 1.0, ..d.clone() }),
        ("+offbeat 0.75", Params { offbeat: 0.75, ..d.clone() }),
        ("+beat_floor 0.4", Params { beat_floor: 0.4, ..d.clone() }),
        ("+recover_db 1.5", Params { recover_db: 1.5, ..d.clone() }),
        ("+fill 0", Params { fill: 0.0, ..d.clone() }),
    ];
    if std::env::var("LUMI_SINGLE").is_ok() {
        return single;
    }
    if std::env::var("LUMI_TEMPO").is_ok() {
        return vec![("global tempo only", Params { local_tempo: false, ..d.clone() }), ("local tempo (default)", d.clone())];
    }
    let mid = Params { floor_db: [2.5, 2.0, 3.5], level_below_p50: 10.0, leak_db: 24.0, tightness: 400.0, recover_win: 8, ..d.clone() };
    vec![
        ("no offbeat softening", Params { offbeat: 1.0, ..d.clone() }),
        ("middle", mid.clone()),
        ("middle spread .22", Params { spread_k: 0.22, ..mid.clone() }),
        ("middle mix_rel 20", Params { mix_rel_db: 20.0, ..mid.clone() }),
        ("middle low floor 3", Params { floor_db: [3.0, 2.0, 3.5], ..mid.clone() }),
        ("middle no fills", Params { fill: 0.0, ..mid.clone() }),
        ("searched (run 1)", Params { spread_k: 0.12, floor_db: [3.0, 2.0, 2.5], level_below_p50: 14.0, mix_rel_db: 20.0, leak_db: 24.0, tightness: 400.0, recover_win: 8, ..d }),
    ]
}

#[test]
#[ignore]
fn compare_candidates() {
    let dir = std::env::var("LUMI_CLOUD_DIR").expect("LUMI_CLOUD_DIR");
    let tracks = load(Path::new(&dir));
    let train: Vec<&Track> = tracks.iter().step_by(2).collect();
    let test: Vec<&Track> = tracks.iter().skip(1).step_by(2).collect();
    line("legacy (held-out)", &summarize(&test, &Params::legacy()).0);
    line("defaults (held-out)", &summarize(&test, &Params::default()).0);
    for (name, p) in candidates() {
        eprintln!("-- {name}");
        line("   train", &summarize(&train, &p).0);
        line("   held-out", &summarize(&test, &p).0);
    }
}
