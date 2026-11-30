//! Vocal isolation for Aria Lyrics, all in Rust.
//!
//! * [`Mdx`]: MDX-Net vocal separation (UVR "Voc_FT"), run through ONNX Runtime.
//!
//! Replaces Demucs (htdemucs, Python/torch) for Aria Lyrics: on the PC's 3
//! container CPUs Demucs needed ~1.2x the song's length and pinned every core,
//! and a song over ~8 min hit the 10-min timeout ("stuck at Separating").
//!
//! The model sees a 6 s stereo spectrogram (n_fft 7680, hop 1024, 3072 bins x
//! 256 frames, real/imag per channel = 4 planes) and returns the vocal
//! spectrogram; chunks are cut with n_fft/2 of context each side, so they join
//! without seams. Same maths as UVR / python-audio-separator's MDX path.
//!
//! * [`focus`]: a cheap "vocal focus" stem (centre-panned energy in the
//!   voice band) used when the lyrics text is already known: whisper only has
//!   to time known words then, and this takes a second instead of minutes.

use rustfft::{num_complex::Complex32, FftPlanner};
use std::sync::Arc;

pub const MDX_SR: usize = 44_100;
const N_FFT: usize = 7680;
const HOP: usize = 1024;
const DIM_F: usize = 3072;
const DIM_T: usize = 256;
const BINS: usize = N_FFT / 2 + 1;
/// Voc_FT's level compensation (UVR model data).
const COMPENSATE: f32 = 1.021;
const TRIM: usize = N_FFT / 2;
const CHUNK: usize = HOP * (DIM_T - 1);
const GEN: usize = CHUNK - 2 * TRIM;

pub struct Mdx {
    session: ort::session::Session,
    window: Vec<f32>,
    fwd: Arc<dyn rustfft::Fft<f32>>,
    inv: Arc<dyn rustfft::Fft<f32>>,
}

fn hann(n: usize) -> Vec<f32> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / n as f32).cos()).collect()
}

/// Reflect padding like torch.stft(center=True, pad_mode="reflect").
fn reflect(x: &[f32], pad: usize) -> Vec<f32> {
    let n = x.len();
    let mut out = Vec::with_capacity(n + 2 * pad);
    for i in (1..=pad).rev() {
        out.push(x[i.min(n - 1)]);
    }
    out.extend_from_slice(x);
    for i in 0..pad {
        out.push(x[n.saturating_sub(2 + i)]);
    }
    out
}

/// One channel of one chunk -> [DIM_F x DIM_T] complex (frequency-major),
/// like torch.stft(center=True, reflect padding, periodic Hann).
fn stft_with(window: &[f32], fwd: &Arc<dyn rustfft::Fft<f32>>, x: &[f32]) -> Vec<Complex32> {
    let p = reflect(x, N_FFT / 2);
    let mut out = vec![Complex32::default(); DIM_F * DIM_T];
    let mut buf = vec![Complex32::default(); N_FFT];
    for t in 0..DIM_T {
        let s = t * HOP;
        for i in 0..N_FFT {
            buf[i] = Complex32::new(p[s + i] * window[i], 0.0);
        }
        fwd.process(&mut buf);
        for f in 0..DIM_F {
            out[f * DIM_T + t] = buf[f];
        }
    }
    out
}

/// Inverse of [`stft_with`] (bins above DIM_F are zero), length CHUNK.
fn istft_with(window: &[f32], inv: &Arc<dyn rustfft::Fft<f32>>, spec: &[Complex32]) -> Vec<f32> {
    let len = HOP * (DIM_T - 1) + N_FFT;
    let mut acc = vec![0f32; len];
    let mut norm = vec![0f32; len];
    let mut buf = vec![Complex32::default(); N_FFT];
    for t in 0..DIM_T {
        buf.iter_mut().for_each(|c| *c = Complex32::default());
        for f in 0..DIM_F {
            buf[f] = spec[f * DIM_T + t];
            if f > 0 {
                buf[N_FFT - f] = spec[f * DIM_T + t].conj();
            }
        }
        inv.process(&mut buf);
        let s = t * HOP;
        for i in 0..N_FFT {
            let w = window[i];
            acc[s + i] += buf[i].re / N_FFT as f32 * w;
            norm[s + i] += w * w;
        }
    }
    let _ = BINS;
    (0..CHUNK).map(|i| {
        let j = i + N_FFT / 2;
        if norm[j] > 1e-8 { acc[j] / norm[j] } else { 0.0 }
    }).collect()
}

impl Mdx {
    pub fn load(path: &std::path::Path, threads: usize) -> Result<Self, String> {
        let env = ort::environment::init().with_name("mdx").build().map_err(|e| e.to_string())?;
        let session = ort::session::Session::builder(&env)
            .map_err(|e| e.to_string())?
            .with_intra_threads(threads)
            .map_err(|e| e.to_string())?
            .with_inter_threads(1)
            .map_err(|e| e.to_string())?
            .commit_from_file(path)
            .map_err(|e| e.to_string())?;
        let mut p = FftPlanner::new();
        Ok(Self { session, window: hann(N_FFT), fwd: p.plan_fft_forward(N_FFT), inv: p.plan_fft_inverse(N_FFT) })
    }

    fn stft(&self, x: &[f32]) -> Vec<Complex32> {
        stft_with(&self.window, &self.fwd, x)
    }

    fn istft(&self, spec: &[Complex32]) -> Vec<f32> {
        istft_with(&self.window, &self.inv, spec)
    }

    /// Vocals of a stereo 44.1 kHz signal. `progress(done, total)` per chunk;
    /// `cancel` stops between chunks.
    pub fn vocals(&mut self, left: &[f32], right: &[f32], progress: &dyn Fn(usize, usize), cancel: &dyn Fn() -> bool) -> Result<[Vec<f32>; 2], String> {
        let n = left.len().min(right.len());
        if n == 0 {
            return Ok([vec![], vec![]]);
        }
        let pad = GEN - n % GEN;
        let mk = |x: &[f32]| {
            let mut v = vec![0f32; TRIM];
            v.extend_from_slice(&x[..n]);
            v.extend(std::iter::repeat_n(0.0, pad + TRIM));
            v
        };
        let (pl, pr) = (mk(left), mk(right));
        let total = (n + pad) / GEN;
        let mut out = [Vec::with_capacity(n + pad), Vec::with_capacity(n + pad)];
        for (k, start) in (0..n + pad).step_by(GEN).enumerate() {
            if cancel() {
                return Err("cancelled".into());
            }
            let specs = [self.stft(&pl[start..start + CHUNK]), self.stft(&pr[start..start + CHUNK])];
            // [1, 4, DIM_F, DIM_T]: c0 re, c0 im, c1 re, c1 im
            let plane = DIM_F * DIM_T;
            let mut input = vec![0f32; 4 * plane];
            for (c, sp) in specs.iter().enumerate() {
                for (i, z) in sp.iter().enumerate() {
                    input[(2 * c) * plane + i] = z.re;
                    input[(2 * c + 1) * plane + i] = z.im;
                }
            }
            let tensor = ort::value::Tensor::from_array(([1usize, 4, DIM_F, DIM_T], input)).map_err(|e| e.to_string())?;
            let outputs = self.session.run(ort::inputs![tensor]).map_err(|e| e.to_string())?;
            let (_, pred) = outputs[0].try_extract_tensor::<f32>().map_err(|e| e.to_string())?;
            if pred.len() != 4 * plane {
                return Err(format!("model returned {} values, expected {}", pred.len(), 4 * plane));
            }
            let pred = pred.to_vec();
            drop(outputs);
            for c in 0..2 {
                let spec: Vec<Complex32> = (0..plane).map(|i| Complex32::new(pred[(2 * c) * plane + i], pred[(2 * c + 1) * plane + i])).collect();
                let wave = self.istft(&spec);
                out[c].extend(wave[TRIM..CHUNK - TRIM].iter().map(|v| v * COMPENSATE));
            }
            progress(k + 1, total);
        }
        for o in out.iter_mut() {
            o.truncate(n);
        }
        Ok(out)
    }
}

// ---- vocal focus (no model) -----------------------------------------------------------------

/// The voice band (150 Hz - 7 kHz) of the mix's mid channel, mono, at `sr`.
/// `pow` > 0 also weights each bin by its centre-ness (mid²/(mid²+side²))^pow.
/// Measured 2026-11-30 against LRCLIB timings: TWICE "Strategy" aligned 97 %
/// of lines (0.16 s median error) at pow 0 but 63 % at pow 2; NLE Choppa
/// "Gamble With My Heart" 80 % (0.40 s) at pow 0 and 96 % (0.24 s) at pow 2.
/// MDX-separated vocals: 95 % (0.19 s). So lyricsgen tries 0, then 2.
pub fn focus(left: &[f32], right: &[f32], sr: usize, pow: f32) -> Vec<f32> {
    const N: usize = 1024;
    const H: usize = 256;
    let n = left.len().min(right.len());
    if n < N {
        return left.iter().zip(right).map(|(l, r)| 0.5 * (l + r)).collect();
    }
    let mut p = FftPlanner::new();
    let (fwd, inv) = (p.plan_fft_forward(N), p.plan_fft_inverse(N));
    let w = hann(N);
    let band: Vec<f32> = (0..=N / 2)
        .map(|b| {
            let f = b as f32 * sr as f32 / N as f32;
            let lo = ((f - 100.0) / 100.0).clamp(0.0, 1.0);
            let hi = ((7000.0 - f) / 1500.0).clamp(0.0, 1.0);
            lo * hi
        })
        .collect();
    let mut out = vec![0f32; n + N];
    let mut norm = vec![0f32; n + N];
    let (mut bl, mut br) = (vec![Complex32::default(); N], vec![Complex32::default(); N]);
    let mut start = 0;
    while start + N <= n {
        for i in 0..N {
            bl[i] = Complex32::new(left[start + i] * w[i], 0.0);
            br[i] = Complex32::new(right[start + i] * w[i], 0.0);
        }
        fwd.process(&mut bl);
        fwd.process(&mut br);
        for b in 0..N {
            let k = if b <= N / 2 { b } else { N - b };
            let m = (bl[b] + br[b]) * 0.5;
            let s = (bl[b] - br[b]) * 0.5;
            let (mm, ss) = (m.norm_sqr(), s.norm_sqr());
            let mask = if mm + ss > 1e-12 { mm / (mm + ss) } else { 0.0 };
            bl[b] = m * (if pow > 0.0 { mask.powf(pow) } else { 1.0 } * band[k]);
        }
        inv.process(&mut bl);
        for i in 0..N {
            out[start + i] += bl[i].re / N as f32 * w[i];
            norm[start + i] += w[i] * w[i];
        }
        start += H;
    }
    out.truncate(n);
    out.iter().zip(&norm).map(|(v, d)| if *d > 1e-6 { v / d } else { 0.0 }).collect()
}

/// Run `f` on its own thread at a lower CPU priority (nice `nice`, and
/// SCHED_IDLE when `idle`): threads it starts (ONNX Runtime's pool,
/// whisper.cpp's workers) inherit it, so a lyrics job only uses CPU nothing
/// else wants. A dedicated thread, so tokio's blocking pool keeps normal priority.
pub async fn run_low<T: Send + 'static>(nice: i32, idle: bool, f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("aria-lyrics".into())
        .spawn(move || {
            unsafe {
                let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
                libc::setpriority(libc::PRIO_PROCESS, tid, nice);
                if idle {
                    let p: libc::sched_param = std::mem::zeroed();
                    libc::syscall(libc::SYS_sched_setscheduler, 0, libc::SCHED_IDLE, &p as *const libc::sched_param);
                }
            }
            let _ = tx.send(f());
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|_| "lyrics worker thread died".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_keeps_the_voice_band() {
        let sr = 16_000;
        let tone = |f: f32, i: usize| (2.0 * std::f32::consts::PI * f * i as f32 / sr as f32).sin();
        // 440 Hz in the centre, 880 Hz hard left, 50 Hz bass in the centre.
        let n = sr * 2;
        let l: Vec<f32> = (0..n).map(|i| 0.3 * tone(440.0, i) + 0.3 * tone(880.0, i) + 0.3 * tone(50.0, i)).collect();
        let r: Vec<f32> = (0..n).map(|i| 0.3 * tone(440.0, i) + 0.3 * tone(50.0, i)).collect();
        let out = focus(&l, &r, sr, 0.0);
        let at = |f: f32| {
            let (mut re, mut im) = (0f32, 0f32);
            for (i, v) in out.iter().enumerate().skip(2048).take(sr) {
                let a = 2.0 * std::f32::consts::PI * f * i as f32 / sr as f32;
                re += v * a.cos();
                im += v * a.sin();
            }
            (re * re + im * im).sqrt() / sr as f32
        };
        let (centre, side, bass) = (at(440.0), at(880.0), at(50.0));
        assert!(centre > 0.1, "centre {centre}");
        // mid channel: a hard-left part comes through at half level
        assert!(side < centre * 0.7, "side {side} vs centre {centre}");
        assert!(bass < centre * 0.1, "bass {bass}");
    }

    #[test]
    fn stft_round_trips() {
        let (fwd, inv) = { let mut p = FftPlanner::new(); (p.plan_fft_forward(N_FFT), p.plan_fft_inverse(N_FFT)) };
        // Exercise stft/istft without a model: identity spectrogram.
        struct T { window: Vec<f32>, fwd: Arc<dyn rustfft::Fft<f32>>, inv: Arc<dyn rustfft::Fft<f32>> }
        let t = T { window: hann(N_FFT), fwd, inv };
        let x: Vec<f32> = (0..CHUNK).map(|i| ((i as f32) * 0.01).sin() * 0.5).collect();
        let spec = stft_with(&t.window, &t.fwd, &x);
        let y = istft_with(&t.window, &t.inv, &spec);
        // Bins above DIM_F (~17.6 kHz at 44.1 kHz) are dropped; a low tone survives intact.
        let err: f32 = x[TRIM..CHUNK - TRIM].iter().zip(&y[TRIM..CHUNK - TRIM]).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(err < 1e-3, "max error {err}");
    }
}
