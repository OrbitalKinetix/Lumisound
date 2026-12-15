//! YouTube Music browsing through the bridge: artist, album and playlist
//! pages, artist / album / playlist search, Charts, Moods & Genres, New
//! Releases, and Release Radar (new releases from the artists in your
//! library). Pages are cached on the device for a few minutes so going back
//! and forth is instant.

use crate::store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct YtmSong {
    /// YouTube video id (stream / download it like any search result).
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: Option<String>,
    #[serde(default, rename = "duration_seconds")]
    pub duration: f64,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct YtmCard {
    /// "album", "single", "ep", "playlist", "artist", "video", "song", "mood".
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    /// Open with `ytm_browse(browse_id, params)`.
    #[serde(default)]
    pub browse_id: Option<String>,
    #[serde(default)]
    pub params: Option<String>,
    /// A single song / video card.
    #[serde(default)]
    pub video_id: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct YtmSection {
    pub title: String,
    #[serde(default)]
    pub songs: Vec<YtmSong>,
    #[serde(default)]
    pub cards: Vec<YtmCard>,
    /// "More" opens this page.
    #[serde(default)]
    pub more_browse_id: Option<String>,
    #[serde(default)]
    pub more_params: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct YtmPage {
    /// "artist", "album", "playlist", "charts", "moods", "category", "releases", "page".
    pub kind: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub sections: Vec<YtmSection>,
}

impl YtmPage {
    /// Every song on the page, in order, without repeats.
    pub fn all_songs(&self) -> Vec<YtmSong> {
        let mut seen = std::collections::HashSet::new();
        self.sections.iter().flat_map(|s| s.songs.iter()).filter(|s| seen.insert(s.id.clone())).cloned().collect()
    }
}

static CACHE: LazyLock<Mutex<HashMap<String, (Instant, YtmPage)>>> = LazyLock::new(Default::default);
const TTL: Duration = Duration::from_secs(10 * 60);

async fn get_page(path: String) -> Option<YtmPage> {
    if let Some((t, p)) = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&path)
        && t.elapsed() < TTL
    {
        return Some(p.clone());
    }
    let p2 = path.clone();
    let res = crate::on_rt(async move { crate::bridge::call("GET", &p2, None, 25.0).await }).await;
    let Ok((200, body)) = res else { return None };
    let page: YtmPage = serde_json::from_slice(&body).ok()?;
    let mut c = CACHE.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if c.len() > 60 {
        c.clear();
    }
    c.insert(path, (Instant::now(), page.clone()));
    Some(page)
}

/// Open an artist / album / playlist / mood page.
#[uniffi::export]
pub async fn ytm_browse(browse_id: String, params: Option<String>) -> Option<YtmPage> {
    let mut path = format!("/api/ytm/browse?id={}", urlencoding::encode(&browse_id));
    if let Some(p) = params.filter(|p| !p.is_empty()) {
        path.push_str(&format!("&params={}", urlencoding::encode(&p)));
    }
    get_page(path).await
}

/// Search YouTube Music for artists, albums or playlists ("artists",
/// "albums", "playlists").
#[uniffi::export]
pub async fn ytm_search_cards(query: String, kind: String) -> Vec<YtmCard> {
    let path = format!("/api/ytm/search?q={}&kind={}", urlencoding::encode(query.trim()), urlencoding::encode(&kind));
    let res = crate::on_rt(async move { crate::bridge::call("GET", &path, None, 20.0).await }).await;
    match res {
        Ok((200, b)) => serde_json::from_slice(&b).unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Charts (country: ISO code like "US", "ZZ" = global).
#[uniffi::export]
pub async fn ytm_charts(country: String) -> Option<YtmPage> {
    get_page(format!("/api/ytm/charts?country={}", urlencoding::encode(&country))).await
}

/// Moods & Genres.
#[uniffi::export]
pub async fn ytm_moods() -> Option<YtmPage> {
    get_page("/api/ytm/moods".into()).await
}

/// New albums and singles on YouTube Music.
#[uniffi::export]
pub async fn ytm_new_releases() -> Option<YtmPage> {
    get_page("/api/ytm/new-releases".into()).await
}

/// Every song of a page (for "Download all" / "Play all"), opening an album
/// or playlist's own page when the card is one.
#[uniffi::export]
pub async fn ytm_page_songs(browse_id: String, params: Option<String>) -> Vec<YtmSong> {
    ytm_browse(browse_id, params).await.map(|p| p.all_songs()).unwrap_or_default()
}

// ---- Release Radar ---------------------------------------------------------------------------

const NS_RADAR: &str = "release_radar_v1";
const RADAR_TTL: f64 = 12.0 * 3600.0;

#[derive(uniffi::Record, Clone, Debug)]
pub struct RadarArtist {
    pub name: String,
    pub songs: u32,
    pub plays: u32,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RadarRelease {
    pub artist: String,
    pub title: String,
    /// "album", "single", "ep".
    pub kind: String,
    #[serde(default)]
    pub year: Option<String>,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    pub browse_id: String,
    /// When the bridge first saw it (unix seconds): "new" is relative to this.
    pub first_seen: f64,
}

#[derive(Serialize, Deserialize, Default)]
struct RadarCache {
    at: f64,
    artists: Vec<String>,
    releases: Vec<RadarRelease>,
    seen_until: f64,
}

/// The artists Release Radar follows: the 40 you listen to most.
pub fn radar_pick_artists(library: &[RadarArtist]) -> Vec<String> {
    let mut by: HashMap<String, (String, u32)> = HashMap::new();
    for a in library {
        let name = a.name.trim();
        let key = name.to_lowercase();
        if name.is_empty() || key == "unknown artist" || key.contains("various") {
            continue;
        }
        let e = by.entry(key).or_insert((name.to_string(), 0));
        e.1 += a.plays * 2 + a.songs;
    }
    let mut v: Vec<(String, u32)> = by.into_values().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.into_iter().take(40).map(|(n, _)| n).collect()
}

/// New releases from your artists (this year and last), newest first.
/// Cached 12 hours unless `refresh`.
#[uniffi::export]
pub async fn radar_releases(library: Vec<RadarArtist>, refresh: bool) -> Vec<RadarRelease> {
    let artists = radar_pick_artists(&library);
    if artists.is_empty() {
        return Vec::new();
    }
    let cached: RadarCache = store::load(NS_RADAR);
    if !refresh && store::now() - cached.at < RADAR_TTL && cached.artists == artists {
        return cached.releases;
    }
    let body = serde_json::json!({"artists": artists});
    let res = crate::on_rt(async move { crate::bridge::call("POST", "/api/radar", serde_json::to_vec(&body).ok(), 90.0).await }).await;
    let Ok((200, b)) = res else { return cached.releases };
    #[derive(Deserialize)]
    struct R {
        releases: Vec<RadarRelease>,
    }
    let Ok(r) = serde_json::from_slice::<R>(&b) else { return cached.releases };
    let mut releases = r.releases;
    releases.sort_by(|a, b| b.first_seen.total_cmp(&a.first_seen).then(b.year.cmp(&a.year)));
    store::save(NS_RADAR, &RadarCache { at: store::now(), artists, releases: releases.clone(), seen_until: cached.seen_until });
    releases
}

/// How many releases arrived since the listener last opened Release Radar.
#[uniffi::export]
pub fn radar_unseen_count() -> u32 {
    let c = store::load_shared::<RadarCache>(NS_RADAR);
    c.releases.iter().filter(|r| r.first_seen > c.seen_until).count() as u32
}

#[uniffi::export]
pub fn radar_mark_seen() {
    let mut c: RadarCache = store::load(NS_RADAR);
    c.seen_until = store::now();
    store::save(NS_RADAR, &c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_listened_artists() {
        let a = |n: &str, s: u32, p: u32| RadarArtist { name: n.into(), songs: s, plays: p };
        let v = radar_pick_artists(&[a("Daft Punk", 10, 50), a("daft punk", 2, 0), a("Unknown Artist", 99, 99), a("Queen", 30, 0), a("Various Artists", 5, 5), a("Low", 1, 0)]);
        assert_eq!(v, vec!["Daft Punk".to_string(), "Queen".into(), "Low".into()]);
    }

    #[test]
    fn page_songs_dedupe() {
        let s = |id: &str| YtmSong { id: id.into(), title: id.into(), artist: "A".into(), album: None, duration: 1.0, thumbnail_url: None };
        let p = YtmPage {
            kind: "artist".into(),
            id: "x".into(),
            title: "X".into(),
            subtitle: String::new(),
            description: String::new(),
            thumbnail_url: None,
            sections: vec![
                YtmSection { title: "Top".into(), songs: vec![s("a"), s("b")], cards: vec![], more_browse_id: None, more_params: None },
                YtmSection { title: "More".into(), songs: vec![s("b"), s("c")], cards: vec![], more_browse_id: None, more_params: None },
            ],
        };
        assert_eq!(p.all_songs().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["a", "b", "c"]);
        let parsed: YtmSong = serde_json::from_str(r#"{"id":"v","title":"T","artist":"A","duration_seconds":227}"#).unwrap();
        assert_eq!(parsed.duration, 227.0);
    }
}
