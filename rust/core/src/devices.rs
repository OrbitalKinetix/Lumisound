//! Audio output devices: every output the app plays through (Bluetooth
//! earbuds and headphones of any brand, speakers, car kits, AirPlay, wired,
//! USB DACs) is remembered by its own identity, recognised (brand, kind,
//! headphone model) and personalised:
//!
//! * LumiBoost is remembered per device, not just per kind of output (two
//!   pairs of earbuds no longer share one level);
//! * headphone correction follows the device: the model chosen for it, else
//!   the catalogue model its Bluetooth name matches (140 models, most of them
//!   not Apple's; see `listening.rs`);
//! * what you hear is delayed by the output (Bluetooth adds 100-300 ms, more
//!   on many non-Apple earbuds): synced lyrics and visuals follow the sound
//!   instead of running ahead of it;
//! * speakers, car kits and TVs skip the headphone-only stages (LumiSpace
//!   rooms, crossfeed) that make no sense on loudspeakers.
//!
//! Swift reads the facts from AVAudioSession on every route change and
//! passes them in (`AudioOutputInfo`); everything else happens here. Devices
//! are reported (no personal names: "Sam's Galaxy Buds2 Pro" is sent as
//! "Galaxy Buds2 Pro") so popular devices can be supported better.

use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const STORE: &str = "output_devices";
/// Devices kept (least recently used ones go first).
const MAX_DEVICES: usize = 40;
/// Most delay compensation applied (beyond this the reading is suspect).
const MAX_DELAY_MS: f64 = 600.0;

/// What iOS says about the current output (`AVAudioSession.currentRoute`).
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct AudioOutputInfo {
    /// `AVAudioSession.Port` raw value ("BluetoothA2DPOutput", "Headphones", "CarAudio"...).
    pub port_type: String,
    /// The name the device advertises ("Sam's Galaxy Buds2 Pro").
    pub port_name: String,
    /// iOS's stable identifier for this device.
    pub uid: String,
    pub channels: u32,
    /// Session sample rate (Hz).
    pub sample_rate: f64,
    /// `outputLatency` (s): for Bluetooth this includes the radio and the earbuds' own buffer.
    pub output_latency: f64,
    /// `ioBufferDuration` (s).
    pub io_buffer: f64,
    /// Spatial Audio turned on for this output (iOS 15+).
    pub spatial_audio: bool,
    /// Selected data source name, if the port has several.
    pub data_source: Option<String>,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum DeviceKind {
    Earbuds,
    Headphones,
    Speaker,
    Car,
    HearingAid,
    Tv,
    Wired,
    UsbDac,
    BuiltIn,
    AirPlay,
    #[default]
    Unknown,
}

impl DeviceKind {
    fn label(self) -> &'static str {
        match self {
            Self::Earbuds => "earbuds",
            Self::Headphones => "headphones",
            Self::Speaker => "speaker",
            Self::Car => "car",
            Self::HearingAid => "hearing aid",
            Self::Tv => "TV",
            Self::Wired => "wired headphones",
            Self::UsbDac => "USB audio",
            Self::BuiltIn => "built-in speaker",
            Self::AirPlay => "AirPlay",
            Self::Unknown => "audio device",
        }
    }
    /// Worn on or in the ears (headphone correction, LumiSpace, crossfeed apply).
    fn worn(self) -> bool {
        matches!(self, Self::Earbuds | Self::Headphones | Self::Wired | Self::HearingAid)
    }
    /// Plays into a room or cabin.
    fn loudspeaker(self) -> bool {
        matches!(self, Self::Speaker | Self::Car | Self::Tv | Self::BuiltIn)
    }
}

/// One remembered output.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OutputDevice {
    /// Stable key (a hash of iOS's identifier; the identifier itself is a Bluetooth address).
    pub key: String,
    /// The name it advertises, as is (kept on this device only).
    pub name: String,
    /// The name without the owner's ("Sam's Galaxy Buds2 Pro" -> "Galaxy Buds2 Pro").
    pub model_name: String,
    pub brand: Option<String>,
    pub kind: DeviceKind,
    /// "Bluetooth", "Bluetooth LE", "Bluetooth (calls)", "AirPlay", "Wired", "USB", "CarPlay", "HDMI", "Built-in".
    pub connection: String,
    pub is_apple: bool,
    /// Catalogue model its name matches (headphone correction).
    pub matched_model: Option<String>,
    /// Model the listener picked for it (wins over the match; "" = none on purpose).
    pub chosen_model: Option<String>,
    /// Smoothed output delay (ms).
    pub latency_ms: f64,
    pub sample_rate: f64,
    pub channels: u32,
    pub spatial_audio: bool,
    pub first_seen: f64,
    pub last_seen: f64,
    pub connections: u32,
    /// LumiBoost remembered for this device (dB).
    pub boost_db: Option<f32>,
    /// The listener's own lyrics/visual delay for it (ms); None = automatic.
    pub delay_override_ms: Option<i32>,
    /// Personalise this device (on by default).
    pub personalize: bool,
    /// Last day (Unix day number) it was reported.
    #[serde(default)]
    pub reported_day: i64,
}

/// What the app should do on the current output.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct OutputProfile {
    pub device: OutputDevice,
    /// Delay between the engine's playback position and what is heard (ms):
    /// lyrics and visuals use position minus this.
    pub heard_delay_ms: i32,
    /// Headphone correction model for this device (None = no correction).
    pub correction_model: Option<String>,
    /// LumiBoost level remembered for this device.
    pub boost_db: Option<f32>,
    /// Skip the headphone-only stages (LumiSpace rooms, crossfeed).
    pub loudspeaker: bool,
    /// One line for the settings screen and bug reports.
    pub summary: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Registry {
    devices: Vec<OutputDevice>,
}

/// The device playing now (for `output_heard_delay_ms` / summaries).
static CURRENT: Mutex<Option<OutputProfile>> = Mutex::new(None);

fn load() -> Registry {
    crate::store::load(STORE)
}

fn save(r: &Registry) {
    crate::store::save(STORE, r);
}

fn fnv(s: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn device_key(info: &AudioOutputInfo) -> String {
    // Built-in outputs have no useful identifier: one entry per port type.
    let id = if info.uid.trim().is_empty() { format!("{}|{}", info.port_type, info.port_name) } else { info.uid.clone() };
    fn_key(&info.port_type, &id)
}

fn fn_key(port_type: &str, id: &str) -> String {
    fnv(&format!("{port_type}|{id}"))
}

/// "Sam's Galaxy Buds2 Pro" -> "Galaxy Buds2 Pro"; "AirPods Pro de Ana" ->
/// "AirPods Pro"; "iPhone de Ana" -> "iPhone". Names without an owner are
/// returned as they are.
pub fn strip_owner(name: &str) -> String {
    let n = name.trim();
    for sep in ["’s ", "'s ", "´s ", "s’ ", "s' "] {
        if let Some(i) = n.find(sep) {
            let rest = n[i + sep.len()..].trim();
            if !rest.is_empty() {
                return rest.to_string();
            }
        }
    }
    let lower = n.to_lowercase();
    for sep in [" de ", " di ", " von ", " van ", " du ", " från ", " fra "] {
        if let Some(i) = lower.find(sep) {
            let head = n[..i].trim();
            if !head.is_empty() {
                return head.to_string();
            }
        }
    }
    n.to_string()
}

/// (needle in the lower-cased name, brand, kind when the name says it)
const BRANDS: &[(&str, &str, Option<DeviceKind>)] = &[
    ("airpods max", "Apple", Some(DeviceKind::Headphones)),
    ("airpods", "Apple", Some(DeviceKind::Earbuds)),
    ("earpods", "Apple", Some(DeviceKind::Wired)),
    ("homepod", "Apple", Some(DeviceKind::Speaker)),
    ("apple tv", "Apple", Some(DeviceKind::Tv)),
    ("beats pill", "Beats", Some(DeviceKind::Speaker)),
    ("powerbeats", "Beats", Some(DeviceKind::Earbuds)),
    ("studio buds", "Beats", Some(DeviceKind::Earbuds)),
    ("solo buds", "Beats", Some(DeviceKind::Earbuds)),
    ("fit pro", "Beats", Some(DeviceKind::Earbuds)),
    ("beats flex", "Beats", Some(DeviceKind::Earbuds)),
    ("beats", "Beats", Some(DeviceKind::Headphones)),
    ("galaxy buds", "Samsung", Some(DeviceKind::Earbuds)),
    ("samsung", "Samsung", None),
    ("pixel buds", "Google", Some(DeviceKind::Earbuds)),
    ("wf-", "Sony", Some(DeviceKind::Earbuds)),
    ("linkbuds", "Sony", Some(DeviceKind::Earbuds)),
    ("wh-", "Sony", Some(DeviceKind::Headphones)),
    ("mdr-", "Sony", Some(DeviceKind::Headphones)),
    ("srs-", "Sony", Some(DeviceKind::Speaker)),
    ("ult field", "Sony", Some(DeviceKind::Speaker)),
    ("ult wear", "Sony", Some(DeviceKind::Headphones)),
    ("sony", "Sony", None),
    ("soundlink", "Bose", Some(DeviceKind::Speaker)),
    ("bose", "Bose", None),
    ("quietcomfort", "Bose", None),
    ("jbl flip", "JBL", Some(DeviceKind::Speaker)),
    ("jbl charge", "JBL", Some(DeviceKind::Speaker)),
    ("jbl go", "JBL", Some(DeviceKind::Speaker)),
    ("jbl clip", "JBL", Some(DeviceKind::Speaker)),
    ("jbl xtreme", "JBL", Some(DeviceKind::Speaker)),
    ("boombox", "JBL", Some(DeviceKind::Speaker)),
    ("partybox", "JBL", Some(DeviceKind::Speaker)),
    ("jbl", "JBL", None),
    ("soundcore motion", "Anker", Some(DeviceKind::Speaker)),
    ("soundcore", "Anker", None),
    ("jabra", "Jabra", None),
    ("momentum", "Sennheiser", None),
    ("sennheiser", "Sennheiser", None),
    ("accentum", "Sennheiser", Some(DeviceKind::Headphones)),
    ("cmf", "Nothing", Some(DeviceKind::Earbuds)),
    ("nothing", "Nothing", None),
    ("oneplus buds", "OnePlus", Some(DeviceKind::Earbuds)),
    ("skullcandy", "Skullcandy", None),
    ("marshall", "Marshall", None),
    ("emberton", "Marshall", Some(DeviceKind::Speaker)),
    ("stanmore", "Marshall", Some(DeviceKind::Speaker)),
    ("beoplay", "Bang & Olufsen", None),
    ("beosound", "Bang & Olufsen", Some(DeviceKind::Speaker)),
    ("ath-", "Audio-Technica", None),
    ("aonic", "Shure", None),
    ("freebuds", "Huawei", Some(DeviceKind::Earbuds)),
    ("freelace", "Huawei", Some(DeviceKind::Earbuds)),
    ("redmi buds", "Xiaomi", Some(DeviceKind::Earbuds)),
    ("xiaomi", "Xiaomi", None),
    ("tozo", "TOZO", Some(DeviceKind::Earbuds)),
    ("earfun", "EarFun", None),
    ("soundpeats", "Soundpeats", None),
    ("jlab", "JLab", None),
    ("edifier", "Edifier", None),
    ("raycon", "Raycon", Some(DeviceKind::Earbuds)),
    ("1more", "1MORE", None),
    ("koss", "Koss", Some(DeviceKind::Headphones)),
    ("ue boom", "Ultimate Ears", Some(DeviceKind::Speaker)),
    ("wonderboom", "Ultimate Ears", Some(DeviceKind::Speaker)),
    ("megaboom", "Ultimate Ears", Some(DeviceKind::Speaker)),
    ("sonos", "Sonos", Some(DeviceKind::Speaker)),
    ("bravia", "Sony", Some(DeviceKind::Tv)),
    ("roku", "Roku", Some(DeviceKind::Tv)),
    ("phonak", "Phonak", Some(DeviceKind::HearingAid)),
    ("oticon", "Oticon", Some(DeviceKind::HearingAid)),
    ("resound", "ReSound", Some(DeviceKind::HearingAid)),
    ("signia", "Signia", Some(DeviceKind::HearingAid)),
    ("starkey", "Starkey", Some(DeviceKind::HearingAid)),
    ("widex", "Widex", Some(DeviceKind::HearingAid)),
    ("hearing", "", Some(DeviceKind::HearingAid)),
];

/// Words in a Bluetooth name that mean a car (head units name themselves after the make).
const CARS: &[&str] = &[
    "car", "carplay", "toyota", "honda", "ford", "sync", "uconnect", "mazda", "subaru", "bmw", "mercedes", "mbux", "audi", "vw", "volkswagen", "kia", "hyundai", "tesla", "chevrolet", "chevy",
    "nissan", "jeep", "lexus", "acura", "infiniti", "volvo", "porsche", "dodge", "ram", "gmc", "buick", "cadillac", "mitsubishi", "peugeot", "renault", "skoda", "seat", "fiat", "mini", "jaguar",
    "land rover", "polestar", "rivian", "entune", "mylink", "starlink", "intellilink", "pioneer", "kenwood", "alpine", "jvc",
];

fn word_in(hay: &str, word: &str) -> bool {
    hay.split(|c: char| !c.is_alphanumeric()).any(|w| w == word) || (word.contains(' ') && hay.contains(word))
}

/// Brand, kind and connection from the port type and name.
fn classify(port_type: &str, name: &str) -> (Option<String>, DeviceKind, String) {
    let n = name.to_lowercase();
    let brand_hit = BRANDS.iter().find(|(needle, _, _)| n.contains(needle));
    let brand = brand_hit.map(|b| b.1).filter(|b| !b.is_empty()).map(str::to_string);
    let named_kind = brand_hit.and_then(|b| b.2);
    let connection = match port_type {
        "BluetoothA2DPOutput" => "Bluetooth",
        "BluetoothLE" => "Bluetooth LE",
        "BluetoothHFP" => "Bluetooth (calls)",
        "AirPlay" => "AirPlay",
        "Headphones" | "HeadsetMicrophone" | "LineOut" => "Wired",
        "USBAudio" => "USB",
        "CarAudio" => "CarPlay",
        "HDMI" => "HDMI",
        "Speaker" | "Receiver" | "BuiltInSpeaker" | "BuiltInReceiver" => "Built-in",
        _ => "Other",
    }
    .to_string();
    let kind = match port_type {
        "Speaker" | "Receiver" | "BuiltInSpeaker" | "BuiltInReceiver" => DeviceKind::BuiltIn,
        "CarAudio" => DeviceKind::Car,
        "HDMI" => DeviceKind::Tv,
        "Headphones" | "HeadsetMicrophone" => named_kind.filter(|k| k.worn()).unwrap_or(DeviceKind::Wired),
        "LineOut" => DeviceKind::Speaker,
        "USBAudio" => named_kind.unwrap_or(DeviceKind::UsbDac),
        "AirPlay" => named_kind.unwrap_or(DeviceKind::AirPlay),
        _ => {
            if let Some(k) = named_kind {
                k
            } else if CARS.iter().any(|c| word_in(&n, c)) {
                DeviceKind::Car
            } else if ["speaker", "soundbar", "boom", "party", "dock", "stereo", "receiver", "home theater", "echo"].iter().any(|w| word_in(&n, w)) {
                DeviceKind::Speaker
            } else if ["tv", "television"].iter().any(|w| word_in(&n, w)) {
                DeviceKind::Tv
            } else if ["buds", "earbuds", "tws", "earphones", "ear", "pods", "in-ear", "true wireless"].iter().any(|w| word_in(&n, w)) {
                DeviceKind::Earbuds
            } else if ["headphones", "headset", "over-ear", "anc", "nc"].iter().any(|w| word_in(&n, w)) {
                DeviceKind::Headphones
            } else {
                DeviceKind::Unknown
            }
        }
    };
    (brand, kind, connection)
}

fn summary(d: &OutputDevice, delay: i32) -> String {
    let mut parts = vec![d.connection.clone(), d.kind.label().to_string()];
    if delay > 0 {
        parts.push(format!("{delay} ms delay"));
    }
    if d.sample_rate > 0.0 {
        parts.push(format!("{:.1} kHz", d.sample_rate / 1000.0).replace(".0 kHz", " kHz"));
    }
    if d.channels > 0 {
        parts.push(format!("{} ch", d.channels));
    }
    if d.spatial_audio {
        parts.push("Spatial Audio".into());
    }
    let name = match (&d.brand, d.model_name.is_empty()) {
        (Some(b), false) if !d.model_name.to_lowercase().contains(&b.to_lowercase()) => format!("{b} {}", d.model_name),
        (_, false) => d.model_name.clone(),
        _ => d.kind.label().to_string(),
    };
    format!("{name} ({})", parts.join(", "))
}

/// The delay (ms) between the engine's position and the sound reaching the
/// listener on this device. Wired and built-in outputs are near zero; only
/// a delay worth correcting (>= 40 ms) is applied.
fn heard_delay(d: &OutputDevice) -> i32 {
    if let Some(o) = d.delay_override_ms {
        return o.clamp(-500, 1000);
    }
    if !d.personalize {
        return 0;
    }
    let ms = d.latency_ms.clamp(0.0, MAX_DELAY_MS);
    if ms < 40.0 { 0 } else { ms.round() as i32 }
}

fn profile(d: OutputDevice, headphone_auto: bool) -> OutputProfile {
    let delay = heard_delay(&d);
    let correction_model = match d.chosen_model.as_deref() {
        Some("") => None,
        Some(m) => Some(m.to_string()),
        None if headphone_auto && d.personalize && d.kind.worn() => d.matched_model.clone(),
        None => None,
    };
    OutputProfile {
        heard_delay_ms: delay,
        correction_model,
        boost_db: d.boost_db.filter(|_| d.personalize),
        loudspeaker: d.personalize && d.kind.loudspeaker(),
        summary: summary(&d, delay),
        device: d,
    }
}

/// The output changed (or the app started): remember the device, update
/// what it knows about it, and say how to play on it. `headphone_auto` is
/// Sound Lab's "match headphones automatically" setting.
#[uniffi::export]
pub fn output_device_connected(info: AudioOutputInfo, headphone_auto: bool, now_epoch: f64) -> OutputProfile {
    let key = device_key(&info);
    let mut reg = load();
    let (brand, kind, connection) = classify(&info.port_type, &info.port_name);
    let model_name = strip_owner(&info.port_name);
    let latency_ms = (info.output_latency.max(0.0) + if info.port_type.starts_with("Bluetooth") { 0.0 } else { info.io_buffer.max(0.0) }) * 1000.0;
    let pos = reg.devices.iter().position(|d| d.key == key);
    let mut d = match pos {
        Some(i) => reg.devices.remove(i),
        None => OutputDevice { key: key.clone(), first_seen: now_epoch, personalize: true, ..Default::default() },
    };
    let fresh = now_epoch - d.last_seen > 30.0;
    d.name = info.port_name.clone();
    d.model_name = model_name.clone();
    d.brand = brand.clone();
    d.kind = kind;
    d.connection = connection;
    d.is_apple = matches!(brand.as_deref(), Some("Apple") | Some("Beats"));
    d.matched_model = if kind.worn() || kind == DeviceKind::Unknown { crate::listening::headphone_match(model_name.clone()) } else { None };
    // An unrecognised name that matches a catalogue model takes its form.
    if d.kind == DeviceKind::Unknown
        && let Some(m) = &d.matched_model
    {
        let over_ear = crate::listening::headphone_models().iter().any(|h| &h.name == m && h.kind == "over-ear");
        d.kind = if over_ear { DeviceKind::Headphones } else { DeviceKind::Earbuds };
    }
    // A Bluetooth delay reading moves with the codec and the link: smooth it.
    if latency_ms.is_finite() && latency_ms > 0.0 {
        d.latency_ms = if d.latency_ms > 0.0 { d.latency_ms * 0.7 + latency_ms * 0.3 } else { latency_ms };
    }
    d.sample_rate = info.sample_rate;
    d.channels = info.channels;
    d.spatial_audio = info.spatial_audio;
    if fresh {
        d.connections += 1;
        // A step in bug reports: "Audio output: Galaxy Buds2 Pro (Bluetooth)".
        crate::logger::logger_breadcrumb(format!("Audio output: {} ({})", if model_name.is_empty() { kind.label().to_string() } else { model_name.clone() }, d.connection));
    }
    d.last_seen = now_epoch;
    let day = (now_epoch / 86_400.0).floor() as i64;
    let report = d.reported_day != day && d.kind != DeviceKind::BuiltIn;
    if report {
        d.reported_day = day;
    }
    reg.devices.insert(0, d.clone());
    reg.devices.truncate(MAX_DEVICES);
    save(&reg);
    let p = profile(d, headphone_auto);
    if report {
        report_device(&p);
    }
    *CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(p.clone());
    p
}

/// Once a day per device: what it is, without the owner's name or its identifier.
fn report_device(p: &OutputProfile) {
    let d = &p.device;
    let detail = serde_json::json!({
        "model_name": d.model_name, "brand": d.brand, "kind": d.kind.label(), "connection": d.connection, "apple": d.is_apple,
        "matched_model": d.matched_model, "chosen_model": d.chosen_model, "latency_ms": d.latency_ms.round(), "sample_rate": d.sample_rate,
        "channels": d.channels, "spatial_audio": d.spatial_audio, "connections": d.connections, "personalize": d.personalize,
        "heard_delay_ms": p.heard_delay_ms, "correction": p.correction_model, "boost_db": d.boost_db,
    });
    crate::logger::logger_event("audio".into(), "output_device".into(), "info".into(), d.model_name.clone(), Some(detail.to_string()), None);
}

/// Every remembered device, most recently used first.
#[uniffi::export]
pub fn output_devices() -> Vec<OutputDevice> {
    load().devices
}

/// The profile of the device playing now (None before the first route reading).
#[uniffi::export]
pub fn output_current_profile() -> Option<OutputProfile> {
    CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
}

/// Lyrics and visuals: the playback position the listener is hearing now.
/// `engine_clock`: the position counts samples handed to the output (the
/// Rust engine), so the output's delay still lies ahead of it. AVPlayer's
/// clock already accounts for it (pass false).
#[uniffi::export]
pub fn output_heard_position(position_secs: f64, engine_clock: bool) -> f64 {
    if !engine_clock {
        return position_secs;
    }
    let delay = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|p| p.heard_delay_ms).unwrap_or(0);
    (position_secs - delay as f64 / 1000.0).max(0.0)
}

/// Headphone correction for the current output: the model chosen for this
/// device, else (with Sound Lab's automatic matching on) the catalogue model
/// its name matches, for worn devices only.
#[uniffi::export]
pub fn output_correction_model(headphone_auto: bool) -> Option<String> {
    let cur = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let d = &cur.as_ref()?.device;
    profile(d.clone(), headphone_auto).correction_model
}

/// Whether the headphone-only stages (LumiSpace rooms, crossfeed) should run
/// on the current output: not on speakers, car kits and TVs.
#[uniffi::export]
pub fn output_allows_spatial() -> bool {
    !CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().is_some_and(|p| p.loudspeaker)
}

/// One line about the current output (bug reports, diagnostics).
#[uniffi::export]
pub fn output_summary() -> String {
    CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref().map(|p| p.summary.clone()).unwrap_or_else(|| "unknown output".into())
}

/// The listener's changes for one device. `chosen_model`: Some(name) picks a
/// catalogue model, Some("") means no correction, None keeps the current
/// choice (use `reset_model` to go back to automatic). Returns the device's
/// profile, or None for an unknown key.
#[uniffi::export]
pub fn output_device_update(key: String, chosen_model: Option<String>, reset_model: bool, delay_override_ms: Option<i32>, reset_delay: bool, personalize: bool, headphone_auto: bool) -> Option<OutputProfile> {
    let mut reg = load();
    let d = reg.devices.iter_mut().find(|d| d.key == key)?;
    if reset_model {
        d.chosen_model = None;
    } else if let Some(m) = chosen_model {
        d.chosen_model = Some(m);
    }
    if reset_delay {
        d.delay_override_ms = None;
    } else if let Some(o) = delay_override_ms {
        d.delay_override_ms = Some(o.clamp(-500, 1000));
    }
    d.personalize = personalize;
    let d = d.clone();
    save(&reg);
    let p = profile(d, headphone_auto);
    let mut cur = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cur.as_ref().is_some_and(|c| c.device.key == key) {
        *cur = Some(p.clone());
    }
    Some(p)
}

/// LumiBoost was set while this device played.
#[uniffi::export]
pub fn output_device_remember_boost(key: String, setting_db: f32) {
    let mut reg = load();
    let Some(d) = reg.devices.iter_mut().find(|d| d.key == key) else { return };
    d.boost_db = Some(setting_db.clamp(0.0, 12.0));
    let (boost, personalize) = (d.boost_db, d.personalize);
    save(&reg);
    let mut cur = CURRENT.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(c) = cur.as_mut().filter(|c| c.device.key == key) {
        c.device.boost_db = boost;
        c.boost_db = boost.filter(|_| personalize);
    }
}

#[uniffi::export]
pub fn output_device_forget(key: String) {
    let mut reg = load();
    reg.devices.retain(|d| d.key != key);
    save(&reg);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(port: &str, name: &str, uid: &str, latency: f64) -> AudioOutputInfo {
        AudioOutputInfo { port_type: port.into(), port_name: name.into(), uid: uid.into(), channels: 2, sample_rate: 48_000.0, output_latency: latency, io_buffer: 0.005, ..Default::default() }
    }

    #[test]
    fn owner_names_are_stripped() {
        assert_eq!(strip_owner("Sam’s Galaxy Buds2 Pro"), "Galaxy Buds2 Pro");
        assert_eq!(strip_owner("Desmond's AirPods Pro"), "AirPods Pro");
        assert_eq!(strip_owner("AirPods Pro de Ana"), "AirPods Pro");
        assert_eq!(strip_owner("WH-1000XM5"), "WH-1000XM5");
        assert_eq!(strip_owner("JBL Flip 6"), "JBL Flip 6");
    }

    #[test]
    fn devices_are_recognised() {
        let c = |p: &str, n: &str| classify(p, n);
        assert_eq!(c("BluetoothA2DPOutput", "Sam's Galaxy Buds2 Pro").0.as_deref(), Some("Samsung"));
        assert_eq!(c("BluetoothA2DPOutput", "Sam's Galaxy Buds2 Pro").1, DeviceKind::Earbuds);
        assert_eq!(c("BluetoothA2DPOutput", "WH-1000XM5").1, DeviceKind::Headphones);
        assert_eq!(c("BluetoothA2DPOutput", "JBL Flip 6").1, DeviceKind::Speaker);
        assert_eq!(c("BluetoothA2DPOutput", "TOYOTA Entune").1, DeviceKind::Car);
        assert_eq!(c("BluetoothA2DPOutput", "My Car").1, DeviceKind::Car);
        assert_eq!(c("CarAudio", "CarPlay").1, DeviceKind::Car);
        assert_eq!(c("BluetoothLE", "Phonak Audeo").1, DeviceKind::HearingAid);
        assert_eq!(c("Headphones", "Headphones").1, DeviceKind::Wired);
        assert_eq!(c("Speaker", "Speaker").1, DeviceKind::BuiltIn);
        assert_eq!(c("AirPlay", "Living Room HomePod").1, DeviceKind::Speaker);
        assert_eq!(c("BluetoothA2DPOutput", "Soundcore Life Q30").0.as_deref(), Some("Anker"));
        assert_eq!(c("BluetoothA2DPOutput", "Cardinal Speaker").1, DeviceKind::Speaker, "'car' as a whole word only");
        assert_eq!(c("BluetoothA2DPOutput", "XYZ-77").1, DeviceKind::Unknown);
    }

    #[test]
    fn catalogue_match_sets_the_form() {
        let (_g, _d) = crate::store::test_store();
        let p = output_device_connected(info("BluetoothA2DPOutput", "soundcore Life Q30", "q30", 0.2), true, 10.0);
        assert_eq!(p.device.kind, DeviceKind::Headphones);
        assert_eq!(p.correction_model.as_deref(), Some("Anker Soundcore Life Q30"));
    }

    #[test]
    fn personalised_per_device() {
        let (_g, _d) = crate::store::test_store();
        let buds = info("BluetoothA2DPOutput", "Sam's Galaxy Buds2 Pro", "AA-BB-CC-DD-EE-FF-tacl", 0.21);
        let p = output_device_connected(buds.clone(), true, 1_000.0);
        assert_eq!(p.device.model_name, "Galaxy Buds2 Pro");
        assert_eq!(p.correction_model.as_deref(), Some("Samsung Galaxy Buds2 Pro"));
        assert_eq!(p.heard_delay_ms, 210);
        assert!(!p.loudspeaker);
        assert!(p.summary.starts_with("Samsung Galaxy Buds2 Pro (Bluetooth, earbuds, 210 ms delay"), "{}", p.summary);
        assert!((output_heard_position(10.0, true) - 9.79).abs() < 1e-9);
        assert_eq!(output_heard_position(10.0, false), 10.0, "AVPlayer's clock is already what's heard");
        assert!(output_allows_spatial());
        // Boost is remembered for this pair only.
        output_device_remember_boost(p.device.key.clone(), 5.0);
        let speaker = output_device_connected(info("BluetoothA2DPOutput", "JBL Flip 6", "11-22", 0.18), true, 2_000.0);
        assert!(speaker.loudspeaker && speaker.correction_model.is_none() && speaker.boost_db.is_none());
        assert!(!output_allows_spatial(), "no LumiSpace rooms on a speaker");
        let back = output_device_connected(buds, true, 3_000.0);
        assert_eq!(back.boost_db, Some(5.0));
        assert_eq!(back.device.connections, 2);
        // Delay smoothing: a new reading moves it 30% of the way.
        let again = output_device_connected(info("BluetoothA2DPOutput", "Sam's Galaxy Buds2 Pro", "AA-BB-CC-DD-EE-FF-tacl", 0.31), true, 3_010.0);
        assert_eq!(again.heard_delay_ms, 240);
        assert_eq!(again.device.connections, 2, "a reading seconds later isn't a new connection");
        // The listener's choices win.
        let k = again.device.key.clone();
        let p = output_device_update(k.clone(), Some(String::new()), false, Some(150), false, true, true).unwrap();
        assert_eq!((p.correction_model, p.heard_delay_ms), (None, 150));
        let p = output_device_update(k.clone(), None, true, None, true, false, true).unwrap();
        assert_eq!((p.correction_model, p.heard_delay_ms, p.boost_db), (None, 0, None), "personalisation off");
        // Wired: no delay to correct.
        let wired = output_device_connected(info("Headphones", "Headphones", "", 0.004), true, 4_000.0);
        assert_eq!(wired.heard_delay_ms, 0);
        assert_eq!(output_devices().len(), 3);
        output_device_forget(k);
        assert_eq!(output_devices().len(), 2);
    }
}
