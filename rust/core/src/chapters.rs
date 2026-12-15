//! Mix Chapters: long DJ mixes and compilations split into their songs.
//!
//! Chapters come from the video's own YouTube chapters or the timestamps
//! in its description (bridge `/api/chapters`, parsed by
//! `lumisound_media::chapters`), or from a tracklist the listener pasted
//! for a song (kept per song and synced through extras' version of the
//! file key). The player asks `chapter_state` on its tick for the title to
//! show in Now Playing, the Live Activity and Discord, and next / previous
//! chapter targets.

use crate::store;
use lumisound_media::chapters::{Chapter as MChapter, parse_chapters};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

const NS_REMOTE: &str = "chapters_remote_v1";
const NS_MANUAL: &str = "chapters_manual_v1";
/// Songs shorter than this aren't looked up (not a mix).
pub const MIN_MIX_SECS: f64 = 8.0 * 60.0;

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Chapter {
    pub start: f64,
    pub title: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ChapterState {
    pub index: u32,
    pub count: u32,
    pub title: String,
    pub start: f64,
    pub end: f64,
    /// Seek target of the next chapter (None on the last).
    pub next_start: Option<f64>,
    /// Seek target for "previous": this chapter's start if more than 3 s in,
    /// else the one before.
    pub previous_start: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct Remote {
    /// source key -> (fetched at, chapters; empty = none).
    by_source: HashMap<String, (f64, Vec<Chapter>)>,
}

/// The playing song's chapters (set by `chapters_track_started` / load).
static CURRENT: LazyLock<RwLock<(String, Vec<Chapter>)>> = LazyLock::new(Default::default);

fn from_media(v: Vec<MChapter>) -> Vec<Chapter> {
    v.into_iter().map(|c| Chapter { start: c.start, title: c.title }).collect()
}

/// Parse a pasted tracklist ("0:00 Intro / 3:15 Artist - Song …").
#[uniffi::export]
pub fn chapters_parse(text: String, duration: f64) -> Vec<Chapter> {
    from_media(parse_chapters(&text, duration))
}

/// Keep a pasted tracklist for this song (empty text removes it). Returns
/// how many chapters it has.
#[uniffi::export]
pub fn chapters_set_manual(song_id: String, text: String, duration: f64) -> u32 {
    let k = crate::extras::song_key(&song_id);
    let c = chapters_parse(text, duration);
    let mut m: HashMap<String, Vec<Chapter>> = store::load(NS_MANUAL);
    if c.is_empty() {
        m.remove(&k);
    } else {
        m.insert(k, c.clone());
    }
    store::save(NS_MANUAL, &m);
    c.len() as u32
}

/// Chapters known on the device for this song (pasted or fetched before).
#[uniffi::export]
pub fn chapters_for(song_id: String, source_key: Option<String>) -> Vec<Chapter> {
    let k = crate::extras::song_key(&song_id);
    if let Some(c) = store::load_shared::<HashMap<String, Vec<Chapter>>>(NS_MANUAL).get(&k) {
        return c.clone();
    }
    let src = source_key.as_deref().or(Some(song_id.as_str())).and_then(crate::crossdevice::source_key);
    src.and_then(|s| store::load_shared::<Remote>(NS_REMOTE).by_source.get(&s).map(|e| e.1.clone())).unwrap_or_default()
}

/// The player started a song: chapters known locally become current at
/// once (so the first tick has them); `chapters_load` fetches the rest.
#[uniffi::export]
pub fn chapters_track_started(song_id: String, source_key: Option<String>) -> u32 {
    let c = chapters_for(song_id.clone(), source_key);
    let n = c.len() as u32;
    *CURRENT.write().unwrap_or_else(std::sync::PoisonError::into_inner) = (song_id, c);
    n
}

/// Fetch the YouTube chapters of a long song (mixes) from the bridge and
/// make them current if it's still playing. Returns how many.
#[uniffi::export]
pub async fn chapters_load(song_id: String, source_key: String, duration: f64) -> u32 {
    if duration > 0.0 && duration < MIN_MIX_SECS {
        return 0;
    }
    let Some(src) = crate::crossdevice::source_key(&source_key) else { return 0 };
    let Some(video) = src.strip_prefix("yt:").map(str::to_string) else { return 0 };
    if let Some((at, c)) = store::load_shared::<Remote>(NS_REMOTE).by_source.get(&src).cloned() {
        // Known (with chapters, or known to have none for a week).
        if !c.is_empty() || store::now() - at < 7.0 * 86400.0 {
            return install(&song_id, c);
        }
    }
    let path = format!("/api/chapters?id={}&duration={:.0}", urlencoding::encode(&video), duration.max(0.0));
    let res = crate::on_rt(async move { crate::bridge::call("GET", &path, None, 30.0).await }).await;
    let Ok((200, body)) = res else { return 0 };
    #[derive(Deserialize)]
    struct R {
        chapters: Vec<Chapter>,
    }
    let Ok(r) = serde_json::from_slice::<R>(&body) else { return 0 };
    let mut m: Remote = store::load(NS_REMOTE);
    if m.by_source.len() > 2000 {
        m.by_source.clear();
    }
    m.by_source.insert(src, (store::now(), r.chapters.clone()));
    store::save(NS_REMOTE, &m);
    install(&song_id, r.chapters)
}

fn install(song_id: &str, c: Vec<Chapter>) -> u32 {
    let n = c.len() as u32;
    let mut cur = CURRENT.write().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cur.0 == song_id && n > 0 {
        cur.1 = c;
    }
    n
}

/// Where the playing song is in its chapters (None without chapters).
#[uniffi::export]
pub fn chapter_state(song_id: String, position: f64, duration: f64) -> Option<ChapterState> {
    let cur = CURRENT.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cur.0 != song_id {
        return None;
    }
    state_of(&cur.1, position, duration)
}

pub fn state_of(c: &[Chapter], position: f64, duration: f64) -> Option<ChapterState> {
    if c.len() < 2 || !position.is_finite() {
        return None;
    }
    let i = c.iter().rposition(|x| x.start <= position + 0.25).unwrap_or(0);
    let end = c.get(i + 1).map_or(if duration > 0.0 { duration } else { c[i].start }, |n| n.start);
    let previous_start = if position - c[i].start > 3.0 || i == 0 { c[i].start } else { c[i - 1].start };
    Some(ChapterState {
        index: i as u32,
        count: c.len() as u32,
        title: c[i].title.clone(),
        start: c[i].start,
        end,
        next_start: c.get(i + 1).map(|n| n.start),
        previous_start,
    })
}

/// The playing song's chapters (for the chapter list sheet).
#[uniffi::export]
pub fn chapters_current(song_id: String) -> Vec<Chapter> {
    let cur = CURRENT.read().unwrap_or_else(std::sync::PoisonError::into_inner);
    if cur.0 == song_id { cur.1.clone() } else { Vec::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_and_navigation() {
        let c = vec![Chapter { start: 0.0, title: "A".into() }, Chapter { start: 100.0, title: "B".into() }, Chapter { start: 250.0, title: "C".into() }];
        let s = state_of(&c, 120.0, 400.0).unwrap();
        assert_eq!((s.index, s.title.as_str(), s.end, s.next_start, s.previous_start), (1, "B", 250.0, Some(250.0), 100.0));
        let s = state_of(&c, 101.0, 400.0).unwrap();
        assert_eq!(s.previous_start, 0.0);
        let s = state_of(&c, 300.0, 400.0).unwrap();
        assert_eq!((s.index, s.end, s.next_start), (2, 400.0, None));
        assert!(state_of(&c[..1], 10.0, 400.0).is_none());
    }

    #[test]
    fn manual_tracklist_is_kept_per_song() {
        let (_g, _d) = store::test_store();
        assert_eq!(chapters_set_manual("local:Mix.opus".into(), "0:00 One\n2:00 Two\n4:00 Three".into(), 600.0), 3);
        assert_eq!(chapters_for("Mix.opus.lms".into(), None).len(), 3);
        assert_eq!(chapters_track_started("Mix.opus.lms".into(), None), 3);
        assert_eq!(chapter_state("Mix.opus.lms".into(), 130.0, 600.0).unwrap().title, "Two");
        assert!(chapter_state("other".into(), 130.0, 600.0).is_none());
        assert_eq!(chapters_set_manual("local:Mix.opus".into(), String::new(), 600.0), 0);
        assert!(chapters_for("Mix.opus".into(), None).is_empty());
    }
}
