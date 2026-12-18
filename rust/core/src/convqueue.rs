//! Lumisound Audio conversion queue: when the background conversion may run
//! (not while paused, hot, in Low Power Mode, or low on battery unplugged;
//! optionally only while charging), how long the rest will take, and the
//! conversion report — songs that didn't convert, why, with Retry and Keep
//! as is. The conversion itself stays where it was (the app's pass + the
//! core's `lms_convert`); this decides and remembers.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

const NS: &str = "conv_queue_v1";
const MAX_FAILURES: usize = 500;
/// A failure is retried by the pass after this long on its own.
const AUTO_RETRY_SECS: f64 = 3.0 * 86400.0;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConvSettings {
    pub paused: bool,
    pub only_while_charging: bool,
    /// Unplugged below this battery level (0-100) it waits.
    pub min_battery: u8,
    /// Keep the original file for this many days after converting, so it
    /// can be restored (0 = don't keep originals).
    #[serde(default = "default_keep_days")]
    pub keep_backup_days: u32,
}

fn default_keep_days() -> u32 {
    7
}

impl Default for ConvSettings {
    fn default() -> Self {
        Self { paused: false, only_while_charging: false, min_battery: 30, keep_backup_days: default_keep_days() }
    }
}

/// Below this much free space the pass waits (the new file is written
/// before the old one goes, and the system needs room of its own).
pub const MIN_FREE_BYTES: f64 = 1.5e9;

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq)]
pub struct ConvConditions {
    /// ProcessInfo thermal state serious or critical.
    pub hot: bool,
    pub low_power_mode: bool,
    pub charging: bool,
    /// 0-100, or a negative number when unknown.
    pub battery_level: f64,
    /// Free space on the device in bytes, or a negative number when unknown.
    pub free_bytes: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ConvGate {
    pub run: bool,
    /// Why it's waiting, for Settings ("Paused", "Waiting for charging", …).
    pub reason: String,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConvFailure {
    pub song_id: String,
    pub title: String,
    pub reason: String,
    pub at: f64,
    pub attempts: u32,
    /// The listener chose to keep it in its current format.
    pub kept: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ConvReport {
    pub failures: Vec<ConvFailure>,
    pub kept: u32,
    /// Seconds a song takes on this device (recent average), 0 if unknown.
    pub seconds_per_song: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    settings: ConvSettings,
    failures: HashMap<String, ConvFailure>,
    /// Recent conversion times (seconds), newest last.
    timings: Vec<f64>,
    /// Originals kept after converting, newest last.
    #[serde(default)]
    backups: Vec<ConvBackup>,
}

/// An original file kept after its song converted.
#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ConvBackup {
    /// The converted song's id ("local:<path in Documents>").
    pub song_id: String,
    pub title: String,
    /// File name inside the backup folder.
    pub backup_file: String,
    /// Where the original was, relative to Documents.
    pub original_rel: String,
    /// Where the converted file is, relative to Documents.
    pub converted_rel: String,
    pub bytes: u64,
    pub at: f64,
}

#[uniffi::export]
pub fn conv_settings() -> ConvSettings {
    store::load_shared::<State>(NS).settings.clone()
}

#[uniffi::export]
pub fn conv_settings_set(settings: ConvSettings) {
    let mut s: State = store::load(NS);
    s.settings = ConvSettings { min_battery: settings.min_battery.min(90), ..settings };
    store::save(NS, &s);
}

/// May the conversion pass run now?
#[uniffi::export]
pub fn conv_gate(conditions: ConvConditions) -> ConvGate {
    let s = conv_settings();
    let wait = |r: &str| ConvGate { run: false, reason: r.into() };
    if s.paused {
        return wait("Paused");
    }
    if conditions.free_bytes >= 0.0 && conditions.free_bytes < MIN_FREE_BYTES {
        return wait("Waiting for free space (1.5 GB needed)");
    }
    if conditions.hot {
        return wait("Waiting for the iPhone to cool down");
    }
    // Per-iPhone budget: no conversion workers while the phone can't spare them.
    if crate::devprofile::work_budget().conversion_workers == 0 {
        return wait("Waiting — the iPhone needs its power for now");
    }
    if s.only_while_charging && !conditions.charging {
        return wait("Waiting for charging");
    }
    if !conditions.charging {
        if conditions.low_power_mode {
            return wait("Waiting — Low Power Mode is on");
        }
        if conditions.battery_level >= 0.0 && conditions.battery_level < s.min_battery as f64 {
            return wait("Waiting for more battery");
        }
    }
    ConvGate { run: true, reason: String::new() }
}

/// A song converted (clears its failure; `seconds` feeds the estimate).
#[uniffi::export]
pub fn conv_record_success(song_id: String, seconds: f64) {
    let mut s: State = store::load(NS);
    s.failures.remove(&song_id);
    if seconds.is_finite() && seconds > 0.0 && seconds < 3600.0 {
        s.timings.push(seconds);
        let n = s.timings.len();
        if n > 40 {
            s.timings.drain(..n - 40);
        }
    }
    store::save(NS, &s);
}

/// A song didn't convert, and why (in words for the report).
#[uniffi::export]
pub fn conv_record_failure(song_id: String, title: String, reason: String) {
    let mut s: State = store::load(NS);
    let now = store::now();
    let e = s.failures.entry(song_id.clone()).or_insert(ConvFailure { song_id, title: title.clone(), reason: reason.clone(), at: now, attempts: 0, kept: false });
    e.title = title;
    e.reason = reason;
    e.at = now;
    e.attempts += 1;
    if s.failures.len() > MAX_FAILURES {
        let mut v: Vec<(String, f64)> = s.failures.iter().filter(|(_, f)| !f.kept).map(|(k, f)| (k.clone(), f.at)).collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        for (k, _) in v.into_iter().take(s.failures.len() - MAX_FAILURES) {
            s.failures.remove(&k);
        }
    }
    store::save(NS, &s);
}

/// Should the pass try this song (not kept as is, not failed recently)?
#[uniffi::export]
pub fn conv_should_try(song_id: String) -> bool {
    let s = store::load_shared::<State>(NS);
    match s.failures.get(&song_id) {
        None => true,
        Some(f) if f.kept => false,
        Some(f) => store::now() - f.at > AUTO_RETRY_SECS * f.attempts.min(4) as f64,
    }
}

/// Retry: the next pass tries these again.
#[uniffi::export]
pub fn conv_retry(song_ids: Vec<String>) {
    let mut s: State = store::load(NS);
    for id in song_ids {
        s.failures.remove(&id);
    }
    store::save(NS, &s);
}

/// Keep as is: never convert these (until Retry).
#[uniffi::export]
pub fn conv_keep_as_is(song_ids: Vec<String>) {
    let mut s: State = store::load(NS);
    for id in song_ids {
        if let Some(f) = s.failures.get_mut(&id) {
            f.kept = true;
        }
    }
    store::save(NS, &s);
}

/// The song's id changed (it converted under a new name elsewhere).
#[uniffi::export]
pub fn conv_forget(song_ids: Vec<String>) {
    conv_retry(song_ids);
}

#[uniffi::export]
pub fn conv_report() -> ConvReport {
    let s = store::load_shared::<State>(NS);
    let mut failures: Vec<ConvFailure> = s.failures.values().cloned().collect();
    failures.sort_by(|a, b| a.kept.cmp(&b.kept).then(b.at.total_cmp(&a.at)));
    let kept = failures.iter().filter(|f| f.kept).count() as u32;
    let secs = if s.timings.is_empty() { 0.0 } else { s.timings.iter().sum::<f64>() / s.timings.len() as f64 };
    ConvReport { failures, kept, seconds_per_song: secs }
}

/// "About 25 minutes left" for `pending` songs (the pass converts in
/// batches, so this is working time, not wall time).
#[uniffi::export]
pub fn conv_eta_text(pending: u32) -> String {
    if pending == 0 {
        return "All done".into();
    }
    let per = conv_report().seconds_per_song;
    if per <= 0.0 {
        return format!("{pending} to go");
    }
    let mins = (per * pending as f64 / 60.0).ceil() as u64;
    match mins {
        0..=1 => format!("{pending} to go · about a minute of work"),
        2..=89 => format!("{pending} to go · about {mins} minutes of work"),
        _ => format!("{pending} to go · about {:.1} hours of work", mins as f64 / 60.0),
    }
}

/// Room to convert a file of `file_bytes`: the new file is written next
/// to the old one, and `MIN_FREE_BYTES` stays free. Unknown free space
/// (negative) doesn't hold the pass up.
#[uniffi::export]
pub fn conv_space_ok(free_bytes: f64, file_bytes: u64) -> bool {
    free_bytes < 0.0 || free_bytes >= file_bytes as f64 * 1.2 + MIN_FREE_BYTES
}

fn backup_name(original_path: &str) -> String {
    let name = std::path::Path::new(original_path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "original".into());
    format!("{}-{}", (store::now() * 1000.0) as u64, name)
}

/// Before converting: keep the original in `backup_dir` (a hard link, so
/// it costs no space until the original is removed). Returns the backup's
/// file name, or None when backups are off, there isn't room to keep one,
/// or it couldn't be made (the conversion goes ahead either way).
#[uniffi::export]
pub fn conv_backup_begin(original_path: String, backup_dir: String, free_bytes: f64) -> Option<String> {
    let days = conv_settings().keep_backup_days;
    if days == 0 {
        return None;
    }
    let size = std::fs::metadata(&original_path).ok()?.len();
    // Keeping it means the original's space isn't freed by the conversion.
    if free_bytes >= 0.0 && free_bytes < size as f64 * 2.0 + MIN_FREE_BYTES * 2.0 {
        return None;
    }
    std::fs::create_dir_all(&backup_dir).ok()?;
    let name = backup_name(&original_path);
    let dest = std::path::Path::new(&backup_dir).join(&name);
    if std::fs::hard_link(&original_path, &dest).is_err() {
        std::fs::copy(&original_path, &dest).ok()?;
    }
    Some(name)
}

/// After converting: `ok` keeps the backup on record (under the converted
/// song's id); otherwise it is removed (the original is still in place).
#[uniffi::export]
pub fn conv_backup_finish(backup_dir: String, backup_file: String, ok: bool, song_id: String, title: String, original_rel: String, converted_rel: String) {
    let path = std::path::Path::new(&backup_dir).join(&backup_file);
    if !ok {
        let _ = std::fs::remove_file(&path);
        return;
    }
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let mut s: State = store::load(NS);
    s.backups.retain(|b| b.song_id != song_id);
    s.backups.push(ConvBackup { song_id, title, backup_file, original_rel, converted_rel, bytes, at: store::now() });
    store::save(NS, &s);
}

/// Kept originals, newest first.
#[uniffi::export]
pub fn conv_backups() -> Vec<ConvBackup> {
    let mut v = store::load_shared::<State>(NS).backups.clone();
    v.reverse();
    v
}

fn free_name(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((a, b)) => (a.to_string(), format!(".{b}")),
        None => (name.to_string(), String::new()),
    };
    (2..1000).map(|i| dir.join(format!("{stem} ({i}){ext}"))).find(|p| !p.exists()).unwrap_or(p)
}

/// Put the original back in place of the converted file. Returns the
/// restored file's path relative to Documents (the song's new id is
/// "local:" + it), or None when the backup is gone. The restored song is
/// kept as is: the pass won't convert it again until Retry.
#[uniffi::export]
pub fn conv_restore(song_id: String, docs_dir: String, backup_dir: String) -> Option<String> {
    let mut s: State = store::load(NS);
    let i = s.backups.iter().position(|b| b.song_id == song_id)?;
    let b = s.backups[i].clone();
    let src = std::path::Path::new(&backup_dir).join(&b.backup_file);
    let docs = std::path::Path::new(&docs_dir);
    if !src.is_file() {
        s.backups.remove(i);
        store::save(NS, &s);
        return None;
    }
    let want = docs.join(&b.original_rel);
    let dir = want.parent().map(std::path::Path::to_path_buf).unwrap_or_else(|| docs.to_path_buf());
    std::fs::create_dir_all(&dir).ok()?;
    let name = want.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| b.backup_file.clone());
    let dest = free_name(&dir, &name);
    if std::fs::rename(&src, &dest).is_err() {
        std::fs::copy(&src, &dest).ok()?;
        let _ = std::fs::remove_file(&src);
    }
    let _ = std::fs::remove_file(docs.join(&b.converted_rel));
    let rel = dest.strip_prefix(docs).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| b.original_rel.clone());
    s.backups.remove(i);
    let id = format!("local:{rel}");
    s.failures.insert(id.clone(), ConvFailure { song_id: id, title: b.title, reason: "Restored to the original file".into(), at: store::now(), attempts: 0, kept: true });
    store::save(NS, &s);
    Some(rel)
}

/// Delete one kept original (`song_id`), or all of them (None). Returns
/// the bytes freed.
#[uniffi::export]
pub fn conv_backups_delete(song_id: Option<String>, backup_dir: String) -> u64 {
    let mut s: State = store::load(NS);
    let mut freed = 0;
    s.backups.retain(|b| {
        let hit = song_id.as_ref().is_none_or(|id| *id == b.song_id);
        if hit && std::fs::remove_file(std::path::Path::new(&backup_dir).join(&b.backup_file)).is_ok() {
            freed += b.bytes;
        }
        !hit
    });
    store::save(NS, &s);
    freed
}

/// Remove originals older than the setting (and files in the backup
/// folder that nothing refers to). Returns how many were removed.
#[uniffi::export]
pub fn conv_backups_prune(backup_dir: String) -> u32 {
    let mut s: State = store::load(NS);
    let keep_secs = s.settings.keep_backup_days as f64 * 86400.0;
    let now = store::now();
    let dir = std::path::Path::new(&backup_dir);
    let before = s.backups.len();
    s.backups.retain(|b| {
        let keep = now - b.at <= keep_secs && dir.join(&b.backup_file).is_file();
        if !keep {
            let _ = std::fs::remove_file(dir.join(&b.backup_file));
        }
        keep
    });
    let mut removed = (before - s.backups.len()) as u32;
    let known: std::collections::HashSet<&str> = s.backups.iter().map(|b| b.backup_file.as_str()).collect();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|d| d.as_secs() > 86400);
            if !known.contains(name.as_str()) && old && std::fs::remove_file(e.path()).is_ok() {
                removed += 1;
            }
        }
    }
    store::save(NS, &s);
    removed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_rules() {
        let (_g, _d) = store::test_store();
        let c = |hot, lpm, charging, level| ConvConditions { hot, low_power_mode: lpm, charging, battery_level: level, free_bytes: -1.0 };
        assert!(conv_gate(c(false, false, false, 80.0)).run);
        assert_eq!(conv_gate(c(true, false, true, 80.0)).reason, "Waiting for the iPhone to cool down");
        assert!(!conv_gate(c(false, true, false, 80.0)).run);
        assert!(conv_gate(c(false, true, true, 80.0)).run, "plugged in: Low Power Mode doesn't matter");
        assert!(!conv_gate(c(false, false, false, 10.0)).run);
        assert!(conv_gate(c(false, false, false, -1.0)).run, "unknown battery (simulator)");
        assert_eq!(conv_gate(ConvConditions { free_bytes: 1e9, ..c(false, false, true, 90.0) }).reason, "Waiting for free space (1.5 GB needed)");
        assert!(conv_space_ok(-1.0, 50_000_000));
        assert!(!conv_space_ok(1.6e9, 200_000_000));
        assert!(conv_space_ok(3e9, 200_000_000));
        conv_settings_set(ConvSettings { paused: false, only_while_charging: true, min_battery: 30, keep_backup_days: 7 });
        assert_eq!(conv_gate(c(false, false, false, 90.0)).reason, "Waiting for charging");
        conv_settings_set(ConvSettings { paused: true, only_while_charging: false, min_battery: 30, keep_backup_days: 7 });
        assert_eq!(conv_gate(c(false, false, true, 90.0)).reason, "Paused");
    }

    #[test]
    fn report_retry_and_keep() {
        let (_g, _d) = store::test_store();
        conv_record_failure("a".into(), "Song A".into(), "Couldn't read the audio".into());
        conv_record_failure("b".into(), "Song B".into(), "Not enough space".into());
        assert!(!conv_should_try("a".into()));
        assert!(conv_should_try("c".into()));
        conv_keep_as_is(vec!["b".into()]);
        let r = conv_report();
        assert_eq!((r.failures.len(), r.kept), (2, 1));
        assert!(!r.failures[0].kept, "open failures first");
        conv_retry(vec!["a".into()]);
        assert!(conv_should_try("a".into()));
        conv_record_success("b".into(), 12.0);
        conv_record_success("x".into(), 18.0);
        assert_eq!(conv_report().failures.len(), 0);
        assert_eq!(conv_eta_text(100), "100 to go · about 25 minutes of work");
        assert_eq!(conv_eta_text(0), "All done");
    }

    #[test]
    fn backup_and_restore_the_original() {
        let (_g, d) = store::test_store();
        let root = d.join("conv");
        let docs = root.join("Documents");
        let backups = root.join("Backups");
        std::fs::create_dir_all(docs.join("Music")).unwrap();
        let orig = docs.join("Music/Song.m4a");
        std::fs::write(&orig, b"original audio").unwrap();
        let (docs_s, bk) = (docs.to_string_lossy().into_owned(), backups.to_string_lossy().into_owned());
        // Not enough room to keep one: no backup.
        assert!(conv_backup_begin(orig.to_string_lossy().into(), bk.clone(), 1e9).is_none());
        let name = conv_backup_begin(orig.to_string_lossy().into(), bk.clone(), -1.0).unwrap();
        // The conversion writes the new file and removes the original.
        std::fs::write(docs.join("Music/Song.opus.lms"), b"converted").unwrap();
        std::fs::remove_file(&orig).unwrap();
        conv_backup_finish(bk.clone(), name, true, "local:Music/Song.opus.lms".into(), "Song".into(), "Music/Song.m4a".into(), "Music/Song.opus.lms".into());
        assert_eq!(conv_backups().len(), 1);
        assert_eq!(conv_backups()[0].bytes, 14);
        let rel = conv_restore("local:Music/Song.opus.lms".into(), docs_s.clone(), bk.clone()).unwrap();
        assert_eq!(rel, "Music/Song.m4a");
        assert_eq!(std::fs::read(&orig).unwrap(), b"original audio");
        assert!(!docs.join("Music/Song.opus.lms").exists());
        assert!(conv_backups().is_empty());
        assert!(!conv_should_try("local:Music/Song.m4a".into()), "restored songs stay as they are");
        // A failed conversion drops its backup.
        let n2 = conv_backup_begin(orig.to_string_lossy().into(), bk.clone(), -1.0).unwrap();
        conv_backup_finish(bk.clone(), n2.clone(), false, "x".into(), "x".into(), "a".into(), "b".into());
        assert!(!backups.join(&n2).exists());
        // Off: nothing kept.
        conv_settings_set(ConvSettings { keep_backup_days: 0, ..ConvSettings::default() });
        assert!(conv_backup_begin(orig.to_string_lossy().into(), bk.clone(), -1.0).is_none());
        assert_eq!(conv_backups_prune(bk), 0);
    }
}
