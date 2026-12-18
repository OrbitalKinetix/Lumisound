//! Download Center: one queue for every download — searches, links from
//! any site, whole albums / artists / playlists, Release Radar, tracklist
//! imports, the Share Sheet, tracked playlists, quality upgrades and cloud
//! copies.
//!
//! The core owns the queue and its rules; the app runs the downloads
//! (`dl_next` hands out the next job allowed right now, the app reports
//! progress / done / failed). Downloads the app starts outside the queue
//! (tracked passes, upgrades) are shown too (`dl_track_begin`).
//!
//! Scheduling: batches (an album, a tracklist, Release Radar…) can wait for
//! Wi-Fi + charging, or the night; single songs never wait unless the queue
//! is paused. On cellular, a song bigger than the cap waits for Wi-Fi.

use crate::store;
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

const NS: &str = "dl_center_v1";
const NS_SETTINGS: &str = "dl_center_settings_v1";
const KEEP_DONE_SECS: f64 = 7.0 * 86400.0;
const MAX_JOBS: usize = 1500;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(uniffi::Enum, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlKind {
    Song,
    Link,
    Album,
    Playlist,
    Artist,
    Radar,
    Tracklist,
    Share,
    Tracked,
    Upgrade,
    Cloud,
}

impl DlKind {
    fn batchable(self) -> bool {
        matches!(self, DlKind::Album | DlKind::Playlist | DlKind::Artist | DlKind::Radar | DlKind::Tracklist | DlKind::Tracked | DlKind::Upgrade)
    }
}

#[derive(uniffi::Enum, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlState {
    Queued,
    Running,
    Paused,
    Done,
    Failed,
    Cancelled,
}

#[derive(uniffi::Enum, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum DlSchedule {
    /// Everything downloads straight away.
    Anytime,
    /// Batches wait for Wi-Fi and charging.
    WifiAndCharging,
    /// Batches wait for the night (00:00–06:00) on Wi-Fi.
    Overnight,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DlSettings {
    pub schedule: DlSchedule,
    /// On cellular, songs bigger than this (MB) wait for Wi-Fi; 0 = no cap.
    pub cellular_cap_mb: u32,
    /// Downloads at once (1–3).
    pub parallel: u32,
    /// Batches of at least this many songs follow the schedule.
    pub batch_threshold: u32,
    pub paused: bool,
}

impl Default for DlSettings {
    fn default() -> Self {
        DlSettings { schedule: DlSchedule::Anytime, cellular_cap_mb: 0, parallel: 2, batch_threshold: 5, paused: false }
    }
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct DlRequest {
    pub kind: DlKind,
    pub title: String,
    pub artist: String,
    pub thumbnail_url: Option<String>,
    /// "youtube", "soundcloud", "bandcamp", "url", "cloud"…
    pub source: String,
    /// Video id, page URL or cloud file name.
    pub source_id: String,
    pub duration: f64,
    /// Playlist to add the song to when it's done.
    pub playlist_id: Option<String>,
    /// What the batch is ("Discovery — Daft Punk"), shown as its group.
    pub group: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DlJob {
    pub id: String,
    pub kind: DlKind,
    pub title: String,
    pub artist: String,
    pub thumbnail_url: Option<String>,
    pub source: String,
    pub source_id: String,
    pub duration: f64,
    pub playlist_id: Option<String>,
    pub group: Option<String>,
    pub batch: bool,
    pub state: DlState,
    pub progress: f64,
    /// Why it's waiting / failed, in words.
    pub note: Option<String>,
    pub created: f64,
    pub finished: Option<f64>,
    pub attempts: u32,
    /// The library file it became.
    pub file: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct DlConditions {
    pub on_wifi: bool,
    pub charging: bool,
    /// Local hour 0–23.
    pub hour: u32,
    /// The app's "Wi-Fi Only Downloads" switch.
    pub wifi_only: bool,
    /// Low Power Mode / serious heat: start nothing new.
    pub constrained: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Default)]
pub struct DlSummary {
    pub running: u32,
    pub queued: u32,
    pub waiting: u32,
    pub failed: u32,
    pub done_today: u32,
}

#[derive(Serialize, Deserialize, Default)]
struct Queue {
    jobs: Vec<DlJob>,
}

fn key(source: &str, id: &str) -> String {
    crate::crossdevice::source_key(&format!("{source}:{id}")).unwrap_or_else(|| format!("{source}:{id}"))
}

fn with<R>(f: impl FnOnce(&mut Queue) -> R) -> R {
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut q: Queue = store::load(NS);
    let r = f(&mut q);
    store::save(NS, &q);
    r
}

#[uniffi::export]
pub fn dl_settings() -> DlSettings {
    store::load(NS_SETTINGS)
}

#[uniffi::export]
pub fn dl_settings_set(s: DlSettings) {
    let s = DlSettings { parallel: s.parallel.clamp(1, 3), batch_threshold: s.batch_threshold.max(2), ..s };
    store::save(NS_SETTINGS, &s);
}

fn new_job(r: DlRequest, batch: bool) -> DlJob {
    DlJob {
        id: uuid::Uuid::new_v4().to_string(),
        kind: r.kind,
        title: r.title,
        artist: r.artist,
        thumbnail_url: r.thumbnail_url,
        source: r.source,
        source_id: r.source_id,
        duration: r.duration,
        playlist_id: r.playlist_id,
        group: r.group,
        batch,
        state: DlState::Queued,
        progress: 0.0,
        note: None,
        created: store::now(),
        finished: None,
        attempts: 0,
        file: None,
    }
}

/// Add downloads to the queue. Songs already queued / running are skipped,
/// and so are songs already in the library (download ledger). Returns the
/// ids of the new jobs.
#[uniffi::export]
pub fn dl_enqueue(requests: Vec<DlRequest>) -> Vec<String> {
    let settings = dl_settings();
    let batch = requests.len() as u32 >= settings.batch_threshold || requests.iter().any(|r| r.kind.batchable() && requests.len() > 1);
    with(|q| {
        let mut ids = Vec::new();
        for r in requests {
            let k = key(&r.source, &r.source_id);
            if q.jobs.iter().any(|j| key(&j.source, &j.source_id) == k && matches!(j.state, DlState::Queued | DlState::Running | DlState::Paused)) {
                continue;
            }
            if r.kind != DlKind::Upgrade && crate::downloads::ledger_filename(format!("{}:{}", r.source, r.source_id)).is_some() {
                continue;
            }
            let j = new_job(r, batch);
            ids.push(j.id.clone());
            q.jobs.push(j);
        }
        trim(q);
        ids
    })
}

fn trim(q: &mut Queue) {
    let now = store::now();
    q.jobs.retain(|j| !matches!(j.state, DlState::Done | DlState::Cancelled) || j.finished.is_none_or(|f| now - f < KEEP_DONE_SECS));
    if q.jobs.len() > MAX_JOBS {
        // Drop the oldest finished first.
        let extra = q.jobs.len() - MAX_JOBS;
        let mut finished: Vec<usize> = q.jobs.iter().enumerate().filter(|(_, j)| matches!(j.state, DlState::Done | DlState::Cancelled | DlState::Failed)).map(|(i, _)| i).collect();
        finished.truncate(extra);
        for i in finished.into_iter().rev() {
            q.jobs.remove(i);
        }
    }
}

/// Why a queued job may not start now (None = it may).
fn wait_reason(j: &DlJob, s: &DlSettings, c: &DlConditions) -> Option<String> {
    if s.paused {
        return Some("Downloads are paused".into());
    }
    if c.constrained {
        return Some("Waiting: Low Power Mode or the phone is hot".into());
    }
    if c.wifi_only && !c.on_wifi {
        return Some("Waiting for Wi-Fi".into());
    }
    if let Some(r) = crate::dlplus::network_wait_reason() {
        return Some(r);
    }
    if !c.on_wifi && s.cellular_cap_mb > 0 {
        // ~2 MB per minute at the qualities we fetch.
        let mb = j.duration / 60.0 * 2.0;
        if mb > s.cellular_cap_mb as f64 {
            return Some(format!("Waiting for Wi-Fi (bigger than {} MB)", s.cellular_cap_mb));
        }
    }
    if j.batch {
        match s.schedule {
            DlSchedule::Anytime => {}
            DlSchedule::WifiAndCharging if !(c.on_wifi && c.charging) => return Some("Waiting for Wi-Fi and charging".into()),
            DlSchedule::Overnight if !(c.on_wifi && c.hour < 6) => return Some("Waiting for tonight".into()),
            _ => {}
        }
    }
    None
}

/// The next job to run now (marked running), or None. Also refreshes every
/// queued job's waiting note.
#[uniffi::export]
pub fn dl_next(conditions: DlConditions) -> Option<DlJob> {
    let s = dl_settings();
    // Per-iPhone budget (heat, Low Power, battery, memory) caps the user's choice.
    let parallel = s.parallel.min(crate::devprofile::work_budget().download_concurrency).max(1);
    with(|q| {
        let running = q.jobs.iter().filter(|j| j.state == DlState::Running && j.kind != DlKind::Tracked && j.kind != DlKind::Upgrade).count() as u32;
        let mut pick = None;
        for (i, j) in q.jobs.iter_mut().enumerate() {
            if j.state != DlState::Queued {
                continue;
            }
            j.note = wait_reason(j, &s, &conditions);
            if pick.is_none() && j.note.is_none() && running < parallel {
                pick = Some(i);
            }
        }
        let i = pick?;
        let j = &mut q.jobs[i];
        j.state = DlState::Running;
        j.attempts += 1;
        j.progress = 0.0;
        Some(j.clone())
    })
}

/// A download started outside the queue (tracked pass, upgrade…): shown in
/// the Download Center while it runs. Returns its id.
#[uniffi::export]
pub fn dl_track_begin(kind: DlKind, title: String, artist: String, source: String, source_id: String) -> String {
    let mut j = new_job(DlRequest { kind, title, artist, thumbnail_url: None, source, source_id, duration: 0.0, playlist_id: None, group: None }, false);
    j.state = DlState::Running;
    j.attempts = 1;
    let id = j.id.clone();
    with(|q| {
        q.jobs.push(j);
        trim(q);
    });
    id
}

fn update(id: &str, f: impl FnOnce(&mut DlJob)) -> bool {
    with(|q| match q.jobs.iter_mut().find(|j| j.id == id) {
        Some(j) => {
            f(j);
            true
        }
        None => false,
    })
}

/// Progress 0..1 of a running job (kept in memory between saves is not
/// needed: the store coalesces writes).
#[uniffi::export]
pub fn dl_progress(id: String, fraction: f64) {
    update(&id, |j| {
        if j.state == DlState::Running {
            j.progress = fraction.clamp(0.0, 1.0);
        }
    });
}

#[uniffi::export]
pub fn dl_finish(id: String, file: Option<String>) {
    update(&id, |j| {
        j.state = DlState::Done;
        j.progress = 1.0;
        j.note = None;
        j.file = file;
        j.finished = Some(store::now());
    });
}

/// A job failed. Bot-wall / rate-limit / network failures go back in the
/// queue (up to 3 tries); others stay failed with the reason.
#[uniffi::export]
pub fn dl_fail(id: String, message: String) -> DlState {
    let mut out = DlState::Failed;
    update(&id, |j| {
        let lower = message.to_lowercase();
        let transient = ["timed out", "timeout", "network", "connection", "rate limit", "429", "503", "502", "bot", "sign in to confirm", "offline"].iter().any(|w| lower.contains(w));
        if transient && j.attempts < 3 {
            j.state = DlState::Queued;
            j.note = Some("Retrying soon".into());
        } else {
            j.state = DlState::Failed;
            j.note = Some(friendly_error(&message));
            j.finished = Some(store::now());
        }
        out = j.state;
    });
    out
}

fn friendly_error(m: &str) -> String {
    let l = m.to_lowercase();
    if l.contains("private") {
        "This video is private".into()
    } else if l.contains("unavailable") || l.contains("removed") || l.contains("404") {
        "No longer available".into()
    } else if l.contains("age") && l.contains("confirm") {
        "Age-restricted: needs YouTube cookies".into()
    } else if l.contains("copyright") {
        "Blocked for copyright".into()
    } else if l.contains("storage") || l.contains("space") {
        "Not enough storage".into()
    } else if l.contains("bot") || l.contains("sign in") {
        "YouTube is blocking downloads right now".into()
    } else {
        let m = m.trim();
        if m.chars().count() > 120 { format!("{}…", m.chars().take(120).collect::<String>()) } else { m.to_string() }
    }
}

#[uniffi::export]
pub fn dl_cancel(id: String) {
    update(&id, |j| {
        if !matches!(j.state, DlState::Done) {
            j.state = DlState::Cancelled;
            j.finished = Some(store::now());
            j.note = None;
        }
    });
}

#[uniffi::export]
pub fn dl_pause(id: String) {
    update(&id, |j| {
        if j.state == DlState::Queued {
            j.state = DlState::Paused;
            j.note = None;
        }
    });
}

#[uniffi::export]
pub fn dl_resume(id: String) {
    update(&id, |j| {
        if matches!(j.state, DlState::Paused | DlState::Failed | DlState::Cancelled) {
            j.state = DlState::Queued;
            j.note = None;
            j.finished = None;
            j.attempts = 0;
        }
    });
}

/// Pause / resume the whole queue (running downloads finish).
#[uniffi::export]
pub fn dl_set_paused(paused: bool) {
    let s = dl_settings();
    dl_settings_set(DlSettings { paused, ..s });
}

/// Retry every failed job. Returns how many.
#[uniffi::export]
pub fn dl_retry_failed() -> u32 {
    with(|q| {
        let mut n = 0;
        for j in q.jobs.iter_mut().filter(|j| j.state == DlState::Failed) {
            j.state = DlState::Queued;
            j.note = None;
            j.finished = None;
            j.attempts = 0;
            n += 1;
        }
        n
    })
}

/// Move a queued job to `index` among the queued jobs (0 = next).
#[uniffi::export]
pub fn dl_move(id: String, index: u32) {
    with(|q| {
        let Some(from) = q.jobs.iter().position(|j| j.id == id) else { return };
        let job = q.jobs.remove(from);
        let queued: Vec<usize> = q.jobs.iter().enumerate().filter(|(_, j)| matches!(j.state, DlState::Queued | DlState::Paused)).map(|(i, _)| i).collect();
        let at = queued.get(index as usize).copied().unwrap_or(q.jobs.len());
        q.jobs.insert(at, job);
    });
}

/// Remove finished, cancelled (and failed with `failed_too`) jobs.
#[uniffi::export]
pub fn dl_clear_finished(failed_too: bool) {
    with(|q| q.jobs.retain(|j| !(matches!(j.state, DlState::Done | DlState::Cancelled) || failed_too && j.state == DlState::Failed)));
}

/// After a launch: jobs left "running" by a killed app go back in line.
#[uniffi::export]
pub fn dl_recover_after_launch() -> u32 {
    with(|q| {
        let mut n = 0;
        for j in q.jobs.iter_mut().filter(|j| j.state == DlState::Running) {
            if matches!(j.kind, DlKind::Tracked | DlKind::Upgrade) {
                // Not ours to re-run: the pass that started it will again.
                j.state = DlState::Cancelled;
                j.finished = Some(store::now());
            } else {
                j.state = DlState::Queued;
                n += 1;
            }
        }
        n
    })
}

/// Every job: running, then queued in order, paused, failed, done (newest).
#[uniffi::export]
pub fn dl_list() -> Vec<DlJob> {
    let q = store::load_shared::<Queue>(NS);
    let rank = |s: DlState| match s {
        DlState::Running => 0,
        DlState::Queued => 1,
        DlState::Paused => 2,
        DlState::Failed => 3,
        DlState::Done => 4,
        DlState::Cancelled => 5,
    };
    let mut v: Vec<(usize, DlJob)> = q.jobs.iter().cloned().enumerate().collect();
    v.sort_by(|(ia, a), (ib, b)| {
        rank(a.state).cmp(&rank(b.state)).then_with(|| {
            if a.state as u8 >= DlState::Failed as u8 {
                b.finished.unwrap_or(0.0).total_cmp(&a.finished.unwrap_or(0.0))
            } else {
                ia.cmp(ib)
            }
        })
    });
    v.into_iter().map(|(_, j)| j).collect()
}

#[uniffi::export]
pub fn dl_summary() -> DlSummary {
    let q = store::load_shared::<Queue>(NS);
    let day_start = store::now() - 86400.0;
    let mut s = DlSummary::default();
    for j in &q.jobs {
        match j.state {
            DlState::Running => s.running += 1,
            DlState::Queued if j.note.is_some() => s.waiting += 1,
            DlState::Queued => s.queued += 1,
            DlState::Failed => s.failed += 1,
            DlState::Done if j.finished.unwrap_or(0.0) > day_start => s.done_today += 1,
            _ => {}
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: &str, kind: DlKind, dur: f64) -> DlRequest {
        DlRequest { kind, title: id.into(), artist: "A".into(), thumbnail_url: None, source: "youtube".into(), source_id: id.into(), duration: dur, playlist_id: None, group: None }
    }

    fn wifi() -> DlConditions {
        DlConditions { on_wifi: true, charging: false, hour: 14, wifi_only: false, constrained: false }
    }

    #[test]
    fn queue_lifecycle() {
        let (_g, _d) = store::test_store();
        let ids = dl_enqueue(vec![req("aaaaaaaaaaa", DlKind::Song, 200.0), req("bbbbbbbbbbb", DlKind::Song, 200.0)]);
        assert_eq!(ids.len(), 2);
        // Same song again: skipped.
        assert!(dl_enqueue(vec![req("aaaaaaaaaaa", DlKind::Song, 200.0)]).is_empty());
        let a = dl_next(wifi()).unwrap();
        assert_eq!(a.title, "aaaaaaaaaaa");
        let b = dl_next(wifi()).unwrap();
        // Two at once by default: nothing more.
        assert!(dl_next(wifi()).is_none());
        dl_progress(a.id.clone(), 0.5);
        dl_finish(a.id.clone(), Some("a.opus.lms".into()));
        assert_eq!(dl_fail(b.id.clone(), "HTTP Error 429: Too Many Requests".into()), DlState::Queued);
        assert_eq!(dl_fail(dl_next(wifi()).unwrap().id, "Video unavailable".into()), DlState::Failed);
        let s = dl_summary();
        assert_eq!((s.failed, s.done_today), (1, 1));
        assert_eq!(dl_list()[0].note.as_deref(), Some("No longer available"));
        assert_eq!(dl_retry_failed(), 1);
        assert!(dl_next(wifi()).is_some());
        assert_eq!(dl_recover_after_launch(), 1);
    }

    #[test]
    fn schedules_and_caps() {
        let (_g, _d) = store::test_store();
        dl_settings_set(DlSettings { schedule: DlSchedule::WifiAndCharging, cellular_cap_mb: 5, ..Default::default() });
        dl_enqueue((0..6).map(|i| req(&format!("album{i:05}xx"), DlKind::Album, 180.0)).collect());
        assert!(dl_next(wifi()).is_none());
        assert_eq!(dl_list()[0].note.as_deref(), Some("Waiting for Wi-Fi and charging"));
        // A single song is not a batch: it goes, but over the cellular cap it waits.
        dl_enqueue(vec![req("singlesongx", DlKind::Song, 600.0)]);
        let cell = DlConditions { on_wifi: false, ..wifi() };
        assert!(dl_next(cell.clone()).is_none());
        assert!(dl_list().iter().any(|j| j.note.as_deref() == Some("Waiting for Wi-Fi (bigger than 5 MB)")));
        assert_eq!(dl_next(wifi()).unwrap().title, "singlesongx");
        let charging = DlConditions { charging: true, ..wifi() };
        assert!(dl_next(charging).unwrap().title.starts_with("album"));
        dl_set_paused(true);
        assert!(dl_next(DlConditions { charging: true, ..wifi() }).is_none());
        dl_set_paused(false);
    }

    #[test]
    fn reorder_pause_cancel() {
        let (_g, _d) = store::test_store();
        let ids = dl_enqueue(vec![req("one00000000", DlKind::Song, 1.0), req("two00000000", DlKind::Song, 1.0), req("three000000", DlKind::Song, 1.0)]);
        dl_move(ids[2].clone(), 0);
        assert_eq!(dl_list()[0].title, "three000000");
        dl_pause(ids[2].clone());
        assert_eq!(dl_next(wifi()).unwrap().title, "one00000000");
        dl_cancel(ids[1].clone());
        assert!(dl_next(wifi()).is_none());
        dl_resume(ids[2].clone());
        assert_eq!(dl_next(wifi()).unwrap().title, "three000000");
        dl_clear_finished(false);
        assert_eq!(dl_list().len(), 2);
    }
}
