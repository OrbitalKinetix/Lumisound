//! Library filters: narrow the library by where songs came from, their
//! real quality, format, lock state, whether they're on the phone or only
//! in the cloud, never played, added recently and star rating — with the
//! count each chip would show. Header reads only, cached per path (call off
//! the main thread on a first pass over a big library).

use crate::lock::lms_badge;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{LazyLock, Mutex};

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum QualityTier {
    Premium,
    Lossless,
    High,
    Standard,
    Low,
    Unknown,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockFilter {
    Locked,
    Unlocked,
}

#[derive(uniffi::Enum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocationFilter {
    OnDevice,
    CloudOnly,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct LibFilterSong {
    pub id: String,
    /// Local file path (None for cloud-only / Apple Music songs).
    pub path: Option<String>,
    pub source_track_id: Option<String>,
    /// Apple Music library item.
    pub apple_music: bool,
    pub date_added: Option<f64>,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct LibFilter {
    /// Any of: "youtube", "soundcloud", "bandcamp", "web", "imported", "apple".
    pub sources: Vec<String>,
    pub qualities: Vec<QualityTier>,
    /// Any of the formats: "opus", "aac", "mp3", "flac", "alac", "wav", …
    pub formats: Vec<String>,
    pub lock: Option<LockFilter>,
    pub location: Option<LocationFilter>,
    pub never_played: bool,
    /// 0 = any.
    pub added_within_days: u32,
    /// 0 = any.
    pub min_rating: u8,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FacetCount {
    pub value: String,
    pub count: u32,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Default)]
pub struct LibFacets {
    pub sources: Vec<FacetCount>,
    pub qualities: Vec<FacetCount>,
    pub formats: Vec<FacetCount>,
    pub locked: u32,
    pub unlocked: u32,
    pub on_device: u32,
    pub cloud_only: u32,
    pub never_played: u32,
    pub added_this_week: u32,
    pub rated: u32,
}

#[derive(Clone)]
struct FileFacts {
    tier: QualityTier,
    format: String,
    locked: bool,
}

static FACTS: LazyLock<Mutex<HashMap<String, FileFacts>>> = LazyLock::new(Default::default);

fn ext_format(path: &str) -> String {
    let p = path.to_lowercase();
    let p = p.strip_suffix(".lms").unwrap_or(&p);
    match p.rsplit('.').next().unwrap_or("") {
        "m4a" | "mp4" | "aac" => "aac",
        "webm" | "opus" => "opus",
        "ogg" | "oga" => "vorbis",
        "aif" | "aiff" => "wav",
        x => x,
    }
    .to_string()
}

fn tier_for(kbps: u32, lossless: bool, premium: bool) -> QualityTier {
    if premium {
        QualityTier::Premium
    } else if lossless {
        QualityTier::Lossless
    } else if kbps >= 192 {
        QualityTier::High
    } else if kbps >= 120 {
        QualityTier::Standard
    } else if kbps > 0 {
        QualityTier::Low
    } else {
        QualityTier::Unknown
    }
}

fn facts(path: &str) -> FileFacts {
    if let Some(f) = FACTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(path) {
        return f.clone();
    }
    let b = lms_badge(path.to_string());
    let f = if b.version == 3 {
        FileFacts { tier: tier_for(b.bitrate_kbps, b.lossless, b.premium), format: b.codec.clone(), locked: true }
    } else {
        let format = ext_format(path);
        let lossless = matches!(format.as_str(), "flac" | "wav" | "alac");
        let kbps = if lossless { 0 } else { lumisound_media::tags::read_info(Path::new(path)).map(|i| i.bitrate_kbps).unwrap_or(0) };
        FileFacts { tier: tier_for(kbps, lossless, false), format, locked: b.version > 0 }
    };
    let mut m = FACTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if m.len() > 30_000 {
        m.clear();
    }
    m.insert(path.to_string(), f.clone());
    f
}

/// Forget cached facts for files that changed (conversion, upgrade).
#[uniffi::export]
pub fn libfilter_forget(paths: Vec<String>) {
    let mut m = FACTS.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    for p in paths {
        m.remove(&p);
    }
}

fn source_of(s: &LibFilterSong) -> &'static str {
    if s.apple_music {
        return "apple";
    }
    match s.source_track_id.as_deref().map(str::to_lowercase) {
        Some(x) if x.starts_with("youtube") => "youtube",
        Some(x) if x.starts_with("soundcloud") => "soundcloud",
        Some(x) if x.starts_with("bandcamp") => "bandcamp",
        Some(x) if x.starts_with("http") || x.starts_with("url") => "web",
        _ => "imported",
    }
}

struct Ctx {
    plays: HashSet<String>,
    now: f64,
}

fn ctx() -> Ctx {
    Ctx { plays: crate::stores::play_history_all().into_iter().filter(|r| r.play_count > 0).map(|r| r.song_id).collect(), now: crate::store::now() }
}

/// The ids of `songs` that pass every set part of `filter`, in order.
#[uniffi::export]
pub fn library_filter(songs: Vec<LibFilterSong>, filter: LibFilter) -> Vec<String> {
    let c = ctx();
    let ratings = if filter.min_rating > 0 { crate::extras::ratings_for(songs.iter().map(|s| s.id.clone()).collect()) } else { Vec::new() };
    let needs_file = !filter.qualities.is_empty() || !filter.formats.is_empty() || filter.lock.is_some();
    songs
        .iter()
        .enumerate()
        .filter(|(i, s)| {
            if !filter.sources.is_empty() && !filter.sources.iter().any(|x| x == source_of(s)) {
                return false;
            }
            if let Some(loc) = filter.location {
                let on = s.path.is_some() || s.apple_music;
                if (loc == LocationFilter::OnDevice) != on {
                    return false;
                }
            }
            if filter.never_played && c.plays.contains(&s.id) {
                return false;
            }
            if filter.added_within_days > 0 && s.date_added.is_none_or(|d| c.now - d > filter.added_within_days as f64 * 86400.0) {
                return false;
            }
            if filter.min_rating > 0 && ratings[*i] < filter.min_rating {
                return false;
            }
            if needs_file {
                let Some(p) = &s.path else { return false };
                let f = facts(p);
                if !filter.qualities.is_empty() && !filter.qualities.contains(&f.tier) {
                    return false;
                }
                if !filter.formats.is_empty() && !filter.formats.iter().any(|x| x.eq_ignore_ascii_case(&f.format)) {
                    return false;
                }
                if let Some(l) = filter.lock {
                    if (l == LockFilter::Locked) != f.locked {
                        return false;
                    }
                }
            }
            true
        })
        .map(|(_, s)| s.id.clone())
        .collect()
}

fn tier_name(t: QualityTier) -> &'static str {
    match t {
        QualityTier::Premium => "premium",
        QualityTier::Lossless => "lossless",
        QualityTier::High => "high",
        QualityTier::Standard => "standard",
        QualityTier::Low => "low",
        QualityTier::Unknown => "unknown",
    }
}

fn counts(m: HashMap<String, u32>) -> Vec<FacetCount> {
    let mut v: Vec<FacetCount> = m.into_iter().map(|(value, count)| FacetCount { value, count }).collect();
    v.sort_by(|a, b| b.count.cmp(&a.count).then(a.value.cmp(&b.value)));
    v
}

/// How many songs each chip would show.
#[uniffi::export]
pub fn library_facets(songs: Vec<LibFilterSong>) -> LibFacets {
    let c = ctx();
    let ratings = crate::extras::ratings_for(songs.iter().map(|s| s.id.clone()).collect());
    let mut f = LibFacets::default();
    let (mut src, mut q, mut fmt) = (HashMap::new(), HashMap::new(), HashMap::new());
    for (i, s) in songs.iter().enumerate() {
        *src.entry(source_of(s).to_string()).or_insert(0) += 1;
        if s.path.is_some() || s.apple_music {
            f.on_device += 1;
        } else {
            f.cloud_only += 1;
        }
        if !c.plays.contains(&s.id) {
            f.never_played += 1;
        }
        if s.date_added.is_some_and(|d| c.now - d <= 7.0 * 86400.0) {
            f.added_this_week += 1;
        }
        if ratings[i] > 0 {
            f.rated += 1;
        }
        if let Some(p) = &s.path {
            let x = facts(p);
            *q.entry(tier_name(x.tier).to_string()).or_insert(0) += 1;
            *fmt.entry(x.format.clone()).or_insert(0) += 1;
            if x.locked {
                f.locked += 1;
            } else {
                f.unlocked += 1;
            }
        }
    }
    f.sources = counts(src);
    f.qualities = counts(q);
    f.formats = counts(fmt);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(id: &str, path: Option<&str>, src: Option<&str>, added: Option<f64>) -> LibFilterSong {
        LibFilterSong { id: id.into(), path: path.map(str::to_string), source_track_id: src.map(str::to_string), apple_music: false, date_added: added }
    }

    #[test]
    fn filters_by_source_location_and_rating() {
        let (_g, _d) = crate::store::test_store();
        let now = crate::store::now();
        let songs = vec![
            s("a", Some("/nope/a.mp3"), Some("youtube:abc"), Some(now)),
            s("b", None, Some("soundcloud:x/y"), Some(now - 30.0 * 86400.0)),
            s("c", Some("/nope/c.flac"), None, None),
        ];
        let f = |filter: LibFilter| library_filter(songs.clone(), filter);
        assert_eq!(f(LibFilter { sources: vec!["youtube".into()], ..Default::default() }), vec!["a"]);
        assert_eq!(f(LibFilter { location: Some(LocationFilter::CloudOnly), ..Default::default() }), vec!["b"]);
        assert_eq!(f(LibFilter { added_within_days: 7, ..Default::default() }), vec!["a"]);
        assert_eq!(f(LibFilter { formats: vec!["flac".into()], ..Default::default() }), vec!["c"]);
        crate::extras::rating_set("c".into(), 4);
        assert_eq!(f(LibFilter { min_rating: 3, ..Default::default() }), vec!["c"]);
        assert_eq!(f(LibFilter { lock: Some(LockFilter::Unlocked), ..Default::default() }), vec!["a", "c"]);
        let facets = library_facets(songs);
        assert_eq!((facets.on_device, facets.cloud_only, facets.rated, facets.added_this_week), (2, 1, 1, 1));
        assert_eq!(facets.never_played, 3);
        assert!(facets.qualities.iter().any(|x| x.value == "lossless" && x.count == 1));
    }

    #[test]
    fn tiers() {
        assert_eq!(tier_for(256, false, true), QualityTier::Premium);
        assert_eq!(tier_for(0, true, false), QualityTier::Lossless);
        assert_eq!(tier_for(320, false, false), QualityTier::High);
        assert_eq!(tier_for(128, false, false), QualityTier::Standard);
        assert_eq!(tier_for(96, false, false), QualityTier::Low);
        assert_eq!(ext_format("/a/Song.m4a.lms"), "aac");
    }
}
