//! Tracklist Import: a pasted list of songs (or the text Aria reads off a
//! screenshot) → matched songs → a playlist, with the ones you don't have
//! found on YouTube Music and downloaded.
//!
//! Lines are cleaned of numbering, timestamps and bullets, split into
//! artist and title ("Artist - Title", "Title by Artist", or a bare title),
//! and matched by spelling similarity (character pairs, so small typos and
//! "feat." differences still match). Both readings of an ambiguous line
//! ("Stand by Me") are tried.

use crate::versions::version_info;
use lumisound_media::chapters::{clean_song_line, split_artist_title};
use serde::Deserialize;
use std::collections::HashSet;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct TracklistLine {
    pub raw: String,
    pub artist: Option<String>,
    pub title: String,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct MatchSong {
    pub id: String,
    pub title: String,
    pub artist: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct TracklistMatch {
    pub line: TracklistLine,
    /// The library song it matched (None = not in the library).
    pub song_id: Option<String>,
    /// 0..1 how sure the match is.
    pub score: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct OnlineMatch {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub duration: f64,
    pub thumbnail_url: Option<String>,
    pub source: String,
    pub score: f64,
}

const THRESHOLD: f64 = 0.72;

/// The song lines of a pasted list (max 500), duplicates removed.
#[uniffi::export]
pub fn tracklist_parse(text: String) -> Vec<TracklistLine> {
    let mut seen = HashSet::new();
    text.lines()
        .filter_map(clean_song_line)
        .map(|l| {
            let (artist, title) = split_artist_title(&l);
            TracklistLine { raw: l, artist, title }
        })
        .filter(|t| seen.insert(format!("{}|{}", norm(t.artist.as_deref().unwrap_or("")), norm(&t.title))))
        .take(500)
        .collect()
}

fn norm(s: &str) -> String {
    let base = version_info(s.to_string(), String::new()).base;
    if base.is_empty() { s.to_lowercase() } else { base }
}

fn bigrams(s: &str) -> Vec<(char, char)> {
    let c: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).collect();
    c.windows(2).map(|w| (w[0], w[1])).collect()
}

/// Dice similarity of character pairs (0..1).
pub fn similarity(a: &str, b: &str) -> f64 {
    let (a, b) = (norm(a), norm(b));
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    if a == b {
        return 1.0;
    }
    let (x, y) = (bigrams(&a), bigrams(&b));
    if x.is_empty() || y.is_empty() {
        return 0.0;
    }
    let mut pool = y.clone();
    let mut hits = 0;
    for g in &x {
        if let Some(i) = pool.iter().position(|h| h == g) {
            pool.swap_remove(i);
            hits += 1;
        }
    }
    2.0 * hits as f64 / (x.len() + y.len()) as f64
}

fn artist_similarity(line_artist: &str, song_artist: &str) -> f64 {
    let s = similarity(line_artist, song_artist);
    // "Daft Punk" vs "Daft Punk, Pharrell Williams".
    let a = norm(line_artist);
    let b = norm(song_artist);
    if !a.is_empty() && (b.contains(&a) || a.contains(&b)) { s.max(0.9) } else { s }
}

/// Score of `song` for a line: best of the line's readings.
pub fn score_line(line: &TracklistLine, title: &str, artist: &str) -> f64 {
    let mut best = 0.0f64;
    let mut readings: Vec<(Option<&str>, &str)> = vec![(line.artist.as_deref(), line.title.as_str())];
    if let Some(a) = line.artist.as_deref() {
        readings.push((Some(line.title.as_str()), a));
        readings.push((None, line.raw.as_str()));
    }
    for (a, t) in readings {
        let ts = similarity(t, title);
        let s = match a {
            Some(a) => 0.7 * ts + 0.3 * artist_similarity(a, artist),
            // Title only: a bare title must match closely.
            None => {
                let combined = similarity(t, &format!("{artist} {title}")).max(ts);
                combined * 0.95
            }
        };
        best = best.max(s);
    }
    best
}

/// Match every line to the library (best song above the bar, each song
/// used once).
#[uniffi::export]
pub fn tracklist_match_library(lines: Vec<TracklistLine>, library: Vec<MatchSong>) -> Vec<TracklistMatch> {
    let mut used = HashSet::new();
    lines
        .into_iter()
        .map(|line| {
            let best = library
                .iter()
                .filter(|s| !used.contains(&s.id))
                .map(|s| (s, score_line(&line, &s.title, &s.artist)))
                .max_by(|a, b| a.1.total_cmp(&b.1));
            match best {
                Some((s, score)) if score >= THRESHOLD => {
                    used.insert(s.id.clone());
                    TracklistMatch { line, song_id: Some(s.id.clone()), score }
                }
                Some((_, score)) => TracklistMatch { line, song_id: None, score },
                None => TracklistMatch { line, song_id: None, score: 0.0 },
            }
        })
        .collect()
}

/// Find a line on YouTube Music (best result above the bar).
#[uniffi::export]
pub async fn tracklist_find_online(line: TracklistLine) -> Option<OnlineMatch> {
    let q = match &line.artist {
        Some(a) => format!("{a} {}", line.title),
        None => line.title.clone(),
    };
    let path = format!("/api/search?q={}&limit=5&source=ytmusic", urlencoding::encode(&q));
    let res = crate::on_rt(async move { crate::bridge::call("GET", &path, None, 20.0).await }).await;
    let Ok((200, body)) = res else { return None };
    #[derive(Deserialize)]
    struct Hit {
        id: String,
        title: String,
        #[serde(default)]
        artist: Option<String>,
        #[serde(default)]
        duration_seconds: Option<f64>,
        #[serde(default)]
        thumbnail_url: Option<String>,
        #[serde(default)]
        source: Option<String>,
    }
    let hits: Vec<Hit> = serde_json::from_slice(&body).ok()?;
    hits.into_iter()
        .map(|h| {
            let artist = h.artist.unwrap_or_default();
            let score = score_line(&line, &h.title, &artist);
            OnlineMatch { id: h.id, title: h.title, artist, duration: h.duration_seconds.unwrap_or(0.0), thumbnail_url: h.thumbnail_url, source: h.source.unwrap_or_else(|| "youtube".into()), score }
        })
        .filter(|m| m.score >= 0.6)
        .max_by(|a, b| a.score.total_cmp(&b.score))
}

/// Read the song list off a screenshot (Aria on the bridge). `image`: JPEG
/// or PNG bytes. Returns the text, one song per line.
#[uniffi::export]
pub async fn tracklist_read_image(image: Vec<u8>) -> Option<String> {
    if image.is_empty() || image.len() > 8 * 1024 * 1024 {
        return None;
    }
    let mime = if image.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else { "image/jpeg" };
    use base64::Engine;
    let body = serde_json::json!({"image": base64::engine::general_purpose::STANDARD.encode(&image), "mime": mime});
    let res = crate::on_rt(async move { crate::bridge::call("POST", "/api/tracklist/ocr", serde_json::to_vec(&body).ok(), 90.0).await }).await;
    let Ok((200, b)) = res else { return None };
    #[derive(Deserialize)]
    struct R {
        text: String,
    }
    serde_json::from_slice::<R>(&b).ok().map(|r| r.text).filter(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn song(id: &str, t: &str, a: &str) -> MatchSong {
        MatchSong { id: id.into(), title: t.into(), artist: a.into() }
    }

    #[test]
    fn parses_lists() {
        let l = tracklist_parse("My favourites:\n1. Daft Punk - One More Time\n2) Levitating by Dua Lipa\n\n3. Bohemian Rhapsody\n4. Daft Punk - One More Time (Official Video)".into());
        assert_eq!(l.len(), 3, "{l:?}");
        assert_eq!(l[0].artist.as_deref(), Some("Daft Punk"));
        assert_eq!(l[1].title, "Levitating");
        assert_eq!(l[2].artist, None);
    }

    #[test]
    fn similarity_handles_noise() {
        assert_eq!(similarity("One More Time", "one more time (Official Video)"), 1.0);
        assert!(similarity("Bohemian Rapsody", "Bohemian Rhapsody") > 0.85);
        assert!(similarity("Hello", "Goodbye") < 0.3);
    }

    #[test]
    fn matches_the_library() {
        let lib = vec![
            song("1", "One More Time", "Daft Punk"),
            song("2", "Levitating (feat. DaBaby)", "Dua Lipa, DaBaby"),
            song("3", "Bohemian Rhapsody", "Queen"),
            song("4", "Stand By Me", "Ben E. King"),
            song("5", "Time", "Pink Floyd"),
        ];
        let lines = tracklist_parse("Daft Punk - One More Time\nLevitating by Dua Lipa\nBohemian Rhapsody\nStand by Me\nSomething Else - Nobody".into());
        let m = tracklist_match_library(lines, lib);
        let ids: Vec<Option<&str>> = m.iter().map(|x| x.song_id.as_deref()).collect();
        assert_eq!(ids, vec![Some("1"), Some("2"), Some("3"), Some("4"), None], "{m:?}");
    }
}
