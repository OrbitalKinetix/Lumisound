//! Explore: YouTube Music artist / album / playlist pages, artist / album /
//! playlist search, Charts, Moods & Genres, New Releases, and Release Radar
//! (new albums and singles from the artists a listener plays). Pages are
//! cached (they change slowly) so opening one is instant for everyone.

use crate::auth::{ApiKey, User};
use crate::cache::TtlCache;
use crate::error::{ApiResult, AppError};
use crate::extract::{J, Q, invalid};
use crate::state::AppState;
use crate::ytmusic;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use chrono::Datelike;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use std::sync::LazyLock;
use std::time::Duration;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/ytm/browse", get(browse))
        .route("/api/ytm/search", get(search))
        .route("/api/ytm/charts", get(charts))
        .route("/api/ytm/moods", get(moods))
        .route("/api/ytm/new-releases", get(new_releases))
        .route("/api/radar", post(radar))
}

static PAGES: LazyLock<TtlCache<String, Value>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(30 * 60), 3000));

fn id_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_%=".contains(c))
}

async fn page(st: &AppState, id: &str, params: Option<&str>, country: Option<&str>) -> ApiResult<Value> {
    let key = format!("{id}|{}|{}", params.unwrap_or(""), country.unwrap_or(""));
    if let Some(v) = PAGES.get(&key) {
        return Ok(v);
    }
    let v = ytmusic::browse(&st.http, id, params, country).await.ok_or_else(|| AppError::new(503, "YouTube Music didn't answer"))?;
    if v["sections"].as_array().is_some_and(|s| !s.is_empty()) {
        PAGES.set(key, v.clone());
    }
    Ok(v)
}

#[derive(Deserialize)]
struct BrowseQ {
    id: Option<String>,
    params: Option<String>,
}

async fn browse(State(st): State<AppState>, _k: ApiKey, Q(q): Q<BrowseQ>) -> ApiResult<Json<Value>> {
    let id = q.id.filter(|i| id_ok(i)).ok_or_else(|| invalid("id", "Field required"))?;
    // A bare playlist id opens its page.
    let id = if id.starts_with("PL") || id.starts_with("OLAK") || id.starts_with("RD") { format!("VL{id}") } else { id };
    let params = q.params.filter(|p| id_ok(p));
    Ok(Json(page(&st, &id, params.as_deref(), None).await?))
}

#[derive(Deserialize)]
struct SearchQ {
    q: Option<String>,
    kind: Option<String>,
}

async fn search(State(st): State<AppState>, _k: ApiKey, Q(q): Q<SearchQ>) -> ApiResult<Json<Value>> {
    let query = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 200).ok_or_else(|| invalid("q", "Field required"))?.to_string();
    let kind = q.kind.unwrap_or_else(|| "artists".into());
    let key = format!("search|{kind}|{}", query.to_lowercase());
    if let Some(v) = PAGES.get(&key) {
        return Ok(Json(v));
    }
    let cards = ytmusic::search_cards(&st.http, &query, &kind).await.ok_or_else(|| AppError::new(503, "YouTube Music didn't answer"))?;
    let v = Value::Array(cards);
    PAGES.set(key, v.clone());
    Ok(Json(v))
}

#[derive(Deserialize)]
struct ChartsQ {
    country: Option<String>,
}

async fn charts(State(st): State<AppState>, _k: ApiKey, Q(q): Q<ChartsQ>) -> ApiResult<Json<Value>> {
    let c = q.country.map(|c| c.trim().to_uppercase()).filter(|c| c.len() == 2 && c.chars().all(|x| x.is_ascii_alphabetic())).unwrap_or_else(|| "ZZ".into());
    Ok(Json(page(&st, "FEmusic_charts", None, Some(&c)).await?))
}

async fn moods(State(st): State<AppState>, _k: ApiKey) -> ApiResult<Json<Value>> {
    Ok(Json(page(&st, "FEmusic_moods_and_genres", None, None).await?))
}

async fn new_releases(State(st): State<AppState>, _k: ApiKey) -> ApiResult<Json<Value>> {
    Ok(Json(page(&st, "FEmusic_new_releases_albums", None, None).await?))
}

// ---- Release Radar --------------------------------------------------------------------------

#[derive(Deserialize)]
struct RadarIn {
    artists: Vec<String>,
}

fn name_key(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The artist's YouTube Music channel (remembered for 30 days).
async fn artist_channel(st: &AppState, name: &str) -> Option<String> {
    let key = name_key(name);
    if key.is_empty() {
        return None;
    }
    let row: Option<(Option<String>,)> = sqlx::query_as("SELECT browse_id FROM ios_radar_artists WHERE name_key = $1 AND resolved_at > NOW() - INTERVAL '30 days'").bind(&key).fetch_optional(&st.db).await.ok().flatten();
    if let Some((id,)) = row {
        return id;
    }
    let cards = ytmusic::search_cards(&st.http, name, "artists").await?;
    // Only an exact name match: a near miss would follow the wrong artist.
    let id = cards.iter().find(|c| name_key(c["title"].as_str().unwrap_or("")) == key).and_then(|c| c["browse_id"].as_str()).map(str::to_string);
    let _ = sqlx::query("INSERT INTO ios_radar_artists (name_key, browse_id, resolved_at) VALUES ($1, $2, NOW()) ON CONFLICT (name_key) DO UPDATE SET browse_id = EXCLUDED.browse_id, resolved_at = NOW()")
        .bind(&key)
        .bind(&id)
        .execute(&st.db)
        .await;
    id
}

/// Albums, singles and EPs on an artist's page from this year or last.
pub fn recent_releases(page: &Value, this_year: i32) -> Vec<(String, String, String, Option<String>, Option<String>)> {
    let artist = page["title"].as_str().unwrap_or("").to_string();
    let mut out = Vec::new();
    for s in page["sections"].as_array().into_iter().flatten() {
        let title = s["title"].as_str().unwrap_or("").to_lowercase();
        if !(title.starts_with("albums") || title.starts_with("singles") || title.starts_with("eps")) {
            continue;
        }
        for c in s["cards"].as_array().into_iter().flatten() {
            let Some(id) = c["browse_id"].as_str() else { continue };
            let year = c["subtitle"].as_str().unwrap_or("").split('•').map(str::trim).find(|p| p.len() == 4 && p.chars().all(|x| x.is_ascii_digit())).map(str::to_string);
            let Some(y) = year.as_deref().and_then(|y| y.parse::<i32>().ok()) else { continue };
            if y < this_year - 1 {
                continue;
            }
            let kind = c["kind"].as_str().unwrap_or("album").to_string();
            out.push((id.to_string(), c["title"].as_str().unwrap_or("").to_string(), kind, year, c["thumbnail_url"].as_str().map(str::to_string)));
        }
    }
    let _ = artist;
    out
}

async fn radar(State(st): State<AppState>, u: User, J(b): J<RadarIn>) -> ApiResult<Json<Value>> {
    if b.artists.len() > 60 {
        return Err(AppError::bad_request("At most 60 artists"));
    }
    if !st.rate_allow(&format!("radar:{}", u.id), 20, Duration::from_secs(3600)) {
        return Err(AppError::new(429, "Release Radar was refreshed a lot this hour"));
    }
    let this_year = chrono::Utc::now().year();
    let found: Vec<Vec<Value>> = futures_util::stream::iter(b.artists.into_iter().take(40))
        .map(|name| {
            let st = st.clone();
            async move {
                let Some(channel) = artist_channel(&st, &name).await else { return Vec::new() };
                let Ok(p) = page(&st, &channel, None, None).await else { return Vec::new() };
                let artist = p["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(&name).to_string();
                let mut out = Vec::new();
                for (id, title, kind, year, thumb) in recent_releases(&p, this_year) {
                    // Last year's releases count as already known the first time they're seen.
                    let first: Option<(chrono::NaiveDateTime,)> = sqlx::query_as(
                        "INSERT INTO ios_radar_releases (browse_id, artist_browse_id, first_seen) VALUES ($1, $2, CASE WHEN $3 THEN NOW() ELSE NOW() - INTERVAL '180 days' END)
                         ON CONFLICT (browse_id) DO UPDATE SET artist_browse_id = EXCLUDED.artist_browse_id RETURNING first_seen",
                    )
                    .bind(&id)
                    .bind(&channel)
                    .bind(year.as_deref() == Some(this_year.to_string().as_str()))
                    .fetch_optional(&st.db)
                    .await
                    .ok()
                    .flatten();
                    let first_seen = first.map(|(t,)| t.and_utc().timestamp() as f64).unwrap_or(0.0);
                    out.push(json!({"artist": artist, "title": title, "kind": kind, "year": year, "thumbnail_url": thumb, "browse_id": id, "first_seen": first_seen}));
                }
                out
            }
        })
        .buffer_unordered(4)
        .collect()
        .await;
    let mut releases: Vec<Value> = found.into_iter().flatten().collect();
    releases.sort_by(|a, b| b["first_seen"].as_f64().unwrap_or(0.0).total_cmp(&a["first_seen"].as_f64().unwrap_or(0.0)));
    Ok(Json(json!({"releases": releases})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_releases_from_an_artist_page() {
        let p = json!({"title": "Daft Punk", "sections": [
            {"title": "Albums", "cards": [
                {"kind": "album", "title": "New One", "subtitle": "2026", "browse_id": "MPREb_a"},
                {"kind": "album", "title": "Old One", "subtitle": "Album • 2013", "browse_id": "MPREb_b"}]},
            {"title": "Singles & EPs", "cards": [{"kind": "single", "title": "Last Year", "subtitle": "2025", "browse_id": "MPREb_c"}]},
            {"title": "Videos", "cards": [{"kind": "song", "title": "V", "subtitle": "2026", "browse_id": "x"}]}
        ]});
        let r = recent_releases(&p, 2026);
        assert_eq!(r.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), vec!["New One", "Last Year"]);
        assert_eq!(name_key("Daft Punk!"), "daftpunk");
    }
}
