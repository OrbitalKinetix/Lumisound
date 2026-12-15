//! Per-song and per-playlist extras the core owns, synced between devices
//! inside `/user/sync` (`core_extras_json`) with no Swift glue:
//!
//! * star ratings (1–5, 0 = none),
//! * custom start / end points (cue in / cue out),
//! * saved queues,
//! * playlist locks (no edits, no removals by sync or tracking),
//! * the Private Vault (hidden songs and playlists, shown only after Face ID),
//! * manual Song Versions links,
//! * Smart Offload pins (songs that always stay on the device).
//!
//! Songs are keyed by `crossdevice::file_key`, the rule every device agrees
//! on ("local:Imported Music/A/Song.opus.lms" and "Song.opus.lms" are the
//! same song). Every entry carries the time it was set; a merge keeps the
//! newer side per entry, and a removal is a newer entry with the empty value
//! (a tombstone), so a removal on one device isn't undone by another.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

const NS: &str = "core_extras_v1";
/// Tombstones older than this are dropped (every device has synced by then).
const TOMBSTONE_TTL: f64 = 180.0 * 86400.0;
const MAX_QUEUES: usize = 50;
const MAX_QUEUE_ITEMS: usize = 2000;

static LOCK: Mutex<()> = Mutex::new(());
/// The vault was unlocked with Face ID in this run (never persisted).
static VAULT_OPEN: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Stamped<T> {
    v: T,
    t: f64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Default)]
struct Cue {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    s: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    e: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Extras {
    #[serde(default)]
    ratings: HashMap<String, Stamped<u8>>,
    #[serde(default)]
    cues: HashMap<String, Stamped<Cue>>,
    #[serde(default)]
    queues: HashMap<String, Stamped<Option<SavedQueue>>>,
    #[serde(default)]
    playlist_locks: HashMap<String, Stamped<bool>>,
    #[serde(default)]
    vault_songs: HashMap<String, Stamped<bool>>,
    #[serde(default)]
    vault_playlists: HashMap<String, Stamped<bool>>,
    /// song key -> group id ("" = automatic, "solo:<key>" = kept apart).
    #[serde(default)]
    version_links: HashMap<String, Stamped<String>>,
    #[serde(default)]
    offload_pins: HashMap<String, Stamped<bool>>,
}

/// The key a song is stored under on every device.
pub fn song_key(song_id: &str) -> String {
    crate::crossdevice::file_key(song_id).unwrap_or_else(|| song_id.trim().to_lowercase())
}

fn with<R>(f: impl FnOnce(&mut Extras) -> R) -> R {
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut x: Extras = store::load(NS);
    let r = f(&mut x);
    store::save(NS, &x);
    r
}

fn read<R>(f: impl FnOnce(&Extras) -> R) -> R {
    let x = store::load_shared::<Extras>(NS);
    f(&x)
}

fn set<T>(m: &mut HashMap<String, Stamped<T>>, k: String, v: T) {
    let t = store::now().max(m.get(&k).map_or(0.0, |s| s.t + 0.001));
    m.insert(k, Stamped { v, t });
}

// ---- ratings ------------------------------------------------------------------------------

/// Rate a song 1–5 stars; 0 clears the rating.
#[uniffi::export]
pub fn rating_set(song_id: String, stars: u8) {
    let k = song_key(&song_id);
    with(|x| set(&mut x.ratings, k, stars.min(5)));
}

/// The song's stars (0 = not rated).
#[uniffi::export]
pub fn rating_get(song_id: String) -> u8 {
    let k = song_key(&song_id);
    read(|x| x.ratings.get(&k).map_or(0, |s| s.v))
}

/// Stars for many songs at once (same order; 0 = not rated).
#[uniffi::export]
pub fn ratings_for(song_ids: Vec<String>) -> Vec<u8> {
    read(|x| song_ids.iter().map(|id| x.ratings.get(&song_key(id)).map_or(0, |s| s.v)).collect())
}

/// How much more (or less) often shuffle, radio and AI DJ pick a song:
/// 1.0 for unrated or 3 stars, up to 1.9 for 5 stars, 0.4 for 1 star.
pub fn rating_weight_of(stars: u8) -> f64 {
    match stars {
        1 => 0.4,
        2 => 0.7,
        4 => 1.4,
        5 => 1.9,
        _ => 1.0,
    }
}

#[uniffi::export]
pub fn rating_weight(song_id: String) -> f64 {
    rating_weight_of(rating_get(song_id))
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RatingCount {
    pub stars: u8,
    pub count: u32,
}

/// How many songs have each star count (for Settings / smart playlists).
#[uniffi::export]
pub fn ratings_summary() -> Vec<RatingCount> {
    read(|x| {
        (1..=5u8).map(|s| RatingCount { stars: s, count: x.ratings.values().filter(|r| r.v == s).count() as u32 }).collect()
    })
}

// ---- custom start / end points -------------------------------------------------------------

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq)]
pub struct CuePoints {
    /// Seconds into the song where playback starts (None = the beginning).
    pub start: Option<f64>,
    /// Seconds into the song where it ends (None = the real end).
    pub end: Option<f64>,
}

/// Minimum length left between the points.
const CUE_MIN_SPAN: f64 = 5.0;

fn clean_point(p: Option<f64>) -> Option<f64> {
    p.filter(|x| x.is_finite() && *x > 0.05)
}

/// Set (or clear with two Nones) a song's start / end points.
#[uniffi::export]
pub fn cue_set(song_id: String, start: Option<f64>, end: Option<f64>) {
    let k = song_key(&song_id);
    let (s, e) = (clean_point(start), clean_point(end));
    let (s, e) = match (s, e) {
        (Some(a), Some(b)) if b - a < CUE_MIN_SPAN => (Some(a), None),
        other => other,
    };
    with(|x| set(&mut x.cues, k, Cue { s, e }));
}

#[uniffi::export]
pub fn cue_get(song_id: String) -> Option<CuePoints> {
    let k = song_key(&song_id);
    read(|x| x.cues.get(&k).map(|c| c.v)).filter(|c| c.s.is_some() || c.e.is_some()).map(|c| CuePoints { start: c.s, end: c.e })
}

#[derive(uniffi::Record, Clone, Copy, Debug, PartialEq)]
pub struct CueWindow {
    pub start: f64,
    pub end: f64,
    /// True when either point differs from the song's real start / end.
    pub custom: bool,
}

/// Where playback of this song really starts and ends, given its length:
/// points past the end are ignored and at least 5 s always plays.
#[uniffi::export]
pub fn cue_effective(song_id: String, duration: f64) -> CueWindow {
    let dur = if duration.is_finite() && duration > 0.0 { duration } else { 0.0 };
    let Some(c) = cue_get(song_id) else { return CueWindow { start: 0.0, end: dur, custom: false } };
    cue_window(c, dur)
}

fn cue_window(c: CuePoints, dur: f64) -> CueWindow {
    if dur <= 0.0 {
        return CueWindow { start: c.start.unwrap_or(0.0), end: c.end.unwrap_or(0.0), custom: c.start.is_some() || c.end.is_some() };
    }
    let mut start = c.start.filter(|s| *s < dur - CUE_MIN_SPAN).unwrap_or(0.0);
    let mut end = c.end.filter(|e| *e > start + CUE_MIN_SPAN && *e < dur - 0.25).unwrap_or(dur);
    if end - start < CUE_MIN_SPAN {
        start = 0.0;
        end = dur;
    }
    CueWindow { start, end, custom: start > 0.0 || end < dur }
}

/// The seek target for the start of a song (0 when it has no start point).
#[uniffi::export]
pub fn cue_start_for(song_id: String, duration: f64) -> f64 {
    cue_effective(song_id, duration).start
}

/// Playback has reached the custom end point: the player should move on.
#[uniffi::export]
pub fn cue_should_end(song_id: String, position: f64, duration: f64) -> bool {
    let w = cue_effective(song_id, duration);
    w.custom && w.end < duration - 0.25 && position >= w.end
}

// ---- saved queues ----------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedQueueItem {
    pub song_id: String,
    pub title: String,
    pub artist: String,
    /// Remote URL for a streamed song (None for library files).
    pub url: Option<String>,
    /// "youtube:<id>" style source id when known.
    pub source_key: Option<String>,
    pub duration: f64,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SavedQueue {
    pub id: String,
    pub name: String,
    pub items: Vec<SavedQueueItem>,
    pub current_index: u32,
    pub position: f64,
    pub created: f64,
    pub updated: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SavedQueueInfo {
    pub id: String,
    pub name: String,
    pub count: u32,
    pub total_seconds: f64,
    pub created: f64,
    pub updated: f64,
    /// Up to 4 song ids for a collage cover.
    pub cover_song_ids: Vec<String>,
}

fn clamp_items(mut items: Vec<SavedQueueItem>) -> Vec<SavedQueueItem> {
    items.truncate(MAX_QUEUE_ITEMS);
    items
}

/// Save the queue under `name`; returns its id. Oldest queues go past 50.
#[uniffi::export]
pub fn queue_save(name: String, items: Vec<SavedQueueItem>, current_index: u32, position: f64) -> String {
    let id = uuid::Uuid::new_v4().to_string();
    let now = store::now();
    let name = if name.trim().is_empty() { "Saved queue".to_string() } else { name.trim().chars().take(80).collect() };
    let q = SavedQueue {
        id: id.clone(),
        name,
        current_index: current_index.min(items.len().saturating_sub(1) as u32),
        items: clamp_items(items),
        position: if position.is_finite() { position.max(0.0) } else { 0.0 },
        created: now,
        updated: now,
    };
    with(|x| {
        set(&mut x.queues, id.clone(), Some(q));
        let mut live: Vec<(String, f64)> = x.queues.iter().filter_map(|(k, s)| s.v.as_ref().map(|q| (k.clone(), q.updated))).collect();
        if live.len() > MAX_QUEUES {
            live.sort_by(|a, b| a.1.total_cmp(&b.1));
            let excess = live.len() - MAX_QUEUES;
            for (k, _) in live.into_iter().take(excess) {
                set(&mut x.queues, k, None);
            }
        }
    });
    id
}

/// Replace a saved queue's songs / place (e.g. "Update with current queue").
#[uniffi::export]
pub fn queue_update(id: String, items: Vec<SavedQueueItem>, current_index: u32, position: f64) -> bool {
    with(|x| {
        let Some(mut q) = x.queues.get(&id).and_then(|s| s.v.clone()) else { return false };
        q.current_index = current_index.min(items.len().saturating_sub(1) as u32);
        q.items = clamp_items(items);
        q.position = if position.is_finite() { position.max(0.0) } else { 0.0 };
        q.updated = store::now();
        set(&mut x.queues, id, Some(q));
        true
    })
}

#[uniffi::export]
pub fn queue_rename(id: String, name: String) -> bool {
    let name = name.trim().chars().take(80).collect::<String>();
    if name.is_empty() {
        return false;
    }
    with(|x| {
        let Some(mut q) = x.queues.get(&id).and_then(|s| s.v.clone()) else { return false };
        q.name = name;
        q.updated = store::now();
        set(&mut x.queues, id, Some(q));
        true
    })
}

#[uniffi::export]
pub fn queue_delete(id: String) {
    with(|x| {
        if x.queues.get(&id).is_some_and(|s| s.v.is_some()) {
            set(&mut x.queues, id, None);
        }
    });
}

/// Saved queues, most recently changed first.
#[uniffi::export]
pub fn queue_list() -> Vec<SavedQueueInfo> {
    let mut v: Vec<SavedQueueInfo> = read(|x| {
        x.queues
            .values()
            .filter_map(|s| s.v.as_ref())
            .map(|q| SavedQueueInfo {
                id: q.id.clone(),
                name: q.name.clone(),
                count: q.items.len() as u32,
                total_seconds: q.items.iter().map(|i| i.duration.max(0.0)).sum(),
                created: q.created,
                updated: q.updated,
                cover_song_ids: q.items.iter().take(4).map(|i| i.song_id.clone()).collect(),
            })
            .collect()
    });
    v.sort_by(|a, b| b.updated.total_cmp(&a.updated));
    v
}

#[uniffi::export]
pub fn queue_get(id: String) -> Option<SavedQueue> {
    read(|x| x.queues.get(&id).and_then(|s| s.v.clone()))
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct QueueResolved {
    pub item: SavedQueueItem,
    /// The library song this item is on this device (None = stream it from
    /// `item.url`, or it isn't here).
    pub library_id: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LibraryRef {
    pub id: String,
    pub source_key: Option<String>,
}

/// Matches a saved queue to this device's library: the same id, else the
/// same file name, else the same source (a YouTube download of the stream).
#[uniffi::export]
pub fn queue_resolve(id: String, library: Vec<LibraryRef>) -> Vec<QueueResolved> {
    let Some(q) = queue_get(id) else { return Vec::new() };
    let by_id: HashSet<&str> = library.iter().map(|l| l.id.as_str()).collect();
    let mut by_key: HashMap<String, &str> = HashMap::new();
    let mut by_source: HashMap<String, &str> = HashMap::new();
    for l in &library {
        by_key.entry(song_key(&l.id)).or_insert(&l.id);
        if let Some(s) = l.source_key.as_deref().and_then(crate::crossdevice::source_key) {
            by_source.entry(s).or_insert(&l.id);
        }
    }
    q.items
        .into_iter()
        .map(|item| {
            let library_id = if by_id.contains(item.song_id.as_str()) {
                Some(item.song_id.clone())
            } else {
                by_key
                    .get(&song_key(&item.song_id))
                    .or_else(|| item.source_key.as_deref().and_then(crate::crossdevice::source_key).and_then(|s| by_source.get(&s)))
                    .or_else(|| item.url.as_deref().and_then(crate::crossdevice::source_key).and_then(|s| by_source.get(&s)))
                    .map(|s| s.to_string())
            };
            QueueResolved { item, library_id }
        })
        .collect()
}

// ---- playlist locks --------------------------------------------------------------------------

#[uniffi::export]
pub fn playlist_lock_set(playlist_id: String, locked: bool) {
    with(|x| set(&mut x.playlist_locks, playlist_id, locked));
}

#[uniffi::export]
pub fn playlist_is_locked(playlist_id: String) -> bool {
    read(|x| x.playlist_locks.get(&playlist_id).is_some_and(|s| s.v))
}

#[uniffi::export]
pub fn playlist_locked_ids() -> Vec<String> {
    read(|x| x.playlist_locks.iter().filter(|(_, s)| s.v).map(|(k, _)| k.clone()).collect())
}

// ---- Private Vault ---------------------------------------------------------------------------

/// Hide (or show again) songs in the Private Vault.
#[uniffi::export]
pub fn vault_set_songs(song_ids: Vec<String>, hidden: bool) {
    with(|x| {
        for id in song_ids {
            set(&mut x.vault_songs, song_key(&id), hidden);
        }
    });
}

#[uniffi::export]
pub fn vault_set_playlist(playlist_id: String, hidden: bool) {
    with(|x| set(&mut x.vault_playlists, playlist_id, hidden));
}

fn vault_song_hidden(x: &Extras, id: &str) -> bool {
    x.vault_songs.get(&song_key(id)).is_some_and(|s| s.v)
}

/// The song is in the vault (whether or not the vault is open).
#[uniffi::export]
pub fn vault_contains(song_id: String) -> bool {
    read(|x| vault_song_hidden(x, &song_id))
}

#[uniffi::export]
pub fn vault_playlist_contains(playlist_id: String) -> bool {
    read(|x| x.vault_playlists.get(&playlist_id).is_some_and(|s| s.v))
}

/// Which of these songs are in the vault (same order).
#[uniffi::export]
pub fn vault_mask(song_ids: Vec<String>) -> Vec<bool> {
    read(|x| {
        if x.vault_songs.values().all(|s| !s.v) {
            return vec![false; song_ids.len()];
        }
        song_ids.iter().map(|id| vault_song_hidden(x, id)).collect()
    })
}

/// Hide the song from the library, search, widgets, Siri, Discord and the
/// listening activity right now: it's in the vault and the vault is closed.
#[uniffi::export]
pub fn vault_hides(song_id: String) -> bool {
    !VAULT_OPEN.load(Ordering::Relaxed) && vault_contains(song_id)
}

/// Never shown outside the vault, even while it's open (presence, activity
/// sharing, widgets): a vaulted song stays private everywhere else.
#[uniffi::export]
pub fn vault_private(song_id: String) -> bool {
    vault_contains(song_id)
}

#[uniffi::export]
pub fn vault_set_open(open: bool) {
    VAULT_OPEN.store(open, Ordering::Relaxed);
}

#[uniffi::export]
pub fn vault_is_open() -> bool {
    VAULT_OPEN.load(Ordering::Relaxed)
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct VaultCounts {
    pub songs: u32,
    pub playlists: u32,
}

#[uniffi::export]
pub fn vault_counts() -> VaultCounts {
    read(|x| VaultCounts {
        songs: x.vault_songs.values().filter(|s| s.v).count() as u32,
        playlists: x.vault_playlists.values().filter(|s| s.v).count() as u32,
    })
}

// ---- Song Versions links -----------------------------------------------------------------------

pub(crate) fn version_override(song_id: &str) -> Option<String> {
    read(|x| x.version_links.get(&song_key(song_id)).map(|s| s.v.clone())).filter(|g| !g.is_empty())
}

/// Put these songs in one versions group (they are versions of one song).
#[uniffi::export]
pub fn versions_link(song_ids: Vec<String>) {
    if song_ids.len() < 2 {
        return;
    }
    let group = format!("g:{}", song_key(&song_ids[0]));
    with(|x| {
        for id in &song_ids {
            set(&mut x.version_links, song_key(id), group.clone());
        }
    });
}

/// Take a song out of its versions group.
#[uniffi::export]
pub fn versions_unlink(song_id: String) {
    let k = song_key(&song_id);
    with(|x| set(&mut x.version_links, k.clone(), format!("solo:{k}")));
}

/// Back to the automatic grouping.
#[uniffi::export]
pub fn versions_reset(song_id: String) {
    with(|x| set(&mut x.version_links, song_key(&song_id), String::new()));
}

// ---- Smart Offload pins ----------------------------------------------------------------------

#[uniffi::export]
pub fn offload_pin(song_id: String, pinned: bool) {
    with(|x| set(&mut x.offload_pins, song_key(&song_id), pinned));
}

#[uniffi::export]
pub fn offload_is_pinned(song_id: String) -> bool {
    read(|x| x.offload_pins.get(&song_key(&song_id)).is_some_and(|s| s.v))
}

pub(crate) fn offload_pinned_keys() -> HashSet<String> {
    read(|x| x.offload_pins.iter().filter(|(_, s)| s.v).map(|(k, _)| k.clone()).collect())
}

// ---- sync ----------------------------------------------------------------------------------

fn merge_map<T: Clone>(local: &mut HashMap<String, Stamped<T>>, remote: HashMap<String, Stamped<T>>) -> u32 {
    let mut changed = 0;
    for (k, r) in remote {
        if !r.t.is_finite() {
            continue;
        }
        match local.get(&k) {
            Some(l) if l.t >= r.t => {}
            _ => {
                local.insert(k, r);
                changed += 1;
            }
        }
    }
    changed
}

fn is_empty_value<T: 'static>(v: &T) -> bool {
    let any = v as &dyn std::any::Any;
    if let Some(b) = any.downcast_ref::<bool>() {
        return !*b;
    }
    if let Some(n) = any.downcast_ref::<u8>() {
        return *n == 0;
    }
    if let Some(s) = any.downcast_ref::<String>() {
        return s.is_empty();
    }
    if let Some(c) = any.downcast_ref::<Cue>() {
        return c.s.is_none() && c.e.is_none();
    }
    if let Some(q) = any.downcast_ref::<Option<SavedQueue>>() {
        return q.is_none();
    }
    false
}

fn compact<T: 'static>(m: &mut HashMap<String, Stamped<T>>, now: f64) {
    m.retain(|_, s| !(is_empty_value(&s.v) && now - s.t > TOMBSTONE_TTL));
}

fn compact_all(x: &mut Extras) {
    let now = store::now();
    compact(&mut x.ratings, now);
    compact(&mut x.cues, now);
    compact(&mut x.queues, now);
    compact(&mut x.playlist_locks, now);
    compact(&mut x.vault_songs, now);
    compact(&mut x.vault_playlists, now);
    compact(&mut x.version_links, now);
    compact(&mut x.offload_pins, now);
}

/// What `/user/sync` carries for these extras (None when there are none).
pub(crate) fn sync_blob() -> Option<String> {
    let x = with(|x| {
        compact_all(x);
        x.clone()
    });
    let empty = x.ratings.is_empty()
        && x.cues.is_empty()
        && x.queues.is_empty()
        && x.playlist_locks.is_empty()
        && x.vault_songs.is_empty()
        && x.vault_playlists.is_empty()
        && x.version_links.is_empty()
        && x.offload_pins.is_empty();
    if empty {
        return None;
    }
    serde_json::to_string(&serde_json::json!({"v": 1, "x": x})).ok()
}

/// Merge the account's copy; returns how many entries changed here.
pub(crate) fn merge_sync_blob(json: &str) -> u32 {
    #[derive(Deserialize)]
    struct Blob {
        v: u32,
        x: Extras,
    }
    let Ok(b) = serde_json::from_str::<Blob>(json) else { return 0 };
    if b.v != 1 {
        return 0;
    }
    let r = b.x;
    with(|x| {
        merge_map(&mut x.ratings, r.ratings)
            + merge_map(&mut x.cues, r.cues)
            + merge_map(&mut x.queues, r.queues)
            + merge_map(&mut x.playlist_locks, r.playlist_locks)
            + merge_map(&mut x.vault_songs, r.vault_songs)
            + merge_map(&mut x.vault_playlists, r.vault_playlists)
            + merge_map(&mut x.version_links, r.version_links)
            + merge_map(&mut x.offload_pins, r.offload_pins)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ratings_are_shared_by_file_name() {
        let (_g, _d) = store::test_store();
        rating_set("local:Imported Music/A/Song.opus.lms".into(), 4);
        assert_eq!(rating_get("Song.opus.lms".into()), 4);
        assert_eq!(ratings_for(vec!["song.m4a".into(), "other".into()]), vec![4, 0]);
        rating_set("Song.opus".into(), 9);
        assert_eq!(rating_get("Song".into()), 5);
        assert_eq!(ratings_summary().iter().find(|r| r.stars == 5).unwrap().count, 1);
        rating_set("Song".into(), 0);
        assert_eq!(rating_get("Song".into()), 0);
        assert!(rating_weight_of(5) > rating_weight_of(3) && rating_weight_of(1) < 1.0);
    }

    #[test]
    fn cue_window_is_safe() {
        let (_g, _d) = store::test_store();
        assert_eq!(cue_effective("x".into(), 200.0), CueWindow { start: 0.0, end: 200.0, custom: false });
        cue_set("x".into(), Some(12.0), Some(180.0));
        assert_eq!(cue_effective("x".into(), 200.0), CueWindow { start: 12.0, end: 180.0, custom: true });
        assert!(cue_should_end("x".into(), 180.5, 200.0));
        assert!(!cue_should_end("x".into(), 100.0, 200.0));
        // Points past a shorter file (a different version) are ignored.
        assert_eq!(cue_effective("x".into(), 100.0), CueWindow { start: 12.0, end: 100.0, custom: true });
        // Too short a span keeps only the start.
        cue_set("y".into(), Some(10.0), Some(12.0));
        assert_eq!(cue_get("y".into()), Some(CuePoints { start: Some(10.0), end: None }));
        cue_set("y".into(), None, None);
        assert_eq!(cue_get("y".into()), None);
        assert_eq!(cue_start_for("y".into(), 100.0), 0.0);
    }

    #[test]
    fn saved_queues_round_trip_and_resolve() {
        let (_g, _d) = store::test_store();
        let item = |id: &str, src: Option<&str>| SavedQueueItem {
            song_id: id.into(),
            title: id.into(),
            artist: "A".into(),
            url: None,
            source_key: src.map(str::to_string),
            duration: 100.0,
        };
        let id = queue_save("  Road trip ".into(), vec![item("local:Music/One.mp3", None), item("youtube:abcdefghijk", Some("youtube:abcdefghijk")), item("gone", None)], 1, 33.0);
        let list = queue_list();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Road trip");
        assert_eq!(list[0].count, 3);
        assert_eq!(list[0].total_seconds, 300.0);
        let lib = vec![
            LibraryRef { id: "local:Other Folder/One.mp3".into(), source_key: None },
            LibraryRef { id: "local:Two.opus.lms".into(), source_key: Some("youtube:abcdefghijk".into()) },
        ];
        let r = queue_resolve(id.clone(), lib);
        assert_eq!(r[0].library_id.as_deref(), Some("local:Other Folder/One.mp3"));
        assert_eq!(r[1].library_id.as_deref(), Some("local:Two.opus.lms"));
        assert_eq!(r[2].library_id, None);
        assert!(queue_rename(id.clone(), "Trip".into()));
        assert_eq!(queue_get(id.clone()).unwrap().name, "Trip");
        queue_delete(id.clone());
        assert!(queue_list().is_empty());
        assert!(queue_get(id).is_none());
    }

    #[test]
    fn vault_and_locks() {
        let (_g, _d) = store::test_store();
        vault_set_open(false);
        vault_set_songs(vec!["local:Secret.mp3".into()], true);
        assert!(vault_contains("Secret.m4a".into()));
        assert!(vault_hides("Secret.mp3".into()));
        assert_eq!(vault_mask(vec!["a".into(), "secret".into()]), vec![false, true]);
        vault_set_open(true);
        assert!(!vault_hides("Secret.mp3".into()));
        assert!(vault_private("Secret.mp3".into()));
        vault_set_open(false);
        vault_set_playlist("P1".into(), true);
        assert_eq!(vault_counts(), VaultCounts { songs: 1, playlists: 1 });
        playlist_lock_set("P2".into(), true);
        assert!(playlist_is_locked("P2".into()));
        assert_eq!(playlist_locked_ids(), vec!["P2".to_string()]);
        playlist_lock_set("P2".into(), false);
        assert!(!playlist_is_locked("P2".into()));
    }

    #[test]
    fn sync_merge_keeps_newer_and_tombstones() {
        let (_g, _d) = store::test_store();
        rating_set("a".into(), 5);
        playlist_lock_set("P".into(), true);
        let blob = sync_blob().unwrap();
        // Later, this device clears the rating.
        std::thread::sleep(std::time::Duration::from_millis(5));
        rating_set("a".into(), 0);
        // Pulling the older copy must not bring 5 stars back.
        assert_eq!(merge_sync_blob(&blob), 0);
        assert_eq!(rating_get("a".into()), 0);
        // A newer remote entry wins.
        let newer = format!(r#"{{"v":1,"x":{{"ratings":{{"b":{{"v":3,"t":{}}}}}}}}}"#, store::now() + 10.0);
        assert_eq!(merge_sync_blob(&newer), 1);
        assert_eq!(rating_get("b".into()), 3);
        assert_eq!(merge_sync_blob("garbage"), 0);
        assert_eq!(merge_sync_blob(r#"{"v":2,"x":{}}"#), 0);
    }

    #[test]
    fn version_links_and_pins() {
        let (_g, _d) = store::test_store();
        versions_link(vec!["A.mp3".into(), "B.mp3".into()]);
        assert_eq!(version_override("a"), Some("g:a".into()));
        assert_eq!(version_override("b.m4a"), Some("g:a".into()));
        versions_unlink("B.mp3".into());
        assert_eq!(version_override("b"), Some("solo:b".into()));
        versions_reset("B.mp3".into());
        assert_eq!(version_override("b"), None);
        offload_pin("C.mp3".into(), true);
        assert!(offload_is_pinned("c".into()));
        assert!(offload_pinned_keys().contains("c"));
    }
}
