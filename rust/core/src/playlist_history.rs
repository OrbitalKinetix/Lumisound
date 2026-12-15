//! Playlist History: every change to a playlist is kept, so it can be put
//! back the way it was last week.
//!
//! The app records the playlist after each change (add, remove, reorder,
//! rename, sync, a tracked-playlist pass). Changes within 2 minutes of each
//! other are one step (a burst of adds), an unchanged playlist adds
//! nothing, and each playlist keeps its last 60 steps for 90 days. Kept on
//! the device (a few KB per playlist).

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

const NS: &str = "playlist_history_v1";
const COALESCE_SECS: f64 = 120.0;
const MAX_STEPS: usize = 60;
const MAX_AGE: f64 = 90.0 * 86400.0;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Step {
    id: String,
    at: f64,
    name: String,
    songs: Vec<String>,
    reason: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PlaylistVersion {
    pub id: String,
    /// When this version was made (unix seconds).
    pub at: f64,
    pub name: String,
    pub song_count: u32,
    /// What changed it: "edit", "sync", "tracked", "restore", "flow sort"…
    pub reason: String,
    /// Compared with the version before it.
    pub added: u32,
    pub removed: u32,
    pub reordered: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PlaylistDiff {
    /// In that version but not now (restoring brings them back).
    pub missing_now: Vec<String>,
    /// Here now but not in that version (restoring removes them).
    pub added_since: Vec<String>,
    pub order_differs: bool,
}

fn diff_counts(old: &[String], new: &[String]) -> (u32, u32, bool) {
    let o: HashSet<&String> = old.iter().collect();
    let n: HashSet<&String> = new.iter().collect();
    let added = new.iter().filter(|s| !o.contains(s)).count() as u32;
    let removed = old.iter().filter(|s| !n.contains(s)).count() as u32;
    let common_old: Vec<&String> = old.iter().filter(|s| n.contains(s)).collect();
    let common_new: Vec<&String> = new.iter().filter(|s| o.contains(s)).collect();
    (added, removed, common_old != common_new)
}

/// Record the playlist as it is now (after a change).
#[uniffi::export]
pub fn playlist_history_record(playlist_id: String, name: String, song_ids: Vec<String>, reason: String) {
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut all: HashMap<String, Vec<Step>> = store::load(NS);
    let now = store::now();
    let steps = all.entry(playlist_id).or_default();
    steps.retain(|s| now - s.at <= MAX_AGE);
    let several = steps.len() > 1;
    if let Some(last) = steps.last_mut() {
        if last.songs == song_ids && last.name == name {
            return;
        }
        // A burst of edits is one step; a sync / restore always starts its own.
        if now - last.at < COALESCE_SECS && last.reason == reason && reason == "edit" && several {
            last.at = now;
            last.name = name;
            last.songs = song_ids;
            store::save(NS, &all);
            return;
        }
    }
    steps.push(Step { id: uuid::Uuid::new_v4().to_string(), at: now, name, songs: song_ids, reason: if reason.is_empty() { "edit".into() } else { reason } });
    if steps.len() > MAX_STEPS {
        let extra = steps.len() - MAX_STEPS;
        steps.drain(..extra);
    }
    store::save(NS, &all);
}

/// Versions of a playlist, newest first (the first is how it is now).
#[uniffi::export]
pub fn playlist_history_list(playlist_id: String) -> Vec<PlaylistVersion> {
    let all = store::load_shared::<HashMap<String, Vec<Step>>>(NS);
    let Some(steps) = all.get(&playlist_id) else { return Vec::new() };
    let mut out: Vec<PlaylistVersion> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (added, removed, reordered) = if i == 0 { (s.songs.len() as u32, 0, false) } else { diff_counts(&steps[i - 1].songs, &s.songs) };
            PlaylistVersion { id: s.id.clone(), at: s.at, name: s.name.clone(), song_count: s.songs.len() as u32, reason: s.reason.clone(), added, removed, reordered }
        })
        .collect();
    out.reverse();
    out
}

/// What restoring `version_id` would change compared with `current`.
#[uniffi::export]
pub fn playlist_history_diff(playlist_id: String, version_id: String, current: Vec<String>) -> Option<PlaylistDiff> {
    let songs = playlist_history_songs(playlist_id, version_id)?;
    let then: HashSet<&String> = songs.iter().collect();
    let now: HashSet<&String> = current.iter().collect();
    Some(PlaylistDiff {
        missing_now: songs.iter().filter(|s| !now.contains(s)).cloned().collect(),
        added_since: current.iter().filter(|s| !then.contains(s)).cloned().collect(),
        order_differs: diff_counts(&songs, &current).2,
    })
}

/// The songs of a version, in order (the app restores the playlist to them
/// and records a "restore" step).
#[uniffi::export]
pub fn playlist_history_songs(playlist_id: String, version_id: String) -> Option<Vec<String>> {
    let all = store::load_shared::<HashMap<String, Vec<Step>>>(NS);
    all.get(&playlist_id)?.iter().find(|s| s.id == version_id).map(|s| s.songs.clone())
}

/// The name a version had.
#[uniffi::export]
pub fn playlist_history_name(playlist_id: String, version_id: String) -> Option<String> {
    let all = store::load_shared::<HashMap<String, Vec<Step>>>(NS);
    all.get(&playlist_id)?.iter().find(|s| s.id == version_id).map(|s| s.name.clone())
}

/// Forget a deleted playlist's history.
#[uniffi::export]
pub fn playlist_history_forget(playlist_id: String) {
    let _g = LOCK.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut all: HashMap<String, Vec<Step>> = store::load(NS);
    if all.remove(&playlist_id).is_some() {
        store::save(NS, &all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: &[&str]) -> Vec<String> {
        x.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn records_steps_and_restores() {
        let (_g, _d) = store::test_store();
        playlist_history_record("P".into(), "Mix".into(), v(&["a", "b", "c"]), "edit".into());
        playlist_history_record("P".into(), "Mix".into(), v(&["a", "b", "c"]), "edit".into()); // unchanged
        playlist_history_record("P".into(), "Mix".into(), v(&["a", "c"]), "sync".into());
        playlist_history_record("P".into(), "Mix".into(), v(&["c", "a", "d"]), "edit".into());
        let h = playlist_history_list("P".into());
        assert_eq!(h.len(), 3);
        assert_eq!((h[0].added, h[0].removed, h[0].reordered), (1, 0, true));
        assert_eq!((h[1].added, h[1].removed, h[1].reason.as_str()), (0, 1, "sync"));
        let first = h[2].id.clone();
        let d = playlist_history_diff("P".into(), first.clone(), v(&["c", "a", "d"])).unwrap();
        assert_eq!(d.missing_now, v(&["b"]));
        assert_eq!(d.added_since, v(&["d"]));
        assert!(d.order_differs);
        assert_eq!(playlist_history_songs("P".into(), first).unwrap(), v(&["a", "b", "c"]));
        // A burst of edits after the first is one step.
        playlist_history_record("P".into(), "Mix".into(), v(&["c", "a", "d", "e"]), "edit".into());
        playlist_history_record("P".into(), "Mix".into(), v(&["c", "a", "d", "e", "f"]), "edit".into());
        let h = playlist_history_list("P".into());
        assert_eq!(h.len(), 3);
        assert_eq!(h[0].song_count, 5);
        playlist_history_forget("P".into());
        assert!(playlist_history_list("P".into()).is_empty());
    }
}
