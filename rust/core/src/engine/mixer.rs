//! The realtime mixer. Owned by the audio callback; the control side talks
//! to it only through lock-free queues (commands in, events out) and a few
//! atomics, so the callback never blocks.

use super::deck::Deck;
use super::fade::FadeCurve;
use super::boost::{BoostRoute, LumiBoost};
use super::dsp::{Biquad, Compressor, Limiter, Ramp, Reverb, Shape, Vibrato};
use super::eq::LumiEq;
use super::fx::{Character, FxCharacter};
use super::immersive::{Orbit, OrbitFocus, Upmix};
use super::pro::{Contour, Correction, CorrectionSet, PeqBand};
use super::space::{LumiSpace, SpatialMode, HEAD_RADIUS};
use super::studio::{Studio, StudioSet, StudioSettings};
use super::health::{EngineIncident, Health, IncidentKind, PlaybackPhase, SLOW_START_MS, atomic_max};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

pub enum Cmd {
    Play,
    Pause { fade_frames: u64 },
    Volume(f32),
    /// Per-track gain (ReplayGain / normalization) for the playing deck, linear.
    TrackGain(f32),
    Eq { gains: [f32; 10], enabled: bool, loudness_match: bool, glide_secs: f32 },
    /// LumiFX character stage (band limits, drive, crush, width).
    Character(FxCharacter),
    /// LumiBoost amount (dB, 0 = off) and output route profile.
    Boost { db: f32, route: BoostRoute },
    Effects { reverb_wet: f32, reverb_preset: String, mono: bool, night: bool },
    /// 8D auto-pan (Hz, 0 = off) and tremolo (Hz, depth 0…1; 0 = off).
    /// LumiSpace mode and head yaw (degrees).
    Spatial { mode: SpatialMode, yaw_deg: f32 },
    Modulation { pan_hz: f32, tremolo_hz: f32, tremolo_depth: f32, vibrato_hz: f32, vibrato_semitones: f32 },
    /// Replace the playing deck immediately (load / seek).
    Replace(Box<Deck>),
    /// Gapless successor: starts the frame the current deck drains.
    QueueNext(Box<Deck>),
    ClearNext,
    /// Fade the current deck out and `deck` in over `frames`.
    Crossfade { deck: Box<Deck>, frames: u64, curve: FadeCurve },
    /// Queued successor with a planned blend (Smart Crossfade): the fade
    /// starts the frame the playing deck reaches `cue.at_pos`.
    QueueBlend { deck: Box<Deck>, cue: BlendCue },
    /// Same track reopened with new speed/pitch, starting a little ahead of
    /// the playing position: swapped in with a short crossfade the moment the
    /// playing deck reaches its start (no gap, no jump back).
    Retune(Box<Deck>),
    Stop,
    /// Lumi Pure: bypass every effect stage; true-peak limiting; output
    /// ceiling (dBFS, lower on lossy wireless links).
    Master { pure: bool, true_peak: bool, ceiling_db: f32 },
    /// Loudness contour for the system volume (0…1).
    Contour { enabled: bool, system_volume: f32 },
    /// Headphone correction + Hearing Tune filters (designed off-thread).
    Correction(Box<CorrectionCmd>),
    /// Spatial Surround upmix and 8D Pro orbit (lap 0 = off).
    Immersive { surround: bool, lap_secs: f32, focus: OrbitFocus, height: bool },
    /// The listener's head radius (cm) and pinna notch (Hz).
    Head { radius_cm: f32, pinna_hz: f32 },
    /// EQ Studio (designed off-thread).
    Studio(Box<StudioCmd>),
    /// LumiBoost 2.0 band shares (× the route profile, 0…1.5 per band).
    BoostShares([f32; 5]),
}

/// The settings (kept for rate changes) and their designed set.
pub struct StudioCmd {
    pub settings: StudioSettings,
    pub set: StudioSet,
}

/// The bands (kept for rate changes) and their designed filters.
pub struct CorrectionCmd {
    pub left: Vec<PeqBand>,
    pub right: Vec<PeqBand>,
    pub preamp_db: f32,
    pub set: CorrectionSet,
}

/// When and how a queued blend runs.
#[derive(Clone, Copy, Debug)]
pub struct BlendCue {
    /// Playing-deck track time (s) at which the fade starts.
    pub at_pos: f64,
    pub frames: u64,
    pub curve: FadeCurve,
    /// Bass swap: (frame into the fade where the bass changes hands, frames it takes).
    pub swap: Option<(u64, u64)>,
}

/// Bass swap in progress: each deck is split at 180 Hz (low = low-pass,
/// high = the rest, so the two always sum back to the input). Highs follow
/// the fade; the outgoing bass holds until `at`, then the basses trade
/// places over `len` frames.
struct Swap {
    frame: u64,
    at: u64,
    len: u64,
    total: u64,
    lp_out: Biquad,
    lp_in: Biquad,
}

impl Swap {
    #[inline]
    fn in_low(&self) -> f32 {
        if self.frame <= self.at {
            0.0
        } else {
            ((self.frame - self.at) as f32 / self.len.max(1) as f32).min(1.0)
        }
    }
}

pub enum Event {
    /// The playing deck drained with nothing queued.
    Ended { id: u64 },
    /// A queued or crossfaded deck became the playing one.
    Started { id: u64 },
    /// The deck decoder failed before producing audio.
    Failed { id: u64 },
    /// Hand finished decks back so they are freed off the audio thread.
    Retire(Box<Deck>),
    /// Health incident (timestamped and logged off the audio thread).
    Incident(EngineIncident),
    /// Anything else to free off the audio thread.
    Garbage(Box<dyn std::any::Any + Send>),
}

/// Wait-free ring of the most recent output (mono) for visualizers.
pub struct Tap {
    buf: Box<[std::sync::atomic::AtomicU32]>,
    pos: std::sync::atomic::AtomicUsize,
}

impl Default for Tap {
    fn default() -> Self {
        Self { buf: (0..16_384).map(|_| std::sync::atomic::AtomicU32::new(0)).collect(), pos: Default::default() }
    }
}

impl Tap {
    #[inline]
    fn push(&self, v: f32) {
        let p = self.pos.load(Ordering::Relaxed);
        self.buf[p % self.buf.len()].store(v.to_bits(), Ordering::Relaxed);
        self.pos.store(p.wrapping_add(1), Ordering::Release);
    }

    /// The latest `n` samples, oldest first.
    pub fn latest(&self, n: usize) -> Vec<f32> {
        let n = n.min(self.buf.len());
        let end = self.pos.load(Ordering::Acquire);
        (0..n).map(|i| f32::from_bits(self.buf[(end.wrapping_sub(n).wrapping_add(i)) % self.buf.len()].load(Ordering::Relaxed))).collect()
    }
}

/// Published by the callback for the control side.
#[derive(Default)]
pub struct Telemetry {
    pub tap: Tap,
    pub position_bits: AtomicU64,
    pub duration_bits: AtomicU64,
    pub playing: AtomicBool,
    pub deck_id: AtomicU64,
    /// Peak levels (L, R) of the last buffer, f32 bits packed.
    pub levels_bits: AtomicU64,
    /// LumiBoost's deepest gain reduction in the last buffer (dB ≤ 0, f32 bits).
    pub boost_reduction_bits: AtomicU32,
    pub health: Health,
}


pub struct Mixer {
    rate: u32,
    cur: Option<Box<Deck>>,
    next: Option<Box<Deck>>,
    fading: Option<(Box<Deck>, Ramp)>,
    /// Pending retune of the playing track (see `Cmd::Retune`).
    retune: Option<Box<Deck>>,
    /// Planned blend into `next` (see `Cmd::QueueBlend`).
    blend: Option<BlendCue>,
    swap: Option<Swap>,
    fade_in: Ramp,
    /// Style of the running fade (`fade_in` = incoming progress, the
    /// fading deck's ramp = 1 − progress).
    curve: FadeCurve,
    master: Ramp,
    volume: f32,
    playing: bool,
    pausing: bool,
    eq: LumiEq,
    character: Character,
    boost: LumiBoost,
    reverb: Reverb,
    /// Last settings, to rebuild the rate-dependent processors (`set_rate`).
    reverb_preset: String,
    spatial_yaw: f32,
    comp: Compressor,
    limiter: Limiter,
    mono: bool,
    spatial: LumiSpace,
    pan_hz: f32,
    pan_phase: f32,
    trem_hz: f32,
    trem_depth: f32,
    trem_phase: f32,
    vibrato: Vibrato,
    pure: bool,
    true_peak: bool,
    ceiling_db: f32,
    contour: Contour,
    contour_set: (bool, f32),
    correction: Correction,
    correction_spec: Option<Box<CorrectionCmd>>,
    studio: Studio,
    studio_spec: Option<Box<StudioCmd>>,
    upmix: Upmix,
    orbit: Orbit,
    immersive: (bool, f32, OrbitFocus, bool),
    head: (f32, f32),
    cmds: rtrb::Consumer<Cmd>,
    events: rtrb::Producer<Event>,
    pub tele: Arc<Telemetry>,
    mon: Monitor,
}

/// Per-episode state for health incidents (audio thread only).
#[derive(Default)]
struct Monitor {
    /// Frames of silence in the current underrun episode of the playing deck…
    cur_starve: u64,
    cur_starve_phase: Option<PlaybackPhase>,
    /// …and of the fading-out deck during a crossfade.
    fade_starve: u64,
    last_render: Option<std::time::Instant>,
    last_playing: bool,
    clip_run: u64,
    last_clip_incident: u64,
    frames: u64,
    /// `frames` at the last processor rebuild (NaN recovery), 0 = never.
    last_rebuild: u64,
}

/// A setting from the app as a number the DSP can use: NaN/Inf (a bad
/// slider value, a division by zero upstream) become `fallback`. `clamp`
/// passes NaN straight through, and one NaN gain poisons a filter's state
/// for good: the output then stays silent until the app is restarted.
#[inline]
fn fin(x: f32, fallback: f32) -> f32 {
    if x.is_finite() { x } else { fallback }
}

impl Mixer {
    pub fn new(rate: u32, cmds: rtrb::Consumer<Cmd>, events: rtrb::Producer<Event>, tele: Arc<Telemetry>) -> Self {
        Self { rate, cur: None, next: None, fading: None, retune: None, blend: None, swap: None, fade_in: Ramp::new(1.0), curve: FadeCurve::EqualPower, master: Ramp::new(0.0), volume: 1.0, playing: false, pausing: false, eq: LumiEq::new(rate as f32), character: Character::new(rate as f32), boost: LumiBoost::new(rate as f32), reverb: Reverb::new(rate as f32), reverb_preset: String::new(), spatial_yaw: 0.0, comp: Compressor::new(rate as f32), limiter: Limiter::new(rate as f32), mono: false, spatial: LumiSpace::new(rate as f32), pan_hz: 0.0, pan_phase: 0.0, trem_hz: 0.0, trem_depth: 0.0, trem_phase: 0.0, vibrato: Vibrato::new(rate as f32), pure: false, true_peak: false, ceiling_db: -0.3, contour: Contour::new(rate as f32), contour_set: (false, 1.0), correction: Correction::new(rate as f32), correction_spec: None, studio: Studio::new(rate as f32), studio_spec: None, upmix: Upmix::new(rate as f32), orbit: Orbit::new(rate as f32), immersive: (false, 0.0, OrbitFocus::Full, true), head: (HEAD_RADIUS, 8200.0), cmds, events, tele, mon: Monitor::default() }
    }

    fn retire(&mut self, d: Box<Deck>) {
        let _ = self.events.push(Event::Retire(d));
    }

    fn incident(&mut self, kind: IncidentKind, phase: PlaybackPhase, deck_id: u64, position: f64, value: f64, budget_ms: f64) {
        if self.events.push(Event::Incident(EngineIncident { kind, phase, deck_id, position, value, budget_ms, message: None, at: 0.0 })).is_err() {
            self.tele.health.incidents_dropped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    fn frames_ms(&self, frames: u64) -> f64 {
        frames as f64 * 1000.0 / self.rate as f64
    }

    /// Ends an underrun episode of the playing deck (audio came back or the deck changed).
    fn end_cur_starve(&mut self, deck_id: u64, position: f64) {
        if self.mon.cur_starve > 0 {
            let (frames, phase) = (self.mon.cur_starve, self.mon.cur_starve_phase.unwrap_or(PlaybackPhase::Playing));
            self.mon.cur_starve = 0;
            self.mon.cur_starve_phase = None;
            let ms = self.frames_ms(frames);
            self.tele.health.underrun_events.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            self.incident(IncidentKind::Underrun, phase, deck_id, position, ms, 0.0);
        }
    }

    fn short_fade(&self) -> u64 {
        (self.rate / 100) as u64 // 10 ms de-click
    }

    fn apply(&mut self, c: Cmd) {
        match c {
            Cmd::Play => {
                self.playing = true;
                self.pausing = false;
                self.master.to(self.volume, self.short_fade());
            }
            Cmd::Pause { fade_frames } => {
                self.pausing = true;
                self.master.to(0.0, fade_frames.max(self.short_fade()));
            }
            Cmd::Volume(v) => {
                self.volume = fin(v, self.volume).clamp(0.0, 2.0);
                if self.playing && !self.pausing {
                    self.master.to(self.volume, self.short_fade() * 3);
                }
            }
            Cmd::TrackGain(g) => {
                if let Some(d) = self.cur.as_mut() {
                    d.set_gain(fin(g, 1.0).clamp(0.0, 4.0));
                }
            }
            Cmd::Eq { gains, enabled, loudness_match, glide_secs } => {
                self.eq.enabled = enabled;
                self.eq.loudness_match = loudness_match;
                self.eq.set_gains_over(&gains.map(|g| fin(g, 0.0)), fin(glide_secs, 0.06));
            }
            Cmd::Character(c) => {
                self.character.set(c);
            }
            Cmd::Boost { db, route } => {
                self.boost.set_route(route);
                self.boost.set_amount(fin(db, 0.0));
            }
            Cmd::Effects { reverb_wet, reverb_preset, mono, night } => {
                self.reverb.set_wet(fin(reverb_wet, 0.0));
                self.reverb.set_preset(&reverb_preset);
                self.reverb_preset = reverb_preset;
                self.mono = mono;
                self.comp.enabled = night;
            }
            Cmd::Spatial { mode, yaw_deg } => {
                let yaw_deg = fin(yaw_deg, 0.0);
                if self.immersive.0 {
                    self.upmix.set(true, yaw_deg, self.head.0, self.head.1);
                }
                self.spatial.set_mode(mode);
                self.spatial.set_yaw(yaw_deg);
                self.spatial_yaw = yaw_deg;
            }
            Cmd::Modulation { pan_hz, tremolo_hz, tremolo_depth, vibrato_hz, vibrato_semitones } => {
                self.vibrato.set(fin(vibrato_hz, 0.0), fin(vibrato_semitones, 0.0));
                self.pan_hz = fin(pan_hz, 0.0).clamp(0.0, 4.0);
                self.trem_hz = fin(tremolo_hz, 0.0).clamp(0.0, 20.0);
                self.trem_depth = fin(tremolo_depth, 0.0).clamp(0.0, 1.0);
            }
            Cmd::Replace(d) => {
                self.swap = None;
                if let Some(old) = self.retune.take() {
                    self.retire(old);
                }
                if let Some(o) = self.cur.as_ref().map(|o| (o.id, o.position())) {
                    self.end_cur_starve(o.0, o.1);
                }
                self.mon.fade_starve = 0;
                if let Some((f, _)) = self.fading.take() {
                    self.retire(f);
                }
                // Seek / load: a 10 ms micro-crossfade from the old position to
                // the new one instead of a hard cut (which clicks on any
                // waveform that isn't at a zero crossing).
                let xf = self.short_fade();
                match self.cur.replace(d) {
                    Some(old) if self.playing && old.frames_played > 0 => {
                        let mut down = Ramp::new(1.0);
                        down.to(0.0, xf);
                        self.fading = Some((old, down));
                        self.curve = FadeCurve::EqualPower;
                        self.fade_in = Ramp::new(0.0);
                        self.fade_in.to(1.0, xf);
                    }
                    Some(old) => {
                        self.retire(old);
                        self.fade_in = Ramp::new(1.0);
                    }
                    None => self.fade_in = Ramp::new(1.0),
                }
                let id = self.cur.as_ref().unwrap().id;
                self.tele.deck_id.store(id, Ordering::Relaxed);
            }
            Cmd::QueueNext(d) => {
                self.blend = None;
                if let Some(old) = self.next.replace(d) {
                    self.retire(old);
                }
            }
            Cmd::QueueBlend { deck, cue } => {
                if let Some(old) = self.next.replace(deck) {
                    self.retire(old);
                }
                self.blend = Some(cue);
            }
            Cmd::ClearNext => {
                self.blend = None;
                if let Some(old) = self.next.take() {
                    self.retire(old);
                }
            }
            Cmd::Crossfade { deck, frames, curve } => {
                self.swap = None;
                if let Some(old) = self.retune.take() {
                    self.retire(old);
                }
                if let Some(o) = self.cur.as_ref().map(|o| (o.id, o.position())) {
                    self.end_cur_starve(o.0, o.1);
                }
                self.mon.fade_starve = 0;
                self.curve = curve;
                if let Some((f, _)) = self.fading.take() {
                    self.retire(f);
                }
                let id = deck.id;
                match self.cur.replace(deck) {
                    Some(old) => {
                        let mut down = Ramp::new(1.0);
                        down.to(0.0, frames);
                        self.fading = Some((old, down));
                        self.fade_in = Ramp::new(0.0);
                        self.fade_in.to(1.0, frames);
                    }
                    None => self.fade_in = Ramp::new(1.0),
                }
                self.tele.deck_id.store(id, Ordering::Relaxed);
                let _ = self.events.push(Event::Started { id });
            }
            Cmd::Retune(d) => {
                if self.cur.as_ref().is_some_and(|c| c.id == d.id) {
                    if let Some(old) = self.retune.replace(d) {
                        self.retire(old);
                    }
                } else {
                    self.retire(d);
                }
            }
            Cmd::Master { pure, true_peak, ceiling_db } => {
                let ceiling_db = fin(ceiling_db, -0.3);
                self.pure = pure;
                self.true_peak = true_peak;
                self.ceiling_db = ceiling_db;
                self.limiter.set_true_peak(true_peak);
                self.limiter.set_ceiling_db(ceiling_db);
            }
            Cmd::Contour { enabled, system_volume } => {
                let system_volume = fin(system_volume, 1.0);
                self.contour_set = (enabled, system_volume);
                self.contour.set(enabled, system_volume);
            }
            Cmd::Correction(c) => {
                self.correction.install(&c.set);
                if let Some(old) = self.correction_spec.replace(c) {
                    let _ = self.events.push(Event::Garbage(old));
                }
            }
            Cmd::Studio(c) => {
                self.studio.install(&c.set);
                if let Some(old) = self.studio_spec.replace(c) {
                    let _ = self.events.push(Event::Garbage(old));
                }
            }
            Cmd::BoostShares(sh) => self.boost.set_shares(sh),
            Cmd::Immersive { surround, lap_secs, focus, height } => {
                self.immersive = (surround, lap_secs, focus, height);
                self.upmix.set(surround, self.spatial_yaw, self.head.0, self.head.1);
                self.orbit.set(lap_secs, focus, height, self.head.0);
            }
            Cmd::Head { radius_cm, pinna_hz } => {
                self.head = ((radius_cm / 100.0).clamp(0.075, 0.10), pinna_hz.clamp(6500.0, 10_000.0));
                self.spatial.set_head(radius_cm, pinna_hz);
                let (sur, lap, focus, height) = self.immersive;
                self.upmix.set(sur, self.spatial_yaw, self.head.0, self.head.1);
                self.orbit.set(lap, focus, height, self.head.0);
            }
            Cmd::Stop => {
                self.swap = None;
                self.blend = None;
                if let Some(old) = self.retune.take() {
                    self.retire(old);
                }
                if let Some(o) = self.cur.as_ref().map(|o| (o.id, o.position())) {
                    self.end_cur_starve(o.0, o.1);
                }
                self.mon.fade_starve = 0;
                self.playing = false;
                self.pausing = false;
                self.master = Ramp::new(0.0);
                for d in [self.cur.take(), self.next.take(), self.fading.take().map(|f| f.0)].into_iter().flatten() {
                    self.retire(d);
                }
            }
        }
    }

    /// Fill `out` (interleaved stereo f32).
    /// Apply queued commands without rendering: used by the control side
    /// when the output callback isn't running (interrupted session, dead
    /// route), so play/pause/seek still take effect instead of piling up.
    /// Follow the output device to a new sample rate: rebuild every
    /// rate-dependent processor with its current settings. The decks are
    /// reopened at the new rate by the engine (see `AudioEngine::adopt_device_rate`).
    pub fn set_rate(&mut self, rate: u32) {
        if rate == self.rate || rate == 0 {
            return;
        }
        self.rate = rate;
        self.rebuild_processors();
    }

    /// Fresh rate-dependent processors (EQ, character, boost, reverb,
    /// compressor, limiter, space, vibrato, contour, correction, immersive),
    /// carrying every setting over. For a new device rate, and to recover
    /// when a processor's state blew up (see `render`).
    fn rebuild_processors(&mut self) {
        let r = self.rate as f32;
        let (eq_on, gains, lm) = (self.eq.enabled, self.eq.gains(), self.eq.loudness_match);
        self.eq = LumiEq::new(r);
        self.eq.enabled = eq_on;
        self.eq.loudness_match = lm;
        self.eq.set_gains(&gains);
        let character = self.character.settings();
        self.character = Character::new(r);
        self.character.set(character);
        let (amount, route, shares) = (self.boost.amount_target(), self.boost.route(), self.boost.shares());
        self.boost = LumiBoost::new(r);
        self.boost.set_shares(shares);
        self.boost.set_route(route);
        self.boost.set_amount(amount);
        let wet = self.reverb.wet_target();
        self.reverb = Reverb::new(r);
        if !self.reverb_preset.is_empty() {
            self.reverb.set_preset(&self.reverb_preset);
        }
        self.reverb.set_wet(wet);
        let night = self.comp.enabled;
        self.comp = Compressor::new(r);
        self.comp.enabled = night;
        self.limiter = Limiter::new(r);
        let mode = self.spatial.mode();
        self.spatial = LumiSpace::new(r);
        self.spatial.set_mode(mode);
        self.spatial.set_yaw(self.spatial_yaw);
        let (hz, st) = self.vibrato.settings();
        self.vibrato = Vibrato::new(r);
        self.vibrato.set(hz, st);
        self.spatial.set_head(self.head.0 * 100.0, self.head.1);
        self.limiter.set_true_peak(self.true_peak);
        self.limiter.set_ceiling_db(self.ceiling_db);
        self.contour = Contour::new(r);
        self.contour.set(self.contour_set.0, self.contour_set.1);
        self.correction = Correction::new(r);
        if let Some(c) = self.correction_spec.as_mut() {
            c.set = Correction::prepare(&c.left, &c.right, c.preamp_db, r);
            self.correction.install(&c.set);
        }
        self.studio = Studio::new(r);
        if let Some(c) = self.studio_spec.as_mut() {
            c.set = Studio::prepare(&c.settings, r);
            self.studio.install(&c.set);
        }
        let (sur, lap, focus, height) = self.immersive;
        self.upmix = Upmix::new(r);
        self.upmix.set(sur, self.spatial_yaw, self.head.0, self.head.1);
        self.orbit = Orbit::new(r);
        self.orbit.set(lap, focus, height, self.head.0);
    }

    /// (id, path, gain, position) of the playing deck and (id, path, gain)
    /// of the queued one, for reopening at a new rate.
    pub fn reopen_targets(&self) -> (Option<(u64, String, f32, f64)>, Option<(u64, String, f32, f64)>) {
        (
            self.cur.as_ref().map(|d| (d.id, d.path.clone(), d.gain, d.position())),
            // A queued deck keeps its start (Skip Silent Intros offset).
            self.next.as_ref().map(|d| (d.id, d.path.clone(), d.gain, d.start_offset)),
        )
    }

    pub fn drain_commands(&mut self) {
        while let Ok(c) = self.cmds.pop() {
            self.apply(c);
        }
    }

    /// Tests: every audible deck has `frames` buffered (or finished decoding),
    /// so an offline render can't outrun a slow (debug-build) decoder.
    #[cfg(test)]
    pub(crate) fn decks_ready(&self, frames: usize) -> bool {
        let ok = |d: &super::deck::Deck| d.buffered_frames() >= frames || d.shared.eof.load(Ordering::Acquire);
        self.cur.as_ref().is_none_or(|d| ok(d)) && self.fading.as_ref().is_none_or(|(d, _)| ok(d))
    }

    /// Swap in a pending retune deck once it is buffered and the playing deck
    /// has reached its start. If it opened late (start already passed), the
    /// frames it is behind are dropped from its ring so it lines up exactly.
    fn step_retune(&mut self) {
        let Some(cur) = self.cur.as_ref() else {
            if let Some(d) = self.retune.take() {
                self.retire(d);
            }
            return;
        };
        let rt = self.retune.as_mut().unwrap();
        if rt.shared.failed.load(Ordering::Acquire) || (rt.drained() && rt.frames_played == 0 && rt.ring.slots() == 0) {
            let d = self.retune.take().unwrap();
            self.retire(d);
            return;
        }
        if cur.drained() {
            // Track ended first: the gapless/next logic takes over.
            let d = self.retune.take().unwrap();
            self.retire(d);
            return;
        }
        let pos = cur.position();
        // Catch up: drop what the retune deck has buffered for audio already played.
        while rt.position() + rt.seg_step_now() * 0.5 < pos && rt.ring.slots() >= 2 {
            let _ = rt.ring.pop();
            let _ = rt.ring.pop();
            rt.advance();
            rt.frames_played -= 1;
        }
        let prefill = start_prefill_samples(self.rate);
        let ready = rt.ring.slots() >= prefill || rt.shared.eof.load(Ordering::Acquire);
        if !ready || rt.position() > pos + cur.seg_step_now() * 0.5 {
            return;
        }
        let new = self.retune.take().unwrap();
        let mut new = new;
        new.handed_over = self.cur.as_ref().is_some_and(|c| c.handed_over);
        if let Some(o) = self.cur.as_ref().map(|o| (o.id, o.position())) {
            self.end_cur_starve(o.0, o.1);
        }
        self.mon.fade_starve = 0;
        if let Some((f, _)) = self.fading.take() {
            self.retire(f);
        }
        // 30 ms equal-power swap: both decks play the same music at the same
        // spot, so the change of pitch is all that is heard.
        let xf = (self.rate as u64 * 3) / 100;
        let (gain, target) = self.cur.as_ref().map_or((new.gain, new.gain_target), |c| (c.gain, c.gain_target));
        new.gain = gain;
        new.gain_target = target;
        // Mark as already playing so the start head-start isn't waited for twice.
        new.frames_played = new.frames_played.max(1);
        let old = self.cur.replace(new).unwrap();
        let mut down = Ramp::new(1.0);
        down.to(0.0, xf);
        self.fading = Some((old, down));
        self.curve = FadeCurve::EqualPower;
        self.fade_in = Ramp::new(0.0);
        self.fade_in.to(1.0, xf);
    }

    /// Start a planned blend once the playing deck reaches its cue and the
    /// incoming deck has its head start buffered.
    fn step_blend(&mut self) {
        let cue = self.blend.unwrap();
        let Some(c) = self.cur.as_ref() else { return };
        if c.position() + c.seg_step_now() * 0.5 < cue.at_pos {
            return;
        }
        let prefill = start_prefill_samples(self.rate);
        let Some(n) = self.next.as_ref() else {
            self.blend = None;
            return;
        };
        if n.ring.slots() < prefill && !n.shared.eof.load(Ordering::Acquire) {
            return;
        }
        self.blend = None;
        let deck = self.next.take().unwrap();
        self.apply(Cmd::Crossfade { deck, frames: cue.frames.max(1), curve: cue.curve });
        if let Some((at, len)) = cue.swap {
            let lp = Biquad::new(Shape::LowPass, 180.0, 0.0, std::f32::consts::FRAC_1_SQRT_2, self.rate as f32);
            let total = cue.frames.max(1);
            let at = at.min(total);
            self.swap = Some(Swap { frame: 0, at, len: len.max(1).min(total - at.min(total)).max(1), total, lp_out: lp, lp_in: lp });
        }
    }

    pub fn render(&mut self, out: &mut [f32]) {
        let t_start = std::time::Instant::now();
        self.tele.health.last_callback_ns.store(super::health::mono_ns(), Ordering::Relaxed);
        while let Ok(c) = self.cmds.pop() {
            self.apply(c);
        }
        let (mut pk_l, mut pk_r) = (0f32, 0f32);
        let (mut sq, mut nsq) = (0f32, 0u32);
        let (mut nonfinite, mut clipped, mut playing_frames) = (0u64, 0u64, 0u64);
        for frame in out.chunks_exact_mut(2) {
            let g = self.master.next();
            if self.pausing && self.master.done() {
                self.playing = false;
                self.pausing = false;
            }
            if !self.playing {
                // Keep the limiter's look-ahead line draining (silence in),
                // or its last 1.5 ms would be cut off: a click on pause.
                let (l, r) = self.limiter.process(0.0, 0.0);
                frame[0] = l;
                frame[1] = r;
                continue;
            }
            playing_frames += 1;
            let (mut l, mut r) = (0.0f32, 0.0f32);
            if self.retune.is_some() {
                self.step_retune();
            }
            if self.blend.is_some() {
                self.step_blend();
            }
            // Gapless hand-over the moment the current deck drains.
            if self.cur.as_ref().is_some_and(|d| d.drained()) {
                let old = self.cur.take().unwrap();
                let failed = old.frames_played == 0 && old.shared.failed.load(Ordering::Acquire);
                let id = old.id;
                self.retire(old);
                self.end_cur_starve(id, 0.0);
                // A planned blend that never started: the incoming deck was
                // decoded for a beat-matched fade that isn't happening, so it
                // drops the tempo nudge and plays at its own speed.
                let missed_blend = self.blend.take().is_some();
                if let Some(mut n) = self.next.take() {
                    if missed_blend {
                        n.shared.nudge_off.store(true, Ordering::Relaxed);
                    }
                    let nid = n.id;
                    n.handed_over = true;
                    self.cur = Some(n);
                    self.tele.deck_id.store(nid, Ordering::Relaxed);
                    let _ = self.events.push(if failed { Event::Failed { id } } else { Event::Started { id: nid } });
                } else {
                    let _ = self.events.push(if failed { Event::Failed { id } } else { Event::Ended { id } });
                }
            }
            let fading_now = self.fading.is_some();
            let mut starve: Option<(u64, f64, PlaybackPhase)> = None;
            let mut resumed: Option<(u64, f64)> = None;
            let mut first_audio: Option<(u64, f64, f64)> = None;
            let prefill = start_prefill_samples(self.rate);
            if let Some(d) = self.cur.as_mut() {
                // A track starts once a short head start is buffered (or the
                // decoder finished): starting on the first decoded packet ran
                // the ring dry a few ms later when the next one was late.
                let ready = d.frames_played > 0 || d.ring.slots() >= prefill || d.shared.eof.load(Ordering::Acquire);
                if d.frames_played == 0 && d.wanted_at.is_none() {
                    // Start latency runs from the first time the mixer wants
                    // this deck's audio, not from when it was opened: a deck
                    // queued minutes ahead (gapless, a planned blend) or
                    // loaded while paused used to be reported as a slow start.
                    d.wanted_at = Some(std::time::Instant::now());
                }
                if ready && d.ring.slots() >= 2 {
                    if d.frames_played == 0 {
                        // A deck opened just now (play, skip, seek) counts
                        // from its open: that wait is what the listener hears.
                        let since = d.wanted_at.map_or(0.0, |w| w.elapsed().as_secs_f64());
                        let fresh = d.wanted_at.is_some_and(|w| w.duration_since(d.opened_at).as_secs_f64() < 0.25);
                        let ms = if fresh { d.opened_at.elapsed().as_secs_f64() } else { since } * 1000.0;
                        first_audio = Some((d.id, d.position(), ms));
                    }
                    d.glide_gain();
                    let a = d.ring.pop().unwrap_or(0.0);
                    let b = d.ring.pop().unwrap_or(0.0);
                    let fi = self.curve.incoming(self.fade_in.next()) * d.gain;
                    if let Some(sw) = self.swap.as_mut() {
                        let (la, lb) = (sw.lp_in.process(0, a), sw.lp_in.process(1, b));
                        let gl = sw.in_low() * d.gain;
                        l += (a - la) * fi + la * gl;
                        r += (b - lb) * fi + lb * gl;
                    } else {
                        l += a * fi;
                        r += b * fi;
                    }
                    d.advance();
                    resumed = Some((d.id, d.position()));
                } else if d.frames_played > 0 && !d.drained() {
                    // Buffer empty mid-track: audible silence. (Before the first
                    // frame it's start latency, measured separately.)
                    let phase = if fading_now {
                        PlaybackPhase::Crossfade
                    } else if d.handed_over && (d.frames_played as f64) < self.rate as f64 * 2.0 {
                        PlaybackPhase::Handover
                    } else if (d.frames_played as f64) < self.rate as f64 * 0.5 {
                        PlaybackPhase::Starting
                    } else {
                        PlaybackPhase::Playing
                    };
                    starve = Some((d.id, d.position(), phase));
                }
            }
            if let Some((id, pos, ms)) = first_audio {
                let h = &self.tele.health;
                atomic_max(&h.start_latency_max_us, (ms * 1000.0) as u64);
                if ms > SLOW_START_MS {
                    h.slow_starts.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let phase = if fading_now { PlaybackPhase::Crossfade } else { PlaybackPhase::Starting };
                    self.incident(IncidentKind::SlowStart, phase, id, pos, ms, 0.0);
                }
            }
            if let Some((_, _, phase)) = starve {
                self.mon.cur_starve += 1;
                self.mon.cur_starve_phase.get_or_insert(phase);
                self.tele.health.underrun_frames.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            } else if let Some((id, pos)) = resumed {
                self.end_cur_starve(id, pos);
            }
            let mut fade_done = false;
            if let Some((d, ramp)) = self.fading.as_mut() {
                let fg = self.curve.outgoing(1.0 - ramp.next()) * d.gain;
                if d.ring.slots() >= 2 {
                    let a = d.ring.pop().unwrap_or(0.0);
                    let b = d.ring.pop().unwrap_or(0.0);
                    if let Some(sw) = self.swap.as_mut() {
                        let (la, lb) = (sw.lp_out.process(0, a), sw.lp_out.process(1, b));
                        let gl = (1.0 - sw.in_low()) * d.gain;
                        l += (a - la) * fg + la * gl;
                        r += (b - lb) * fg + lb * gl;
                    } else {
                        l += a * fg;
                        r += b * fg;
                    }
                    d.advance();
                    if self.mon.fade_starve > 0 {
                        let (frames, id, pos) = (self.mon.fade_starve, d.id, d.position());
                        self.mon.fade_starve = 0;
                        let ms = frames as f64 * 1000.0 / self.rate as f64;
                        self.tele.health.underrun_events.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let _ = self.events.push(Event::Incident(EngineIncident { kind: IncidentKind::Underrun, phase: PlaybackPhase::Crossfade, deck_id: id, position: pos, value: ms, budget_ms: 0.0, message: None, at: 0.0 }));
                    }
                } else if !d.drained() {
                    self.mon.fade_starve += 1;
                    self.tele.health.underrun_frames.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                }
                fade_done = ramp.done() || d.drained();
            }
            if let Some(sw) = self.swap.as_mut() {
                sw.frame += 1;
                if sw.frame >= sw.total || (self.fading.is_none() && sw.in_low() >= 1.0) {
                    self.swap = None;
                }
            }
            if fade_done {
                self.swap = None;
                let (d, _) = self.fading.take().unwrap();
                self.mon.fade_starve = 0;
                self.retire(d);
            }
            // Lumi Pure: nothing but volume, correction and the limiter.
            let fx = !self.pure;
            if fx {
                (l, r) = self.eq.process(l, r);
                (l, r) = self.character.process(l, r);
                (l, r) = self.reverb.process(l, r);
                (l, r) = self.comp.process(l, r);
            }
            if self.mono && fx {
                let m = (l + r) * 0.5;
                (l, r) = (m, m);
            }
            if fx {
                (l, r) = self.spatial.process(l, r);
                if self.upmix.active() {
                    (l, r) = self.upmix.process(l, r);
                }
                if self.orbit.active() {
                    (l, r) = self.orbit.process(l, r);
                }
            }
            let tau = std::f32::consts::TAU;
            if self.pan_hz > 0.0 && fx {
                // Constant-power balance swing: gains sqrt(1±x) keep L²+R²
                // steady as the sound circles (the old linear attenuation
                // dipped ~2 dB at each side). x = 0.6 gives the same 2:1
                // (6 dB) side-to-side ratio as before.
                self.pan_phase = (self.pan_phase + tau * self.pan_hz / self.rate as f32) % tau;
                let x = self.pan_phase.sin() * 0.6;
                l *= (1.0 - x).sqrt();
                r *= (1.0 + x).sqrt();
            }
            if fx {
                (l, r) = self.vibrato.process(l, r);
            }
            if self.trem_hz > 0.0 && self.trem_depth > 0.0 && fx {
                self.trem_phase = (self.trem_phase + tau * self.trem_hz / self.rate as f32) % tau;
                let lfo = 1.0 - self.trem_depth / 2.0 + self.trem_depth / 2.0 * self.trem_phase.sin();
                l *= lfo;
                r *= lfo;
            }
            if fx && self.contour.active() {
                (l, r) = self.contour.process(l, r);
            }
            if self.correction.active() {
                (l, r) = self.correction.process(l, r);
            }
            if fx && self.studio.active() {
                (l, r) = self.studio.process(l, r);
            }
            l *= g;
            r *= g;
            // Volume boost on the final level, ahead of the limiter.
            if fx {
                (l, r) = self.boost.process(l, r);
            }
            // NaN/Inf (a DSP state blow-up) must never reach the speaker.
            if !l.is_finite() || !r.is_finite() {
                nonfinite += 1;
                l = if l.is_finite() { l } else { 0.0 };
                r = if r.is_finite() { r } else { 0.0 };
            }
            if l.abs() > 1.0 || r.abs() > 1.0 {
                clipped += 1;
            }
            // Look-ahead limiter instead of a hard clip: EQ boosts, crossfade
            // overlap or reverb pushing past full scale are turned down
            // smoothly rather than squared off (harsh distortion).
            (l, r) = self.limiter.process(l, r);
            frame[0] = l.clamp(-1.0, 1.0);
            frame[1] = r.clamp(-1.0, 1.0);
            self.tele.tap.push((frame[0] + frame[1]) * 0.5);
            pk_l = pk_l.max(frame[0].abs());
            pk_r = pk_r.max(frame[1].abs());
            sq += frame[0] * frame[0] + frame[1] * frame[1];
            nsq += 2;
        }
        super::studio::note_output(sq, nsq);
        if let Some(d) = self.cur.as_ref() {
            self.tele.position_bits.store(d.position().to_bits(), Ordering::Relaxed);
            self.tele.duration_bits.store(d.duration().to_bits(), Ordering::Relaxed);
        }
        self.tele.playing.store(self.playing, Ordering::Relaxed);
        self.tele.boost_reduction_bits.store(self.boost.take_reduction().to_bits(), Ordering::Relaxed);
        self.tele.levels_bits.store(((pk_l.to_bits() as u64) << 32) | pk_r.to_bits() as u64, Ordering::Relaxed);
        // A processor produced NaN/Inf: its filter state stays poisoned, so
        // every later buffer would come out silent (scrubbed above). Rebuild
        // the processors with the same settings, at most every 2 s (it
        // allocates, so not on every bad buffer).
        if nonfinite > 0 && (self.mon.last_rebuild == 0 || self.mon.frames.saturating_sub(self.mon.last_rebuild) > self.rate as u64 * 2) {
            self.rebuild_processors();
            self.mon.last_rebuild = self.mon.frames.max(1);
            self.tele.health.dsp_rebuilds.fetch_add(1, Ordering::Relaxed);
        }
        self.account(out.len() / 2, t_start, playing_frames, nonfinite, clipped);
    }

    /// Callback-level health: render time vs budget, late callbacks,
    /// invalid samples and clipping episodes.
    fn account(&mut self, frames: usize, t_start: std::time::Instant, playing_frames: u64, nonfinite: u64, clipped: u64) {
        use std::sync::atomic::Ordering::Relaxed;
        let budget = frames as f64 / self.rate as f64;
        let took = t_start.elapsed().as_secs_f64();
        let load = if budget > 0.0 { took / budget } else { 0.0 };
        let deck = self.cur.as_ref().map(|d| (d.id, d.position())).unwrap_or((0, 0.0));
        let phase = if self.fading.is_some() { PlaybackPhase::Crossfade } else { PlaybackPhase::Playing };
        {
            let h = &self.tele.health;
            h.sample_rate.store(self.rate as u64, Relaxed);
            h.buffer_frames.store(frames as u64, Relaxed);
            h.callbacks.fetch_add(1, Relaxed);
            h.playing_frames.fetch_add(playing_frames, Relaxed);
            h.load_sum_micro.fetch_add((load * 1e6) as u64, Relaxed);
            atomic_max(&h.load_max_micro, (load * 1e6) as u64);
        }
        if playing_frames > 0 && load > 1.0 {
            self.tele.health.callback_overruns.fetch_add(1, Relaxed);
            self.incident(IncidentKind::CallbackOverrun, phase, deck.0, deck.1, took * 1000.0, budget * 1000.0);
        }
        // The OS should call back every ~budget; a gap well beyond it while
        // playing means the device or process was stalled (audible).
        if let Some(prev) = self.mon.last_render {
            let gap = t_start.duration_since(prev).as_secs_f64();
            if self.mon.last_playing && playing_frames > 0 && gap > budget * 2.5 + 0.005 && gap < 5.0 {
                self.tele.health.late_callbacks.fetch_add(1, Relaxed);
                self.incident(IncidentKind::LateCallback, phase, deck.0, deck.1, gap * 1000.0, budget * 1000.0);
            }
        }
        self.mon.last_render = Some(t_start);
        self.mon.last_playing = playing_frames > 0;
        if nonfinite > 0 {
            self.tele.health.nonfinite_samples.fetch_add(nonfinite, Relaxed);
            self.incident(IncidentKind::NonFinite, phase, deck.0, deck.1, nonfinite as f64, 0.0);
        }
        // Clipping: one incident per episode (rate-limited to every 5 s).
        self.mon.frames += frames as u64;
        if clipped > 0 {
            self.tele.health.clipped_samples.fetch_add(clipped, Relaxed);
            self.mon.clip_run += clipped;
        }
        if self.mon.clip_run > 0 && (clipped == 0 || self.mon.frames - self.mon.last_clip_incident > self.rate as u64 * 5) {
            if self.mon.clip_run as f64 > self.rate as f64 * 0.01 {
                let run = self.mon.clip_run as f64;
                self.incident(IncidentKind::Clipping, phase, deck.0, deck.1, run, 0.0);
                self.mon.last_clip_incident = self.mon.frames;
            }
            if clipped == 0 {
                self.mon.clip_run = 0;
            }
        }
    }
}

/// Head start (interleaved samples) a deck buffers before its first frame plays.
pub(crate) const START_PREFILL_MS: usize = 60;

#[inline]
pub(crate) fn start_prefill_samples(rate: u32) -> usize {
    rate as usize * START_PREFILL_MS / 1000 * 2
}
