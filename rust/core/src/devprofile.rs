//! Per-iPhone automatic tuning: one place that knows what *this* phone can
//! afford in CPU, GPU, memory and battery, and hands every system a budget.
//!
//! * **What the phone is** (read once, in Rust): `hw.machine` (model
//!   identifier), `hw.memsize`, `hw.perflevel0/1.physicalcpu` (performance /
//!   efficiency cores) through `sysctlbyname`, plus a table of chips, GPU
//!   cores and ProMotion per identifier. Unknown or future models fall back
//!   to the measured RAM and core counts, so a new iPhone is never treated
//!   as an old one.
//! * **What it can afford right now**: heat (thermal state), Low Power Mode,
//!   battery level / charging, foreground, memory left before jetsam
//!   (`os_proc_available_memory`) and recent memory warnings.
//!
//! `device_budget()` combines the two into [`DeviceBudget`]: image cache
//! size and decode size, how many covers may slide at once and at what frame
//! rate, analysis/conversion workers, DSP quality (resampler, limiter
//! oversampling, spectrum rate), decode-ahead seconds, download concurrency
//! and sync batching. It's cheap (a few atomics + one small struct) and the
//! result only changes when an input does (`device_budget_generation`).
//!
//! Playback itself is never starved: every budget keeps at least what
//! glitch-free audio needs; only optional work shrinks.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::Instant;

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DeviceTier {
    /// A11–A12 or ≤ 3 GB (iPhone 8/X/XS/XR).
    Low,
    /// A13–A14 (iPhone 11/12, SE 2).
    Mid,
    /// A15–A16 (iPhone 13/14/15, SE 3).
    High,
    /// A17 Pro and newer with ≥ 8 GB (15 Pro, 16, 17, Air).
    Ultra,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum DspQuality {
    /// Cheapest resampler, no limiter oversampling, spectrum ≤ 15 fps.
    Eco,
    Balanced,
    /// Best resampler, 4× true-peak oversampling.
    High,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct DeviceClass {
    pub model_identifier: String,
    pub chip: String,
    /// Apple A-series generation (11 = A11 … 19 = A19); 0 = unknown.
    pub chip_gen: u32,
    pub ram_mb: u64,
    pub perf_cores: u32,
    pub efficiency_cores: u32,
    pub gpu_cores: u32,
    pub promotion: bool,
    pub tier: DeviceTier,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct DeviceBudget {
    pub tier: DeviceTier,
    /// Decoded-image memory cache (MB).
    pub image_cache_mb: u32,
    /// Longest side (px) for full-screen artwork decode; thumbnails use
    /// their on-screen pixel size, capped by this.
    pub artwork_max_px: u32,
    /// Covers allowed to slide at the same time (0 = all still).
    pub max_panning_layers: u32,
    /// Frame-rate range for the slides (CAFrameRateRange). Max is 60: the
    /// app targets a steady 60 Hz even on ProMotion screens.
    pub pan_fps_min: u32,
    pub pan_fps_max: u32,
    /// Cap for decorative animations (backgrounds, glows).
    pub decor_fps: u32,
    /// Live blur / glass materials allowed (else flat fills).
    pub live_blur: bool,
    /// Background analysis (mood, hooks, insights) threads; 0 = wait.
    pub analysis_workers: u32,
    /// Lumisound Audio conversion threads; 0 = wait.
    pub conversion_workers: u32,
    pub dsp_quality: DspQuality,
    /// True-peak limiter oversampling factor (1, 2 or 4).
    pub limiter_oversample: u32,
    /// Spectrum / meter refresh for visible visualizers.
    pub spectrum_fps: u32,
    /// Seconds of the next song decoded and processed ahead.
    pub decode_ahead_secs: f64,
    pub download_concurrency: u32,
    /// Seconds between background sync pushes (changes are coalesced).
    pub sync_coalesce_secs: u32,
    /// Rows/cells to prefetch artwork for beyond the visible ones.
    pub list_prefetch: u32,
    /// Why the budget is below the tier's normal one (empty = full budget).
    pub reasons: Vec<String>,
}

// ---- model table ------------------------------------------------------------------------------

struct Spec {
    id: &'static str,
    chip: &'static str,
    cgen: u32,
    ram_gb: u32,
    gpu: u32,
    promotion: bool,
}

const fn s(id: &'static str, chip: &'static str, cgen: u32, ram_gb: u32, gpu: u32, promotion: bool) -> Spec {
    Spec { id, chip, cgen, ram_gb, gpu, promotion }
}

static SPECS: &[Spec] = &[
    s("iPhone10,1", "A11", 11, 2, 3, false),
    s("iPhone10,2", "A11", 11, 3, 3, false),
    s("iPhone10,3", "A11", 11, 3, 3, false),
    s("iPhone10,4", "A11", 11, 2, 3, false),
    s("iPhone10,5", "A11", 11, 3, 3, false),
    s("iPhone10,6", "A11", 11, 3, 3, false),
    s("iPhone11,2", "A12", 12, 4, 4, false),
    s("iPhone11,4", "A12", 12, 4, 4, false),
    s("iPhone11,6", "A12", 12, 4, 4, false),
    s("iPhone11,8", "A12", 12, 3, 4, false),
    s("iPhone12,1", "A13", 13, 4, 4, false),
    s("iPhone12,3", "A13", 13, 4, 4, false),
    s("iPhone12,5", "A13", 13, 4, 4, false),
    s("iPhone12,8", "A13", 13, 3, 4, false),
    s("iPhone13,1", "A14", 14, 4, 4, false),
    s("iPhone13,2", "A14", 14, 4, 4, false),
    s("iPhone13,3", "A14", 14, 6, 4, false),
    s("iPhone13,4", "A14", 14, 6, 4, false),
    s("iPhone14,2", "A15", 15, 6, 5, true),
    s("iPhone14,3", "A15", 15, 6, 5, true),
    s("iPhone14,4", "A15", 15, 4, 4, false),
    s("iPhone14,5", "A15", 15, 4, 4, false),
    s("iPhone14,6", "A15", 15, 4, 4, false),
    s("iPhone14,7", "A15", 15, 6, 5, false),
    s("iPhone14,8", "A15", 15, 6, 5, false),
    s("iPhone15,2", "A16", 16, 6, 5, true),
    s("iPhone15,3", "A16", 16, 6, 5, true),
    s("iPhone15,4", "A16", 16, 6, 5, false),
    s("iPhone15,5", "A16", 16, 6, 5, false),
    s("iPhone16,1", "A17 Pro", 17, 8, 6, true),
    s("iPhone16,2", "A17 Pro", 17, 8, 6, true),
    s("iPhone17,1", "A18 Pro", 18, 8, 6, true),
    s("iPhone17,2", "A18 Pro", 18, 8, 6, true),
    s("iPhone17,3", "A18", 18, 8, 5, false),
    s("iPhone17,4", "A18", 18, 8, 5, false),
    s("iPhone17,5", "A18", 18, 8, 4, false),
    s("iPhone18,1", "A19 Pro", 19, 12, 6, true),
    s("iPhone18,2", "A19 Pro", 19, 12, 6, true),
    s("iPhone18,3", "A19", 19, 8, 5, true),
    s("iPhone18,4", "A19 Pro", 19, 12, 5, true),
];

/// Chip generation from an identifier's major number when the exact model
/// isn't in the table (iPhoneN,x: N=10 → A11 … N=18 → A19; newer = newer).
fn gen_from_identifier(id: &str) -> u32 {
    let Some(rest) = id.strip_prefix("iPhone") else { return 0 };
    rest.split(',').next().and_then(|m| m.parse::<u32>().ok()).map(|m| m + 1).unwrap_or(0)
}

pub(crate) fn tier_for(cgen: u32, ram_mb: u64) -> DeviceTier {
    let ram_gb = ram_mb as f64 / 1024.0;
    match cgen {
        0 => {
            // Unknown chip (iPad, simulator, a future identifier scheme): go by RAM.
            if ram_gb >= 7.5 {
                DeviceTier::Ultra
            } else if ram_gb >= 5.5 {
                DeviceTier::High
            } else if ram_gb >= 3.5 {
                DeviceTier::Mid
            } else {
                DeviceTier::Low
            }
        }
        1..=12 => DeviceTier::Low,
        13..=14 => {
            if ram_gb < 3.5 { DeviceTier::Low } else { DeviceTier::Mid }
        }
        15..=16 => {
            if ram_gb < 4.5 { DeviceTier::Mid } else { DeviceTier::High }
        }
        _ => {
            if ram_gb >= 7.5 { DeviceTier::Ultra } else { DeviceTier::High }
        }
    }
}

// ---- reading the hardware ---------------------------------------------------------------------

#[cfg(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "watchos"))]
fn sysctl_string(name: &str) -> Option<String> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut len: libc::size_t = 0;
    unsafe {
        if libc::sysctlbyname(cname.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) != 0 || len == 0 {
            return None;
        }
        let mut buf = vec![0u8; len];
        if libc::sysctlbyname(cname.as_ptr(), buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) != 0 {
            return None;
        }
        buf.truncate(len);
        while buf.last() == Some(&0) {
            buf.pop();
        }
        String::from_utf8(buf).ok()
    }
}

#[cfg(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "watchos"))]
fn sysctl_u64(name: &str) -> Option<u64> {
    let cname = std::ffi::CString::new(name).ok()?;
    let mut v: u64 = 0;
    let mut len: libc::size_t = std::mem::size_of::<u64>();
    let rc = unsafe { libc::sysctlbyname(cname.as_ptr(), (&mut v as *mut u64).cast(), &mut len, std::ptr::null_mut(), 0) };
    if rc != 0 {
        return None;
    }
    // 4-byte values (core counts) land in the low half on little-endian arm64.
    Some(if len == 4 { v & 0xFFFF_FFFF } else { v })
}

#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "watchos")))]
fn sysctl_string(_name: &str) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "tvos", target_os = "watchos")))]
fn sysctl_u64(name: &str) -> Option<u64> {
    match name {
        "hw.memsize" => std::fs::read_to_string("/proc/meminfo")
            .ok()?
            .lines()
            .find(|l| l.starts_with("MemTotal:"))?
            .split_whitespace()
            .nth(1)?
            .parse::<u64>()
            .ok()
            .map(|kb| kb * 1024),
        "hw.perflevel0.physicalcpu" => std::thread::available_parallelism().ok().map(|n| n.get() as u64),
        _ => None,
    }
}

pub(crate) fn classify(id: &str, memsize: Option<u64>, perf: Option<u64>, eff: Option<u64>) -> DeviceClass {
    let spec = SPECS.iter().find(|s| s.id == id);
    let ram_mb = memsize.map(|b| b / (1024 * 1024)).filter(|m| *m > 0).or(spec.map(|s| s.ram_gb as u64 * 1024)).unwrap_or(4096);
    let cgen = spec.map(|s| s.cgen).unwrap_or_else(|| gen_from_identifier(id));
    let (default_perf, default_eff) = (2, 4);
    DeviceClass {
        model_identifier: id.to_string(),
        chip: spec.map(|s| s.chip.to_string()).unwrap_or_else(|| if cgen > 0 { format!("A{cgen}") } else { "unknown".into() }),
        chip_gen: cgen,
        ram_mb,
        perf_cores: perf.map(|v| v as u32).filter(|v| *v > 0).unwrap_or(default_perf),
        efficiency_cores: eff.map(|v| v as u32).unwrap_or(default_eff),
        gpu_cores: spec.map(|s| s.gpu).unwrap_or(if cgen >= 17 { 6 } else if cgen >= 15 { 5 } else { 4 }),
        promotion: spec.map(|s| s.promotion).unwrap_or(cgen >= 19),
        tier: tier_for(cgen, ram_mb),
    }
}

static CLASS: LazyLock<DeviceClass> = LazyLock::new(|| {
    let id = sysctl_string("hw.machine").unwrap_or_default();
    classify(&id, sysctl_u64("hw.memsize"), sysctl_u64("hw.perflevel0.physicalcpu"), sysctl_u64("hw.perflevel1.physicalcpu"))
});

/// This phone's tier (no allocation).
pub(crate) fn tier() -> DeviceTier {
    CLASS.tier
}

/// What this device is (read once).
#[uniffi::export]
pub fn device_class() -> DeviceClass {
    CLASS.clone()
}

// ---- live state -------------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct LiveState {
    thermal_raw: i64,
    low_power: bool,
    foreground: bool,
    battery: f32,
    charging: bool,
    memory_warning_at: Option<Instant>,
    /// Bytes left before jetsam, from the last reading (None = unknown).
    available_memory: Option<u64>,
}

static LIVE: LazyLock<Mutex<LiveState>> = LazyLock::new(|| {
    Mutex::new(LiveState { thermal_raw: 0, low_power: false, foreground: true, battery: 1.0, charging: false, memory_warning_at: None, available_memory: None })
});
static GENERATION: AtomicU64 = AtomicU64::new(1);
/// Memory pressure lasts this long after a warning.
const MEMORY_WARNING_SECS: f64 = 90.0;

fn bump() {
    GENERATION.fetch_add(1, Relaxed);
}

/// Heat / Low Power / foreground (the thermal governor forwards these).
pub(crate) fn note_thermal(thermal_raw: i64, low_power: bool, foreground: bool) {
    let mut st = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    if st.thermal_raw != thermal_raw || st.low_power != low_power || st.foreground != foreground {
        st.thermal_raw = thermal_raw;
        st.low_power = low_power;
        st.foreground = foreground;
        bump();
    }
}

/// Battery level (0…1, negative = unknown) and whether it's charging.
#[uniffi::export]
pub fn device_note_battery(level: f32, charging: bool) {
    let level = if level.is_finite() && level >= 0.0 { level.min(1.0) } else { 1.0 };
    let mut st = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    // Only crossings that change a budget count (keeps the generation quiet).
    let band = |l: f32| if l < 0.1 { 0 } else if l < 0.2 { 1 } else if l < 0.4 { 2 } else { 3 };
    if band(st.battery) != band(level) || st.charging != charging {
        bump();
    }
    st.battery = level;
    st.charging = charging;
}

/// A memory warning from the system: caches shrink for 90 s.
#[uniffi::export]
pub fn device_note_memory_warning() {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner).memory_warning_at = Some(Instant::now());
    bump();
}

/// The perf sampler's reading of memory left before jetsam.
pub(crate) fn note_available_memory(bytes: u64) {
    let mut st = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
    let band = |b: Option<u64>| match b.map(|v| v / (1024 * 1024)) {
        None => 3,
        Some(0..200) => 0,
        Some(200..400) => 1,
        Some(400..800) => 2,
        _ => 3,
    };
    if band(st.available_memory) != band(Some(bytes)) {
        bump();
    }
    st.available_memory = Some(bytes);
}

/// Changes whenever the budget may have changed: views re-read
/// `device_budget()` only when this moves.
#[uniffi::export]
pub fn device_budget_generation() -> u64 {
    GENERATION.load(Relaxed)
}

// ---- the budget -------------------------------------------------------------------------------

pub(crate) struct Inputs {
    thermal_raw: i64,
    low_power: bool,
    foreground: bool,
    battery: f32,
    charging: bool,
    memory_pressure: bool,
    available_mb: Option<u64>,
}

pub(crate) fn budget_for(c: &DeviceClass, i: &Inputs) -> DeviceBudget {
    use DeviceTier::*;
    let t = c.tier;
    let pick = |low: u32, mid: u32, high: u32, ultra: u32| match t {
        Low => low,
        Mid => mid,
        High => high,
        Ultra => ultra,
    };
    let mut reasons = Vec::new();
    let mut b = DeviceBudget {
        tier: t,
        image_cache_mb: pick(96, 160, 224, 320),
        artwork_max_px: pick(600, 800, 1000, 1200),
        max_panning_layers: pick(10, 18, 28, 36),
        pan_fps_min: 30,
        pan_fps_max: 60,
        decor_fps: pick(30, 30, 60, 60),
        live_blur: t >= High,
        analysis_workers: (c.perf_cores.saturating_sub(1)).clamp(1, pick(1, 1, 2, 3)),
        conversion_workers: pick(1, 1, 2, 2),
        dsp_quality: match t {
            Low => DspQuality::Eco,
            Mid => DspQuality::Balanced,
            _ => DspQuality::High,
        },
        limiter_oversample: pick(1, 2, 4, 4),
        spectrum_fps: pick(15, 30, 30, 30),
        decode_ahead_secs: pick(5, 10, 15, 20) as f64,
        download_concurrency: pick(2, 3, 4, 5),
        sync_coalesce_secs: 5,
        list_prefetch: pick(6, 10, 16, 24),
        reasons: Vec::new(),
    };
    // Heat: fair trims decoration, serious stops optional motion and heavy
    // work, critical keeps only playback.
    match i.thermal_raw {
        1 => {
            reasons.push("warm".into());
            b.decor_fps = 30;
            b.max_panning_layers = b.max_panning_layers * 2 / 3;
            b.conversion_workers = b.conversion_workers.min(1);
        }
        2 => {
            reasons.push("hot".into());
            b.decor_fps = 30;
            b.pan_fps_max = 30;
            b.max_panning_layers = b.max_panning_layers.min(6);
            b.live_blur = false;
            b.analysis_workers = 0;
            b.conversion_workers = 0;
            b.dsp_quality = b.dsp_quality.min(DspQuality::Balanced);
            b.limiter_oversample = b.limiter_oversample.min(2);
            b.spectrum_fps = b.spectrum_fps.min(15);
            b.download_concurrency = b.download_concurrency.min(2);
        }
        r if r >= 3 => {
            reasons.push("very hot".into());
            b.decor_fps = 0;
            b.pan_fps_max = 30;
            b.max_panning_layers = 0;
            b.live_blur = false;
            b.analysis_workers = 0;
            b.conversion_workers = 0;
            b.dsp_quality = DspQuality::Eco;
            b.limiter_oversample = 1;
            b.spectrum_fps = 0;
            b.download_concurrency = 1;
        }
        _ => {}
    }
    if i.low_power {
        reasons.push("Low Power Mode".into());
        b.decor_fps = b.decor_fps.min(30);
        b.pan_fps_max = 30;
        b.max_panning_layers = b.max_panning_layers.min(8);
        b.live_blur = false;
        b.analysis_workers = b.analysis_workers.min(if i.charging { 1 } else { 0 });
        b.conversion_workers = if i.charging { b.conversion_workers.min(1) } else { 0 };
        b.dsp_quality = b.dsp_quality.min(DspQuality::Balanced);
        b.limiter_oversample = b.limiter_oversample.min(2);
        b.spectrum_fps = b.spectrum_fps.min(15);
        b.download_concurrency = b.download_concurrency.min(2);
        b.sync_coalesce_secs = 30;
    }
    if !i.charging && i.battery < 0.2 {
        reasons.push("battery low".into());
        b.analysis_workers = 0;
        b.conversion_workers = 0;
        b.max_panning_layers = b.max_panning_layers.min(6);
        b.download_concurrency = 1;
        b.sync_coalesce_secs = b.sync_coalesce_secs.max(60);
        if i.battery < 0.1 {
            b.max_panning_layers = 0;
            b.decor_fps = 0;
            b.spectrum_fps = b.spectrum_fps.min(10);
        }
    }
    // Memory: warnings and little headroom shrink caches and decode-ahead.
    let tight = i.available_mb.is_some_and(|m| m < 400);
    if i.memory_pressure || tight {
        reasons.push(if i.memory_pressure { "memory warning".into() } else { "memory tight".into() });
        b.image_cache_mb = (b.image_cache_mb / 4).max(16);
        b.artwork_max_px = b.artwork_max_px.min(600);
        b.decode_ahead_secs = b.decode_ahead_secs.min(5.0);
        b.list_prefetch = b.list_prefetch.min(4);
        b.analysis_workers = b.analysis_workers.min(1);
    } else if i.available_mb.is_some_and(|m| m < 800) {
        b.image_cache_mb = (b.image_cache_mb / 2).max(24);
        b.decode_ahead_secs = b.decode_ahead_secs.min(8.0);
    }
    if !i.foreground {
        b.max_panning_layers = 0;
        b.decor_fps = 0;
        b.spectrum_fps = 0;
        b.image_cache_mb = (b.image_cache_mb / 2).max(16);
        b.list_prefetch = 0;
    }
    // Floors that keep playback glitch-free whatever happens above.
    b.decode_ahead_secs = b.decode_ahead_secs.max(3.0);
    b.download_concurrency = b.download_concurrency.max(1);
    b.reasons = reasons;
    b
}

fn inputs() -> Inputs {
    let st = LIVE.lock().unwrap_or_else(PoisonError::into_inner).clone();
    Inputs {
        thermal_raw: st.thermal_raw,
        low_power: st.low_power,
        foreground: st.foreground,
        battery: st.battery,
        charging: st.charging,
        memory_pressure: st.memory_warning_at.is_some_and(|t| t.elapsed().as_secs_f64() < MEMORY_WARNING_SECS),
        available_mb: st.available_memory.map(|b| b / (1024 * 1024)),
    }
}

/// This phone's budget right now.
#[uniffi::export]
pub fn device_budget() -> DeviceBudget {
    budget_for(&CLASS, &inputs())
}

/// The budget job schedulers (downloads, conversion) use. Unit tests of
/// those modules see a calm phone, whatever other tests did to the shared
/// live state.
pub(crate) fn work_budget() -> DeviceBudget {
    if cfg!(test) {
        budget_for(&CLASS, &Inputs { thermal_raw: 0, low_power: false, foreground: true, battery: 1.0, charging: false, memory_pressure: false, available_mb: None })
    } else {
        device_budget()
    }
}

// ---- artwork slides ---------------------------------------------------------------------------

/// Covers sliding right now (each on-screen `PanningArtwork` holds a slot).
static PAN_ACTIVE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// A cover was turned away since the last release: views waiting for a
/// slot should try again.
static PAN_DENIED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Cached slot limit and its generation (`device_budget()` allocates; the
/// slot calls run per cell layout).
static PAN_LIMIT: LazyLock<Mutex<(u64, u32, u32, u32)>> = LazyLock::new(|| Mutex::new((0, 0, 30, 60)));

fn pan_limits() -> (u32, u32, u32) {
    let cgen = device_budget_generation();
    let mut c = PAN_LIMIT.lock().unwrap_or_else(PoisonError::into_inner);
    if c.0 != cgen {
        let b = device_budget();
        *c = (cgen, b.max_panning_layers, b.pan_fps_min, b.pan_fps_max);
    }
    (c.1, c.2, c.3)
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PanGrant {
    /// False: show the art still and centered (budget full, heat, Low
    /// Power, battery, background). Try again on `pan_should_retry`.
    pub granted: bool,
    pub fps_min: u32,
    pub fps_max: u32,
    /// Seconds for one sweep across `travel_pt` (same visual pace at any size).
    pub leg_secs: f64,
}

/// A cover with `travel_pt` of hidden art (over a `extent_pt` frame) asks to
/// slide. Art that overflows by less than 4 pt never slides (nothing to
/// reveal, and a slot saved).
#[uniffi::export]
pub fn pan_acquire(travel_pt: f64, extent_pt: f64) -> PanGrant {
    let (limit, fps_min, fps_max) = pan_limits();
    let leg = if extent_pt > 0.0 && travel_pt.is_finite() { (travel_pt / (extent_pt * 0.06)).max(5.0) } else { 5.0 };
    let deny = PanGrant { granted: false, fps_min, fps_max, leg_secs: leg };
    if !(travel_pt.is_finite() && travel_pt >= 4.0) || limit == 0 {
        if limit == 0 && travel_pt >= 4.0 {
            PAN_DENIED.store(true, Relaxed);
        }
        return deny;
    }
    let ok = PAN_ACTIVE.try_update(Relaxed, Relaxed, |n| (n < limit).then_some(n + 1)).is_ok();
    if !ok {
        PAN_DENIED.store(true, Relaxed);
        return deny;
    }
    PanGrant { granted: true, fps_min, fps_max, leg_secs: leg }
}

/// A sliding cover left the screen or stopped. True: covers were turned
/// away earlier, so waiting ones should ask again.
#[uniffi::export]
pub fn pan_release() -> bool {
    let _ = PAN_ACTIVE.try_update(Relaxed, Relaxed, |n| Some(n.saturating_sub(1)));
    PAN_DENIED.swap(false, Relaxed)
}

/// How many covers may slide now (cached; cheap enough to call per frame).
#[uniffi::export]
pub fn pan_limit() -> u32 {
    pan_limits().0
}

/// Slides running now and the current limit (Performance Monitor).
#[uniffi::export]
pub fn pan_status() -> Vec<u32> {
    vec![PAN_ACTIVE.load(Relaxed), pan_limits().0]
}

/// The budget went down (heat, Low Power…): more slides are running than
/// allowed. Views drop theirs until the count fits.
#[uniffi::export]
pub fn pan_over_budget() -> bool {
    PAN_ACTIVE.load(Relaxed) > pan_limits().0
}

/// When covers ask for and get back slide slots (milliseconds).
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PanTiming {
    /// A cover must stay on screen this long before it asks for a slot:
    /// rows flicking past during a scroll never start (or stop) a slide.
    pub settle_ms: u32,
    /// Freed slots are offered to waiting covers once, this long after the
    /// last release (scrolling has settled), not once per release: a
    /// release per row scrolled off used to wake every waiting cover on
    /// screen (telemetry 2026-12-20, v2.0.0.90 Library stutter).
    pub wake_ms: u32,
}

#[uniffi::export]
pub fn pan_timing() -> PanTiming {
    match tier() {
        DeviceTier::Low => PanTiming { settle_ms: 600, wake_ms: 900 },
        DeviceTier::Mid => PanTiming { settle_ms: 450, wake_ms: 700 },
        DeviceTier::High | DeviceTier::Ultra => PanTiming { settle_ms: 350, wake_ms: 600 },
    }
}

// ---- free space -------------------------------------------------------------------------------

/// Free bytes on the volume holding `path`, from `statvfs`: one quick
/// syscall, never a round trip to the system's purgeable-space service (the
/// Foundation "important usage" figure blocked the main thread for up to
/// 2.5 s). Purgeable space isn't counted, so it errs low. -1 when unknown.
#[uniffi::export]
pub fn disk_free_bytes(path: String) -> f64 {
    #[cfg(unix)]
    {
        let Ok(c) = std::ffi::CString::new(path) else { return -1.0 };
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        // SAFETY: `c` is a valid NUL-terminated path and `st` a writable statvfs.
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return -1.0;
        }
        #[allow(clippy::unnecessary_cast)]
        let free = st.f_bavail as f64 * st.f_frsize as f64;
        free
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        -1.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_space_and_pan_timing() {
        let dir = std::env::temp_dir();
        assert!(disk_free_bytes(dir.to_string_lossy().into_owned()) > 0.0);
        assert_eq!(disk_free_bytes("/definitely/not/here".into()), -1.0);
        assert_eq!(disk_free_bytes("bad\0path".into()), -1.0);
        let t = pan_timing();
        assert!(t.settle_ms >= 300 && t.wake_ms > t.settle_ms);
    }

    fn calm() -> Inputs {
        Inputs { thermal_raw: 0, low_power: false, foreground: true, battery: 0.8, charging: false, memory_pressure: false, available_mb: Some(2000) }
    }

    #[test]
    fn tiers_follow_chip_and_ram() {
        assert_eq!(classify("iPhone10,3", None, None, None).tier, DeviceTier::Low);
        assert_eq!(classify("iPhone12,1", None, None, None).tier, DeviceTier::Mid);
        assert_eq!(classify("iPhone14,5", None, None, None).tier, DeviceTier::Mid, "A15 with 4 GB");
        assert_eq!(classify("iPhone15,2", None, None, None).tier, DeviceTier::High);
        assert_eq!(classify("iPhone17,1", None, None, None).tier, DeviceTier::Ultra);
        // A future identifier isn't treated as old.
        let f = classify("iPhone21,1", Some(12 << 30), Some(2), Some(4));
        assert_eq!(f.chip_gen, 22);
        assert_eq!(f.tier, DeviceTier::Ultra);
        // Unknown device by RAM.
        assert_eq!(classify("iPad16,3", Some(8 << 30), None, None).tier, DeviceTier::Ultra);
        assert!(classify("iPhone16,2", None, None, None).promotion);
    }

    #[test]
    fn budgets_shrink_with_heat_power_battery_and_memory() {
        let c = classify("iPhone17,1", Some(8 << 30), Some(2), Some(4));
        let full = budget_for(&c, &calm());
        assert!(full.reasons.is_empty());
        assert_eq!(full.pan_fps_max, 60);
        assert!(full.max_panning_layers >= 28);
        let hot = budget_for(&c, &Inputs { thermal_raw: 2, ..calm() });
        assert!(hot.max_panning_layers <= 6 && hot.analysis_workers == 0 && !hot.live_blur);
        let crit = budget_for(&c, &Inputs { thermal_raw: 3, ..calm() });
        assert_eq!(crit.max_panning_layers, 0);
        assert!(crit.decode_ahead_secs >= 3.0, "playback floor kept");
        let lpm = budget_for(&c, &Inputs { low_power: true, ..calm() });
        assert_eq!(lpm.conversion_workers, 0);
        let lpm_charging = budget_for(&c, &Inputs { low_power: true, charging: true, ..calm() });
        assert_eq!(lpm_charging.conversion_workers, 1);
        let mem = budget_for(&c, &Inputs { memory_pressure: true, ..calm() });
        assert!(mem.image_cache_mb <= full.image_cache_mb / 4);
        let bg = budget_for(&c, &Inputs { foreground: false, ..calm() });
        assert_eq!(bg.max_panning_layers, 0);
        let empty = budget_for(&c, &Inputs { battery: 0.05, ..calm() });
        assert_eq!(empty.max_panning_layers, 0);
        assert_eq!(empty.download_concurrency, 1);
    }

    #[test]
    fn low_tier_is_cheaper_than_ultra() {
        let low = budget_for(&classify("iPhone10,1", None, None, None), &calm());
        let ultra = budget_for(&classify("iPhone18,2", None, None, None), &calm());
        assert!(low.image_cache_mb < ultra.image_cache_mb);
        assert!(low.max_panning_layers < ultra.max_panning_layers);
        assert_eq!(low.dsp_quality, DspQuality::Eco);
        assert_eq!(ultra.limiter_oversample, 4);
        assert!(!low.live_blur && ultra.live_blur);
    }

    #[test]
    fn pan_slots_are_bounded_and_skip_tiny_overflow() {
        assert!(!pan_acquire(2.0, 100.0).granted, "under 4 pt never slides");
        assert!(!pan_acquire(f64::NAN, 100.0).granted);
        let g = pan_acquire(40.0, 100.0);
        if g.granted {
            assert!(g.leg_secs >= 5.0 && g.fps_max <= 60);
            pan_release();
        }
        assert!(pan_status()[0] < 1000);
    }

    #[test]
    fn generation_moves_only_on_real_changes() {
        let g0 = device_budget_generation();
        device_note_battery(0.81, false);
        device_note_battery(0.80, false);
        let g1 = device_budget_generation();
        device_note_battery(0.15, false);
        assert!(device_budget_generation() > g1);
        assert!(g1 >= g0);
    }
}
