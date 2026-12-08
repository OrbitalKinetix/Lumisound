//! Batch tag editor: MusicBrainz suggestions for a song (through the
//! bridge, which paces requests the way MusicBrainz asks) and writing the
//! same fields to many songs at once. Only fields that are set are written;
//! everything else in each file is left as it was.

use crate::downloads::{TrackTags, tags_write};
use serde::Deserialize;

#[derive(uniffi::Record, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct TagSuggestion {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    pub album: Option<String>,
    pub year: Option<String>,
    pub track_number: Option<u32>,
    pub genre: Option<String>,
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub score: f64,
}

#[derive(Deserialize)]
struct Out {
    #[serde(default)]
    suggestions: Vec<TagSuggestion>,
}

/// Best matching official releases for this title/artist, best first.
#[uniffi::export]
pub async fn tag_suggestions(title: String, artist: String) -> Vec<TagSuggestion> {
    let title = title.trim().to_string();
    if title.is_empty() {
        return Vec::new();
    }
    let path = format!("/api/musicbrainz/lookup?title={}&artist={}", urlencoding::encode(&title), urlencoding::encode(artist.trim()));
    let res = crate::on_rt(async move { crate::bridge::call("GET", &path, None, 20.0).await }).await;
    match res {
        Ok((200, body)) => serde_json::from_slice::<Out>(&body).map(|o| o.suggestions).unwrap_or_default(),
        _ => Vec::new(),
    }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq, Default)]
pub struct TagBatchResult {
    pub written: u32,
    /// Files that couldn't be tagged, with the reason.
    pub failed: Vec<String>,
}

fn blank(s: &Option<String>) -> Option<String> {
    s.as_ref().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Write the set fields of `tags` to every file. Titles and track numbers
/// only make sense per song, so with more than one file they're skipped.
#[uniffi::export]
pub fn tags_write_batch(paths: Vec<String>, tags: TrackTags) -> TagBatchResult {
    let several = paths.len() > 1;
    let t = TrackTags {
        title: if several { None } else { blank(&tags.title) },
        artist: blank(&tags.artist),
        album: blank(&tags.album),
        genre: blank(&tags.genre),
        year: blank(&tags.year),
        track_number: if several { None } else { tags.track_number.filter(|n| *n > 0) },
        source_track_id: None,
        thumbnail_url: None,
    };
    let mut r = TagBatchResult::default();
    for p in paths {
        let name = std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.clone());
        if !crate::downloads::tags_can_write(p.clone()) {
            r.failed.push(format!("{name}: this format can't be tagged"));
            continue;
        }
        match tags_write(p, t.clone()) {
            Ok(()) => r.written += 1,
            Err(e) => r.failed.push(format!("{name}: {e}")),
        }
    }
    r
}

/// Set the cover art of every file (JPEG or PNG bytes).
#[uniffi::export]
pub fn tags_write_artwork(paths: Vec<String>, image: Vec<u8>) -> TagBatchResult {
    let mut r = TagBatchResult::default();
    if image.len() < 64 || image.len() > 20 * 1024 * 1024 {
        r.failed.push("That image can't be used".into());
        return r;
    }
    for p in paths {
        match lumisound_media::tags::write_artwork(std::path::Path::new(&p), &image) {
            Ok(()) => r.written += 1,
            Err(e) => r.failed.push(e),
        }
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn batch_skips_per_song_fields_and_reports_untaggable() {
        let d = std::env::temp_dir().join(format!("lumi-tagbatch-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("x.txt");
        std::fs::write(&p, b"not audio").unwrap();
        let r = tags_write_batch(vec![p.to_string_lossy().into(), "/nope/y.mp3".into()], TrackTags { album: Some("  A ".into()), ..Default::default() });
        assert_eq!(r.written, 0);
        assert_eq!(r.failed.len(), 2);
        let _ = std::fs::remove_dir_all(&d);
        let s: Out = serde_json::from_str(r#"{"suggestions":[{"title":"T","artist":"A","album":null,"year":"2001","track_number":3,"genre":null,"artwork_url":null,"score":98}]}"#).unwrap();
        assert_eq!(s.suggestions[0].track_number, Some(3));
        assert_eq!(blank(&Some("  ".into())), None);
    }
}
