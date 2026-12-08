//! Song Insights: tempo, key, loudness, dynamic range, an energy curve
//! and a real-quality check.
//!
//! The quality check looks at what the file really holds rather than what
//! it says it is. Lossy encoders throw away the highest frequencies above
//! a cut-off that depends on the bitrate (about 16 kHz at 128 kbps MP3,
//! 19–20 kHz at 256–320 kbps), leaving a steep "wall" in the spectrum. A
//! FLAC / WAV / ALAC with such a wall was made from a lossy file: no more
//! quality than that file. Measured on three 15 s slices at the file's
//! own sample rate; the energy curve and loudness range on the whole song
//! at 11.025 kHz. Cached per file.

use crate::store;
use lumisound_media::decode;
use rustfft::{FftPlanner, num_complex::Complex32};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

const NS: &str = "insights_v1";
const FFT: usize = 4096;
const CURVE_POINTS: usize = 48;

#[derive(uniffi::Enum, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum QualityKind {
    /// Full band, lossless container.
    Lossless,
    /// Lossy, but at a high bitrate (cut-off ≥ 19 kHz or Opus).
    HighLossy,
    /// Lossy at a normal bitrate (16–19 kHz).
    Lossy,
    /// Lossy at a low bitrate (under 16 kHz).
    Low,
    /// A lossless container holding audio that was lossy before.
    Upscaled,
    Unknown,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct QualityVerdict {
    pub kind: QualityKind,
    /// "True lossless", "Made from a ~128 kbps file", …
    pub headline: String,
    pub detail: String,
    /// The bitrate the audio really has (estimated from the cut-off).
    pub effective_kbps: Option<u32>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SongInsights {
    pub duration: f64,
    pub bpm: Option<f64>,
    pub key: Option<String>,
    pub camelot: Option<String>,
    /// Integrated loudness (LUFS) of the measured slices.
    pub lufs: Option<f64>,
    /// Highest sample peak (dBFS).
    pub peak_db: Option<f64>,
    /// Loudness range: the spread between quiet and loud parts (dB).
    pub loudness_range_db: Option<f64>,
    /// 0..1 energy over the song, 48 points.
    pub energy_curve: Vec<f32>,
    /// Where the high frequencies stop (Hz); None = full band.
    pub cutoff_hz: Option<f64>,
    pub codec: String,
    pub sample_rate: u32,
    pub channels: u32,
    /// The file's own bitrate (from its size), kbps.
    pub file_kbps: u32,
    pub quality: QualityVerdict,
}

fn codec_of(path: &str) -> String {
    let info = crate::lock::lms_info(path.to_string());
    if info.version == 3 && !info.codec.is_empty() {
        return info.codec;
    }
    let p = path.to_lowercase();
    let p = p.strip_suffix(".lms").unwrap_or(&p);
    match p.rsplit('.').next().unwrap_or("") {
        "flac" => "flac",
        "wav" | "aif" | "aiff" => "pcm",
        "mp3" => "mp3",
        "opus" | "webm" => "opus",
        "ogg" | "oga" => "vorbis",
        "m4a" | "mp4" | "aac" | "caf" => "aac",
        "alac" => "alac",
        other => other,
    }
    .to_string()
}

fn lossless_codec(c: &str) -> bool {
    matches!(c, "flac" | "pcm" | "alac" | "wav")
}

/// Average power spectrum (dB) of `mono` at `rate`, loud frames only.
fn spectrum(mono: &[f32]) -> Option<Vec<f64>> {
    if mono.len() < FFT * 4 {
        return None;
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT);
    let win: Vec<f32> = (0..FFT).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FFT as f32).cos()).collect();
    let mut acc = vec![0.0f64; FFT / 2];
    let mut used = 0;
    let mut buf = vec![Complex32::new(0.0, 0.0); FFT];
    let mut i = 0;
    while i + FFT <= mono.len() {
        let s = &mono[i..i + FFT];
        let rms = (s.iter().map(|x| x * x).sum::<f32>() / FFT as f32).sqrt();
        if rms > 0.01 {
            for k in 0..FFT {
                buf[k] = Complex32::new(s[k] * win[k], 0.0);
            }
            fft.process(&mut buf);
            for k in 0..FFT / 2 {
                acc[k] += buf[k].norm_sqr() as f64;
            }
            used += 1;
        }
        i += FFT;
    }
    (used >= 8).then(|| acc.iter().map(|p| 10.0 * (p / used as f64 + 1e-20).log10()).collect())
}

/// Where a steep drop in the spectrum is (Hz), if any.
pub fn find_cutoff(spec_db: &[f64], rate: u32) -> Option<f64> {
    let hz = |k: usize| k as f64 * rate as f64 / FFT as f64;
    let bin = |f: f64| ((f * FFT as f64 / rate as f64) as usize).min(spec_db.len() - 1);
    // Smooth over ~150 Hz.
    let w = bin(150.0).max(1);
    let sm: Vec<f64> = (0..spec_db.len()).map(|k| {
        let a = k.saturating_sub(w);
        let b = (k + w).min(spec_db.len() - 1);
        spec_db[a..=b].iter().sum::<f64>() / (b - a + 1) as f64
    }).collect();
    let reference = sm[bin(2000.0)..bin(6000.0)].iter().sum::<f64>() / (bin(6000.0) - bin(2000.0)) as f64;
    let top = bin((rate as f64 / 2.0 - 300.0).min(22_000.0));
    // Search from 10 kHz up: the first place the level falls 25 dB within
    // 600 Hz and stays down (a wall), not a gentle roll-off.
    // Walls from 20.3 kHz up are the normal anti-alias filter of any file.
    let step = bin(600.0).max(1);
    let limit = bin(20_300.0).min(top);
    let mut k = bin(10_000.0);
    while k + step < limit {
        let drop = sm[k] - sm[k + step];
        let below = sm[k + step..top].iter().copied().fold(f64::MIN, f64::max);
        if drop > 25.0 && below < reference - 50.0 && sm[k] > reference - 45.0 {
            return Some(hz(k + step / 2));
        }
        k += 1;
    }
    None
}

fn kbps_for_cutoff(c: f64) -> u32 {
    match c {
        x if x < 11_500.0 => 64,
        x if x < 14_500.0 => 96,
        x if x < 16_500.0 => 128,
        x if x < 17_500.0 => 160,
        x if x < 18_700.0 => 192,
        x if x < 19_700.0 => 256,
        _ => 320,
    }
}

pub fn verdict(codec: &str, cutoff: Option<f64>, file_kbps: u32) -> QualityVerdict {
    let lossless = lossless_codec(codec);
    match (lossless, cutoff) {
        (true, None) => QualityVerdict {
            kind: QualityKind::Lossless,
            headline: "True lossless".into(),
            detail: "Full-range audio all the way up: nothing was thrown away.".into(),
            effective_kbps: None,
        },
        (true, Some(c)) => {
            let k = kbps_for_cutoff(c);
            QualityVerdict {
                kind: QualityKind::Upscaled,
                headline: format!("Made from a ~{k} kbps file"),
                detail: format!(
                    "This {} file stops at {:.1} kHz, like a {k} kbps lossy file. It was converted from one, so it sounds no better than that file and takes more space.",
                    codec.to_uppercase(),
                    c / 1000.0
                ),
                effective_kbps: Some(k),
            }
        }
        (false, None) => QualityVerdict {
            kind: QualityKind::HighLossy,
            headline: "High quality".into(),
            detail: format!("{} with the full range of hearing kept.", codec.to_uppercase()),
            effective_kbps: (file_kbps > 0).then_some(file_kbps),
        },
        (false, Some(c)) => {
            let k = kbps_for_cutoff(c);
            // Opus keeps 20 kHz at every music bitrate; AAC/MP3 by bitrate.
            let (kind, headline) = if c >= 19_000.0 || codec == "opus" && c >= 15_500.0 {
                (QualityKind::HighLossy, "High quality")
            } else if c >= 16_000.0 {
                (QualityKind::Lossy, "Standard quality")
            } else {
                (QualityKind::Low, "Low quality")
            };
            let note = if file_kbps > k + 64 && k < 256 { format!(" The file is {file_kbps} kbps, but the sound inside is closer to {k} kbps (re-encoded from a smaller file).") } else { String::new() };
            QualityVerdict {
                kind,
                headline: headline.into(),
                detail: format!("{} up to {:.1} kHz, about what a {k} kbps file keeps.{note}", codec.to_uppercase(), c / 1000.0),
                effective_kbps: Some(k.min(if file_kbps > 0 { file_kbps.max(k) } else { k })),
            }
        }
    }
}

fn loudness_range(mono: &[i16], rate: u32) -> Option<f64> {
    let win = rate as usize * 3;
    let mut levels: Vec<f64> = mono
        .chunks(win)
        .filter(|c| c.len() == win)
        .map(|c| {
            let ms = c.iter().map(|x| (*x as f64 / 32768.0).powi(2)).sum::<f64>() / c.len() as f64;
            10.0 * (ms + 1e-12).log10()
        })
        .filter(|db| *db > -70.0)
        .collect();
    if levels.len() < 4 {
        return None;
    }
    let mean_pow = levels.iter().map(|d| 10f64.powf(d / 10.0)).sum::<f64>() / levels.len() as f64;
    let gate = 10.0 * mean_pow.log10() - 20.0;
    levels.retain(|d| *d > gate);
    levels.sort_by(|a, b| a.total_cmp(b));
    let p = |q: f64| levels[((levels.len() - 1) as f64 * q).round() as usize];
    Some(((p(0.95) - p(0.10)) * 10.0).round() / 10.0)
}

fn energy_curve(mono: &[i16]) -> Vec<f32> {
    if mono.is_empty() {
        return Vec::new();
    }
    let chunk = (mono.len() / CURVE_POINTS).max(1);
    let rms: Vec<f32> = mono.chunks(chunk).take(CURVE_POINTS).map(|c| (c.iter().map(|x| (*x as f32 / 32768.0).powi(2)).sum::<f32>() / c.len() as f32).sqrt()).collect();
    let max = rms.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    rms.into_iter().map(|r| ((r / max) * 100.0).round() / 100.0).collect()
}

fn measure(path: &str, cache_dir: &str) -> Option<SongInsights> {
    let readable = crate::lock::lms_playable_path(path.to_string(), cache_dir.to_string());
    let rp = Path::new(&readable);
    let probe = decode::probe(rp)?;
    let dur = probe.duration;
    let codec = codec_of(path);
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let info = crate::lock::lms_info(path.to_string());
    let file_kbps = if info.bitrate_kbps > 0 { info.bitrate_kbps } else if dur > 0.0 { (size as f64 * 8.0 / dur / 1000.0).round() as u32 } else { 0 };

    // Spectrum, loudness and peak from three slices at the native rate.
    let mut mono_native: Vec<f32> = Vec::new();
    let mut chans_all: Vec<Vec<f32>> = Vec::new();
    let mut rate = probe.sample_rate;
    let slice = 15.0f64.min(dur / 3.0).max(1.0);
    for frac in [0.2, 0.5, 0.8] {
        let start = ((dur - slice) * frac).max(0.0);
        if let Some((r, ch)) = decode::planar(rp, Some(start), Some(slice)) {
            rate = r;
            let n = ch.first().map_or(0, |c| c.len());
            for i in 0..n {
                mono_native.push(ch.iter().map(|c| c[i]).sum::<f32>() / ch.len() as f32);
            }
            if chans_all.is_empty() {
                chans_all = ch;
            } else {
                for (a, b) in chans_all.iter_mut().zip(ch) {
                    a.extend(b);
                }
            }
        }
    }
    let peak = chans_all.iter().flat_map(|c| c.iter()).fold(0.0f32, |m, x| m.max(x.abs()));
    let lufs = lumisound_media::analysis::integrated_lufs(rate, &chans_all);
    let cutoff = spectrum(&mono_native).and_then(|s| find_cutoff(&s, rate));
    drop(chans_all);
    drop(mono_native);

    let mono = decode::mono_pcm(rp, 11_025, None, Some(900.0)).unwrap_or_default();
    let bpm = crate::analysis::bpm_cached(path.to_string());
    let key = crate::analysis::key_estimate(path.to_string(), cache_dir.to_string()).map(|k| k.key);
    let camelot = lumisound_media::analysis::camelot(key.as_deref()).map(str::to_string);
    Some(SongInsights {
        duration: dur,
        bpm,
        camelot,
        key,
        lufs: lufs.map(|l| (l * 10.0).round() / 10.0),
        peak_db: (peak > 0.0).then(|| ((20.0 * (peak as f64).log10()) * 10.0).round() / 10.0),
        loudness_range_db: loudness_range(&mono, 11_025),
        energy_curve: energy_curve(&mono),
        cutoff_hz: cutoff.map(|c| c.round()),
        quality: verdict(&codec, cutoff, file_kbps),
        codec,
        sample_rate: rate,
        channels: probe.channels as u32,
        file_kbps,
    })
}

/// Cached insights of a file (never decodes).
#[uniffi::export]
pub fn song_insights_cached(path: String) -> Option<SongInsights> {
    store::load_shared::<HashMap<String, SongInsights>>(NS).get(&path).cloned()
}

/// Insights of a library file (decodes ~1 minute at full quality plus the
/// whole song at low rate: call off the main thread).
#[uniffi::export]
pub fn song_insights(path: String, cache_dir: String) -> Option<SongInsights> {
    if let Some(i) = song_insights_cached(path.clone()) {
        return Some(i);
    }
    let i = measure(&path, &cache_dir)?;
    let mut m: HashMap<String, SongInsights> = store::load(NS);
    if m.len() > 3000 {
        m.clear();
    }
    m.insert(path, i.clone());
    store::save(NS, &m);
    Some(i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise_spectrum(rate: u32, lowpass: Option<f64>) -> Vec<f64> {
        // White-ish noise, optionally band-limited by zeroing bins (a wall).
        let mut x: u64 = 0x9E3779B97F4A7C15;
        let mut mono = Vec::with_capacity(rate as usize * 4);
        for _ in 0..rate as usize * 4 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            mono.push(((x >> 40) as f32 / (1u64 << 24) as f32 - 0.5) * 0.5);
        }
        let mut s = spectrum(&mono).unwrap();
        if let Some(lp) = lowpass {
            let b = (lp * FFT as f64 / rate as f64) as usize;
            for v in s.iter_mut().skip(b) {
                *v -= 90.0;
            }
        }
        s
    }

    #[test]
    fn finds_lossy_walls() {
        assert_eq!(find_cutoff(&noise_spectrum(44_100, None), 44_100), None);
        let c = find_cutoff(&noise_spectrum(44_100, Some(16_000.0)), 44_100).expect("wall");
        assert!((c - 16_000.0).abs() < 500.0, "{c}");
        let c = find_cutoff(&noise_spectrum(48_000, Some(19_600.0)), 48_000).expect("wall");
        assert!((c - 19_600.0).abs() < 500.0, "{c}");
    }

    #[test]
    fn verdicts() {
        assert_eq!(verdict("flac", None, 900).kind, QualityKind::Lossless);
        let v = verdict("flac", Some(16_000.0), 900);
        assert_eq!((v.kind, v.effective_kbps), (QualityKind::Upscaled, Some(128)));
        assert!(v.headline.contains("128"));
        assert_eq!(verdict("mp3", Some(19_900.0), 320).kind, QualityKind::HighLossy);
        assert_eq!(verdict("aac", Some(16_200.0), 128).kind, QualityKind::Lossy);
        assert_eq!(verdict("mp3", Some(11_000.0), 64).kind, QualityKind::Low);
        assert!(verdict("mp3", Some(16_000.0), 320).detail.contains("re-encoded"));
        assert_eq!(verdict("opus", Some(20_000.0), 130).kind, QualityKind::HighLossy);
    }

    #[test]
    fn loudness_and_curve() {
        let mut m = vec![0i16; 0];
        for i in 0..11_025 * 60 {
            let level = if i < 11_025 * 30 { 3000.0 } else { 20000.0 };
            m.push(((i as f64 * 0.05).sin() * level) as i16);
        }
        let lra = loudness_range(&m, 11_025).unwrap();
        assert!(lra > 10.0 && lra < 20.0, "{lra}");
        let c = energy_curve(&m);
        assert_eq!(c.len(), 48);
        assert!(c[0] < 0.3 && c[47] > 0.9);
    }
}
