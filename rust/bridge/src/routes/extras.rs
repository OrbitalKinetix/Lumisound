//! Endpoints behind the 2026-12 feature set: Hook Preview for streams
//! (YouTube's "most replayed" heatmap), Mix Chapters (the video's chapters
//! or the timestamps in its description), lyrics translation +
//! romanization, reading a tracklist from a screenshot, and MusicBrainz
//! tag suggestions for the batch tag editor.

use crate::auth::{ApiKey, User, account_token_user_id};
use crate::cache::TtlCache;
use crate::error::{ApiResult, AppError};
use crate::extract::{J, Q, invalid};
use crate::state::AppState;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/hook", get(hook))
        .route("/api/chapters", get(chapters))
        .route("/api/lyrics/translate", post(translate))
        .route("/api/tracklist/ocr", post(tracklist_ocr))
        .route("/api/musicbrainz/lookup", get(musicbrainz))
}

const PREVIEW: f64 = 15.0;

/// The bits of `yt-dlp --dump-json` these use, per video (one process for
/// both hook and chapters; a day in memory).
#[derive(Clone)]
struct VideoFacts {
    duration: f64,
    heatmap: Vec<(f64, f64, f64)>,
    chapters: Vec<(f64, String)>,
    description: String,
}

static FACTS: LazyLock<TtlCache<String, VideoFacts>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(24 * 3600), 4000));

fn video_id_ok(id: &str) -> bool {
    id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

async fn facts(st: &AppState, headers: &HeaderMap, id: &str) -> ApiResult<VideoFacts> {
    if !video_id_ok(id) {
        return Err(invalid("id", "Not a YouTube video id"));
    }
    if let Some(f) = FACTS.get(&id.to_string()) {
        return Ok(f);
    }
    let user = account_token_user_id(st, headers);
    let mut args: Vec<String> = vec!["--dump-json".into(), "--no-playlist".into(), "--skip-download".into()];
    args.extend(st.ytdlp.cookie_args(user.as_deref(), false).await);
    args.push(format!("https://www.youtube.com/watch?v={id}"));
    let entries = st.ytdlp.run_json(&args, Duration::from_secs(25)).await.map_err(|_| AppError::new(504, "YouTube didn't answer in time"))?;
    let e = entries.first().ok_or_else(|| AppError::not_found("Video not found"))?;
    let f = VideoFacts {
        duration: e["duration"].as_f64().unwrap_or(0.0),
        heatmap: e["heatmap"]
            .as_array()
            .map(|a| a.iter().filter_map(|h| Some((h["start_time"].as_f64()?, h["end_time"].as_f64()?, h["value"].as_f64()?))).collect())
            .unwrap_or_default(),
        chapters: e["chapters"]
            .as_array()
            .map(|a| a.iter().filter_map(|c| Some((c["start_time"].as_f64()?, c["title"].as_str()?.trim().to_string()))).filter(|(_, t)| !t.is_empty()).collect())
            .unwrap_or_default(),
        description: e["description"].as_str().unwrap_or("").chars().take(20_000).collect(),
    };
    FACTS.set(id.to_string(), f.clone());
    Ok(f)
}

/// The 15 s window listeners replay most, leaving out the intro and the
/// end. (start, confidence) — None without a heatmap.
pub fn peak_window(heat: &[(f64, f64, f64)], duration: f64) -> Option<(f64, f64)> {
    if heat.len() < 10 || duration < 40.0 {
        return None;
    }
    let max = heat.iter().map(|h| h.2).fold(0.0f64, f64::max);
    if max <= 0.0 {
        return None;
    }
    let mut best: Option<(f64, f64)> = None;
    for &(s, _, _) in heat {
        if s < duration * 0.08 || s + PREVIEW > duration * 0.95 {
            continue;
        }
        let (mut sum, mut len) = (0.0, 0.0);
        for &(a, b, v) in heat {
            let o = (b.min(s + PREVIEW) - a.max(s)).max(0.0);
            sum += v * o;
            len += o;
        }
        if len <= 0.0 {
            continue;
        }
        let avg = sum / len;
        if best.is_none_or(|(_, b)| avg > b) {
            best = Some((s, avg));
        }
    }
    best.map(|(s, v)| (s, (v / max).clamp(0.0, 1.0)))
}

#[derive(Deserialize)]
struct IdQ {
    id: Option<String>,
    duration: Option<f64>,
}

async fn hook(State(st): State<AppState>, _k: ApiKey, headers: HeaderMap, Q(q): Q<IdQ>) -> ApiResult<Json<Value>> {
    let id = q.id.ok_or_else(|| invalid("id", "Field required"))?;
    let f = facts(&st, &headers, &id).await?;
    let dur = if f.duration > 0.0 { f.duration } else { q.duration.unwrap_or(0.0) };
    let (start, confidence) = peak_window(&f.heatmap, dur).unwrap_or_else(|| ((dur * 0.33).min((dur - PREVIEW).max(0.0)), 0.0));
    Ok(Json(json!({"start": start, "end": (start + PREVIEW).min(dur.max(start + 1.0)), "confidence": confidence})))
}

async fn chapters(State(st): State<AppState>, _k: ApiKey, headers: HeaderMap, Q(q): Q<IdQ>) -> ApiResult<Json<Value>> {
    let id = q.id.ok_or_else(|| invalid("id", "Field required"))?;
    let f = facts(&st, &headers, &id).await?;
    let dur = if f.duration > 0.0 { f.duration } else { q.duration.unwrap_or(0.0) };
    let list: Vec<Value> = if f.chapters.len() >= 2 {
        f.chapters.iter().map(|(s, t)| json!({"start": s, "title": t})).collect()
    } else {
        lumisound_media::chapters::parse_chapters(&f.description, dur).into_iter().map(|c| json!({"start": c.start, "title": c.title})).collect()
    };
    Ok(Json(json!({"chapters": list})))
}

#[derive(Deserialize)]
struct TranslateIn {
    lines: Vec<String>,
    language: Option<String>,
    #[serde(default = "yes")]
    translate: bool,
}

fn yes() -> bool {
    true
}

static TRANSLATIONS: LazyLock<TtlCache<String, Value>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(7 * 24 * 3600), 2000));

/// Lyrics in another language: a line-by-line translation and, for
/// non-Latin scripts the app can't romanize itself (Chinese), a romanized
/// reading. Lines stay aligned with the input (synced lyrics keep timing).
async fn translate(State(st): State<AppState>, u: User, J(b): J<TranslateIn>) -> ApiResult<Json<Value>> {
    if b.lines.is_empty() || b.lines.len() > 400 || b.lines.iter().map(|l| l.len()).sum::<usize>() > 40_000 {
        return Err(AppError::bad_request("Between 1 and 400 lines of lyrics"));
    }
    if !st.rate_allow(&format!("lyrics-translate:{}", u.id), 30, Duration::from_secs(3600)) {
        return Err(AppError::new(429, "Too many translations this hour"));
    }
    let lang = b.language.as_deref().map(str::trim).filter(|l| !l.is_empty() && l.len() <= 40).unwrap_or("English").to_string();
    let key = {
        use sha2::Digest as _;
        let mut h = sha2::Sha256::new();
        h.update(lang.as_bytes());
        h.update([b.translate as u8]);
        for l in &b.lines {
            h.update(l.as_bytes());
            h.update([0]);
        }
        hex::encode(h.finalize())
    };
    if let Some(v) = TRANSLATIONS.get(&key) {
        return Ok(Json(v));
    }
    let system = format!(
        "You translate song lyrics. You get a JSON array of lyric lines. Return exactly one output line per input line, in the same order. \
         `translated`: each line translated into {lang}, natural and singable, keeping slang and tone; an empty or instrumental line stays empty; a line already in {lang} is copied. \
         `romanized`: each line in Latin letters as it is pronounced (Pinyin with tone marks for Mandarin, Jyutping for Cantonese, Hepburn for Japanese, Revised Romanization for Korean); a line already in Latin letters is copied. {}",
        if b.translate { "" } else { "Leave `translated` as copies of the input." }
    );
    let schema = json!({"type": "object", "properties": {
        "translated": {"type": "array", "items": {"type": "string"}},
        "romanized": {"type": "array", "items": {"type": "string"}}
    }, "required": ["translated", "romanized"]});
    let parts = vec![json!({"text": serde_json::to_string(&b.lines).unwrap_or_default()})];
    let text = st.gemini_raw(&crate::gemini::model(), &system, parts, &schema, Duration::from_secs(90)).await.map_err(|_| AppError::new(503, "Translation is unavailable right now"))?;
    let v: Value = serde_json::from_str(&text).map_err(|_| AppError::new(502, "Translation came back unreadable"))?;
    let fit = |k: &str| -> Vec<String> {
        let mut a: Vec<String> = v[k].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect()).unwrap_or_default();
        a.resize(b.lines.len(), String::new());
        a
    };
    let out = json!({"translated": fit("translated"), "romanized": fit("romanized"), "language": lang});
    TRANSLATIONS.set(key, out.clone());
    Ok(Json(out))
}

#[derive(Deserialize)]
struct OcrIn {
    image: String,
    mime: Option<String>,
}

/// Read the song list out of a screenshot (a playlist, a festival lineup,
/// a tracklist post): one "Artist - Title" per line.
async fn tracklist_ocr(State(st): State<AppState>, u: User, J(b): J<OcrIn>) -> ApiResult<Json<Value>> {
    if b.image.len() > 14 * 1024 * 1024 {
        return Err(AppError::new(413, "Screenshot too large"));
    }
    let bytes = base64::engine::general_purpose::STANDARD.decode(b.image.as_bytes()).map_err(|_| invalid("image", "Not base64"))?;
    let mime = match b.mime.as_deref() {
        Some(m @ ("image/png" | "image/jpeg" | "image/heic" | "image/webp")) => m.to_string(),
        _ if bytes.starts_with(&[0x89, b'P', b'N', b'G']) => "image/png".into(),
        _ => "image/jpeg".into(),
    };
    if !st.rate_allow(&format!("tracklist-ocr:{}", u.id), 20, Duration::from_secs(3600)) {
        return Err(AppError::new(429, "Too many screenshots this hour"));
    }
    let system = "You read song lists from screenshots of music apps, playlists, setlists and tracklist posts. \
                  Return every song in the order shown as one line \"Artist - Title\" (just the title when no artist is shown). \
                  Leave out headings, durations, play counts, buttons and anything that isn't a song.";
    let schema = json!({"type": "object", "properties": {"songs": {"type": "array", "items": {"type": "string"}}}, "required": ["songs"]});
    let parts = vec![json!({"text": "Songs in this screenshot:"}), json!({"inlineData": {"mimeType": mime, "data": b.image}})];
    let text = st.gemini_raw(&crate::gemini::model(), system, parts, &schema, Duration::from_secs(90)).await.map_err(|_| AppError::new(503, "Reading screenshots is unavailable right now"))?;
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    let songs: Vec<String> = v["songs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).take(500).collect()).unwrap_or_default();
    Ok(Json(json!({"text": songs.join("\n")})))
}

#[derive(Deserialize)]
struct MbQ {
    title: Option<String>,
    artist: Option<String>,
}

static MB_CACHE: LazyLock<TtlCache<String, Value>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(7 * 24 * 3600), 5000));
/// MusicBrainz allows one request a second per client.
static MB_PACE: LazyLock<tokio::sync::Mutex<std::time::Instant>> = LazyLock::new(|| tokio::sync::Mutex::new(std::time::Instant::now() - Duration::from_secs(2)));

/// Tag suggestions from MusicBrainz: the official title, credited artist,
/// album, year and track number of the best matching recordings.
async fn musicbrainz(State(st): State<AppState>, u: User, Q(q): Q<MbQ>) -> ApiResult<Json<Value>> {
    let title = q.title.as_deref().map(str::trim).filter(|t| !t.is_empty()).ok_or_else(|| invalid("title", "Field required"))?;
    let artist = q.artist.as_deref().map(str::trim).unwrap_or("");
    if !st.rate_allow(&format!("musicbrainz:{}", u.id), 300, Duration::from_secs(3600)) {
        return Err(AppError::new(429, "Too many lookups this hour"));
    }
    let key = format!("{}|{}", title.to_lowercase(), artist.to_lowercase());
    if let Some(v) = MB_CACHE.get(&key) {
        return Ok(Json(v));
    }
    let esc = |s: &str| s.chars().filter(|c| !"+-&|!(){}[]^\"~*?:\\/".contains(*c)).collect::<String>();
    let mut query = format!("recording:\"{}\"", esc(title));
    if !artist.is_empty() && artist != "Unknown Artist" {
        query.push_str(&format!(" AND artist:\"{}\"", esc(artist)));
    }
    {
        let mut last = MB_PACE.lock().await;
        let wait = Duration::from_millis(1100).saturating_sub(last.elapsed());
        tokio::time::sleep(wait).await;
        *last = std::time::Instant::now();
    }
    let r = st
        .http
        .get("https://musicbrainz.org/ws/2/recording")
        .query(&[("query", query.as_str()), ("fmt", "json"), ("limit", "8")])
        .header("User-Agent", "LumisoundBridge/1.0")
        .timeout(Duration::from_secs(12))
        .send()
        .await
        .map_err(|_| AppError::new(503, "MusicBrainz didn't answer"))?;
    if !r.status().is_success() {
        return Err(AppError::new(503, "MusicBrainz is busy, try again in a moment"));
    }
    let v: Value = r.json().await.unwrap_or_default();
    let out = json!({"suggestions": mb_suggestions(&v)});
    MB_CACHE.set(key, out.clone());
    Ok(Json(out))
}

/// Recording search results → suggestions, best first, one per album.
pub fn mb_suggestions(v: &Value) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for rec in v["recordings"].as_array().into_iter().flatten() {
        let score = rec["score"].as_f64().unwrap_or(0.0);
        if score < 70.0 {
            continue;
        }
        let artist: String = rec["artist-credit"].as_array().map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect()).unwrap_or_default();
        let title = rec["title"].as_str().unwrap_or("").to_string();
        // Prefer official albums, then singles, earliest first.
        let mut releases: Vec<&Value> = rec["releases"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
        releases.sort_by_key(|r| {
            let kind = r["release-group"]["primary-type"].as_str().unwrap_or("");
            let official = r["status"].as_str() == Some("Official");
            let comp = r["release-group"]["secondary-types"].as_array().is_some_and(|s| s.iter().any(|x| x == "Compilation"));
            (!official, comp, kind != "Album", r["date"].as_str().unwrap_or("9999").to_string())
        });
        let rel = releases.first();
        let album = rel.and_then(|r| r["title"].as_str()).map(str::to_string);
        let year = rel.and_then(|r| r["date"].as_str()).and_then(|d| d.get(..4)).map(str::to_string);
        let track = rel.and_then(|r| r["media"][0]["track"][0]["number"].as_str()).and_then(|n| n.parse::<u32>().ok());
        let release_id = rel.and_then(|r| r["id"].as_str());
        let dedupe = format!("{}|{}|{}", title.to_lowercase(), artist.to_lowercase(), album.clone().unwrap_or_default().to_lowercase());
        if !seen.insert(dedupe) {
            continue;
        }
        out.push(json!({
            "title": title,
            "artist": artist,
            "album": album,
            "year": year,
            "track_number": track,
            "genre": rec["tags"].as_array().and_then(|t| t.iter().max_by_key(|x| x["count"].as_i64().unwrap_or(0))).and_then(|t| t["name"].as_str()),
            "artwork_url": release_id.map(|id| format!("https://coverartarchive.org/release/{id}/front-500")),
            "score": score,
        }));
        if out.len() >= 5 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_most_replayed_window() {
        // 200 s song, 2 s buckets, a bump at 60-80 s and a spike in the intro.
        let heat: Vec<(f64, f64, f64)> = (0..100)
            .map(|i| {
                let s = i as f64 * 2.0;
                let v = if s < 6.0 { 1.0 } else if (60.0..80.0).contains(&s) { 0.9 } else { 0.2 };
                (s, s + 2.0, v)
            })
            .collect();
        let (start, conf) = peak_window(&heat, 200.0).unwrap();
        assert!((60.0..=66.0).contains(&start), "{start}");
        assert!(conf > 0.8);
        assert!(peak_window(&heat[..5], 200.0).is_none());
    }

    #[test]
    fn musicbrainz_suggestions() {
        let v = json!({"recordings": [
            {"score": 100, "title": "One More Time", "artist-credit": [{"name": "Daft Punk", "joinphrase": ""}],
             "releases": [
                {"id": "comp", "title": "Hits 2001", "status": "Official", "date": "2001-05-01", "release-group": {"primary-type": "Album", "secondary-types": ["Compilation"]}, "media": [{"track": [{"number": "4"}]}]},
                {"id": "disc", "title": "Discovery", "status": "Official", "date": "2001-03-12", "release-group": {"primary-type": "Album"}, "media": [{"track": [{"number": "1"}]}]}
             ],
             "tags": [{"name": "house", "count": 3}, {"name": "electronic", "count": 7}]},
            {"score": 40, "title": "Other", "artist-credit": [], "releases": []}
        ]});
        let s = mb_suggestions(&v);
        assert_eq!(s.len(), 1);
        assert_eq!(s[0]["album"], "Discovery");
        assert_eq!(s[0]["year"], "2001");
        assert_eq!(s[0]["track_number"], 1);
        assert_eq!(s[0]["genre"], "electronic");
        assert_eq!(s[0]["artwork_url"], "https://coverartarchive.org/release/disc/front-500");
    }
}
