//! Share Sheet downloads: the Share extension hands whatever was shared
//! (a link, or text with a link in it) to `share_inbox_add`, which writes
//! it to the App Group's inbox; the app drains the inbox when it opens and
//! queues the downloads in the Download Center. Links from YouTube (videos,
//! Shorts, YouTube Music, playlists), SoundCloud, Bandcamp and any other
//! site yt-dlp reads are understood.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(uniffi::Enum, Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkKind {
    /// One song / video.
    Track,
    /// A playlist or album (download every song).
    Playlist,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SharedLink {
    /// "youtube", "soundcloud", "bandcamp" or "web".
    pub source: String,
    /// Video id (YouTube) or the page URL.
    pub source_id: String,
    pub url: String,
    pub kind: LinkKind,
    /// Title the sharing app gave, if any.
    pub title: Option<String>,
    pub shared_at: f64,
}

fn first_url(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || c == '<' || c == '>' || c == '"')
        .find(|w| w.starts_with("http://") || w.starts_with("https://"))
        .map(|w| w.trim_end_matches(['.', ',', ')', ']', '!', '?', ';']).to_string())
}

fn youtube_id_ok(id: &str) -> bool {
    id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// What a shared link is (None when there's no usable link in `text`).
#[uniffi::export]
pub fn link_classify(text: String) -> Option<SharedLink> {
    let raw = first_url(&text)?;
    let u = url::Url::parse(&raw).ok()?;
    let host = u.host_str()?.to_lowercase();
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    let title = {
        let t = text.replace(&raw, " ");
        let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
        (!t.is_empty() && t.chars().count() <= 200).then_some(t)
    };
    let mk = |source: &str, source_id: String, kind: LinkKind| SharedLink { source: source.into(), source_id, url: raw.clone(), kind, title: title.clone(), shared_at: crate::store::now() };
    if host == "youtu.be" {
        let id = u.path().trim_matches('/').to_string();
        return youtube_id_ok(&id).then(|| mk("youtube", id, LinkKind::Track));
    }
    if host == "youtube.com" || host == "music.youtube.com" {
        let v = u.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.to_string());
        if let Some(v) = v.filter(|v| youtube_id_ok(v)) {
            return Some(mk("youtube", v, LinkKind::Track));
        }
        let mut seg = u.path_segments()?;
        let first = seg.next().unwrap_or("");
        if matches!(first, "shorts" | "embed" | "live") {
            let id = seg.next().unwrap_or("").to_string();
            return youtube_id_ok(&id).then(|| mk("youtube", id, LinkKind::Track));
        }
        if first == "playlist" || first == "browse" || u.query_pairs().any(|(k, _)| k == "list") {
            return Some(mk("youtube", raw.clone(), LinkKind::Playlist));
        }
        return None;
    }
    if host.ends_with("soundcloud.com") || host == "on.soundcloud.com" {
        let kind = if u.path().contains("/sets/") { LinkKind::Playlist } else { LinkKind::Track };
        return Some(mk("soundcloud", raw.clone(), kind));
    }
    if host.ends_with("bandcamp.com") {
        let kind = if u.path().starts_with("/album/") { LinkKind::Playlist } else { LinkKind::Track };
        return Some(mk("bandcamp", raw.clone(), kind));
    }
    if host.ends_with("spotify.com") || host.ends_with("music.apple.com") {
        // Handled by the app's own link import (matched to YouTube).
        return Some(mk("web", raw.clone(), if u.path().contains("/track/") || u.path().contains("/song/") { LinkKind::Track } else { LinkKind::Playlist }));
    }
    Some(mk("web", raw.clone(), LinkKind::Track))
}

fn inbox_dir(group_dir: &str) -> PathBuf {
    Path::new(group_dir).join("ShareInbox")
}

/// Called by the Share extension: keep what was shared for the app.
/// Returns false when there's no link in it.
#[uniffi::export]
pub fn share_inbox_add(group_dir: String, text: String) -> bool {
    let Some(link) = link_classify(text) else { return false };
    let dir = inbox_dir(&group_dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    let name = format!("{}-{}.json", (link.shared_at * 1000.0) as u64, &uuid::Uuid::new_v4().simple().to_string()[..8]);
    let tmp = dir.join(format!(".{name}"));
    let Ok(bytes) = serde_json::to_vec(&link) else { return false };
    std::fs::write(&tmp, bytes).is_ok() && std::fs::rename(&tmp, dir.join(name)).is_ok()
}

/// Everything shared since last time, oldest first; the inbox is emptied.
/// The Share extension (which doesn't carry the core) drops the raw shared
/// text as `<time>-<id>.txt`; those are classified here.
#[uniffi::export]
pub fn share_inbox_drain(group_dir: String) -> Vec<SharedLink> {
    let dir = inbox_dir(&group_dir);
    let Ok(rd) = std::fs::read_dir(&dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json" || e == "txt") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    files.sort();
    let mut out: Vec<SharedLink> = Vec::new();
    for f in files {
        let link = match std::fs::read(&f) {
            Ok(b) if f.extension().is_some_and(|e| e == "txt") => {
                let at = std::fs::metadata(&f).ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64());
                (b.len() <= 64 * 1024).then(|| String::from_utf8_lossy(&b).into_owned()).and_then(link_classify).map(|mut l| {
                    if let Some(at) = at {
                        l.shared_at = at;
                    }
                    l
                })
            }
            Ok(b) => serde_json::from_slice::<SharedLink>(&b).ok(),
            Err(_) => None,
        };
        if let Some(l) = link
            && !out.iter().any(|o| o.source == l.source && o.source_id == l.source_id)
        {
            out.push(l);
        }
        let _ = std::fs::remove_file(&f);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_links() {
        let c = |t: &str| link_classify(t.into());
        let y = c("Check this out https://youtu.be/dQw4w9WgXcQ?si=abc").unwrap();
        assert_eq!((y.source.as_str(), y.source_id.as_str(), y.kind), ("youtube", "dQw4w9WgXcQ", LinkKind::Track));
        assert_eq!(y.title.as_deref(), Some("Check this out"));
        assert_eq!(c("https://music.youtube.com/watch?v=JhulBGMA7G4&list=RD").unwrap().source_id, "JhulBGMA7G4");
        assert_eq!(c("https://www.youtube.com/shorts/abcdefghijk").unwrap().source_id, "abcdefghijk");
        assert_eq!(c("https://youtube.com/playlist?list=PLx").unwrap().kind, LinkKind::Playlist);
        assert_eq!(c("https://soundcloud.com/artist/sets/mix").unwrap().kind, LinkKind::Playlist);
        assert_eq!(c("https://artist.bandcamp.com/track/song").unwrap().source, "bandcamp");
        assert_eq!(c("https://audiomack.com/a/song/b").unwrap().source, "web");
        assert!(c("no link here").is_none());
        assert!(c("https://youtube.com/watch?v=short").is_none());
    }

    #[test]
    fn inbox_round_trip() {
        let dir = std::env::temp_dir().join(format!("lumi-share-{}", uuid::Uuid::new_v4()));
        let d = dir.to_string_lossy().to_string();
        assert!(share_inbox_add(d.clone(), "https://youtu.be/dQw4w9WgXcQ".into()));
        assert!(share_inbox_add(d.clone(), "https://soundcloud.com/a/b".into()));
        assert!(!share_inbox_add(d.clone(), "hello".into()));
        // What the Share extension writes: raw text, classified on drain.
        std::fs::write(dir.join("ShareInbox").join("9-a.txt"), "Listen https://artist.bandcamp.com/album/x").unwrap();
        std::fs::write(dir.join("ShareInbox").join("9-b.txt"), "https://youtu.be/dQw4w9WgXcQ again").unwrap();
        std::fs::write(dir.join("ShareInbox").join("9-c.txt"), "no link").unwrap();
        let v = share_inbox_drain(d.clone());
        assert_eq!(v.len(), 3, "{v:?}");
        assert_eq!(v.iter().filter(|l| l.source == "bandcamp").count(), 1);
        assert!(share_inbox_drain(d).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }
}
