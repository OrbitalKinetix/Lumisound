//! What a bug report says about the device (2026-12-06). Reports used to
//! carry "iPhone17,3, iOS 26.6" and nothing else; now they say which iPhone,
//! which build, which audio output (any brand: `devices.rs`), the network,
//! storage, battery and heat, the engine and the account state. Swift reads
//! the facts iOS knows; the wording and the structure are made here.

use serde_json::{Map, Value, json};

/// What the app knows about the device right now.
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct DeviceFacts {
    /// `utsname.machine` ("iPhone17,3").
    pub model_identifier: String,
    pub os_name: String,
    pub os_version: String,
    pub app_version: String,
    pub build: String,
    pub locale: String,
    pub time_zone: String,
    pub low_power: bool,
    /// "nominal", "fair", "serious", "critical".
    pub thermal: String,
    /// 0...1, negative when unknown.
    pub battery_level: f32,
    /// "charging", "full", "unplugged", "unknown".
    pub battery_state: String,
    pub storage_free_bytes: u64,
    pub storage_total_bytes: u64,
    /// "wifi", "cellular", "wired", "offline", "other".
    pub network: String,
    pub network_constrained: bool,
    /// "Lumisound engine" or "AVPlayer".
    pub engine: String,
    pub signed_in: bool,
    pub library_songs: u32,
    pub downloaded_songs: u32,
    /// Seconds since the app started.
    pub session_secs: f64,
    /// Resident memory (MB).
    pub memory_mb: f64,
}

/// The two forms a report carries.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct DeviceReport {
    /// One line ("iPhone 16 (iPhone17,3), iOS 26.6.2 · Lumisound 2.0.0.84 (412) · Galaxy Buds2 Pro").
    pub summary: String,
    /// Structured fields (JSON object) for the report card and filtering.
    pub detail_json: String,
}

/// Marketing names of the iPhones that run iOS 26 (the app's minimum).
const IPHONES: &[(&str, &str)] = &[
    ("iPhone12,1", "iPhone 11"),
    ("iPhone12,3", "iPhone 11 Pro"),
    ("iPhone12,5", "iPhone 11 Pro Max"),
    ("iPhone12,8", "iPhone SE (2nd generation)"),
    ("iPhone13,1", "iPhone 12 mini"),
    ("iPhone13,2", "iPhone 12"),
    ("iPhone13,3", "iPhone 12 Pro"),
    ("iPhone13,4", "iPhone 12 Pro Max"),
    ("iPhone14,2", "iPhone 13 Pro"),
    ("iPhone14,3", "iPhone 13 Pro Max"),
    ("iPhone14,4", "iPhone 13 mini"),
    ("iPhone14,5", "iPhone 13"),
    ("iPhone14,6", "iPhone SE (3rd generation)"),
    ("iPhone14,7", "iPhone 14"),
    ("iPhone14,8", "iPhone 14 Plus"),
    ("iPhone15,2", "iPhone 14 Pro"),
    ("iPhone15,3", "iPhone 14 Pro Max"),
    ("iPhone15,4", "iPhone 15"),
    ("iPhone15,5", "iPhone 15 Plus"),
    ("iPhone16,1", "iPhone 15 Pro"),
    ("iPhone16,2", "iPhone 15 Pro Max"),
    ("iPhone17,1", "iPhone 16 Pro"),
    ("iPhone17,2", "iPhone 16 Pro Max"),
    ("iPhone17,3", "iPhone 16"),
    ("iPhone17,4", "iPhone 16 Plus"),
    ("iPhone17,5", "iPhone 16e"),
    ("iPhone18,1", "iPhone 17 Pro"),
    ("iPhone18,2", "iPhone 17 Pro Max"),
    ("iPhone18,3", "iPhone 17"),
    ("iPhone18,4", "iPhone Air"),
];

/// "iPhone 16 (iPhone17,3)"; unknown identifiers are shown as they are.
pub fn model_name(identifier: &str) -> String {
    match IPHONES.iter().find(|(id, _)| *id == identifier) {
        Some((_, name)) => format!("{name} ({identifier})"),
        None if identifier.is_empty() => "unknown".into(),
        None => identifier.to_string(),
    }
}

fn gb(bytes: u64) -> String {
    format!("{:.1} GB", bytes as f64 / 1e9)
}

fn duration(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        _ => format!("{} h {} min", s / 3600, (s % 3600) / 60),
    }
}

/// Builds both forms of the report from the facts and the core's own state
/// (the audio output playing now and the devices it remembers).
#[uniffi::export]
pub fn bug_report_device(facts: DeviceFacts) -> DeviceReport {
    let f = &facts;
    let model = model_name(&f.model_identifier);
    let os = format!("{} {}", if f.os_name.is_empty() { "iOS" } else { &f.os_name }, f.os_version);
    let app = if f.build.is_empty() || f.build == f.app_version { f.app_version.clone() } else { format!("{} ({})", f.app_version, f.build) };
    let profile = crate::devices::output_current_profile();
    let output = profile.as_ref().map(|p| {
        let mut s = p.summary.clone();
        if let Some(m) = &p.correction_model {
            s.push_str(&format!(" · correcting as {m}"));
        }
        if let Some(b) = p.boost_db.filter(|b| *b > 0.0) {
            s.push_str(&format!(" · LumiBoost +{b:.1} dB"));
        }
        s
    });
    let others: Vec<String> = crate::devices::output_devices()
        .into_iter()
        .filter(|d| profile.as_ref().is_none_or(|p| p.device.key != d.key) && d.kind != crate::devices::DeviceKind::BuiltIn)
        .take(5)
        .map(|d| match &d.brand {
            Some(b) if !d.model_name.to_lowercase().contains(&b.to_lowercase()) => format!("{b} {} ({})", d.model_name, d.connection),
            _ => format!("{} ({})", d.model_name, d.connection),
        })
        .collect();
    let mut battery = if f.battery_level >= 0.0 { format!("{:.0}% {}", f.battery_level * 100.0, f.battery_state) } else { f.battery_state.clone() };
    if f.low_power {
        battery.push_str(", Low Power Mode");
    }
    let heat = if f.thermal.is_empty() || f.thermal == "nominal" { String::new() } else { format!(", {} heat", f.thermal) };
    let storage = if f.storage_total_bytes > 0 { format!("{} free of {}", gb(f.storage_free_bytes), gb(f.storage_total_bytes)) } else { String::new() };
    let network = if f.network_constrained { format!("{} (Low Data Mode)", f.network) } else { f.network.clone() };
    let mut d = Map::new();
    let mut put = |k: &str, v: Value| {
        if !matches!(&v, Value::String(s) if s.is_empty()) && !v.is_null() {
            d.insert(k.into(), v);
        }
    };
    put("model", json!(model));
    put("os", json!(os));
    put("app", json!(app));
    put("output", json!(output.clone().unwrap_or_else(|| "not read yet".into())));
    put("engine", json!(f.engine));
    put("network", json!(network));
    put("storage", json!(storage));
    put("battery", json!(format!("{battery}{heat}")));
    put("locale", json!(format!("{} · {}", f.locale, f.time_zone).trim_matches([' ', '·']).to_string()));
    put("account", json!(if f.signed_in { "signed in" } else { "signed out" }));
    put("library", json!(format!("{} songs, {} downloaded", f.library_songs, f.downloaded_songs)));
    put("session", json!(format!("{} · {:.0} MB memory", duration(f.session_secs), f.memory_mb)));
    if !others.is_empty() {
        put("other_outputs", json!(others.join(", ")));
    }
    let mut summary = format!("{model}, {os} · Lumisound {app}");
    if let Some(o) = profile.as_ref().map(|p| p.device.model_name.clone()).filter(|n| !n.is_empty()) {
        summary.push_str(&format!(" · {o}"));
    }
    DeviceReport { summary, detail_json: Value::Object(d).to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_are_named() {
        assert_eq!(model_name("iPhone17,3"), "iPhone 16 (iPhone17,3)");
        assert_eq!(model_name("iPad16,3"), "iPad16,3");
        assert_eq!(model_name(""), "unknown");
    }

    #[test]
    fn a_report_describes_the_device_and_its_output() {
        let (_g, _d) = crate::store::test_store();
        let info = crate::devices::AudioOutputInfo {
            port_type: "BluetoothA2DPOutput".into(),
            port_name: "Sam's Galaxy Buds2 Pro".into(),
            uid: "buds".into(),
            channels: 2,
            sample_rate: 48_000.0,
            output_latency: 0.2,
            ..Default::default()
        };
        crate::devices::output_device_connected(info, true, 100.0);
        let r = bug_report_device(DeviceFacts {
            model_identifier: "iPhone17,3".into(),
            os_version: "26.6.2".into(),
            app_version: "2.0.0.84".into(),
            build: "412".into(),
            locale: "en_US".into(),
            time_zone: "America/New_York".into(),
            thermal: "serious".into(),
            battery_level: 0.42,
            battery_state: "unplugged".into(),
            storage_free_bytes: 12_300_000_000,
            storage_total_bytes: 128_000_000_000,
            network: "wifi".into(),
            engine: "Lumisound engine".into(),
            signed_in: true,
            library_songs: 3378,
            downloaded_songs: 1200,
            session_secs: 4000.0,
            memory_mb: 212.4,
            ..Default::default()
        });
        assert_eq!(r.summary, "iPhone 16 (iPhone17,3), iOS 26.6.2 · Lumisound 2.0.0.84 (412) · Galaxy Buds2 Pro");
        let d: Value = serde_json::from_str(&r.detail_json).unwrap();
        assert!(d["output"].as_str().unwrap().starts_with("Samsung Galaxy Buds2 Pro (Bluetooth, earbuds, 200 ms delay"), "{}", d["output"]);
        assert!(d["output"].as_str().unwrap().contains("correcting as Samsung Galaxy Buds2 Pro"));
        assert!(!d["output"].as_str().unwrap().contains("Sam's"), "no owner names");
        assert_eq!(d["battery"], "42% unplugged, serious heat");
        assert_eq!(d["storage"], "12.3 GB free of 128.0 GB");
        assert_eq!(d["session"], "1 h 6 min · 212 MB memory");
        assert_eq!(d["library"], "3378 songs, 1200 downloaded");
    }
}
