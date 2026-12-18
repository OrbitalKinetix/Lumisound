//! Downloading and converting, 2026-12-18 (D1–D15 in
//! PROPOSAL-2026-12-18-features.md). The transfer itself is
//! `client::download_to` (now resumable and rate-capped); this module holds
//! the decisions and bookkeeping around it.
//!
//! * D1 quality upgrade watcher — songs whose stored quality is below what
//!   the account can fetch now (`upgrade_candidates`); the Download Center's
//!   Upgrade jobs replace them in place.
//! * D2 prefer official audio — scores search candidates so the audio upload
//!   beats a music video with skits and dialogue (`candidate_score`).
//! * D4 integrity check + D5 analysis at download + D6 offline-complete
//!   package (`download_finish`): full decode, then loudness/tempo/key/hook
//!   measured and, for Lumisound Audio files, lyrics/chapters/analysis stored
//!   inside the file.
//! * D7 export presets, D9 "you already have this", D10 naming templates,
//!   D11 Release Radar auto-download picks, D12 bandwidth caps and network
//!   pauses, D13 split a chaptered mix, D14 the 30-day ledger, D15 the
//!   conversion A/B check.

use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

// ---- settings ---------------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DlPlusSettings {
    /// Megabits per second; 0 = no cap.
    pub cap_mbps: f64,
    pub pause_on_hotspot: bool,
    pub pause_on_low_data: bool,
    /// D2: prefer the audio upload over the music video.
    pub prefer_official_audio: bool,
    /// D4/D5/D6 after every download.
    pub verify_and_analyze: bool,
    /// D11: new releases from these artists download overnight.
    pub radar_auto: bool,
    pub radar_artists: Vec<String>,
    /// D10: e.g. "{artist}/{album}/{track} - {title}".
    pub name_template: String,
}

impl Default for DlPlusSettings {
    fn default() -> Self {
        Self {
            cap_mbps: 0.0,
            pause_on_hotspot: true,
            pause_on_low_data: true,
            prefer_official_audio: true,
            verify_and_analyze: true,
            radar_auto: false,
            radar_artists: Vec::new(),
            name_template: "{artist} - {title}".into(),
        }
    }
}

const NS: &str = "dlplus_settings";
static CAP_BPS: AtomicU64 = AtomicU64::new(u64::MAX);
static HOTSPOT: AtomicBool = AtomicBool::new(false);
static LOW_DATA: AtomicBool = AtomicBool::new(false);

#[uniffi::export]
pub fn dlplus_settings() -> DlPlusSettings {
    crate::store::load::<Option<DlPlusSettings>>(NS).unwrap_or_default()
}

#[uniffi::export]
pub fn dlplus_settings_set(s: DlPlusSettings) {
    let mut s = s;
    s.cap_mbps = if s.cap_mbps.is_finite() { s.cap_mbps.clamp(0.0, 1000.0) } else { 0.0 };
    s.radar_artists.truncate(200);
    s.name_template = s.name_template.chars().take(120).collect();
    CAP_BPS.store(u64::MAX, Relaxed);
    crate::store::save(NS, &Some(s));
}

/// Bytes per second the transfer may use (0 = unlimited).
pub(crate) fn bandwidth_cap_bps() -> u64 {
    let c = CAP_BPS.load(Relaxed);
    if c != u64::MAX {
        return c;
    }
    let mbps = dlplus_settings().cap_mbps;
    let bps = if mbps > 0.0 { (mbps * 125_000.0) as u64 } else { 0 };
    CAP_BPS.store(bps, Relaxed);
    bps
}

/// The network the phone is on (NWPath: expensive = Personal Hotspot or
/// cellular, constrained = Low Data Mode).
#[uniffi::export]
pub fn dl_network_note(hotspot: bool, low_data: bool) {
    HOTSPOT.store(hotspot, Relaxed);
    LOW_DATA.store(low_data, Relaxed);
}

/// Why downloads wait on this network (None = go).
pub(crate) fn network_wait_reason() -> Option<String> {
    let s = dlplus_settings();
    if s.pause_on_low_data && LOW_DATA.load(Relaxed) {
        return Some("Waiting: Low Data Mode is on".into());
    }
    if s.pause_on_hotspot && HOTSPOT.load(Relaxed) {
        return Some("Waiting: on a Personal Hotspot".into());
    }
    None
}

static LAST_RATE: AtomicU64 = AtomicU64::new(0);
static RESUMES: AtomicU64 = AtomicU64::new(0);

pub(crate) fn note_transfer(bytes: u64, secs: f64, resumes: u32) {
    if secs > 0.0 {
        LAST_RATE.store((bytes as f64 / secs) as u64, Relaxed);
    }
    RESUMES.fetch_add(resumes as u64, Relaxed);
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct TransferStats {
    pub last_bytes_per_sec: u64,
    /// Downloads that dropped and carried on where they stopped (this session).
    pub resumed: u64,
}

#[uniffi::export]
pub fn dl_transfer_stats() -> TransferStats {
    TransferStats { last_bytes_per_sec: LAST_RATE.load(Relaxed), resumed: RESUMES.load(Relaxed) }
}

// ---- D1 quality upgrades ----------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct OwnedTrack {
    pub song_id: String,
    pub source_id: Option<String>,
    /// "yt:774", "yt:251", "yt:140", "import"… (LMS3 `quality`).
    pub quality: Option<String>,
    pub kbps: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct UpgradeOffer {
    pub song_id: String,
    pub source_id: String,
    pub from_kbps: u32,
    pub reason: String,
}

/// Rank of a stored quality (higher = better).
pub(crate) fn quality_rank(q: Option<&str>, kbps: u32) -> u32 {
    match q.unwrap_or("") {
        "yt:774" => 100,
        "yt:251" => 60,
        "yt:140" => 50,
        "yt:250" => 30,
        "yt:249" | "yt:139" => 20,
        _ if kbps >= 250 => 90,
        _ if kbps >= 160 => 55,
        _ if kbps > 0 => 25,
        _ => 0,
    }
}

/// YouTube songs stored below what can be fetched now (Premium 774 when the
/// account has YouTube Premium, else 251), oldest-quality first.
#[uniffi::export]
pub fn upgrade_candidates(tracks: Vec<OwnedTrack>, premium: bool) -> Vec<UpgradeOffer> {
    let best = if premium { 100 } else { 60 };
    let mut out: Vec<(u32, UpgradeOffer)> = tracks
        .into_iter()
        .filter_map(|t| {
            let src = t.source_id.clone().filter(|s| s.starts_with("youtube:"))?;
            let rank = quality_rank(t.quality.as_deref(), t.kbps);
            (rank > 0 && rank < best).then(|| {
                let reason = if premium { "A YouTube Premium quality copy is available" } else { "A higher-quality copy is available" };
                (rank, UpgradeOffer { song_id: t.song_id, source_id: src, from_kbps: t.kbps, reason: reason.into() })
            })
        })
        .collect();
    out.sort_by_key(|(r, _)| *r);
    out.into_iter().map(|(_, o)| o).collect()
}

// ---- D2 official audio ------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct Candidate {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: f64,
}

/// Higher = more likely the plain audio: "- Topic" channels and "(Official
/// Audio)" win; "Official Video", "MV", "live", "reaction", "lyrics video"
/// lose; a length far from the expected one loses.
#[uniffi::export]
pub fn candidate_score(c: Candidate, want_title: String, want_duration: Option<f64>) -> i32 {
    let t = c.title.to_lowercase();
    let ch = c.channel.to_lowercase();
    let mut s = 0i32;
    if ch.ends_with(" - topic") {
        s += 40;
    }
    if t.contains("official audio") || t.contains("(audio)") || t.contains("[audio]") {
        s += 30;
    }
    for (w, p) in [("official video", 25), ("music video", 25), (" mv", 20), ("(mv)", 20), ("live", 15), ("reaction", 40), ("cover", 15), ("lyric video", 5), ("slowed", 15), ("sped up", 15), ("8d", 15), ("nightcore", 20)] {
        if t.contains(w) && !want_title.to_lowercase().contains(w.trim()) {
            s -= p;
        }
    }
    if let Some(d) = want_duration.filter(|d| *d > 0.0) {
        let off = (c.duration - d).abs();
        s -= if off <= 3.0 { 0 } else if off <= 10.0 { 5 } else if off <= 30.0 { 15 } else { 35 };
    }
    s
}

/// The best candidate's id (None for an empty list).
#[uniffi::export]
pub fn candidate_pick(cands: Vec<Candidate>, want_title: String, want_duration: Option<f64>) -> Option<String> {
    if !dlplus_settings().prefer_official_audio {
        return cands.first().map(|c| c.id.clone());
    }
    cands.into_iter().map(|c| (candidate_score(c.clone(), want_title.clone(), want_duration), c.id)).max_by_key(|(s, _)| *s).map(|(_, id)| id)
}

// ---- D4/D5/D6 finishing a download ------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct FinishResult {
    /// The file decodes from start to end.
    pub ok: bool,
    pub reason: Option<String>,
    pub duration: f64,
    pub analyzed: bool,
    /// Extra data stored inside the file (Lumisound Audio only).
    pub embedded: Vec<String>,
}

/// After a download lands: decode it fully (a corrupt file is reported so
/// the queue retries it), measure it, and for LMS3 files keep lyrics,
/// chapters and the analysis inside the file. Runs off the main thread.
#[uniffi::export]
pub fn download_finish(path: String, cache_dir: String, lyrics: Option<String>, chapters_json: Option<String>) -> FinishResult {
    let p = std::path::Path::new(&path);
    let Some(fp) = lumisound_media::decode::fingerprint(p) else {
        return FinishResult { ok: false, reason: Some("The file didn't decode — it will be downloaded again".into()), ..Default::default() };
    };
    let duration = fp.frames as f64 / fp.rate.max(1) as f64;
    if duration < 1.0 {
        return FinishResult { ok: false, reason: Some("The file is empty".into()), duration, ..Default::default() };
    }
    let mut r = FinishResult { ok: true, duration, ..Default::default() };
    // Measuring is skipped while the iPhone saves power (the library's own
    // analysis pass picks the song up later).
    if !dlplus_settings().verify_and_analyze || crate::devprofile::work_budget().analysis_workers == 0 {
        return r;
    }
    let insights = crate::insights::song_insights(path.clone(), cache_dir.clone());
    let hook = crate::hooks::hook_find(path.clone(), cache_dir, None);
    r.analyzed = insights.is_some();
    if lumisound_media::lms3::is_lms3(p)
        && let Some(mut meta) = lumisound_media::lms3::read_meta(p)
    {
        let mut put = |k: &str, v: Option<String>, label: &str| {
            if let Some(v) = v.filter(|v| !v.is_empty() && v.len() < 512 * 1024) {
                meta.extra.retain(|(x, _)| x != k);
                meta.extra.push((k.into(), v.into_bytes()));
                r.embedded.push(label.into());
            }
        };
        put("lumi.lyrics", lyrics, "lyrics");
        put("lumi.chapters", chapters_json, "chapters");
        let analysis = serde_json::json!({
            "lufs": insights.as_ref().map(|i| i.lufs),
            "bpm": insights.as_ref().map(|i| i.bpm),
            "key": insights.as_ref().map(|i| i.key.clone()),
            "hook_start": hook.start,
            "hook_end": hook.end,
        });
        put("lumi.analysis", Some(analysis.to_string()), "analysis");
        if !r.embedded.is_empty() {
            let _ = lumisound_media::lms3::set_meta(p, &meta);
        }
    }
    r
}

/// A Download Center job's file landed at `path`: check it (D4), measure
/// it (D5/D6) and log it (D14). The app then calls `dl_finish` when `ok`,
/// or `dl_fail` with `reason` (the queue retries it).
#[uniffi::export]
pub fn download_completed(job_id: String, path: String, cache_dir: String) -> FinishResult {
    let r = download_finish(path.clone(), cache_dir, None, None);
    if r.ok
        && let Some(j) = crate::dlcenter::dl_list().into_iter().find(|j| j.id == job_id)
    {
        let p = std::path::Path::new(&path);
        dl_ledger_add(LedgerEntry {
            at: crate::store::now(),
            source_id: format!("{}:{}", j.source, j.source_id),
            title: j.title,
            artist: j.artist,
            origin: j.group.unwrap_or_else(|| j.source.clone()),
            filename: p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
            bytes: std::fs::metadata(p).map(|m| m.len()).unwrap_or(0),
        });
    }
    r
}

/// What a Lumisound Audio file carries inside (L1): lyrics, chapters, analysis.
#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct LmsEmbedded {
    pub lyrics: Option<String>,
    pub chapters_json: Option<String>,
    pub analysis_json: Option<String>,
}

#[uniffi::export]
pub fn lms_embedded(path: String) -> LmsEmbedded {
    let Some(m) = lumisound_media::lms3::read_meta(std::path::Path::new(&path)) else { return LmsEmbedded::default() };
    let get = |k: &str| m.extra.iter().find(|(x, _)| x == k).and_then(|(_, v)| String::from_utf8(v.clone()).ok());
    LmsEmbedded { lyrics: get("lumi.lyrics"), chapters_json: get("lumi.chapters"), analysis_json: get("lumi.analysis") }
}

// ---- D7 export presets ------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ExportPreset {
    pub id: String,
    pub name: String,
    /// original, flac, wav
    pub format: String,
    pub zip: bool,
    pub name_template: Option<String>,
}

#[uniffi::export]
pub fn export_presets() -> Vec<ExportPreset> {
    let mut v: Vec<ExportPreset> = crate::store::load("export_presets");
    if v.is_empty() {
        v = vec![
            ExportPreset { id: "archive".into(), name: "Archive (FLAC)".into(), format: "flac".into(), zip: true, name_template: Some("{artist}/{album}/{track} - {title}".into()) },
            ExportPreset { id: "studio".into(), name: "Studio (WAV)".into(), format: "wav".into(), zip: true, name_template: None },
            ExportPreset { id: "as_is".into(), name: "As downloaded".into(), format: "original".into(), zip: false, name_template: None },
        ];
    }
    v
}

#[uniffi::export]
pub fn export_preset_save(p: ExportPreset) -> bool {
    if !matches!(p.format.as_str(), "original" | "flac" | "wav") || p.name.trim().is_empty() {
        return false;
    }
    let mut v = export_presets();
    v.retain(|x| x.id != p.id);
    v.push(p);
    v.truncate(20);
    crate::store::save("export_presets", &v);
    true
}

#[uniffi::export]
pub fn export_preset_delete(id: String) {
    let mut v = export_presets();
    v.retain(|x| x.id != id);
    crate::store::save("export_presets", &v);
}

// ---- D9 duplicates ----------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct LibTrack {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
    pub kbps: u32,
    pub quality: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct HaveIt {
    pub song_id: String,
    /// The copy you have is at least as good as the one you'd download.
    pub yours_is_better: bool,
}

pub(crate) fn norm_title(s: &str) -> String {
    let s = s.to_lowercase();
    let cut = s.find(['(', '[']).map(|i| &s[..i]).unwrap_or(&s).to_string();
    let cut = cut.split(" - official").next().unwrap_or(&cut).to_string();
    cut.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Before downloading: is this song already in the library (same title and
/// artist, length within 3 s)?
#[uniffi::export]
pub fn already_have(title: String, artist: String, duration: f64, quality: Option<String>, library: Vec<LibTrack>) -> Option<HaveIt> {
    let (t, a) = (norm_title(&title), norm_title(&artist));
    if t.is_empty() {
        return None;
    }
    let new_rank = quality_rank(quality.as_deref(), 0);
    library
        .into_iter()
        .filter(|x| norm_title(&x.title) == t && (a.is_empty() || norm_title(&x.artist) == a || norm_title(&x.artist).contains(&a)))
        .filter(|x| duration <= 0.0 || x.duration <= 0.0 || (x.duration - duration).abs() <= 3.0)
        .max_by_key(|x| quality_rank(x.quality.as_deref(), x.kbps))
        .map(|x| HaveIt { yours_is_better: quality_rank(x.quality.as_deref(), x.kbps) >= new_rank, song_id: x.song_id })
}

// ---- D10 naming templates ---------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct NameTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub track: Option<u32>,
    pub year: Option<String>,
}

fn safe_part(s: &str) -> String {
    let s: String = s.chars().map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "Unknown".into() } else { s.chars().take(100).collect() }
}

/// A relative path from a template: {title} {artist} {album} {track} {year};
/// "/" makes folders. Every part is made safe for any file system.
#[uniffi::export]
pub fn export_name(template: String, tags: NameTags, ext: String) -> String {
    let t = if template.trim().is_empty() { "{artist} - {title}".to_string() } else { template };
    let parts: Vec<String> = t
        .split('/')
        .filter(|p| !p.trim().is_empty())
        .take(4)
        .map(|p| {
            let filled = p
                .replace("{title}", &tags.title)
                .replace("{artist}", &tags.artist)
                .replace("{album}", &tags.album)
                .replace("{track}", &tags.track.map(|n| format!("{n:02}")).unwrap_or_default())
                .replace("{year}", tags.year.as_deref().unwrap_or(""));
            safe_part(filled.trim_start_matches(" - ").trim())
        })
        .collect();
    let ext = ext.trim_start_matches('.');
    format!("{}.{}", parts.join("/"), if ext.is_empty() { "m4a" } else { ext })
}

// ---- D11 radar auto-download ------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RadarCandidate {
    pub browse_id: String,
    pub artist: String,
    pub title: String,
    pub is_new: bool,
}

/// New releases from the chosen artists, not picked before.
#[uniffi::export]
pub fn radar_auto_pick(releases: Vec<RadarCandidate>) -> Vec<String> {
    let s = dlplus_settings();
    if !s.radar_auto {
        return Vec::new();
    }
    let want: Vec<String> = s.radar_artists.iter().map(|a| norm_title(a)).collect();
    let mut done: Vec<String> = crate::store::load("radar_auto_done");
    let picks: Vec<String> = releases
        .into_iter()
        .filter(|r| r.is_new && !done.contains(&r.browse_id) && (want.is_empty() || want.contains(&norm_title(&r.artist))))
        .map(|r| r.browse_id)
        .take(10)
        .collect();
    done.extend(picks.iter().cloned());
    let n = done.len();
    if n > 2000 {
        done.drain(..n - 2000);
    }
    crate::store::save("radar_auto_done", &done);
    picks
}

// ---- D13 split a mix --------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SplitPart {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

/// Chapters → parts (end = next start, last = the file's end); parts under
/// 5 s are merged into the previous one.
#[uniffi::export]
pub fn split_plan(titles: Vec<String>, starts: Vec<f64>, duration: f64) -> Vec<SplitPart> {
    let mut v: Vec<(String, f64)> = titles.into_iter().zip(starts).filter(|(_, s)| s.is_finite() && *s >= 0.0 && *s < duration).collect();
    v.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut out: Vec<SplitPart> = Vec::new();
    for (i, (t, s)) in v.iter().enumerate() {
        let end = v.get(i + 1).map(|n| n.1).unwrap_or(duration);
        if end - s < 5.0 {
            if let Some(last) = out.last_mut() {
                last.end = end;
            }
            continue;
        }
        out.push(SplitPart { title: t.clone(), start: *s, end });
    }
    out
}

/// Cuts `path` into FLAC files (lossless from the decoded audio), one per
/// part, in `out_dir`. Returns the written paths.
#[uniffi::export]
pub fn split_mix(path: String, parts: Vec<SplitPart>, out_dir: String, artist: String) -> Vec<String> {
    let mut out = Vec::new();
    let _ = std::fs::create_dir_all(&out_dir);
    for (i, p) in parts.iter().enumerate() {
        let name = export_name("{track} - {title}".into(), NameTags { title: p.title.clone(), artist: artist.clone(), album: String::new(), track: Some(i as u32 + 1), year: None }, "flac".into());
        let dst = std::path::Path::new(&out_dir).join(name);
        if crate::exporter::write_flac_range(&path, &dst.to_string_lossy(), p.start, p.end, &p.title, &artist) {
            out.push(dst.to_string_lossy().into_owned());
        }
    }
    out
}

// ---- D14 ledger -------------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct LedgerEntry {
    pub at: f64,
    pub source_id: String,
    pub title: String,
    pub artist: String,
    /// Where it came from (site / playlist / share).
    pub origin: String,
    pub filename: String,
    pub bytes: u64,
}

const LEDGER_DAYS: f64 = 30.0;

#[uniffi::export]
pub fn dl_ledger_add(e: LedgerEntry) {
    let mut v: Vec<LedgerEntry> = crate::store::load("dl_ledger");
    let now = crate::store::now();
    v.retain(|x| now - x.at < LEDGER_DAYS * 86_400.0 && !(x.source_id == e.source_id && x.filename == e.filename));
    v.push(e);
    let n = v.len();
    if n > 5000 {
        v.drain(..n - 5000);
    }
    crate::store::save("dl_ledger", &v);
}

/// Newest first.
#[uniffi::export]
pub fn dl_ledger() -> Vec<LedgerEntry> {
    let mut v: Vec<LedgerEntry> = crate::store::load("dl_ledger");
    let now = crate::store::now();
    v.retain(|x| now - x.at < LEDGER_DAYS * 86_400.0);
    v.sort_by(|a, b| b.at.total_cmp(&a.at));
    v
}

#[uniffi::export]
pub fn dl_ledger_remove(source_id: String, filename: String) {
    let mut v: Vec<LedgerEntry> = crate::store::load("dl_ledger");
    v.retain(|x| !(x.source_id == source_id && x.filename == filename));
    crate::store::save("dl_ledger", &v);
}

// ---- D15 conversion A/B -----------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ConversionCheck {
    /// Same audio, sample for sample.
    pub identical: bool,
    pub original_secs: f64,
    pub converted_secs: f64,
    pub note: String,
}

#[uniffi::export]
pub fn conversion_check(original: String, converted: String) -> Option<ConversionCheck> {
    let a = lumisound_media::decode::fingerprint(std::path::Path::new(&original))?;
    let b = lumisound_media::decode::fingerprint(std::path::Path::new(&converted))?;
    let (sa, sb) = (a.frames as f64 / a.rate.max(1) as f64, b.frames as f64 / b.rate.max(1) as f64);
    let identical = a == b;
    let note = if identical {
        "Identical — the converted file is the same audio, bit for bit".to_string()
    } else if (sa - sb).abs() < 0.05 {
        "Same length, but the audio differs (the original was re-encoded)".to_string()
    } else {
        format!("Lengths differ by {:.2} s", (sa - sb).abs())
    };
    Some(ConversionCheck { identical, original_secs: sa, converted_secs: sb, note })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_audio_wins() {
        let topic = Candidate { id: "a".into(), title: "Song".into(), channel: "Artist - Topic".into(), duration: 200.0 };
        let mv = Candidate { id: "b".into(), title: "Song (Official Music Video)".into(), channel: "ArtistVEVO".into(), duration: 260.0 };
        let live = Candidate { id: "c".into(), title: "Song (Live)".into(), channel: "Artist".into(), duration: 201.0 };
        assert!(candidate_score(topic.clone(), "Song".into(), Some(200.0)) > candidate_score(mv.clone(), "Song".into(), Some(200.0)));
        assert!(candidate_score(topic.clone(), "Song".into(), Some(200.0)) > candidate_score(live.clone(), "Song".into(), Some(200.0)));
        // Asking for the live version doesn't punish it.
        assert!(candidate_score(live, "Song (Live)".into(), None) >= 0);
    }

    #[test]
    fn upgrades_only_below_reach() {
        let t = |q: &str, k| OwnedTrack { song_id: q.into(), source_id: Some("youtube:x".into()), quality: Some(q.into()), kbps: k };
        let v = upgrade_candidates(vec![t("yt:774", 256), t("yt:251", 140), t("yt:140", 128)], true);
        assert_eq!(v.iter().map(|o| o.song_id.as_str()).collect::<Vec<_>>(), vec!["yt:140", "yt:251"]);
        assert!(upgrade_candidates(vec![t("yt:251", 140)], false).is_empty());
        let local = OwnedTrack { song_id: "l".into(), source_id: None, quality: None, kbps: 96 };
        assert!(upgrade_candidates(vec![local], true).is_empty());
    }

    #[test]
    fn duplicates_and_names() {
        let lib = vec![LibTrack { song_id: "1".into(), title: "Song (Remastered)".into(), artist: "Band".into(), duration: 200.0, kbps: 256, quality: Some("yt:774".into()) }];
        let h = already_have("Song".into(), "Band".into(), 201.5, Some("yt:251".into()), lib.clone()).unwrap();
        assert!(h.yours_is_better);
        assert!(already_have("Song".into(), "Band".into(), 260.0, None, lib.clone()).is_none(), "different length");
        let n = export_name("{artist}/{album}/{track} - {title}".into(), NameTags { title: "A/B?".into(), artist: "X".into(), album: "".into(), track: Some(3), year: None }, ".flac".into());
        assert_eq!(n, "X/Unknown/03 - A_B_.flac");
        assert_eq!(export_name("".into(), NameTags { title: "T".into(), artist: "A".into(), ..Default::default() }, "m4a".into()), "A - T.m4a");
    }

    #[test]
    fn split_plan_merges_short_parts() {
        let p = split_plan(vec!["a".into(), "b".into(), "c".into()], vec![0.0, 100.0, 102.0], 300.0);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].end, 102.0, "a 2 s part folds into the one before");
        assert_eq!(p[1].start, 102.0);
        assert_eq!(p[1].end, 300.0);
    }

    #[test]
    fn settings_round_trip_and_network_pause() {
        let (_g, _d) = crate::store::test_store();
        dlplus_settings_set(DlPlusSettings { cap_mbps: 8.0, ..Default::default() });
        assert_eq!(bandwidth_cap_bps(), 1_000_000);
        dl_network_note(true, false);
        assert!(network_wait_reason().is_some());
        dl_network_note(false, false);
        assert!(network_wait_reason().is_none());
        dlplus_settings_set(DlPlusSettings::default());
        assert_eq!(bandwidth_cap_bps(), 0);
    }
}
