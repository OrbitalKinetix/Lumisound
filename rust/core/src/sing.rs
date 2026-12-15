//! Sing mode: sing over the track with the real vocal turned down.
//!
//! * `sing_mix` renders the instrumental stem plus the vocal stem at the
//!   listener's level ("guide vocals") into one file for the engine. Both
//!   stems stream through (one decode thread each, a few blocks in flight),
//!   so memory stays at a few hundred KB whatever the song's length.
//! * `vocal_contour` is the singer's melody: the pitch of the vocal stem
//!   every 50 ms (cached per stem file).
//! * `PitchTracker` hears the microphone (YIN pitch detection on 1024-sample
//!   frames at 16 kHz, about 64 ms of audio per estimate) so the app can show
//!   how close the listener is to the melody.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

/// Lowest/highest sung pitch we look for (Hz).
const F_MIN: f32 = 70.0;
const F_MAX: f32 = 1000.0;
const YIN_RATE: u32 = 16_000;
const YIN_FRAME: usize = 1024;
const YIN_THRESHOLD: f32 = 0.15;

/// YIN fundamental estimate of `frame` at `rate`; None if unvoiced.
pub fn yin(frame: &[f32], rate: u32) -> Option<f32> {
    let w = frame.len() / 2;
    let tau_min = (rate as f32 / F_MAX) as usize;
    let tau_max = ((rate as f32 / F_MIN) as usize).min(w - 1);
    if tau_max <= tau_min + 2 {
        return None;
    }
    let energy: f32 = frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32;
    if energy < 1e-6 {
        return None;
    }
    let mut d = vec![0f32; tau_max + 1];
    for tau in 1..=tau_max {
        let mut s = 0f32;
        for i in 0..w {
            let x = frame[i] - frame[i + tau];
            s += x * x;
        }
        d[tau] = s;
    }
    // Cumulative mean normalised difference.
    let mut run = 0f32;
    let mut cm = vec![1f32; tau_max + 1];
    for tau in 1..=tau_max {
        run += d[tau];
        cm[tau] = if run > 0.0 { d[tau] * tau as f32 / run } else { 1.0 };
    }
    let mut tau = tau_min;
    while tau < tau_max {
        if cm[tau] < YIN_THRESHOLD {
            while tau + 1 < tau_max && cm[tau + 1] < cm[tau] {
                tau += 1;
            }
            // Parabolic interpolation around the dip.
            let (a, b, c) = (cm[tau - 1], cm[tau], cm[tau + 1]);
            let den = a - 2.0 * b + c;
            let shift = if den.abs() > 1e-9 { 0.5 * (a - c) / den } else { 0.0 };
            return Some(rate as f32 / (tau as f32 + shift.clamp(-1.0, 1.0)));
        }
        tau += 1;
    }
    None
}

/// Hz -> MIDI note number (fractional): 69 = A4 = 440 Hz.
#[uniffi::export]
pub fn pitch_to_midi(hz: f32) -> f32 {
    if hz <= 0.0 {
        return 0.0;
    }
    69.0 + 12.0 * (hz / 440.0).log2()
}

/// How close a sung pitch is to the target, in cents, folded into one
/// octave (singing an octave lower than the recording counts as on pitch).
#[uniffi::export]
pub fn pitch_cents_off(sung_hz: f32, target_hz: f32) -> f32 {
    if sung_hz <= 0.0 || target_hz <= 0.0 {
        return f32::NAN;
    }
    let c = 1200.0 * (sung_hz / target_hz).log2();
    (c + 600.0).rem_euclid(1200.0) - 600.0
}

/// Microphone pitch: feed any-rate mono blocks, read the latest estimate.
#[derive(uniffi::Object)]
pub struct PitchTracker {
    st: Mutex<(Vec<f32>, f64, Option<f32>)>,
}

#[uniffi::export]
impl PitchTracker {
    #[uniffi::constructor]
    pub fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self { st: Mutex::new((Vec::with_capacity(YIN_FRAME * 2), 0.0, None)) })
    }

    /// Add microphone samples (mono, `rate` Hz); returns the pitch (Hz) of
    /// the newest full frame, or None when nothing is being sung.
    pub fn push(&self, samples: Vec<f32>, rate: u32) -> Option<f32> {
        let mut st = self.st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let step = rate.max(1) as f64 / YIN_RATE as f64;
        // Decimate by picking (with a 2-tap average) - enough for voice.
        let mut pos = st.1;
        while (pos as usize) < samples.len() {
            let i = pos as usize;
            let v = if i + 1 < samples.len() { (samples[i] + samples[i + 1]) * 0.5 } else { samples[i] };
            st.0.push(v);
            pos += step;
        }
        st.1 = pos - samples.len() as f64;
        let mut result = None;
        while st.0.len() >= YIN_FRAME {
            result = yin(&st.0[..YIN_FRAME], YIN_RATE);
            // Hop half a frame.
            st.0.drain(..YIN_FRAME / 2);
        }
        if result.is_some() || st.2.is_some() {
            st.2 = result;
        }
        result
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PitchPoint {
    pub time: f64,
    /// 0 = no voice.
    pub hz: f32,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct ContourCache {
    entries: Vec<(String, Vec<PitchPoint>)>,
}

/// The melody of a vocal stem: pitch every 50 ms (0 where nobody sings).
/// Cached for the last few stems.
#[uniffi::export]
pub fn vocal_contour(vocals_path: String) -> Vec<PitchPoint> {
    let mut cache: ContourCache = crate::store::load("sing_contours");
    if let Some((_, c)) = cache.entries.iter().find(|(p, _)| *p == vocals_path) {
        return c.clone();
    }
    let hop = (YIN_RATE / 20) as usize;
    let mut buf: Vec<f32> = Vec::new();
    let mut out = Vec::new();
    let mut t = 0.0f64;
    lumisound_media::decode::mono_pcm_blocks(Path::new(&vocals_path), YIN_RATE, 4096, |block| {
        buf.extend(block.iter().map(|&s| s as f32 / 32768.0));
        while buf.len() >= YIN_FRAME {
            out.push(PitchPoint { time: t, hz: yin(&buf[..YIN_FRAME], YIN_RATE).unwrap_or(0.0) });
            buf.drain(..hop);
            t += hop as f64 / YIN_RATE as f64;
        }
        true
    });
    cache.entries.retain(|(p, _)| *p != vocals_path);
    cache.entries.push((vocals_path, out.clone()));
    while cache.entries.len() > 5 {
        cache.entries.remove(0);
    }
    crate::store::save("sing_contours", &cache);
    out
}

/// The target pitch at `time` (0 when the singer is silent there).
#[uniffi::export]
pub fn contour_at(contour: Vec<PitchPoint>, time: f64) -> f32 {
    let i = contour.partition_point(|p| p.time <= time);
    if i == 0 { 0.0 } else { contour[i - 1].hz }
}

/// Instrumental + vocals × `vocal_gain` (0…1) into a 16-bit WAV at
/// `out_path`. Both stems come from the same separation (same rate and
/// length). Streams both; false if either can't be read.
#[uniffi::export]
pub fn sing_mix(instrumental_path: String, vocals_path: String, vocal_gain: f32, out_path: String) -> bool {
    use std::sync::mpsc::sync_channel;
    let gain = vocal_gain.clamp(0.0, 1.0);
    let (tx, rx) = sync_channel::<Vec<f32>>(4);
    let vp = vocals_path.clone();
    // Vocals decode on their own thread, interleaved stereo blocks.
    let worker = std::thread::spawn(move || {
        lumisound_media::decode::for_each_block(Path::new(&vp), |_, ch, s| {
            let st: Vec<f32> = if ch >= 2 { s.chunks(ch).flat_map(|f| [f[0], f[1]]).collect() } else { s.iter().flat_map(|&x| [x, x]).collect() };
            tx.send(st).is_ok()
        })
    });
    let Ok(file) = std::fs::File::create(&out_path) else { return false };
    let mut w = std::io::BufWriter::new(file);
    // Header with placeholder sizes, fixed at the end.
    let mut rate_seen = 0u32;
    if w.write_all(&[0u8; 44]).is_err() {
        return false;
    }
    let mut pending: Vec<f32> = Vec::new();
    let mut frames: u64 = 0;
    let ok = lumisound_media::decode::for_each_block(Path::new(&instrumental_path), |rate, ch, s| {
        rate_seen = rate;
        let inst: Vec<f32> = if ch >= 2 { s.chunks(ch).flat_map(|f| [f[0], f[1]]).collect() } else { s.iter().flat_map(|&x| [x, x]).collect() };
        while pending.len() < inst.len() {
            match rx.recv() {
                Ok(b) => pending.extend(b),
                Err(_) => break,
            }
        }
        let n = inst.len();
        let mut bytes = Vec::with_capacity(n * 2);
        for (i, x) in inst.iter().enumerate() {
            let v = pending.get(i).copied().unwrap_or(0.0);
            let y = (x + v * gain).clamp(-1.0, 1.0);
            bytes.extend_from_slice(&((y * 32767.0).round() as i16).to_le_bytes());
        }
        pending.drain(..n.min(pending.len()));
        frames += (n / 2) as u64;
        w.write_all(&bytes).is_ok()
    });
    drop(rx);
    let _ = worker.join();
    if !ok || rate_seen == 0 {
        let _ = std::fs::remove_file(&out_path);
        return false;
    }
    let data = (frames * 4) as u32;
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + data).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&rate_seen.to_le_bytes());
    h.extend_from_slice(&(rate_seen * 4).to_le_bytes());
    h.extend_from_slice(&4u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&data.to_le_bytes());
    let Ok(mut f) = w.into_inner() else { return false };
    use std::io::Seek;
    f.seek(std::io::SeekFrom::Start(0)).is_ok() && f.write_all(&h).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(hz: f32, rate: u32, n: usize) -> Vec<f32> {
        (0..n).map(|i| (2.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin() * 0.5 + 0.2 * (4.0 * std::f32::consts::PI * hz * i as f32 / rate as f32).sin()).collect()
    }

    #[test]
    fn yin_finds_sung_pitches() {
        for hz in [110.0, 220.0, 330.0, 523.25] {
            let f = yin(&tone(hz, 16_000, 1024), 16_000).unwrap();
            assert!((pitch_cents_off(f, hz)).abs() < 15.0, "{hz}: {f}");
        }
        assert!(yin(&[0.0; 1024], 16_000).is_none());
    }

    #[test]
    fn tracker_decimates_from_mic_rate() {
        let t = PitchTracker::new();
        let mut got = None;
        for chunk in tone(196.0, 48_000, 48_000).chunks(4800) {
            if let Some(p) = t.push(chunk.to_vec(), 48_000) {
                got = Some(p);
            }
        }
        let p = got.unwrap();
        assert!(pitch_cents_off(p, 196.0).abs() < 20.0, "{p}");
        // An octave below counts as on pitch.
        assert!(pitch_cents_off(110.0, 220.0).abs() < 1.0);
        assert!((pitch_to_midi(440.0) - 69.0).abs() < 1e-4);
    }

    #[test]
    fn mix_and_contour_from_wav_stems() {
        let dir = std::env::temp_dir().join(format!("lumi-sing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wav = |name: &str, hz: f32| {
            let p = dir.join(name);
            assert!(crate::listening::hearing_tone_wav(hz, -6.0, 0, p.to_string_lossy().into()));
            p.to_string_lossy().into_owned()
        };
        let inst = wav("inst.wav", 110.0);
        let vox = wav("vox.wav", 330.0);
        let out = dir.join("mix.wav").to_string_lossy().into_owned();
        assert!(sing_mix(inst.clone(), vox.clone(), 0.3, out.clone()));
        let b = std::fs::read(&out).unwrap();
        assert_eq!(&b[..4], b"RIFF");
        assert_eq!(b.len(), std::fs::read(&inst).unwrap().len());
        let c = vocal_contour(vox);
        let voiced: Vec<f32> = c.iter().filter(|p| p.hz > 0.0).map(|p| p.hz).collect();
        assert!(!voiced.is_empty());
        assert!(voiced.iter().all(|&h| pitch_cents_off(h, 330.0).abs() < 30.0), "{voiced:?}");
        assert!(contour_at(c, 0.6) > 300.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
