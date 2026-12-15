//! SponsorBlock (2026-12-07): the parts of a YouTube video that aren't the
//! song (the skit before a music video, a sponsor read, "like and
//! subscribe"), from the crowd-sourced database at sponsor.ajay.app.
//!
//! * Downloads: the app sends `sponsorblock=<categories>` with every
//!   `/api/download` and relay request (`sponsorblock_param`); the bridge
//!   has yt-dlp cut those parts out of the file (`--sponsorblock-remove`,
//!   stream copy) and tags it `LUMISOUND_SPONSORBLOCK`.
//! * Streams: the file is YouTube's, uncut, so the player skips instead.
//!   `sponsorblock_track_started` + `sponsorblock_load` fetch the segments
//!   for the playing stream (bridge `/api/sponsorblock`, cached there and
//!   warmed with the queue's prefetch); the player's 0.5 s tick asks
//!   `sponsorblock_skip`.
//!   A part that was skipped and that the listener then went back into is
//!   left alone (they want to hear it).
//!
//! Settings: `sponsorblock_enabled` (default on) and
//! `sponsorblock_categories` (comma list; empty = the defaults), synced
//! with the other preferences. Swift reads them and passes them in.

use serde::Deserialize;
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SponsorCategory {
    /// SponsorBlock's name ("music_offtopic").
    pub key: String,
    pub title: String,
    pub detail: String,
    pub default_on: bool,
}

/// (key, title, detail, on by default). Order = how settings list them.
const CATALOGUE: &[(&str, &str, &str, bool)] = &[
    ("music_offtopic", "Non-music parts", "Talking, skits and story scenes before, during or after the song in a music video", true),
    ("sponsor", "Sponsors", "Paid promotions read in the video", true),
    ("selfpromo", "Self-promotion", "Merch, shout-outs and the artist's other channels", true),
    ("interaction", "Subscribe reminders", "\"Like and subscribe\", follow and comment requests", true),
    ("intro", "Intro cards", "Title cards and channel intros with no song in them", false),
    ("outro", "End screens", "End cards and credits after the song is over", false),
    ("preview", "Previews and recaps", "Teasers for what's coming and recaps of what's been", false),
    ("filler", "Filler", "Tangents and jokes that aren't the song (more aggressive)", false),
];

/// Presets the compact settings screens offer (key, title).
const PRESETS: &[(&str, &str)] = &[("music", "Non-music parts only"), ("standard", "Recommended"), ("everything", "Everything")];

fn preset_keys(preset: &str) -> Vec<&'static str> {
    match preset {
        "music" => vec!["music_offtopic"],
        "everything" => CATALOGUE.iter().map(|c| c.0).collect(),
        _ => CATALOGUE.iter().filter(|c| c.3).map(|c| c.0).collect(),
    }
}

/// Every category, for the settings list.
#[uniffi::export]
pub fn sponsorblock_catalogue() -> Vec<SponsorCategory> {
    CATALOGUE.iter().map(|(k, t, d, on)| SponsorCategory { key: k.to_string(), title: t.to_string(), detail: d.to_string(), default_on: *on }).collect()
}

/// The chosen categories in catalogue order: known names only, no repeats;
/// an empty or unreadable setting means the defaults.
pub fn chosen(categories: &str) -> Vec<&'static str> {
    let picked: HashSet<&str> = categories.split(',').map(str::trim).filter(|c| !c.is_empty()).collect();
    let out: Vec<&'static str> = CATALOGUE.iter().map(|c| c.0).filter(|k| picked.contains(k)).collect();
    if out.is_empty() { preset_keys("standard") } else { out }
}

/// The `sponsorblock` value for a bridge download request, or None when
/// SponsorBlock is off (the parameter is then left out).
#[uniffi::export]
pub fn sponsorblock_param(enabled: bool, categories: String) -> Option<String> {
    enabled.then(|| chosen(&categories).join(","))
}

/// Turns one category on or off and returns the new setting value.
#[uniffi::export]
pub fn sponsorblock_toggle(categories: String, key: String, on: bool) -> String {
    let mut set: Vec<&'static str> = chosen(&categories);
    if on {
        if let Some(k) = CATALOGUE.iter().map(|c| c.0).find(|k| *k == key) {
            set.push(k);
        }
    } else {
        set.retain(|k| *k != key);
    }
    let picked: HashSet<&str> = set.into_iter().collect();
    let ordered: Vec<&str> = CATALOGUE.iter().map(|c| c.0).filter(|k| picked.contains(k)).collect();
    // Turning the last one off keeps "Non-music parts" (use the switch to
    // turn SponsorBlock off), so the setting never reads as "defaults".
    if ordered.is_empty() { "music_offtopic".into() } else { ordered.join(",") }
}

/// Which preset the setting matches ("music", "standard", "everything"),
/// or "custom".
#[uniffi::export]
pub fn sponsorblock_preset_of(categories: String) -> String {
    let c = chosen(&categories);
    PRESETS.iter().map(|p| p.0).find(|p| preset_keys(p) == c).unwrap_or("custom").to_string()
}

/// The setting value for a preset.
#[uniffi::export]
pub fn sponsorblock_preset_categories(preset: String) -> String {
    preset_keys(&preset).join(",")
}

/// One line for settings rows ("Non-music parts, Sponsors +2").
#[uniffi::export]
pub fn sponsorblock_summary(enabled: bool, categories: String) -> String {
    if !enabled {
        return "Off".into();
    }
    let c = chosen(&categories);
    let titles: Vec<&str> = c.iter().filter_map(|k| CATALOGUE.iter().find(|x| x.0 == *k).map(|x| x.1)).collect();
    match titles.len() {
        0 => "Off".into(),
        1 | 2 => titles.join(", "),
        n => format!("{}, {} +{}", titles[0], titles[1], n - 2),
    }
}

// ---- skipping in streams --------------------------------------------------------------------

#[derive(Deserialize, Clone, Debug, PartialEq)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub category: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct SponsorSkip {
    /// Where to continue (seconds).
    pub to: f64,
    /// The part runs to the end of the track: go to the next track instead.
    pub end_of_track: bool,
    pub category: String,
    /// For a short notice ("Skipped non-music part").
    pub label: String,
}

#[derive(Default)]
struct Playing {
    video: String,
    segments: Vec<Segment>,
    /// Segments already skipped once: going back into one plays it.
    skipped: HashSet<usize>,
}

static PLAYING: LazyLock<Mutex<Playing>> = LazyLock::new(Default::default);

/// The YouTube video id a stream URL plays (`/api/stream/proxy?…&id=…&
/// source=youtube`), or None for anything else (downloaded files: those
/// are already cut, or were downloaded before and play as they are).
#[uniffi::export]
pub fn sponsorblock_video_for_url(url: String) -> Option<String> {
    let u = url::Url::parse(&url).ok()?;
    if !matches!(u.scheme(), "http" | "https") || (!u.path().ends_with("/api/stream/proxy") && !u.path().ends_with("/api/stream")) {
        return None;
    }
    let (mut id, mut source) = (None, None);
    for (k, v) in u.query_pairs() {
        match k.as_ref() {
            "id" => id = Some(v.into_owned()),
            "source" => source = Some(v.into_owned()),
            _ => {}
        }
    }
    let id = id?;
    let valid = id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    (source.as_deref().unwrap_or("youtube") == "youtube" && valid).then_some(id)
}

fn install(video: &str, segments: Vec<Segment>) {
    let mut p = PLAYING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // Only for the track still playing (a quick skip may have moved on).
    if p.video == video {
        p.segments = segments;
        p.skipped.clear();
    }
}

/// A track started (call on the main thread, before anything else about
/// it): forgets the last one's segments and returns the YouTube video to
/// load (`sponsorblock_load`) when it's a stream and SponsorBlock is on.
#[uniffi::export]
pub fn sponsorblock_track_started(url: String, enabled: bool) -> Option<String> {
    let video = if enabled { sponsorblock_video_for_url(url) } else { None };
    *PLAYING.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Playing { video: video.clone().unwrap_or_default(), ..Default::default() };
    video
}

/// Loads the parts to skip for `video` (bridge `/api/sponsorblock`) and
/// installs them if it's still the playing track. Returns how many.
#[uniffi::export]
pub async fn sponsorblock_load(video: String, duration: f64, categories: String) -> u32 {
    let cats = chosen(&categories).join(",");
    let dur = if duration.is_finite() && duration > 0.0 { format!("&duration={duration:.1}") } else { String::new() };
    let path = format!("/api/sponsorblock?id={}&categories={}{dur}", urlencoding::encode(&video), urlencoding::encode(&cats));
    let segments = crate::on_rt(async move {
        let Ok((200, body)) = crate::bridge::call("GET", &path, None, 8.0).await else { return Vec::new() };
        #[derive(Deserialize)]
        struct R {
            segments: Vec<Segment>,
        }
        serde_json::from_slice::<R>(&body).map(|r| r.segments).unwrap_or_default()
    })
    .await;
    let n = segments.len() as u32;
    if n > 0 {
        crate::logger::logger_breadcrumb(format!("SponsorBlock: {n} part(s) to skip in {video}"));
    }
    install(&video, segments);
    n
}

fn label(category: &str) -> String {
    match category {
        "music_offtopic" => "Skipped a non-music part".into(),
        "sponsor" => "Skipped a sponsor".into(),
        "selfpromo" => "Skipped self-promotion".into(),
        "interaction" => "Skipped a subscribe reminder".into(),
        "intro" => "Skipped the intro".into(),
        "outro" => "Skipped the end screen".into(),
        "preview" => "Skipped a preview".into(),
        _ => "Skipped a part".into(),
    }
}

fn plan(p: &mut Playing, position: f64, duration: f64) -> Option<SponsorSkip> {
    if !position.is_finite() {
        return None;
    }
    // Inside a part, not in its last half second (a jump would be pointless).
    let i = p.segments.iter().position(|s| position >= s.start - 0.05 && position < s.end - 0.5)?;
    if !p.skipped.insert(i) {
        return None;
    }
    let s = &p.segments[i];
    let end_of_track = duration.is_finite() && duration > 0.0 && s.end >= duration - 1.0;
    Some(SponsorSkip { to: s.end, end_of_track, category: s.category.clone(), label: label(&s.category) })
}

/// Called with the player's position on every tick of a stream: where to
/// jump when it's inside a part to skip (once per part per play).
#[uniffi::export]
pub fn sponsorblock_skip(url: String, position: f64, duration: f64) -> Option<SponsorSkip> {
    let video = sponsorblock_video_for_url(url)?;
    let mut p = PLAYING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if p.video != video {
        return None;
    }
    plan(&mut p, position, duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories_and_presets() {
        assert_eq!(sponsorblock_param(false, "sponsor".into()), None);
        assert_eq!(sponsorblock_param(true, "".into()).unwrap(), "music_offtopic,sponsor,selfpromo,interaction");
        assert_eq!(sponsorblock_param(true, "filler, sponsor,bogus,sponsor".into()).unwrap(), "sponsor,filler");
        assert_eq!(sponsorblock_preset_of("".into()), "standard");
        assert_eq!(sponsorblock_preset_of("music_offtopic".into()), "music");
        assert_eq!(sponsorblock_preset_of(sponsorblock_preset_categories("everything".into())), "everything");
        assert_eq!(sponsorblock_preset_of("sponsor".into()), "custom");
        assert_eq!(sponsorblock_toggle("".into(), "intro".into(), true), "music_offtopic,sponsor,selfpromo,interaction,intro");
        assert_eq!(sponsorblock_toggle("sponsor".into(), "sponsor".into(), false), "music_offtopic");
        assert_eq!(sponsorblock_summary(true, "music_offtopic".into()), "Non-music parts");
        assert_eq!(sponsorblock_summary(true, "".into()), "Non-music parts, Sponsors +2");
        assert_eq!(sponsorblock_summary(false, "".into()), "Off");
        assert_eq!(sponsorblock_catalogue().len(), 8);
    }

    #[test]
    fn stream_urls() {
        let u = "https://bridge.example/api/stream/proxy?id=9bZkp7q19f0&source=youtube&format=m4a&ticket=x";
        assert_eq!(sponsorblock_video_for_url(u.into()).as_deref(), Some("9bZkp7q19f0"));
        assert_eq!(sponsorblock_video_for_url("https://b.example/api/stream/proxy?id=123&source=soundcloud".into()), None);
        assert_eq!(sponsorblock_video_for_url("file:///var/mobile/Song.opus".into()), None);
        assert_eq!(sponsorblock_video_for_url("https://b.example/api/download?id=9bZkp7q19f0".into()), None);
    }

    #[test]
    fn a_new_track_forgets_the_last() {
        let (_g, _d) = crate::store::test_store();
        let u = "https://b.example/api/stream/proxy?id=9bZkp7q19f0&source=youtube".to_string();
        assert_eq!(sponsorblock_track_started(u.clone(), true).as_deref(), Some("9bZkp7q19f0"));
        install("9bZkp7q19f0", vec![Segment { start: 0.0, end: 4.0, category: "music_offtopic".into() }]);
        assert_eq!(sponsorblock_skip(u.clone(), 0.5, 252.0).map(|s| s.to), Some(4.0));
        // Off, or another track: nothing installed, nothing skipped.
        assert_eq!(sponsorblock_track_started(u.clone(), false), None);
        install("9bZkp7q19f0", vec![Segment { start: 0.0, end: 4.0, category: "music_offtopic".into() }]);
        assert_eq!(sponsorblock_skip(u, 0.5, 252.0), None, "a late answer for a track no longer playing is dropped");
    }

    #[test]
    fn skips_each_part_once() {
        let seg = |s: f64, e: f64, c: &str| Segment { start: s, end: e, category: c.into() };
        let mut p = Playing { video: "v".into(), segments: vec![seg(0.0, 4.0, "music_offtopic"), seg(100.0, 110.0, "sponsor"), seg(222.3, 252.2, "music_offtopic")], skipped: HashSet::new() };
        let first = plan(&mut p, 0.0, 252.2).unwrap();
        assert_eq!((first.to, first.end_of_track), (4.0, false));
        assert_eq!(first.label, "Skipped a non-music part");
        assert!(plan(&mut p, 50.0, 252.2).is_none());
        assert_eq!(plan(&mut p, 100.4, 252.2).unwrap().to, 110.0);
        assert!(plan(&mut p, 109.8, 252.2).is_none(), "the last half second isn't worth a jump");
        // Went back into it: plays.
        assert!(plan(&mut p, 101.0, 252.2).is_none());
        let end = plan(&mut p, 222.5, 252.2).unwrap();
        assert!(end.end_of_track);
    }
}
