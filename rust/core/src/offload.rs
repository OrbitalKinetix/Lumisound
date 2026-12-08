//! Smart Offload + storage budget: songs you haven't played for a while
//! that are also in your cloud library lose their copy on the phone. They
//! stay in the library as cloud songs, stream from the cloud, and download
//! again when played offline, pinned, or with "Keep on iPhone".
//!
//! Never offloaded: pinned songs (extras), favourites (optional), songs
//! added in the last 14 days, songs not in the cloud, and songs in the
//! Private Vault (they'd show up in the cloud list).

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

const NS_SETTINGS: &str = "offload_settings_v1";
const NS_DONE: &str = "offload_done_v1";
const FRESH_SECS: f64 = 14.0 * 86400.0;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct OffloadSettings {
    pub enabled: bool,
    /// Offload songs not played for this many days.
    pub unplayed_days: u32,
    /// Keep music on the phone under this many GB (0 = no budget).
    pub budget_gb: f64,
    pub keep_favorites: bool,
}

impl Default for OffloadSettings {
    fn default() -> Self {
        OffloadSettings { enabled: false, unplayed_days: 60, budget_gb: 0.0, keep_favorites: true }
    }
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct OffloadSong {
    pub id: String,
    pub path: String,
    pub size_bytes: u64,
    /// Unix seconds; None = never played here.
    pub last_played: Option<f64>,
    pub date_added: Option<f64>,
    pub favorite: bool,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct OffloadPlan {
    /// Song ids to offload, oldest-played first.
    pub song_ids: Vec<String>,
    pub bytes: u64,
    /// Music on the phone now / after.
    pub local_bytes_before: u64,
    pub local_bytes_after: u64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Default)]
pub struct OffloadStats {
    pub songs: u32,
    pub bytes_saved: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Done {
    at: f64,
    bytes: u64,
    /// The song id it had (where it goes back to).
    #[serde(default)]
    id: String,
}

#[uniffi::export]
pub fn offload_settings() -> OffloadSettings {
    store::load(NS_SETTINGS)
}

#[uniffi::export]
pub fn offload_settings_set(s: OffloadSettings) {
    store::save(NS_SETTINGS, &OffloadSettings { unplayed_days: s.unplayed_days.clamp(7, 3650), budget_gb: s.budget_gb.max(0.0), ..s });
}

/// What Smart Offload would remove now. `cloud_names`: file names in the
/// cloud library (matched by `crossdevice::file_key`). `now`: unix seconds.
#[uniffi::export]
pub fn offload_plan(songs: Vec<OffloadSong>, cloud_names: Vec<String>, settings: OffloadSettings, now: f64) -> OffloadPlan {
    let cloud: HashSet<String> = cloud_names.iter().map(|n| crate::extras::song_key(n)).collect();
    let pinned = crate::extras::offload_pinned_keys();
    let vault = crate::extras::vault_mask(songs.iter().map(|s| s.id.clone()).collect());
    let local_before: u64 = songs.iter().map(|s| s.size_bytes).sum();
    let cutoff = now - settings.unplayed_days as f64 * 86400.0;
    let mut cands: Vec<&OffloadSong> = songs
        .iter()
        .zip(vault)
        .filter(|(s, hidden)| {
            let k = crate::extras::song_key(&s.id);
            !hidden
                && cloud.contains(&k)
                && !pinned.contains(&k)
                && !(settings.keep_favorites && s.favorite)
                && s.date_added.is_none_or(|d| now - d > FRESH_SECS)
                && s.size_bytes > 0
        })
        .map(|(s, _)| s)
        .collect();
    // Least recently played first (never played = oldest), bigger first on ties.
    cands.sort_by(|a, b| a.last_played.unwrap_or(0.0).total_cmp(&b.last_played.unwrap_or(0.0)).then(b.size_bytes.cmp(&a.size_bytes)));
    let budget = (settings.budget_gb * 1e9) as u64;
    let mut picked = Vec::new();
    let mut bytes = 0u64;
    for s in cands {
        let stale = s.last_played.is_none_or(|l| l < cutoff);
        let over_budget = budget > 0 && local_before - bytes > budget;
        if stale || over_budget {
            picked.push(s.id.clone());
            bytes += s.size_bytes;
        }
    }
    OffloadPlan { song_ids: picked, bytes, local_bytes_before: local_before, local_bytes_after: local_before - bytes }
}

/// The app removed the phone copy of these songs.
#[uniffi::export]
pub fn offload_record(song_ids: Vec<String>, sizes: Vec<u64>) {
    let mut m: HashMap<String, Done> = store::load(NS_DONE);
    for (i, id) in song_ids.iter().enumerate() {
        m.insert(crate::extras::song_key(id), Done { at: store::now(), bytes: sizes.get(i).copied().unwrap_or(0), id: id.clone() });
    }
    store::save(NS_DONE, &m);
}

/// The song is back on the phone.
#[uniffi::export]
pub fn offload_restored(song_id: String) {
    let mut m: HashMap<String, Done> = store::load(NS_DONE);
    if m.remove(&crate::extras::song_key(&song_id)).is_some() {
        store::save(NS_DONE, &m);
    }
}

#[uniffi::export]
pub fn offload_is_offloaded(song_id: String) -> bool {
    store::load_shared::<HashMap<String, Done>>(NS_DONE).contains_key(&crate::extras::song_key(&song_id))
}

/// Song keys (file names) that were offloaded: the library shows them as
/// cloud songs with "Download again".
#[uniffi::export]
pub fn offload_offloaded_keys() -> Vec<String> {
    store::load_shared::<HashMap<String, Done>>(NS_DONE).keys().cloned().collect()
}

/// The song ids that were offloaded, to download back to the same place
/// (records from before ids were kept give their key).
#[uniffi::export]
pub fn offload_offloaded_ids() -> Vec<String> {
    store::load_shared::<HashMap<String, Done>>(NS_DONE).iter().map(|(k, d)| if d.id.is_empty() { k.clone() } else { d.id.clone() }).collect()
}

#[uniffi::export]
pub fn offload_stats() -> OffloadStats {
    let m = store::load_shared::<HashMap<String, Done>>(NS_DONE);
    OffloadStats { songs: m.len() as u32, bytes_saved: m.values().map(|d| d.bytes).sum() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, mb: u64, last: Option<f64>, fav: bool) -> OffloadSong {
        OffloadSong { id: id.into(), path: format!("/x/{id}"), size_bytes: mb * 1_000_000, last_played: last, date_added: Some(0.0), favorite: fav }
    }

    #[test]
    fn plans_stale_cloud_songs() {
        let (_g, _d) = store::test_store();
        let now = 400.0 * 86400.0;
        let day = 86400.0;
        let songs = vec![
            s("local:Old.mp3", 10, Some(now - 200.0 * day), false),
            s("local:Never.mp3", 8, None, false),
            s("local:Recent.mp3", 9, Some(now - day), false),
            s("local:Fav.mp3", 7, Some(now - 300.0 * day), true),
            s("local:NotInCloud.mp3", 6, None, false),
            s("local:Pinned.mp3", 5, None, false),
        ];
        crate::extras::offload_pin("Pinned.mp3".into(), true);
        let cloud = vec!["Old.opus.lms".into(), "Never.mp3".into(), "Recent.mp3".into(), "Fav.mp3".into(), "Pinned.mp3".into()];
        let p = offload_plan(songs.clone(), cloud.clone(), OffloadSettings { enabled: true, ..Default::default() }, now);
        assert_eq!(p.song_ids, vec!["local:Never.mp3".to_string(), "local:Old.mp3".to_string()]);
        assert_eq!(p.bytes, 18_000_000);
        // A budget offloads more, oldest-played first, until under it.
        let p = offload_plan(songs, cloud, OffloadSettings { enabled: true, budget_gb: 0.027, unplayed_days: 3650, ..Default::default() }, now);
        assert_eq!(p.song_ids, vec!["local:Never.mp3".to_string(), "local:Old.mp3".to_string()]);
        assert!(p.local_bytes_after <= 27_000_000);
        offload_record(vec!["local:Old.mp3".into()], vec![10_000_000]);
        assert!(offload_is_offloaded("Old.mp3".into()));
        assert_eq!(offload_stats(), OffloadStats { songs: 1, bytes_saved: 10_000_000 });
        offload_restored("Old.mp3".into());
        assert!(!offload_is_offloaded("Old.mp3".into()));
    }
}
