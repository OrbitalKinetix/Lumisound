//! Shared, cheap music features from mono PCM (FFT, not per-note
//! filters): 12-bin chroma and loudness per frame. Used by Hook Preview
//! (where the chorus is), Song Versions (where the same moment is in
//! another version), Flow Sort and Song Insights (energy).

use rustfft::{FftPlanner, num_complex::Complex32};

pub const RATE: u32 = 11_025;
pub const FRAME: usize = 4096;
pub const HOP: usize = 2048;

/// Seconds per hop at `RATE`.
pub fn hop_secs() -> f64 {
    HOP as f64 / RATE as f64
}

pub struct Frames {
    /// L2-normalised chroma per frame (all zero for silence).
    pub chroma: Vec<[f32; 12]>,
    /// RMS level per frame (0..1).
    pub rms: Vec<f32>,
}

fn pitch_class_of_bin(bin: usize) -> Option<usize> {
    let f = bin as f64 * RATE as f64 / FRAME as f64;
    // 55 Hz (A1) .. 2 kHz: the range that carries harmony.
    if !(55.0..=2000.0).contains(&f) {
        return None;
    }
    let midi = 69.0 + 12.0 * (f / 440.0).log2();
    Some(((midi.round() as i64).rem_euclid(12)) as usize)
}

/// Chroma + RMS frames of `pcm` (mono, `RATE`).
pub fn frames(pcm: &[i16]) -> Frames {
    if pcm.len() < FRAME {
        return Frames { chroma: Vec::new(), rms: Vec::new() };
    }
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / FRAME as f32).cos()).collect();
    let map: Vec<Option<usize>> = (0..FRAME / 2).map(pitch_class_of_bin).collect();
    let n = (pcm.len() - FRAME) / HOP + 1;
    let mut chroma = Vec::with_capacity(n);
    let mut rms = Vec::with_capacity(n);
    let mut buf = vec![Complex32::new(0.0, 0.0); FRAME];
    let mut scratch = vec![Complex32::new(0.0, 0.0); fft.get_inplace_scratch_len()];
    for i in 0..n {
        let s = &pcm[i * HOP..i * HOP + FRAME];
        let mut sq = 0.0f64;
        for (k, x) in s.iter().enumerate() {
            let v = *x as f32 / 32768.0;
            sq += (v * v) as f64;
            buf[k] = Complex32::new(v * window[k], 0.0);
        }
        rms.push((sq / FRAME as f64).sqrt() as f32);
        fft.process_with_scratch(&mut buf, &mut scratch);
        let mut c = [0.0f32; 12];
        for (bin, pc) in map.iter().enumerate() {
            if let Some(pc) = pc {
                c[*pc] += buf[bin].norm_sqr().sqrt();
            }
        }
        let norm = c.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 1e-6 {
            c.iter_mut().for_each(|x| *x /= norm);
        }
        chroma.push(c);
    }
    Frames { chroma, rms }
}

/// Average consecutive frames into blocks of `per` frames.
pub fn blocks(f: &Frames, per: usize) -> Frames {
    let per = per.max(1);
    let n = f.chroma.len() / per;
    let mut chroma = Vec::with_capacity(n);
    let mut rms = Vec::with_capacity(n);
    for b in 0..n {
        let mut c = [0.0f32; 12];
        let mut r = 0.0f32;
        for i in b * per..(b + 1) * per {
            for k in 0..12 {
                c[k] += f.chroma[i][k];
            }
            r += f.rms[i];
        }
        let norm = c.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 1e-6 {
            c.iter_mut().for_each(|x| *x /= norm);
        }
        chroma.push(c);
        rms.push(r / per as f32);
    }
    Frames { chroma, rms }
}

#[inline]
pub fn cos(a: &[f32; 12], b: &[f32; 12]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// `p`-th percentile (0..1) of `v`.
pub fn percentile(v: &[f32], p: f64) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    s[((s.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize]
}

#[cfg(test)]
pub(crate) mod testsig {
    /// A synthetic "song": sections of chords (sum of sines) at `RATE`.
    /// `sections`: (chord root semitones above A3, seconds, level).
    pub fn song(sections: &[(i32, f64, f32)]) -> Vec<i16> {
        let mut out = Vec::new();
        let sr = super::RATE as f64;
        for (root, secs, level) in sections {
            let freqs: Vec<f64> = [0, 4, 7].iter().map(|i| 220.0 * 2f64.powf((*root + i) as f64 / 12.0)).collect();
            let n = (secs * sr) as usize;
            for k in 0..n {
                let t = k as f64 / sr;
                let v: f64 = freqs.iter().map(|f| (2.0 * std::f64::consts::PI * f * t).sin()).sum::<f64>() / 3.0;
                out.push((v * *level as f64 * 30000.0) as i16);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chroma_finds_the_chord() {
        let pcm = testsig::song(&[(0, 3.0, 0.5)]); // A major: A C# E
        let f = frames(&pcm);
        assert!(!f.chroma.is_empty());
        let c = f.chroma[f.chroma.len() / 2];
        let mut idx: Vec<usize> = (0..12).collect();
        idx.sort_by(|a, b| c[*b].total_cmp(&c[*a]));
        let top: std::collections::HashSet<usize> = idx[..3].iter().copied().collect();
        // Pitch classes with C = 0: A = 9, C# = 1, E = 4.
        assert_eq!(top, [9usize, 1, 4].into_iter().collect());
        assert!(f.rms[0] > 0.1);
    }
}
