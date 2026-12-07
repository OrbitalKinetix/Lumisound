//! SponsorBlock (2026-12-07): the crowd-sourced database of the parts of a
//! YouTube video that aren't the video (https://sponsor.ajay.app). For a
//! music app the big one is `music_offtopic`: the skit, talking or story
//! before and after the song in a music video. Downloads cut the chosen
//! parts out with yt-dlp's own `--sponsorblock-remove` (stream copy, no
//! re-encode); streams skip them in the app (`GET /api/sponsorblock`).
//!
//! Lookups are privacy-preserving: only the first 4 hex characters of the
//! video id's SHA-256 leave the server, and the answer (every video sharing
//! that prefix) is filtered here. Answers are cached for 6 hours (1 hour for
//! "nothing found"), so a playlist doesn't ask twice.

use crate::cache::TtlCache;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::LazyLock;
use std::time::Duration;

const API: &str = "https://sponsor.ajay.app/api/skipSegments";
const HIT_TTL: Duration = Duration::from_secs(6 * 3600);
const MISS_TTL: Duration = Duration::from_secs(3600);
/// A segment whose video length disagrees with ours by more than this was
/// timed against another cut of the video (re-upload, edit): ignored.
const DURATION_SLACK: f64 = 3.0;
/// Shorter than this isn't worth a jump.
const MIN_SEGMENT: f64 = 0.8;

/// Every category SponsorBlock has that a skip makes sense for.
pub const CATEGORIES: &[&str] = &["music_offtopic", "sponsor", "selfpromo", "interaction", "intro", "outro", "preview", "filler"];
/// What a download or stream drops when the app sends nothing.
pub const DEFAULT_CATEGORIES: &[&str] = &["music_offtopic", "sponsor", "selfpromo", "interaction"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Segment {
    pub start: f64,
    pub end: f64,
    pub category: String,
}

/// One "skip" segment as SponsorBlock has it, before the choice is applied.
#[derive(Clone, Debug, PartialEq)]
pub struct Raw {
    pub start: f64,
    pub end: f64,
    pub category: String,
    /// The video length it was timed against (0 = not recorded).
    pub video_duration: f64,
}

/// Per video, every category (the choice is applied per request).
static CACHE: LazyLock<TtlCache<String, Vec<Raw>>> = LazyLock::new(|| TtlCache::new(HIT_TTL, 4096));

/// The categories in a request's `sponsorblock` value: "off" / "none" / ""
/// = none, "default" = `DEFAULT_CATEGORIES`, otherwise a comma list of
/// known names (unknown ones dropped, order kept, no repeats).
pub fn parse_categories(raw: Option<&str>) -> Vec<String> {
    let Some(raw) = raw.map(str::trim) else { return Vec::new() };
    match raw.to_ascii_lowercase().as_str() {
        "" | "off" | "none" | "0" | "false" => Vec::new(),
        "default" | "on" | "1" | "true" => DEFAULT_CATEGORIES.iter().map(|c| c.to_string()).collect(),
        list => {
            let mut out: Vec<String> = Vec::new();
            for c in list.split(',').map(str::trim) {
                if CATEGORIES.contains(&c) && !out.iter().any(|o| o == c) {
                    out.push(c.to_string());
                }
            }
            out
        }
    }
}

/// YouTube ids are 11 characters of [A-Za-z0-9_-].
pub fn valid_video_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn hash_prefix(id: &str) -> String {
    hex::encode(Sha256::digest(id.as_bytes()))[..4].to_string()
}

/// This video's "skip" segments in one hash-prefix answer (the answer
/// holds every video sharing the prefix).
pub fn raw_from_answer(answer: &Value, id: &str) -> Vec<Raw> {
    let Some(video) = answer.as_array().and_then(|a| a.iter().find(|v| v["videoID"].as_str() == Some(id))) else { return Vec::new() };
    video["segments"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|s| s["actionType"].as_str().unwrap_or("skip") == "skip")
        .filter_map(|s| {
            let r = s["segment"].as_array()?;
            Some(Raw {
                start: r.first()?.as_f64()?.max(0.0),
                end: r.get(1)?.as_f64()?,
                category: s["category"].as_str()?.to_string(),
                video_duration: s["videoDuration"].as_f64().unwrap_or(0.0),
            })
        })
        .collect()
}

/// The segments to drop: the chosen categories only, checked against the
/// video's length (when known: one timed against another cut of the video
/// is wrong), clipped to it, sorted and merged where they touch or overlap.
pub fn select(raw: &[Raw], categories: &[String], duration: Option<f64>) -> Vec<Segment> {
    let ours = duration.filter(|d| *d > 0.0);
    let mut segs: Vec<Segment> = raw
        .iter()
        .filter(|s| categories.iter().any(|c| *c == s.category))
        .filter(|s| !matches!(ours, Some(d) if s.video_duration > 0.0 && (s.video_duration - d).abs() > DURATION_SLACK))
        .filter_map(|s| {
            let end = ours.map_or(s.end, |d| s.end.min(d));
            (end - s.start >= MIN_SEGMENT).then(|| Segment { start: s.start, end, category: s.category.clone() })
        })
        .collect();
    segs.sort_by(|a, b| a.start.total_cmp(&b.start));
    let mut merged: Vec<Segment> = Vec::new();
    for s in segs {
        match merged.last_mut() {
            Some(last) if s.start <= last.end + 0.2 => {
                if s.end > last.end {
                    last.end = s.end;
                }
            }
            _ => merged.push(s),
        }
    }
    merged
}

/// The video's length as SponsorBlock's submitters timed it (the most
/// common non-zero value), from the cached answer.
pub fn cached_video_duration(id: &str) -> Option<f64> {
    let raw = CACHE.get(&id.to_string())?;
    let mut lens: Vec<f64> = raw.iter().map(|r| r.video_duration).filter(|d| *d > 0.0).collect();
    lens.sort_by(f64::total_cmp);
    // Median: one stray submission doesn't move it.
    lens.get(lens.len() / 2).copied()
}

/// Replacing an existing file (a quality upgrade) must keep its timeline:
/// cut only when the existing file is the cut length (closer to the video
/// minus the parts than to the whole video). Unknown video length = don't.
pub fn existing_was_cut(existing: f64, video: Option<f64>, removed: f64) -> bool {
    match video {
        Some(v) if removed > 0.0 => (existing - (v - removed)).abs() + 0.5 < (existing - v).abs(),
        _ => false,
    }
}

/// Seconds the segments take out.
pub fn removed_secs(segs: &[Segment]) -> f64 {
    segs.iter().map(|s| s.end - s.start).sum()
}

/// The segments for one video (empty when there are none, the id isn't a
/// YouTube id, no categories were asked for, or SponsorBlock is down: a
/// lookup never holds up a download or a stream).
pub async fn segments(http: &reqwest::Client, id: &str, categories: &[String], duration: Option<f64>) -> Vec<Segment> {
    if categories.is_empty() || !valid_video_id(id) {
        return Vec::new();
    }
    let key = id.to_string();
    let raw = match CACHE.get(&key) {
        Some(r) => r,
        None => {
            let all = serde_json::to_string(CATEGORIES).unwrap_or_default();
            let url = format!("{API}/{}", hash_prefix(id));
            let r = http.get(&url).query(&[("categories", all.as_str()), ("actionTypes", "[\"skip\"]")]).timeout(Duration::from_secs(6)).send().await;
            let raw = match r {
                // 404 = nothing for any video with this prefix.
                Ok(resp) if resp.status().as_u16() == 404 => Vec::new(),
                Ok(resp) if resp.status().is_success() => match resp.json::<Value>().await {
                    Ok(answer) => raw_from_answer(&answer, id),
                    Err(e) => {
                        tracing::warn!("sponsorblock: unreadable answer for {id}: {e}");
                        return Vec::new();
                    }
                },
                Ok(resp) => {
                    tracing::warn!("sponsorblock: HTTP {} for {id}", resp.status());
                    return Vec::new();
                }
                Err(e) => {
                    tracing::warn!("sponsorblock: lookup failed for {id}: {e}");
                    return Vec::new();
                }
            };
            CACHE.set_ttl(key, raw.clone(), if raw.is_empty() { MISS_TTL } else { HIT_TTL });
            raw
        }
    };
    select(&raw, categories, duration)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cats(c: &[&str]) -> Vec<String> {
        c.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn categories_are_parsed() {
        assert!(parse_categories(None).is_empty());
        assert!(parse_categories(Some("off")).is_empty());
        assert_eq!(parse_categories(Some("default")), cats(DEFAULT_CATEGORIES));
        assert_eq!(parse_categories(Some("sponsor, music_offtopic,sponsor,bogus")), cats(&["sponsor", "music_offtopic"]));
    }

    #[test]
    fn upgrades_keep_the_timeline() {
        assert!(existing_was_cut(218.5, Some(252.2), 33.9));
        assert!(!existing_was_cut(252.0, Some(252.2), 33.9));
        assert!(!existing_was_cut(218.5, None, 33.9));
        assert!(!existing_was_cut(218.5, Some(252.2), 0.0));
    }

    #[test]
    fn video_ids() {
        assert!(valid_video_id("dQw4w9WgXcQ"));
        assert!(!valid_video_id("dQw4w9WgXc"));
        assert!(!valid_video_id("../../etc/p"));
        assert_eq!(hash_prefix("dQw4w9WgXcQ").len(), 4);
    }

    #[test]
    fn segments_are_filtered_checked_and_merged() {
        let answer = json!([
            {"videoID": "otherVideo1", "segments": [{"category": "sponsor", "actionType": "skip", "segment": [0.0, 30.0]}]},
            {"videoID": "abcdefghijk", "segments": [
                {"category": "music_offtopic", "actionType": "skip", "segment": [0.0, 12.5], "videoDuration": 240.2},
                {"category": "sponsor", "actionType": "skip", "segment": [12.4, 20.0], "videoDuration": 240.0},
                {"category": "intro", "actionType": "skip", "segment": [30.0, 40.0], "videoDuration": 240.0},
                {"category": "music_offtopic", "actionType": "skip", "segment": [225.0, 260.0], "videoDuration": 0},
                {"category": "selfpromo", "actionType": "mute", "segment": [100.0, 110.0]},
                {"category": "sponsor", "actionType": "skip", "segment": [50.0, 50.3]},
                {"category": "sponsor", "actionType": "skip", "segment": [60.0, 70.0], "videoDuration": 300.0}
            ]}
        ]);
        let raw = raw_from_answer(&answer, "abcdefghijk");
        assert_eq!(raw.len(), 6, "the mute segment is not a skip");
        let segs = select(&raw, &cats(DEFAULT_CATEGORIES), Some(240.0));
        assert_eq!(
            segs,
            vec![
                Segment { start: 0.0, end: 20.0, category: "music_offtopic".into() },
                Segment { start: 225.0, end: 240.0, category: "music_offtopic".into() },
            ],
            "merged, intro not chosen, tiny dropped, other-length timing dropped, clipped to the end"
        );
        assert!((removed_secs(&segs) - 35.0).abs() < 1e-9);
        assert!(raw_from_answer(&answer, "missing0000").is_empty());
        assert!(select(&raw, &[], None).is_empty());
        // One category alone keeps its own segment even where it overlapped another.
        assert_eq!(select(&raw, &cats(&["sponsor"]), Some(240.0)), vec![Segment { start: 12.4, end: 20.0, category: "sponsor".into() }]);
        // Length unknown: nothing is dropped for its timing.
        assert_eq!(select(&raw, &cats(&["sponsor"]), None).len(), 2);
    }
}
