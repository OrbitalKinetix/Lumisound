//! YouTube Music search, straight from music.youtube.com's own API (the
//! WEB_REMIX InnerTube client the website uses) — one HTTP request, no
//! yt-dlp process: songs come back with clean titles, every credited
//! artist, the album, the length and square album art. Results are normal
//! YouTube video ids, so streaming/downloading them is unchanged (and gets
//! Premium audio when the account's cookies are Premium).

use serde_json::{Value, json};
use std::time::Duration;

const API: &str = "https://music.youtube.com/youtubei/v1/search?prettyPrint=false";
const CLIENT_VERSION: &str = "1.20251110.01.00";
/// The "Songs" filter of the search page.
const SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA%3D%3D";

fn runs_text(v: &Value) -> String {
    v["runs"].as_array().map(|r| r.iter().filter_map(|x| x["text"].as_str()).collect::<String>()).unwrap_or_default()
}

fn walk<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(r) = m.get("musicResponsiveListItemRenderer") {
                out.push(r);
            }
            for x in m.values() {
                walk(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
        _ => {}
    }
}

fn parse_duration(s: &str) -> i64 {
    s.split(':').try_fold(0i64, |acc, p| p.trim().parse::<i64>().ok().map(|n| acc * 60 + n)).unwrap_or(0)
}

/// Square artwork at `size` px (the API hands out 60/120 px googleusercontent URLs).
fn art(url: &str, size: u32) -> String {
    match url.rfind("=w") {
        Some(i) if url.contains("googleusercontent.com") => format!("{}=w{size}-h{size}-l90-rj", &url[..i]),
        _ => url.to_string(),
    }
}

/// One search-result row → the app's track shape.
pub fn parse_item(r: &Value) -> Option<Value> {
    let vid = r["playlistItemData"]["videoId"].as_str().or_else(|| r["overlay"]["musicItemThumbnailOverlayRenderer"]["content"]["musicPlayButtonRenderer"]["playNavigationEndpoint"]["watchEndpoint"]["videoId"].as_str())?;
    let cols = r["flexColumns"].as_array()?;
    let col = |i: usize| cols.get(i).map(|c| &c["musicResponsiveListItemFlexColumnRenderer"]["text"]);
    let title = col(0).map(runs_text).filter(|t| !t.is_empty())?;
    let mut artists: Vec<String> = Vec::new();
    let (mut album, mut duration) = (None, 0i64);
    if let Some(runs) = col(1).and_then(|c| c["runs"].as_array()) {
        for x in runs {
            let text = x["text"].as_str().unwrap_or("").trim();
            let page = x["navigationEndpoint"]["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"].as_str();
            match page {
                Some("MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL") => artists.push(text.to_string()),
                Some("MUSIC_PAGE_TYPE_ALBUM") => album = Some(text.to_string()),
                _ if text.contains(':') && text.chars().all(|c| c.is_ascii_digit() || c == ':') => duration = parse_duration(text),
                _ => {}
            }
        }
        if artists.is_empty() {
            // Unlinked artist names: the first run before " • ".
            if let Some(t) = runs.first().and_then(|x| x["text"].as_str()) {
                artists.push(t.trim().to_string());
            }
        }
    }
    if duration == 0 {
        if let Some(fixed) = r["fixedColumns"].as_array() {
            duration = fixed.iter().map(|c| parse_duration(&runs_text(&c["musicResponsiveListItemFixedColumnRenderer"]["text"]))).find(|d| *d > 0).unwrap_or(0);
        }
    }
    let thumbs = r["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array();
    let thumb = thumbs.and_then(|t| t.last()).and_then(|t| t["url"].as_str()).map(|u| art(u, 544)).unwrap_or_else(|| format!("https://i.ytimg.com/vi/{vid}/hqdefault.jpg"));
    let artist = artists.join(", ");
    Some(json!({
        "id": vid,
        "title": title,
        "artist": if artist.is_empty() { "Unknown Artist".to_string() } else { artist },
        "album": album,
        "duration_seconds": duration,
        "thumbnail_url": thumb,
        "source": "youtube",
        "youtube_url": format!("https://music.youtube.com/watch?v={vid}"),
        "ytmusic": true,
    }))
}

async fn post(http: &reqwest::Client, endpoint: &str, mut body: Value) -> Option<Value> {
    body["context"] = json!({"client": {"clientName": "WEB_REMIX", "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US"}});
    let res = http
        .post(format!("https://music.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
        .timeout(Duration::from_secs(12))
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36")
        .json(&body)
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        tracing::warn!("YouTube Music {endpoint} answered {}", res.status());
        return None;
    }
    res.json().await.ok()
}

fn last_thumb(v: &Value) -> Option<String> {
    v["musicThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array().and_then(|t| t.last()).and_then(|t| t["url"].as_str()).map(|u| art(u, 544))
}

fn page_type(nav: &Value) -> &str {
    nav["browseEndpoint"]["browseEndpointContextSupportedConfigs"]["browseEndpointContextMusicConfig"]["pageType"].as_str().unwrap_or("")
}

/// What a card opens: album / single / ep / playlist / artist / song.
fn card_kind(nav: &Value, subtitle: &str, section_hint: &str) -> String {
    if nav["watchEndpoint"]["videoId"].is_string() {
        return "song".into();
    }
    match page_type(nav) {
        "MUSIC_PAGE_TYPE_ALBUM" | "MUSIC_PAGE_TYPE_AUDIOBOOK" => {
            let first = subtitle.split('•').next().unwrap_or("").trim().to_lowercase();
            if matches!(first.as_str(), "single" | "ep" | "album") {
                first
            } else if section_hint.to_lowercase().starts_with("single") {
                "single".into()
            } else {
                "album".into()
            }
        }
        "MUSIC_PAGE_TYPE_PLAYLIST" => "playlist".into(),
        "MUSIC_PAGE_TYPE_ARTIST" | "MUSIC_PAGE_TYPE_USER_CHANNEL" => "artist".into(),
        _ if nav["browseEndpoint"]["browseId"].as_str().is_some_and(|b| b.starts_with("FEmusic_moods")) => "mood".into(),
        _ => "page".into(),
    }
}

fn card(kind: String, title: String, subtitle: String, thumb: Option<String>, nav: &Value) -> Value {
    json!({
        "kind": kind,
        "title": title,
        "subtitle": subtitle,
        "thumbnail_url": thumb,
        "browse_id": nav["browseEndpoint"]["browseId"].as_str(),
        "params": nav["browseEndpoint"]["params"].as_str(),
        "video_id": nav["watchEndpoint"]["videoId"].as_str(),
    })
}

fn two_row_card(r: &Value, hint: &str) -> Option<Value> {
    let title = runs_text(&r["title"]);
    if title.is_empty() {
        return None;
    }
    let subtitle = runs_text(&r["subtitle"]);
    let nav = &r["navigationEndpoint"];
    Some(card(card_kind(nav, &subtitle, hint), title, subtitle, last_thumb(&r["thumbnailRenderer"]), nav))
}

/// A list row that opens a page (artist / album / playlist search results,
/// chart albums and artists).
fn row_card(r: &Value, hint: &str) -> Option<Value> {
    let nav = &r["navigationEndpoint"];
    nav["browseEndpoint"]["browseId"].as_str()?;
    let cols = r["flexColumns"].as_array()?;
    let col = |i: usize| cols.get(i).map(|c| runs_text(&c["musicResponsiveListItemFlexColumnRenderer"]["text"])).unwrap_or_default();
    let title = col(0);
    if title.is_empty() {
        return None;
    }
    let subtitle = col(1);
    Some(card(card_kind(nav, &subtitle, hint), title, subtitle, last_thumb(&r["thumbnail"]), nav))
}

fn nav_button_card(r: &Value) -> Option<Value> {
    let title = runs_text(&r["buttonText"]);
    let nav = &r["clickCommand"];
    nav["browseEndpoint"]["browseId"].as_str()?;
    Some(card("mood".into(), title, String::new(), None, nav))
}

const SECTION_KEYS: [&str; 4] = ["musicShelfRenderer", "musicCarouselShelfRenderer", "musicPlaylistShelfRenderer", "gridRenderer"];

fn find_sections<'a>(v: &'a Value, out: &mut Vec<(&'static str, &'a Value)>) {
    match v {
        Value::Object(m) => {
            for k in SECTION_KEYS {
                if let Some(s) = m.get(k) {
                    out.push((k, s));
                    return;
                }
            }
            for x in m.values() {
                find_sections(x, out);
            }
        }
        Value::Array(a) => a.iter().for_each(|x| find_sections(x, out)),
        _ => {}
    }
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

fn section(kind: &str, s: &Value) -> Option<Value> {
    let title = [&s["title"], &s["header"]["musicCarouselShelfBasicHeaderRenderer"]["title"], &s["header"]["gridHeaderRenderer"]["title"]].into_iter().map(runs_text).find(|t| !t.is_empty()).unwrap_or_default();
    let items = s["contents"].as_array().or_else(|| s["items"].as_array())?;
    let (mut songs, mut cards) = (Vec::new(), Vec::new());
    for it in items {
        if let Some(r) = it.get("musicResponsiveListItemRenderer") {
            if let Some(song) = parse_item(r) {
                songs.push(song);
            } else if let Some(c) = row_card(r, &title) {
                cards.push(c);
            }
        } else if let Some(r) = it.get("musicTwoRowItemRenderer") {
            if let Some(c) = two_row_card(r, &title) {
                cards.push(c);
            }
        } else if let Some(r) = it.get("musicNavigationButtonRenderer") {
            if let Some(c) = nav_button_card(r) {
                cards.push(c);
            }
        }
    }
    // Podcasts aren't music.
    cards.retain(|c| !c["browse_id"].as_str().is_some_and(|b| b.starts_with("MPSP")));
    if songs.is_empty() && cards.is_empty() {
        return None;
    }
    let title = if title.is_empty() && !songs.is_empty() { "Songs".to_string() } else { title };
    let more = s["header"]["musicCarouselShelfBasicHeaderRenderer"]["moreContentButton"]["buttonRenderer"]["navigationEndpoint"]["browseEndpoint"]
        .as_object()
        .or_else(|| s["bottomEndpoint"]["browseEndpoint"].as_object());
    let _ = kind;
    Some(json!({
        "title": title,
        "songs": songs,
        "cards": cards,
        "more_browse_id": more.and_then(|m| m.get("browseId")).and_then(Value::as_str),
        "more_params": more.and_then(|m| m.get("params")).and_then(Value::as_str),
    }))
}

/// What a browse id is.
pub fn page_kind(id: &str) -> &'static str {
    match id {
        _ if id.starts_with("UC") => "artist",
        _ if id.starts_with("MPREb_") => "album",
        _ if id.starts_with("VL") || id.starts_with("PL") || id.starts_with("OLAK") => "playlist",
        _ if id.starts_with("MPAD") => "discography",
        "FEmusic_charts" => "charts",
        "FEmusic_moods_and_genres" => "moods",
        "FEmusic_moods_and_genres_category" => "category",
        _ if id.starts_with("FEmusic_new_releases") => "releases",
        _ => "page",
    }
}

/// A browse response → the app's page shape.
pub fn parse_page(id: &str, v: &Value) -> Value {
    let kind = page_kind(id);
    let mut found = Vec::new();
    find_sections(&v["contents"], &mut found);
    let mut sections: Vec<Value> = found.into_iter().filter_map(|(k, s)| section(k, s)).collect();
    let header = ["musicResponsiveHeaderRenderer", "musicImmersiveHeaderRenderer", "musicVisualHeaderRenderer", "musicDetailHeaderRenderer", "musicHeaderRenderer"].iter().find_map(|k| find_key(v, k));
    let (mut title, mut subtitle, mut description, mut thumb) = (String::new(), String::new(), String::new(), None);
    let mut header_artist = String::new();
    if let Some(h) = header {
        title = runs_text(&h["title"]);
        subtitle = [runs_text(&h["subtitle"]), runs_text(&h["secondSubtitle"])].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" • ");
        header_artist = runs_text(&h["straplineTextOne"]);
        description = runs_text(&h["description"]["musicDescriptionShelfRenderer"]["description"]);
        if description.is_empty() {
            description = runs_text(&h["description"]);
        }
        thumb = last_thumb(&h["thumbnail"]).or_else(|| last_thumb(&h["thumbnail"]["croppedSquareThumbnailRenderer"]));
        if thumb.is_none() {
            thumb = h["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]["thumbnails"].as_array().and_then(|t| t.last()).and_then(|t| t["url"].as_str()).map(str::to_string);
        }
    }
    if title.is_empty() {
        title = match kind {
            "charts" => "Charts".into(),
            "moods" => "Moods & Genres".into(),
            "releases" => "New Releases".into(),
            _ => String::new(),
        };
    }
    // Album tracks leave the artist and art to the header.
    if kind == "album" {
        for s in sections.iter_mut() {
            for song in s["songs"].as_array_mut().into_iter().flatten() {
                if song["artist"] == "Unknown Artist" && !header_artist.is_empty() {
                    song["artist"] = json!(header_artist);
                }
                if song["album"].is_null() {
                    song["album"] = json!(title);
                }
                if let Some(t) = &thumb {
                    song["thumbnail_url"] = json!(t);
                }
            }
        }
        if !header_artist.is_empty() {
            subtitle = if subtitle.is_empty() { header_artist.clone() } else { format!("{header_artist} • {subtitle}") };
        }
    }
    if kind == "releases" {
        for s in sections.iter_mut() {
            if s["title"].as_str().unwrap_or("").is_empty() {
                s["title"] = json!("New albums & singles");
            }
        }
    }
    json!({"kind": kind, "id": id, "title": title, "subtitle": subtitle, "description": description, "thumbnail_url": thumb, "sections": sections})
}

/// Open a page. `country`: charts only.
pub async fn browse(http: &reqwest::Client, id: &str, params: Option<&str>, country: Option<&str>) -> Option<Value> {
    let mut body = json!({"browseId": id});
    if let Some(p) = params.filter(|p| !p.is_empty()) {
        body["params"] = json!(p);
    }
    if let Some(c) = country {
        body["formData"] = json!({"selectedValues": [c]});
    }
    let v = post(http, "browse", body).await?;
    Some(parse_page(id, &v))
}

/// Search filters for artists / albums / playlists.
fn search_param(kind: &str) -> Option<&'static str> {
    match kind {
        "artists" => Some("EgWKAQIgAWoKEAkQBRAKEAMQBA%3D%3D"),
        "albums" => Some("EgWKAQIYAWoKEAkQBRAKEAMQBA%3D%3D"),
        "playlists" => Some("EgeKAQQoAEABagoQAxAEEAoQCRAF"),
        "songs" => Some(SONGS),
        _ => None,
    }
}

/// Artist / album / playlist results as cards.
pub async fn search_cards(http: &reqwest::Client, query: &str, kind: &str) -> Option<Vec<Value>> {
    let params = search_param(kind)?;
    let v = post(http, "search", json!({"query": query, "params": params})).await?;
    let mut rows = Vec::new();
    walk(&v, &mut rows);
    let mut seen = std::collections::HashSet::new();
    Some(rows.into_iter().filter_map(|r| row_card(r, "")).filter(|c| seen.insert(c["browse_id"].as_str().unwrap_or("").to_string())).take(30).collect())
}

/// Songs matching `query` (None when YouTube Music didn't answer).
pub async fn search(http: &reqwest::Client, query: &str, limit: usize) -> Option<Vec<Value>> {
    let body = json!({
        "context": {"client": {"clientName": "WEB_REMIX", "clientVersion": CLIENT_VERSION, "hl": "en", "gl": "US"}},
        "query": query,
        "params": SONGS,
    });
    let res = http
        .post(API)
        .timeout(Duration::from_secs(10))
        .header("Origin", "https://music.youtube.com")
        .header("Referer", "https://music.youtube.com/")
        .header("User-Agent", "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0 Safari/537.36")
        .json(&body)
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        tracing::warn!("YouTube Music search answered {}", res.status());
        return None;
    }
    let v: Value = res.json().await.ok()?;
    let mut rows = Vec::new();
    walk(&v, &mut rows);
    let mut seen = std::collections::HashSet::new();
    Some(rows.into_iter().filter_map(parse_item).filter(|t| seen.insert(t["id"].as_str().unwrap_or("").to_string())).take(limit).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Real responses saved from music.youtube.com (`YTM_FIXTURES=dir` with
    /// artist.json, album.json, charts.json, moods.json, newrel.json).
    #[test]
    #[ignore]
    fn parses_saved_pages() {
        let Ok(dir) = std::env::var("YTM_FIXTURES") else { return };
        for (file, id) in [("artist.json", "UCRr1xG_2WIDs18a6cIiCxeA"), ("album.json", "MPREb_x"), ("charts.json", "FEmusic_charts"), ("moods.json", "FEmusic_moods_and_genres"), ("newrel.json", "FEmusic_new_releases_albums")] {
            let v: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{file}")).unwrap()).unwrap();
            let p = parse_page(id, &v);
            println!("== {file}: kind={} title={:?} subtitle={:?} thumb={}", p["kind"], p["title"], p["subtitle"], p["thumbnail_url"].is_string());
            for s in p["sections"].as_array().unwrap() {
                let first_song = s["songs"].get(0).map(|x| format!("{} / {} / {}s", x["title"], x["artist"], x["duration_seconds"])).unwrap_or_default();
                let first_card = s["cards"].get(0).map(|x| format!("{} [{}] {} -> {}", x["title"], x["kind"], x["subtitle"], x["browse_id"])).unwrap_or_default();
                println!("   {:?}: {} songs {} cards more={} | {first_song} | {first_card}", s["title"], s["songs"].as_array().unwrap().len(), s["cards"].as_array().unwrap().len(), s["more_browse_id"]);
            }
            assert!(!p["sections"].as_array().unwrap().is_empty(), "{file}");
        }
    }

    #[test]
    fn kinds_and_cards() {
        assert_eq!(page_kind("UCRr1xG_2WIDs18a6cIiCxeA"), "artist");
        assert_eq!(page_kind("MPREb_QyFghw1wUbX"), "album");
        assert_eq!(page_kind("VLPL123"), "playlist");
        let nav = json!({"browseEndpoint": {"browseId": "MPREb_x", "browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}}}});
        assert_eq!(card_kind(&nav, "Single • Daft Punk", ""), "single");
        assert_eq!(card_kind(&nav, "2023", "Singles & EPs"), "single");
        assert_eq!(card_kind(&nav, "2023", "Albums"), "album");
        let album_page = json!({"contents": {"twoColumnBrowseResultsRenderer": {
            "tabs": [{"tabRenderer": {"content": {"sectionListRenderer": {"contents": [{"musicResponsiveHeaderRenderer": {
                "title": {"runs": [{"text": "Discovery"}]}, "subtitle": {"runs": [{"text": "Album • 2001"}]},
                "straplineTextOne": {"runs": [{"text": "Daft Punk"}]},
                "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://yt3.googleusercontent.com/x=w60-h60-l90-rj"}]}}}}}]}}}}],
            "secondaryContents": {"sectionListRenderer": {"contents": [{"musicShelfRenderer": {"contents": [{"musicResponsiveListItemRenderer": {
                "playlistItemData": {"videoId": "FGBhQbmPwH8"},
                "flexColumns": [{"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "One More Time"}]}}}, {"musicResponsiveListItemFlexColumnRenderer": {"text": {}}}],
                "fixedColumns": [{"musicResponsiveListItemFixedColumnRenderer": {"text": {"runs": [{"text": "5:21"}]}}}]}}]}}]}}}}});
        let p = parse_page("MPREb_x", &album_page);
        assert_eq!(p["title"], "Discovery");
        assert_eq!(p["subtitle"], "Daft Punk • Album • 2001");
        let song = &p["sections"][0]["songs"][0];
        assert_eq!((song["artist"].as_str(), song["album"].as_str(), song["duration_seconds"].as_i64()), (Some("Daft Punk"), Some("Discovery"), Some(321)));
        assert_eq!(song["thumbnail_url"], "https://yt3.googleusercontent.com/x=w544-h544-l90-rj");
    }
    #[test]
    fn parses_song_row() {
        let r = json!({
            "playlistItemData": {"videoId": "JhulBGMA7G4"},
            "thumbnail": {"musicThumbnailRenderer": {"thumbnail": {"thumbnails": [{"url": "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj"}, {"url": "https://lh3.googleusercontent.com/abc=w120-h120-l90-rj"}]}}},
            "flexColumns": [
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [{"text": "Harder, Better, Faster, Stronger"}]}}},
                {"musicResponsiveListItemFlexColumnRenderer": {"text": {"runs": [
                    {"text": "Daft Punk", "navigationEndpoint": {"browseEndpoint": {"browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ARTIST"}}}}},
                    {"text": " • "},
                    {"text": "Discovery", "navigationEndpoint": {"browseEndpoint": {"browseEndpointContextSupportedConfigs": {"browseEndpointContextMusicConfig": {"pageType": "MUSIC_PAGE_TYPE_ALBUM"}}}}},
                    {"text": " • "}, {"text": "3:47"}]}}}
            ]
        });
        let t = parse_item(&r).unwrap();
        assert_eq!(t["id"], "JhulBGMA7G4");
        assert_eq!(t["artist"], "Daft Punk");
        assert_eq!(t["album"], "Discovery");
        assert_eq!(t["duration_seconds"], 227);
        assert_eq!(t["thumbnail_url"], "https://lh3.googleusercontent.com/abc=w544-h544-l90-rj");
    }
}
