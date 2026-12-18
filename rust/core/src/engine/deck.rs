//! A deck: one track being decoded on its own thread into a lock-free ring
//! buffer of interleaved stereo f32 at the output rate. The mixer (audio
//! callback) only ever pops from the ring.

use rubato::{FftFixedIn, Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::FormatOptions;
use symphonia::core::meta::MetadataOptions;

/// ~1.5 s of stereo audio at 48 kHz.
const RING_SAMPLES: usize = 48_000 * 2 * 3 / 2;
const CHUNK: usize = 1024;

pub struct DeckShared {
    pub stop: AtomicBool,
    /// Decoder reached the end (or failed) and wrote everything it will.
    pub eof: AtomicBool,
    pub failed: AtomicBool,
    pub duration_bits: AtomicU64,
    /// Set when a beat-match nudge must stop: the deck took over without the
    /// blend it was stretched for (gapless hand-over), so it plays at the
    /// listener's own speed from the next decoded chunk on.
    pub nudge_off: AtomicBool,
}

pub struct Deck {
    pub id: u64,
    pub path: String,
    /// Track position (seconds) of the first frame this deck produces.
    pub start_offset: f64,
    pub frames_played: u64,
    pub out_rate: u32,
    pub ring: rtrb::Consumer<f32>,
    pub shared: Arc<DeckShared>,
    /// Per-track gain (ReplayGain / normalization), linear.
    pub gain: f32,
    /// Where `gain` is gliding to (a new ReplayGain mid-track eases in over
    /// ~0.25 s instead of stepping).
    pub gain_target: f32,
    /// Playback speed (track seconds per output second) the deck opened with.
    pub speed: f64,
    /// (output frames, track seconds per output frame) runs from the decode
    /// thread, so position stays exact while the rate changes.
    segs: rtrb::Consumer<(u64, f64)>,
    seg_left: u64,
    seg_step: f64,
    track_secs: f64,
    /// When the deck was opened (first-audio latency).
    pub opened_at: std::time::Instant,
    /// When the mixer first asked this deck for audio while playing (start
    /// latency is counted from here: a queued or paused deck isn't late).
    pub wanted_at: Option<std::time::Instant>,
    /// Became current by gapless hand-over (phase for incidents).
    pub handed_over: bool,
}

/// Tempo match for a beat-matched crossfade: play at `start` × speed, hold for
/// `hold_frames` output frames, then ease linearly to 1 over `ramp_frames`.
#[derive(Clone, Copy, Debug)]
pub struct Nudge {
    pub start: f64,
    pub hold_frames: u64,
    pub ramp_frames: u64,
}

impl Nudge {
    fn at(&self, frame: u64) -> f64 {
        if frame <= self.hold_frames {
            return self.start;
        }
        let t = (frame - self.hold_frames) as f64 / self.ramp_frames.max(1) as f64;
        if t >= 1.0 { 1.0 } else { self.start + (1.0 - self.start) * t }
    }
}

impl Deck {
    /// Set the per-track gain: at once before the first frame, else gliding.
    pub fn set_gain(&mut self, g: f32) {
        self.gain_target = g;
        if self.frames_played == 0 {
            self.gain = g;
        }
    }

    /// One output frame of the gain glide (time constant ~0.25 s).
    #[inline]
    pub fn glide_gain(&mut self) {
        if self.gain != self.gain_target {
            let k = 1.0 - (-1.0 / (0.25 * self.out_rate.max(1) as f32)).exp();
            self.gain += (self.gain_target - self.gain) * k;
            if (self.gain_target - self.gain).abs() < 1e-4 {
                self.gain = self.gain_target;
            }
        }
    }

    pub fn position(&self) -> f64 {
        self.start_offset + self.track_secs
    }

    /// One output frame was played.
    #[inline]
    pub fn advance(&mut self) {
        self.frames_played += 1;
        if self.seg_left == 0 {
            if let Ok((n, step)) = self.segs.pop() {
                self.seg_left = n;
                self.seg_step = step;
            }
        }
        self.seg_left = self.seg_left.saturating_sub(1);
        self.track_secs += self.seg_step;
    }

    /// Track seconds per output frame right now.
    #[inline]
    pub fn seg_step_now(&self) -> f64 {
        self.seg_step
    }

    pub fn duration(&self) -> f64 {
        f64::from_bits(self.shared.duration_bits.load(Ordering::Relaxed))
    }

    /// Everything decoded has been played.
    pub fn drained(&self) -> bool {
        self.shared.eof.load(Ordering::Acquire) && self.ring.slots() == 0
    }

    pub fn buffered_frames(&self) -> usize {
        self.ring.slots() / 2
    }
}

impl Drop for Deck {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Release);
    }
}

/// Open `path` and start decoding from `start` seconds. Returns once the
/// container is probed (fails fast on unreadable files).
pub fn open(id: u64, path: &str, start: f64, out_rate: u32, gain: f32, speed: f64, pitch_semitones: f64, nudge: Option<Nudge>, tele: Arc<super::mixer::Telemetry>) -> Result<Deck, String> {
    let opened_at = std::time::Instant::now();
    let speed = speed.clamp(0.25, 4.0);
    let pitch = 2f64.powf(pitch_semitones.clamp(-24.0, 24.0) / 12.0);
    // Pitch: resample to out_rate/p and play at out_rate (p times faster and
    // higher), then time-stretch by s/p so the tempo comes out at s. Exact
    // ratio (no rounding): pitch shifts use a band-limited sinc resampler,
    // which handles any ratio cleanly (the FFT resampler only suits ratios
    // of "nice" rates and measured -37 dB THD+N on pitch shifts).
    let target = out_rate as f64 / pitch;
    let stretch_ratio = speed / pitch;
    // Locked `.lms` tracks decode in place (unmasked on the fly): no unlocked
    // copy, so a cold start never waits on decrypting the whole file.
    let (mss, hint) = lumisound_media::decode::media_source(Path::new(path)).map_err(|e| e.to_string())?;
    let probed = lumisound_media::decode::format_probe()
        .format(&hint, mss, &FormatOptions { enable_gapless: true, ..Default::default() }, &MetadataOptions::default())
        .map_err(|e| format!("unsupported file: {e}"))?;
    let mut fmt = probed.format;
    let track = lumisound_media::decode::audio_track(&*fmt).ok_or("no audio track")?.clone();
    let p = &track.codec_params;
    let src_rate = p.sample_rate.ok_or("unknown sample rate")?;
    let duration = match (p.n_frames, p.time_base) {
        (Some(n), Some(tb)) => {
            let t = tb.calc_time(n);
            t.seconds as f64 + t.frac
        }
        (Some(n), None) => n as f64 / src_rate as f64,
        _ => 0.0,
    };
    // Encoder priming / padding the container knows about (AAC in MP4,
    // ADPCM WAV): trimmed so gapless albums really are gapless.
    let gapless = lumisound_media::gapless::for_track(Path::new(path), p.codec);
    let duration = gapless.and_then(|g| g.duration(src_rate)).unwrap_or(duration);
    let mut dec = lumisound_media::opus::codecs().make(p, &DecoderOptions::default()).map_err(|e| e.to_string())?;
    // The decoder's own rate wins: HE-AAC plays at twice its core rate.
    let src_rate = dec.codec_params().sample_rate.unwrap_or(src_rate);
    let (trim, actual_start) = lumisound_media::decode::start_at(&mut *fmt, track.id, src_rate, gapless, Some(start));
    // Decode lead by device (L3): newer iPhones keep up to 4 s decoded ahead
    // (rides out heavy UI work and throttling), older ones 1.5 s (memory).
    let lead = (crate::devprofile::work_budget().decode_ahead_secs / 2.0).clamp(1.5, 4.0);
    let ring = (RING_SAMPLES as f64 * lead / 1.5) as usize;
    let (prod, cons) = rtrb::RingBuffer::<f32>::new(ring * (out_rate as usize).div_ceil(48_000).max(1));
    let shared = Arc::new(DeckShared { stop: AtomicBool::new(false), eof: AtomicBool::new(false), failed: AtomicBool::new(false), duration_bits: AtomicU64::new(duration.to_bits()), nudge_off: AtomicBool::new(false) });
    let (seg_prod, segs) = rtrb::RingBuffer::<(u64, f64)>::new(8192);
    let sh = shared.clone();
    let tid = track.id;
    let tempo = Tempo { stretch_ratio, speed, out_rate, nudge };
    std::thread::Builder::new()
        .name("lumisound-deck".into())
        .spawn(move || {
            raise_decode_priority();
            let mut stats = DecodeStats::default();
            let r = decode_loop(&mut *fmt, &mut *dec, tid, src_rate, target, out_rate, tempo, trim, prod, seg_prod, &sh, &mut stats);
            report_decode(&tele, id, actual_start, duration, src_rate, &stats, r.as_ref().err());
            if r.is_err() {
                sh.failed.store(true, Ordering::Release);
            }
            sh.eof.store(true, Ordering::Release);
        })
        .map_err(|e| e.to_string())?;
    Ok(Deck { id, path: path.to_string(), start_offset: actual_start.max(0.0), frames_played: 0, out_rate, ring: cons, shared, gain, gain_target: gain, speed, segs, seg_left: 0, seg_step: speed / out_rate as f64, track_secs: 0.0, opened_at, wanted_at: None, handed_over: false })
}

/// The decode thread feeds the realtime mixer: run it ahead of ordinary
/// background work so a busy app (library scans, analysis, UI) or a
/// throttled phone doesn't starve the ring.
fn raise_decode_priority() {
    #[cfg(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "watchos"))]
    unsafe {
        libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_USER_INTERACTIVE, 0);
    }
    // Android: the audio band of thread priorities (THREAD_PRIORITY_AUDIO).
    #[cfg(target_os = "android")]
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, libc::gettid() as libc::id_t, -16);
    }
}

/// What the decode thread saw, reported when it finishes.
#[derive(Default)]
struct DecodeStats {
    frames: u64,
    /// Time spent in the codec only (not waiting on the ring).
    decode_secs: f64,
    decode_errors: u64,
    read_error: Option<String>,
}

fn report_decode(tele: &super::mixer::Telemetry, deck: u64, start: f64, duration: f64, src_rate: u32, st: &DecodeStats, err: Option<&String>) {
    use super::health::{EngineIncident, IncidentKind, PlaybackPhase, SLOW_DECODE_X, atomic_min_nonzero};
    use std::sync::atomic::Ordering::Relaxed;
    let h = &tele.health;
    let decoded_secs = st.frames as f64 / src_rate.max(1) as f64;
    let reached = start + decoded_secs;
    let inc = |kind, value: f64, message: Option<String>| EngineIncident { kind, phase: PlaybackPhase::Playing, deck_id: deck, position: reached, value, budget_ms: 0.0, message, at: 0.0 };
    if st.decode_errors > 0 {
        h.decode_errors.fetch_add(st.decode_errors, Relaxed);
        h.record(inc(IncidentKind::DecodeErrors, st.decode_errors as f64, None));
    }
    // Speed over a meaningful stretch only (codec time, excluding ring waits).
    if decoded_secs >= 5.0 && st.decode_secs > 0.0 {
        let x = decoded_secs / st.decode_secs;
        atomic_min_nonzero(&h.decode_speed_min_milli, (x * 1000.0) as u64);
        if x < SLOW_DECODE_X {
            h.slow_decodes.fetch_add(1, Relaxed);
            h.record(inc(IncidentKind::SlowDecode, x, None));
        }
    }
    if let Some(e) = err {
        if st.frames == 0 {
            h.deck_failures.fetch_add(1, Relaxed);
            h.record(inc(IncidentKind::DeckFailed, 0.0, Some(e.clone())));
        } else {
            h.decode_stopped_early.fetch_add(1, Relaxed);
            h.record(inc(IncidentKind::DecodeStoppedEarly, (duration - reached).max(0.0), Some(e.clone())));
        }
    } else if duration > 0.0 && reached < duration - 2.0 && st.frames > 0 {
        // Ended (stopped decks report nothing: they exit before EOF) well short of the end.
        if let Some(e) = &st.read_error {
            h.decode_stopped_early.fetch_add(1, Relaxed);
            h.record(inc(IncidentKind::DecodeStoppedEarly, duration - reached, Some(e.clone())));
        }
    }
}

fn push_all(prod: &mut rtrb::Producer<f32>, data: &[f32], sh: &DeckShared) -> bool {
    let mut off = 0;
    while off < data.len() {
        if sh.stop.load(Ordering::Acquire) {
            return false;
        }
        let n = prod.slots().min(data.len() - off);
        if n == 0 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            continue;
        }
        if let Ok(mut chunk) = prod.write_chunk_uninit(n) {
            let (a, b) = chunk.as_mut_slices();
            for (d, s) in a.iter_mut().chain(b.iter_mut()).zip(&data[off..off + n]) {
                d.write(*s);
            }
            unsafe { chunk.commit_all() };
        }
        off += n;
    }
    true
}

struct Tempo {
    stretch_ratio: f64,
    speed: f64,
    out_rate: u32,
    nudge: Option<Nudge>,
}

fn push_seg(segs: &mut rtrb::Producer<(u64, f64)>, frames: usize, step: f64, sh: &DeckShared) -> bool {
    if frames == 0 {
        return true;
    }
    let mut v = (frames as u64, step);
    loop {
        match segs.push(v) {
            Ok(()) => return true,
            Err(rtrb::PushError::Full(back)) => {
                if sh.stop.load(Ordering::Acquire) {
                    return false;
                }
                v = back;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
    }
}

/// The deck's resampler (rubato's trait isn't object-safe).
enum Rs {
    Fft(FftFixedIn<f32>),
    Sinc(SincFixedIn<f32>),
}

impl Rs {
    fn process(&mut self, input: &[&[f32]; 2], active: Option<&[bool]>) -> rubato::ResampleResult<Vec<Vec<f32>>> {
        match self {
            Rs::Fft(r) => r.process(input, active),
            Rs::Sinc(r) => r.process(input, active),
        }
    }
}

/// No resampling when the source already matches; the FFT resampler for a
/// plain rate change (e.g. 44.1 -> 48 kHz: exact, efficient); a 256-tap
/// windowed-sinc resampler for pitch shifts (arbitrary ratio, no rounding).
fn make_resampler(src_rate: u32, target: f64, out_rate: u32) -> Result<Option<Rs>, String> {
    let pitched = (target - out_rate as f64).abs() > 1e-6;
    if !pitched {
        if src_rate == out_rate {
            return Ok(None);
        }
        return FftFixedIn::<f32>::new(src_rate as usize, out_rate as usize, CHUNK, 2, 2).map(|r| Some(Rs::Fft(r))).map_err(|e| e.to_string());
    }
    // Resampler tier by device and battery (L9): full 256 taps unless the
    // phone is saving power (Eco: Low Power Mode, hot, low battery, oldest
    // iPhones), where 128 taps still keep aliasing below audibility.
    let sinc_len = match crate::devprofile::work_budget().dsp_quality {
        crate::devprofile::DspQuality::Eco => 128,
        _ => 256,
    };
    let params = SincInterpolationParameters { sinc_len, f_cutoff: 0.95, interpolation: SincInterpolationType::Cubic, oversampling_factor: 256, window: WindowFunction::BlackmanHarris2 };
    SincFixedIn::<f32>::new(target / src_rate as f64, 1.0, params, CHUNK, 2).map(|r| Some(Rs::Sinc(r))).map_err(|e| e.to_string())
}

fn decode_loop(
    fmt: &mut dyn symphonia::core::formats::FormatReader,
    dec: &mut dyn symphonia::core::codecs::Decoder,
    track_id: u32,
    src_rate: u32,
    target: f64,
    out_rate: u32,
    tempo: Tempo,
    mut trim: lumisound_media::gapless::Trim,
    mut prod: rtrb::Producer<f32>,
    mut segs: rtrb::Producer<(u64, f64)>,
    sh: &DeckShared,
    stats: &mut DecodeStats,
) -> Result<(), String> {
    let mut wsola = super::stretch::Wsola::new(tempo.stretch_ratio * tempo.nudge.map_or(1.0, |n| n.start));
    let mut out_frames: u64 = 0;
    let mut stretched: Vec<f32> = Vec::with_capacity(CHUNK * 8);
    let mut resampler = make_resampler(src_rate, target, out_rate)?;
    let mut pending: [Vec<f32>; 2] = [Vec::with_capacity(CHUNK * 2), Vec::with_capacity(CHUNK * 2)];
    let mut sbuf: Option<SampleBuffer<f32>> = None;
    let mut inter = Vec::with_capacity(CHUNK * 4);
    let mut emit = |data: &[f32], prod: &mut rtrb::Producer<f32>| -> bool {
        let n = match tempo.nudge {
            Some(n) if !sh.nudge_off.load(Ordering::Relaxed) => n.at(out_frames),
            _ => 1.0,
        };
        wsola.set_ratio(tempo.stretch_ratio * n);
        let step = tempo.speed * n / tempo.out_rate as f64;
        let out: &[f32] = if wsola.can_bypass() {
            data
        } else {
            stretched.clear();
            wsola.process(data, &mut stretched);
            if wsola.is_identity() {
                wsola.drain_identity(&mut stretched);
            }
            &stretched
        };
        out_frames += (out.len() / 2) as u64;
        push_seg(&mut segs, out.len() / 2, step, sh) && push_all(prod, out, sh)
    };
    let mut flush = |pending: &mut [Vec<f32>; 2], rs: &mut Option<Rs>, prod: &mut rtrb::Producer<f32>, inter: &mut Vec<f32>, last: bool| -> bool {
        match rs {
            None => {
                let n = pending[0].len();
                inter.clear();
                for i in 0..n {
                    inter.push(pending[0][i]);
                    inter.push(pending[1][i]);
                }
                pending[0].clear();
                pending[1].clear();
                emit(inter, prod)
            }
            Some(r) => {
                while pending[0].len() >= CHUNK || (last && !pending[0].is_empty()) {
                    // The final partial chunk is zero-padded to CHUNK; keep
                    // only the output its real frames account for (the
                    // padding was a short silence at the end of the track).
                    let real = pending[0].len().min(CHUNK);
                    if pending[0].len() < CHUNK {
                        pending[0].resize(CHUNK, 0.0);
                        pending[1].resize(CHUNK, 0.0);
                    }
                    let input = [&pending[0][..CHUNK], &pending[1][..CHUNK]];
                    let Ok(out) = r.process(&input, None) else { return false };
                    inter.clear();
                    let keep = if real < CHUNK { ((real as f64 * out[0].len() as f64 / CHUNK as f64).round() as usize).min(out[0].len()) } else { out[0].len() };
                    for i in 0..keep {
                        inter.push(out[0][i]);
                        inter.push(out[1][i]);
                    }
                    pending[0].drain(..CHUNK);
                    pending[1].drain(..CHUNK);
                    if !emit(inter, prod) {
                        return false;
                    }
                }
                true
            }
        }
    };
    loop {
        if sh.stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let packet = match fmt.next_packet() {
            Ok(p) => p,
            Err(Error::IoError(e)) => {
                // UnexpectedEof is the normal end; anything else is a read error.
                if e.kind() != std::io::ErrorKind::UnexpectedEof {
                    stats.read_error = Some(e.to_string());
                }
                break;
            }
            Err(Error::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let t0 = std::time::Instant::now();
        let decoded = match dec.decode(&packet) {
            Ok(d) => d,
            Err(Error::DecodeError(_)) => {
                stats.decode_errors += 1;
                continue;
            }
            Err(e) => return Err(e.to_string()),
        };
        stats.decode_secs += t0.elapsed().as_secs_f64();
        stats.frames += decoded.frames() as u64;
        let spec = *decoded.spec();
        let ch = spec.channels.count().max(1);
        let need = decoded.capacity() * ch;
        if sbuf.as_ref().is_none_or(|b| b.capacity() < need) {
            sbuf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
        }
        let b = sbuf.as_mut().unwrap();
        b.copy_interleaved_ref(decoded);
        let keep = trim.keep(b.samples().len() / ch);
        for f in b.samples()[keep.start * ch..keep.end * ch].chunks(ch) {
            let (l, r) = if ch == 1 { (f[0], f[0]) } else { (f[0], f[1]) };
            pending[0].push(l);
            pending[1].push(r);
        }
        if !flush(&mut pending, &mut resampler, &mut prod, &mut inter, false) {
            return Ok(());
        }
        if trim.done() {
            break; // the rest is encoder padding
        }
    }
    flush(&mut pending, &mut resampler, &mut prod, &mut inter, true);
    // The stretcher still holds the last analysis window: without this the
    // final ~85 ms of every track went missing at any speed/pitch but 1.
    if !wsola.can_bypass() {
        stretched.clear();
        wsola.finish(&mut stretched);
        let n = match tempo.nudge {
            Some(n) if !sh.nudge_off.load(Ordering::Relaxed) => n.at(out_frames),
            _ => 1.0,
        };
        let step = tempo.speed * n / tempo.out_rate as f64;
        let _ = push_seg(&mut segs, stretched.len() / 2, step, sh) && push_all(&mut prod, &stretched, sh);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Everything a deck plays, as interleaved stereo.
    fn play_all(path: &str, start: f64) -> (Deck, Vec<f32>) {
        let mut d = open(1, path, start, 44_100, 1.0, 1.0, 0.0, None, Arc::new(super::super::mixer::Telemetry::default())).unwrap();
        let mut out = Vec::new();
        let t0 = std::time::Instant::now();
        while !d.drained() && t0.elapsed().as_secs() < 20 {
            while let Ok(v) = d.ring.pop() {
                out.push(v);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        while let Ok(v) = d.ring.pop() {
            out.push(v);
        }
        (d, out)
    }

    /// AAC in M4A plays without its encoder priming or end padding: the
    /// music starts on the first frame and the length is exact.
    #[test]
    fn aac_m4a_is_gapless() {
        let dir = std::env::temp_dir().join(format!("deck-gapless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let m4a = dir.join("t.m4a");
        let made = std::process::Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100:duration=2", "-ac", "2", "-c:a", "aac", "-b:a", "192k"])
            .arg(&m4a)
            .status()
            .is_ok_and(|s| s.success());
        if !made {
            eprintln!("ffmpeg not installed: skipping");
            return;
        }
        let (d, out) = play_all(m4a.to_str().unwrap(), 0.0);
        let frames = out.len() / 2;
        assert!((frames as i64 - 88_200).abs() <= 2, "played {frames} frames, want 88200");
        assert!((d.duration() - 2.0).abs() < 0.001, "duration {}", d.duration());
        // No priming silence: the first 5 ms already carry the tone.
        let head = &out[..440];
        let rms = (head.iter().map(|v| v * v).sum::<f32>() / head.len() as f32).sqrt();
        assert!(rms > 0.05, "head rms {rms}: priming silence still there");
        // A seek lands on music time.
        let (d, out) = play_all(m4a.to_str().unwrap(), 1.0);
        assert!((d.start_offset - 1.0).abs() < 0.03, "seek landed at {}", d.start_offset);
        let left = d.start_offset + (out.len() / 2) as f64 / 44_100.0;
        assert!((left - 2.0).abs() < 0.002, "seeked deck ends at {left}s");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
