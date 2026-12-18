//! Profiles, social and account sync, 2026-12-18 (PROPOSAL-2026-12-18-features.md).
//!
//! Profiles: showcase slots, per-section privacy, Close Friends, status with
//! expiry, artwork theme, anthem, saved looks, badges (computed here, so a
//! client can't award itself one), guestbook (profile comments the owner
//! approves), stats + Rewind from play history, Taste Match.
//!
//! Social: Listen Along (presence carries track + position), timestamped
//! moments, weekly challenges, inbox, mutes, reports, share streaks,
//! opt-in suggestions and per-artist leaderboards, collaborative playlist
//! credits and likes, room rules, close-friend alerts.
//!
//! Sync: per-record versions with a per-account clock (delta pulls), op ids
//! (a retried push never applies twice), playlist conflict merge + review,
//! devices (rename, remote sign-out, new-device alert), handoff, daily
//! restore points (30 days), export / import, a live "sync_changed" push.
//!
//! EQ gallery: share presets, rate them, send one to a friend.
//!
//! Guardrails, all enforced here: rate limits per user and action, text
//! cleaning (length, control characters, links, repeated characters, an
//! optional blocklist from LUMI_TEXT_BLOCKLIST), blocks hide everything both
//! ways, ghost sessions hide Listen Along, privacy levels are applied on
//! the server, and everything opt-in starts off.

use crate::auth::User;
use crate::cache::TtlCache;
use crate::error::{ApiResult, AppError};
use crate::extract::{J, Q};
use crate::routes::social::{blocked, display_name, is_friend};
use crate::state::AppState;
use axum::Json;
use axum::Router;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::routing::{delete, get, post, put};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

pub fn routes() -> Router<AppState> {
    Router::new()
        // profiles
        .route("/api/profile2/me", get(me).put(update_me))
        .route("/api/profile2/user/{id}", get(view_profile))
        .route("/api/profile2/user/{id}/guestbook", post(guestbook_post))
        .route("/api/profile2/guestbook/pending", get(guestbook_pending))
        .route("/api/profile2/guestbook/{cid}/{action}", post(guestbook_answer))
        .route("/api/profile2/stats", get(stats))
        .route("/api/profile2/rewind", get(rewind))
        .route("/api/profile2/badges/{id}", get(badges))
        .route("/api/profile2/taste/{id}", get(taste))
        .route("/api/social/close-friends", get(close_list))
        .route("/api/social/close-friends/{id}", put(close_add).delete(close_remove))
        // social
        .route("/api/social/listen-along/{id}", get(listen_along))
        .route("/api/social/moments", get(moments).post(moment_post))
        .route("/api/social/moments/{id}", delete(moment_delete))
        .route("/api/social/challenge", get(challenge))
        .route("/api/social/challenge/entry", post(challenge_entry))
        .route("/api/social/challenge/vote", post(challenge_vote))
        .route("/api/social/inbox", get(inbox))
        .route("/api/social/mutes", get(mutes))
        .route("/api/social/mutes/{id}", put(mute).delete(unmute))
        .route("/api/social/report", post(report))
        .route("/api/social/streaks", get(streaks))
        .route("/api/social/suggestions2", get(suggestions))
        .route("/api/social/leaderboard/artist", get(artist_board))
        .route("/api/social/playlist/{pid}/credits", get(playlist_credits))
        .route("/api/social/playlist/{pid}/track/{tid}/added", post(playlist_mark_added))
        .route("/api/social/playlist/{pid}/track/{tid}/like", post(playlist_like))
        .route("/rooms/{code}/rules", get(room_rules_get).put(room_rules_set))
        // sync
        .route("/user/sync2/devices/register", post(device_register))
        .route("/user/sync2/devices", get(devices))
        .route("/user/sync2/devices/{id}", put(device_rename).delete(device_revoke))
        .route("/user/sync2", get(sync_pull).post(sync_push))
        .route("/user/sync2/status", get(sync_status))
        .route("/user/sync2/conflicts", get(conflicts))
        .route("/user/sync2/conflicts/{id}/resolve", post(conflict_resolve))
        .route("/user/sync2/snapshots", get(snapshots).post(snapshot_now))
        .route("/user/sync2/snapshots/{id}/restore", post(snapshot_restore))
        .route("/user/handoff", get(handoff_get).put(handoff_put))
        .route("/user/sync2/export", get(export))
        .route("/user/sync2/import", post(import))
        // EQ gallery
        .route("/api/eq/presets", get(eq_presets).post(eq_preset_post))
        .route("/api/eq/presets/mine", get(eq_presets_mine))
        .route("/api/eq/presets/{id}", get(eq_preset_get).delete(eq_preset_delete))
        .route("/api/eq/presets/{id}/rate", post(eq_preset_rate))
        .route("/api/eq/presets/{id}/send/{friend}", post(eq_preset_send))
}

// ---- guardrails -------------------------------------------------------------------------------

/// (user|action) -> count in the current window.
static RATE: LazyLock<TtlCache<String, u32>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(3600), 200_000));

/// At most `max` of `action` per user per `window`.
fn rate_limit(user: &str, action: &str, max: u32, window: Duration) -> ApiResult<()> {
    let k = format!("{user}|{action}");
    let n = RATE.get(&k).unwrap_or(0);
    if n >= max {
        return Err(AppError::new(429, "Slow down a little — try again later"));
    }
    if n == 0 {
        RATE.set_ttl(k, 1, window);
    } else {
        // Keep the window's original expiry: count in place.
        RATE.set_ttl(k, n + 1, window);
    }
    Ok(())
}

static BLOCKLIST: LazyLock<Vec<String>> = LazyLock::new(|| {
    std::env::var("LUMI_TEXT_BLOCKLIST").unwrap_or_default().split(',').map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect()
});

/// Cleans user text: trims, collapses whitespace, drops control
/// characters, limits length; rejects links, long character runs and
/// blocklisted words. `None` for empty.
pub(crate) fn clean_text(s: Option<&str>, max: usize, allow_links: bool) -> ApiResult<Option<String>> {
    let Some(raw) = s else { return Ok(None) };
    let t: String = raw.chars().filter(|c| !c.is_control() || *c == ' ').collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return Ok(None);
    }
    if t.chars().count() > max {
        return Err(AppError::bad_request(format!("Keep it to {max} characters")));
    }
    let low = t.to_lowercase();
    if !allow_links && (low.contains("http://") || low.contains("https://") || low.contains("www.") || low.contains(".com/")) {
        return Err(AppError::bad_request("Links aren't allowed here"));
    }
    let mut run = 1;
    let mut prev = '\0';
    for c in t.chars() {
        run = if c == prev { run + 1 } else { 1 };
        if run > 12 {
            return Err(AppError::bad_request("That's a lot of the same character"));
        }
        prev = c;
    }
    if BLOCKLIST.iter().any(|w| low.split(|c: char| !c.is_alphanumeric()).any(|x| x == w)) {
        return Err(AppError::bad_request("Please keep it friendly"));
    }
    Ok(Some(t))
}

fn db<E: std::fmt::Display>(e: E) -> AppError {
    AppError::new(500, e.to_string())
}

/// Viewer's relation to a profile owner.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Rel {
    Everyone = 0,
    Friend = 1,
    Close = 2,
    Me = 3,
}

async fn relation(st: &AppState, viewer: &str, owner: &str) -> ApiResult<Rel> {
    if viewer == owner {
        return Ok(Rel::Me);
    }
    if !is_friend(st, viewer, owner).await? {
        return Ok(Rel::Everyone);
    }
    let close: Option<i32> = sqlx::query_scalar("SELECT 1 FROM ios_close_friends WHERE user_id = $1 AND friend_id = $2").bind(owner).bind(viewer).fetch_optional(&st.db).await?;
    Ok(if close.is_some() { Rel::Close } else { Rel::Friend })
}

/// "everyone" | "friends" | "close" | "me" -> the least relation that sees it.
fn level_needed(v: Option<&Value>, default: Rel) -> Rel {
    match v.and_then(Value::as_str) {
        Some("everyone") => Rel::Everyone,
        Some("friends") => Rel::Friend,
        Some("close") => Rel::Close,
        Some("me") => Rel::Me,
        _ => default,
    }
}

/// Sections and who sees them by default (friends-only unless the owner opens it up).
const SECTIONS: &[(&str, Rel)] = &[
    ("showcase", Rel::Friend),
    ("now_playing", Rel::Friend),
    ("stats", Rel::Friend),
    ("badges", Rel::Everyone),
    ("status", Rel::Friend),
    ("anthem", Rel::Friend),
    ("guestbook", Rel::Friend),
    ("playlists", Rel::Friend),
    ("taste", Rel::Friend),
];

// ---- profiles ---------------------------------------------------------------------------------

type ExtRow = (Value, Value, Option<String>, Option<String>, Option<chrono::NaiveDateTime>, Option<Value>, Option<Value>, Value, Option<String>, bool, bool, bool, Value);

async fn ext_row(st: &AppState, user: &str) -> ApiResult<Option<ExtRow>> {
    Ok(sqlx::query_as(
        "SELECT showcase, privacy, status_text, status_emoji, status_expires, theme, anthem, looks, active_look, discoverable, leaderboards, read_receipts, alerts FROM ios_profile_ext WHERE user_id = $1",
    )
    .bind(user)
    .fetch_optional(&st.db)
    .await?)
}

fn ext_json(r: Option<ExtRow>) -> Value {
    let Some(r) = r else {
        return json!({"showcase": [], "privacy": {}, "status": null, "theme": null, "anthem": null, "looks": [], "active_look": null,
            "discoverable": false, "leaderboards": false, "read_receipts": true, "alerts": {}});
    };
    let now = chrono::Utc::now().naive_utc();
    let status = match (&r.2, r.4) {
        (Some(t), exp) if exp.is_none_or(|e| e > now) => json!({"text": t, "emoji": r.3, "expires": exp.map(|e| e.and_utc().to_rfc3339())}),
        _ => Value::Null,
    };
    json!({"showcase": r.0, "privacy": r.1, "status": status, "theme": r.5, "anthem": r.6, "looks": r.7, "active_look": r.8,
        "discoverable": r.9, "leaderboards": r.10, "read_receipts": r.11, "alerts": r.12})
}

async fn me(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    Ok(Json(ext_json(ext_row(&st, &u.id).await?)))
}

#[derive(Deserialize)]
struct StatusIn {
    text: Option<String>,
    emoji: Option<String>,
    /// 1…168 hours; None = until cleared.
    hours: Option<f64>,
}

#[derive(Deserialize)]
struct MeIn {
    showcase: Option<Value>,
    privacy: Option<Value>,
    status: Option<Option<StatusIn>>,
    theme: Option<Value>,
    anthem: Option<Value>,
    looks: Option<Value>,
    active_look: Option<Option<String>>,
    discoverable: Option<bool>,
    leaderboards: Option<bool>,
    read_receipts: Option<bool>,
    alerts: Option<Value>,
}

const SHOWCASE_KINDS: &[&str] = &["top_songs", "obsession", "playlist", "fingerprint", "badges", "latest_drop", "stats", "anthem"];

fn check_showcase(v: &Value) -> ApiResult<Value> {
    let arr = v.as_array().ok_or_else(|| AppError::bad_request("showcase must be a list"))?;
    if arr.len() > 6 {
        return Err(AppError::bad_request("Up to 6 showcase slots"));
    }
    let mut out = Vec::new();
    for s in arr {
        let kind = s.get("kind").and_then(Value::as_str).unwrap_or("");
        if !SHOWCASE_KINDS.contains(&kind) {
            return Err(AppError::bad_request("Unknown showcase slot"));
        }
        let r = s.get("ref").and_then(Value::as_str).map(|r| r.chars().take(200).collect::<String>());
        out.push(json!({"kind": kind, "ref": r}));
    }
    Ok(Value::Array(out))
}

fn check_privacy(v: &Value) -> ApiResult<Value> {
    let obj = v.as_object().ok_or_else(|| AppError::bad_request("privacy must be an object"))?;
    let mut out = Map::new();
    for (k, lvl) in obj {
        if !SECTIONS.iter().any(|(s, _)| s == k) {
            continue;
        }
        let l = lvl.as_str().unwrap_or("");
        if !matches!(l, "everyone" | "friends" | "close" | "me") {
            return Err(AppError::bad_request("Privacy is everyone, friends, close or me"));
        }
        out.insert(k.clone(), json!(l));
    }
    Ok(Value::Object(out))
}

fn small_json(v: &Value, max_bytes: usize) -> ApiResult<Value> {
    if serde_json::to_vec(v).map(|b| b.len()).unwrap_or(usize::MAX) > max_bytes {
        return Err(AppError::bad_request("That's too much to store"));
    }
    Ok(v.clone())
}

async fn update_me(State(st): State<AppState>, u: User, J(b): J<MeIn>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "profile_update", 120, Duration::from_secs(3600))?;
    sqlx::query("INSERT INTO ios_profile_ext (user_id) VALUES ($1) ON CONFLICT DO NOTHING").bind(&u.id).execute(&st.db).await?;
    if let Some(v) = &b.showcase {
        sqlx::query("UPDATE ios_profile_ext SET showcase = $2 WHERE user_id = $1").bind(&u.id).bind(check_showcase(v)?).execute(&st.db).await?;
    }
    if let Some(v) = &b.privacy {
        sqlx::query("UPDATE ios_profile_ext SET privacy = $2 WHERE user_id = $1").bind(&u.id).bind(check_privacy(v)?).execute(&st.db).await?;
    }
    if let Some(s) = &b.status {
        match s {
            None => {
                sqlx::query("UPDATE ios_profile_ext SET status_text = NULL, status_emoji = NULL, status_expires = NULL WHERE user_id = $1").bind(&u.id).execute(&st.db).await?;
            }
            Some(s) => {
                let text = clean_text(s.text.as_deref(), 80, false)?;
                let emoji = clean_text(s.emoji.as_deref(), 16, false)?;
                let exp = s.hours.filter(|h| h.is_finite()).map(|h| chrono::Utc::now().naive_utc() + chrono::Duration::minutes((h.clamp(1.0, 168.0) * 60.0) as i64));
                sqlx::query("UPDATE ios_profile_ext SET status_text = $2, status_emoji = $3, status_expires = $4 WHERE user_id = $1")
                    .bind(&u.id)
                    .bind(text)
                    .bind(emoji)
                    .bind(exp)
                    .execute(&st.db)
                    .await?;
            }
        }
    }
    for (col, v, max) in [("theme", &b.theme, 512), ("anthem", &b.anthem, 2048), ("looks", &b.looks, 16_384), ("alerts", &b.alerts, 1024)] {
        if let Some(v) = v {
            let v = small_json(v, max)?;
            if col == "looks" && v.as_array().is_some_and(|a| a.len() > 12) {
                return Err(AppError::bad_request("Up to 12 saved looks"));
            }
            sqlx::query(&format!("UPDATE ios_profile_ext SET {col} = $2 WHERE user_id = $1")).bind(&u.id).bind(v).execute(&st.db).await?;
        }
    }
    if let Some(a) = &b.active_look {
        sqlx::query("UPDATE ios_profile_ext SET active_look = $2 WHERE user_id = $1").bind(&u.id).bind(a.as_deref().map(|s| s.chars().take(40).collect::<String>())).execute(&st.db).await?;
    }
    for (col, v) in [("discoverable", b.discoverable), ("leaderboards", b.leaderboards), ("read_receipts", b.read_receipts)] {
        if let Some(v) = v {
            sqlx::query(&format!("UPDATE ios_profile_ext SET {col} = $2 WHERE user_id = $1")).bind(&u.id).bind(v).execute(&st.db).await?;
        }
    }
    sqlx::query("UPDATE ios_profile_ext SET updated_at = NOW() WHERE user_id = $1").bind(&u.id).execute(&st.db).await?;
    Ok(Json(ext_json(ext_row(&st, &u.id).await?)))
}

async fn view_profile(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if blocked(&st, &u.id, &id).await? {
        return Err(AppError::not_found("User not found"));
    }
    let rel = relation(&st, &u.id, &id).await?;
    let ext = ext_json(ext_row(&st, &id).await?);
    let privacy = ext.get("privacy").cloned().unwrap_or(json!({}));
    let sees = |section: &str| {
        let default = SECTIONS.iter().find(|(s, _)| *s == section).map(|(_, r)| *r).unwrap_or(Rel::Friend);
        rel >= level_needed(privacy.get(section), default)
    };
    let mut out = Map::new();
    out.insert("relation".into(), json!(format!("{rel:?}").to_lowercase()));
    out.insert("display_name".into(), json!(display_name(&st, &id).await));
    if sees("showcase") {
        out.insert("showcase".into(), ext["showcase"].clone());
    }
    if sees("status") {
        out.insert("status".into(), ext["status"].clone());
    }
    if sees("anthem") {
        out.insert("anthem".into(), ext["anthem"].clone());
    }
    out.insert("theme".into(), ext["theme"].clone());
    if sees("badges") {
        out.insert("badges".into(), badges_of(&st, &id).await?);
    }
    if sees("guestbook") {
        let rows: Vec<Value> = sqlx::query_scalar(
            "SELECT json_build_object('id', c.id, 'body', c.body, 'song', c.song, 'author', json_build_object('user_id', a.id, 'username', a.username, 'display_name', a.display_name), 'created_at', lumi_iso(c.created_at)) \
             FROM ios_social_profile_comments c JOIN ios_users a ON a.id = c.author_user_id \
             WHERE c.profile_user_id = $1 AND c.approved AND NOT EXISTS (SELECT 1 FROM ios_social_blocks b WHERE (b.user_id = $2 AND b.blocked_id = c.author_user_id) OR (b.user_id = c.author_user_id AND b.blocked_id = $2)) \
             ORDER BY c.created_at DESC LIMIT 30",
        )
        .bind(&id)
        .bind(&u.id)
        .fetch_all(&st.db)
        .await?;
        out.insert("guestbook".into(), Value::Array(rows));
    }
    if sees("now_playing") && !crate::routes::social_plus::is_ghost(&st, &id).await {
        out.insert("now_playing".into(), presence_of(&st, &id).await?);
    }
    if sees("stats") {
        out.insert("stats".into(), stats_for(&st, &id, "month").await?);
    }
    if sees("taste") && rel != Rel::Me {
        out.insert("taste".into(), taste_between(&st, &u.id, &id, false).await?);
    }
    if sees("playlists") {
        let pls: Vec<Value> = sqlx::query_scalar(
            "SELECT json_build_object('id', p.id, 'name', p.name, 'songs', (SELECT COUNT(*) FROM ios_playlist_tracks t WHERE t.playlist_id = p.id), \
               'covers', (SELECT COALESCE(json_agg(x.title), '[]') FROM (SELECT title FROM ios_playlist_tracks t WHERE t.playlist_id = p.id ORDER BY position LIMIT 4) x)) \
             FROM ios_user_playlists p WHERE p.user_id = $1 AND p.id = ANY(SELECT jsonb_array_elements(showcase)->>'ref' FROM ios_profile_ext WHERE user_id = $1)",
        )
        .bind(&id)
        .fetch_all(&st.db)
        .await
        .unwrap_or_default();
        out.insert("pinned_playlists".into(), Value::Array(pls));
    }
    // A visit, counted once a day (the existing profile-view table).
    if rel != Rel::Me {
        let _ = sqlx::query(
            "INSERT INTO ios_social_profile_views (id, viewer_user_id, profile_user_id) SELECT $3, $1, $2 \
             WHERE NOT EXISTS (SELECT 1 FROM ios_social_profile_views WHERE viewer_user_id = $1 AND profile_user_id = $2 AND viewed_at > NOW() - INTERVAL '1 day')",
        )
        .bind(&u.id)
        .bind(&id)
        .bind(uuid::Uuid::new_v4().to_string())
        .execute(&st.db)
        .await;
    }
    Ok(Json(Value::Object(out)))
}

async fn presence_of(st: &AppState, id: &str) -> ApiResult<Value> {
    let r: Option<(bool, Option<String>, Option<String>, Option<String>, Option<String>, Option<f64>, Option<chrono::NaiveDateTime>, Option<f64>, Option<String>)> = sqlx::query_as(
        "SELECT is_playing AND last_seen_at > NOW() - INTERVAL '3 minutes', now_playing_title, now_playing_artist, now_playing_artwork_url, track_url, position_secs, position_at, duration_secs, source_track_id \
         FROM ios_presence_state WHERE user_id = $1",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let Some(r) = r else { return Ok(Value::Null) };
    if !r.0 {
        return Ok(Value::Null);
    }
    // Extrapolate the position to now (the client reports every ~15 s).
    let pos = match (r.5, r.6) {
        (Some(p), Some(at)) => {
            let el = (chrono::Utc::now().naive_utc() - at).num_milliseconds() as f64 / 1000.0;
            let p = p + el.clamp(0.0, 600.0);
            Some(r.7.map(|d| p.min(d)).unwrap_or(p))
        }
        _ => None,
    };
    Ok(json!({"title": r.1, "artist": r.2, "artwork_url": r.3, "track_url": r.4, "position_secs": pos, "duration_secs": r.7, "source_track_id": r.8}))
}

async fn listen_along(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if id == u.id || blocked(&st, &u.id, &id).await? || !is_friend(&st, &u.id, &id).await? {
        return Err(AppError::not_found("Not available"));
    }
    if crate::routes::social_plus::is_ghost(&st, &id).await {
        return Ok(Json(Value::Null));
    }
    let share: Option<bool> = sqlx::query_scalar("SELECT share_now_playing FROM ios_social_profiles WHERE user_id = $1").bind(&id).fetch_optional(&st.db).await?;
    if share == Some(false) {
        return Ok(Json(Value::Null));
    }
    // Section privacy applies too.
    let rel = relation(&st, &u.id, &id).await?;
    let ext = ext_json(ext_row(&st, &id).await?);
    if rel < level_needed(ext["privacy"].get("now_playing"), Rel::Friend) {
        return Ok(Json(Value::Null));
    }
    Ok(Json(presence_of(&st, &id).await?))
}

#[derive(Deserialize)]
struct GuestbookIn {
    body: Option<String>,
    song: Option<Value>,
}

async fn guestbook_post(State(st): State<AppState>, u: User, Path(id): Path<String>, J(b): J<GuestbookIn>) -> ApiResult<Json<Value>> {
    if id == u.id {
        return Err(AppError::bad_request("That's your own guestbook"));
    }
    if blocked(&st, &u.id, &id).await? || !is_friend(&st, &u.id, &id).await? {
        return Err(AppError::forbidden("Only friends can sign a guestbook"));
    }
    rate_limit(&u.id, "guestbook", 10, Duration::from_secs(3600))?;
    let body = clean_text(b.body.as_deref(), 280, false)?;
    let song = b.song.as_ref().map(|s| small_json(s, 1024)).transpose()?;
    if body.is_none() && song.is_none() {
        return Err(AppError::bad_request("Leave a song or a note"));
    }
    let cid = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO ios_social_profile_comments (id, profile_user_id, author_user_id, body, approved, song) VALUES ($1, $2, $3, $4, FALSE, $5)")
        .bind(&cid)
        .bind(&id)
        .bind(&u.id)
        .bind(body.unwrap_or_default())
        .bind(song)
        .execute(&st.db)
        .await?;
    let name = display_name(&st, &u.id).await;
    let _ = st.create_notification(&id, "guestbook", "Guestbook", &format!("{name} signed your guestbook — approve it to show it"), json!({"comment_id": cid}), false).await;
    Ok(Json(json!({"id": cid, "pending": true})))
}

async fn guestbook_pending(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('id', c.id, 'body', c.body, 'song', c.song, 'author', json_build_object('user_id', a.id, 'username', a.username, 'display_name', a.display_name), 'created_at', lumi_iso(c.created_at)) \
         FROM ios_social_profile_comments c JOIN ios_users a ON a.id = c.author_user_id WHERE c.profile_user_id = $1 AND NOT c.approved ORDER BY c.created_at DESC LIMIT 100",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(rows)))
}

async fn guestbook_answer(State(st): State<AppState>, u: User, Path((cid, action)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    let n = match action.as_str() {
        "approve" => sqlx::query("UPDATE ios_social_profile_comments SET approved = TRUE WHERE id = $1 AND profile_user_id = $2").bind(&cid).bind(&u.id).execute(&st.db).await?.rows_affected(),
        "reject" => sqlx::query("DELETE FROM ios_social_profile_comments WHERE id = $1 AND profile_user_id = $2").bind(&cid).bind(&u.id).execute(&st.db).await?.rows_affected(),
        _ => return Err(AppError::bad_request("approve or reject")),
    };
    if n == 0 {
        return Err(AppError::not_found("Not found"));
    }
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct RangeQ {
    range: Option<String>,
    period: Option<String>,
}

/// Stats from play history (plays deduplicated across devices: the same
/// title within a minute counts once).
async fn stats_for(st: &AppState, user: &str, range: &str) -> ApiResult<Value> {
    let interval = match range {
        "week" => "7 days",
        "year" => "365 days",
        "all" => "100 years",
        _ => "30 days",
    };
    stats_between(st, user, &format!("NOW() - INTERVAL '{interval}'"), "NOW()").await
}

async fn stats_between(st: &AppState, user: &str, from_sql: &str, to_sql: &str) -> ApiResult<Value> {
    let base = format!(
        "WITH p AS (SELECT DISTINCT ON (LOWER(title), date_trunc('minute', played_at)) title, COALESCE(artist, '') AS artist, played_at, GREATEST(listen_seconds, 0) AS secs \
         FROM ios_play_history WHERE user_id = $1 AND played_at >= {from_sql} AND played_at < {to_sql})"
    );
    let totals: (i64, Option<i64>, i64, i64) = sqlx::query_as(&format!(
        "{base} SELECT COUNT(*), SUM(secs)::BIGINT, COUNT(DISTINCT NULLIF(artist, '')), COUNT(DISTINCT date_trunc('day', played_at)) FROM p"
    ))
    .bind(user)
    .fetch_one(&st.db)
    .await?;
    let top_artists: Vec<(String, i64)> =
        sqlx::query_as(&format!("{base} SELECT artist, COUNT(*) FROM p WHERE artist <> '' GROUP BY artist ORDER BY 2 DESC LIMIT 10")).bind(user).fetch_all(&st.db).await?;
    let top_songs: Vec<(String, String, i64)> =
        sqlx::query_as(&format!("{base} SELECT MIN(title), artist, COUNT(*) FROM p GROUP BY LOWER(title), artist ORDER BY 3 DESC LIMIT 10")).bind(user).fetch_all(&st.db).await?;
    let biggest: Option<(chrono::NaiveDate, i64)> =
        sqlx::query_as(&format!("{base} SELECT played_at::date, COUNT(*) FROM p GROUP BY 1 ORDER BY 2 DESC LIMIT 1")).bind(user).fetch_optional(&st.db).await?;
    let new_artists: i64 = sqlx::query_scalar(&format!(
        "{base} SELECT COUNT(DISTINCT artist) FROM p WHERE artist <> '' AND NOT EXISTS (SELECT 1 FROM ios_play_history h WHERE h.user_id = $1 AND h.artist = p.artist AND h.played_at < {from_sql})"
    ))
    .bind(user)
    .fetch_one(&st.db)
    .await
    .unwrap_or(0);
    // Streak: consecutive days up to today with any play.
    let days: Vec<chrono::NaiveDate> =
        sqlx::query_scalar("SELECT DISTINCT played_at::date FROM ios_play_history WHERE user_id = $1 AND played_at > NOW() - INTERVAL '400 days' ORDER BY 1 DESC")
            .bind(user)
            .fetch_all(&st.db)
            .await?;
    Ok(json!({
        "plays": totals.0, "minutes": totals.1.unwrap_or(0) / 60, "artists": totals.2, "active_days": totals.3,
        "top_artists": top_artists.into_iter().map(|(a, n)| json!({"artist": a, "plays": n})).collect::<Vec<_>>(),
        "top_songs": top_songs.into_iter().map(|(t, a, n)| json!({"title": t, "artist": a, "plays": n})).collect::<Vec<_>>(),
        "biggest_day": biggest.map(|(d, n)| json!({"day": d.to_string(), "plays": n})),
        "new_artists": new_artists,
        "streak_days": streak(&days, chrono::Utc::now().date_naive()),
    }))
}

/// Consecutive days ending today (or yesterday, so a streak isn't lost
/// before today's first song).
pub(crate) fn streak(days_desc: &[chrono::NaiveDate], today: chrono::NaiveDate) -> u32 {
    let mut expect = today;
    let mut n = 0;
    for (i, d) in days_desc.iter().enumerate() {
        if i == 0 && *d == today - chrono::Duration::days(1) {
            expect = *d;
        }
        if *d == expect {
            n += 1;
            expect -= chrono::Duration::days(1);
        } else if *d < expect {
            break;
        }
    }
    n
}

async fn stats(State(st): State<AppState>, u: User, Q(q): Q<RangeQ>) -> ApiResult<Json<Value>> {
    Ok(Json(stats_for(&st, &u.id, q.range.as_deref().unwrap_or("month")).await?))
}

/// Rewind: a month ("2026-11") or a year ("2026").
async fn rewind(State(st): State<AppState>, u: User, Q(q): Q<RangeQ>) -> ApiResult<Json<Value>> {
    let p = q.period.unwrap_or_default();
    let (from, to) = if let Some((y, m)) = p.split_once('-') {
        let (y, m): (i32, u32) = (y.parse().map_err(|_| AppError::bad_request("period"))?, m.parse().map_err(|_| AppError::bad_request("period"))?);
        let from = chrono::NaiveDate::from_ymd_opt(y, m, 1).ok_or_else(|| AppError::bad_request("period"))?;
        let to = if m == 12 { chrono::NaiveDate::from_ymd_opt(y + 1, 1, 1) } else { chrono::NaiveDate::from_ymd_opt(y, m + 1, 1) }.ok_or_else(|| AppError::bad_request("period"))?;
        (from, to)
    } else {
        let y: i32 = p.parse().map_err(|_| AppError::bad_request("period is YYYY or YYYY-MM"))?;
        (chrono::NaiveDate::from_ymd_opt(y, 1, 1).ok_or_else(|| AppError::bad_request("period"))?, chrono::NaiveDate::from_ymd_opt(y + 1, 1, 1).ok_or_else(|| AppError::bad_request("period"))?)
    };
    let mut v = stats_between(&st, &u.id, &format!("'{from}'::timestamp"), &format!("'{to}'::timestamp")).await?;
    v["period"] = json!(p);
    Ok(Json(v))
}

// ---- badges -----------------------------------------------------------------------------------

/// Badge id, title, and the rule (checked here from real data).
const BADGES: &[(&str, &str)] = &[
    ("streak_7", "7-day streak"),
    ("streak_30", "30-day streak"),
    ("streak_100", "100-day streak"),
    ("plays_1000", "1,000 songs"),
    ("plays_10000", "10,000 songs"),
    ("artists_100", "100 artists"),
    ("drops_25", "Shared 25 songs"),
    ("party_host", "Party host"),
    ("night_owl", "Night owl"),
    ("guestbook_10", "10 guestbook notes"),
];

async fn compute_badges(st: &AppState, user: &str) -> ApiResult<Vec<&'static str>> {
    let mut got = Vec::new();
    let days: Vec<chrono::NaiveDate> =
        sqlx::query_scalar("SELECT DISTINCT played_at::date FROM ios_play_history WHERE user_id = $1 AND played_at > NOW() - INTERVAL '400 days' ORDER BY 1 DESC")
            .bind(user)
            .fetch_all(&st.db)
            .await?;
    // Best run anywhere in the window (not only the current one).
    let mut best = 0u32;
    let mut run = 0u32;
    let mut prev: Option<chrono::NaiveDate> = None;
    for d in &days {
        run = if prev.is_some_and(|p| p - chrono::Duration::days(1) == *d) { run + 1 } else { 1 };
        best = best.max(run);
        prev = Some(*d);
    }
    for (n, id) in [(7, "streak_7"), (30, "streak_30"), (100, "streak_100")] {
        if best >= n {
            got.push(id);
        }
    }
    let (plays, artists): (i64, i64) =
        sqlx::query_as("SELECT COUNT(*), COUNT(DISTINCT artist) FROM ios_play_history WHERE user_id = $1").bind(user).fetch_one(&st.db).await?;
    if plays >= 1000 {
        got.push("plays_1000");
    }
    if plays >= 10_000 {
        got.push("plays_10000");
    }
    if artists >= 100 {
        got.push("artists_100");
    }
    let drops: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_social_drops WHERE from_user_id = $1 AND kind = 'song'").bind(user).fetch_one(&st.db).await?;
    if drops >= 25 {
        got.push("drops_25");
    }
    let party: Option<i32> = sqlx::query_scalar("SELECT 1 FROM ios_party_requests WHERE user_id = $1 AND status IN ('accepted', 'played') LIMIT 1").bind(user).fetch_optional(&st.db).await?;
    if party.is_some() {
        got.push("party_host");
    }
    let night: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_play_history WHERE user_id = $1 AND EXTRACT(HOUR FROM played_at) BETWEEN 1 AND 4").bind(user).fetch_one(&st.db).await?;
    if night >= 200 {
        got.push("night_owl");
    }
    let gb: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_social_profile_comments WHERE profile_user_id = $1 AND approved").bind(user).fetch_one(&st.db).await?;
    if gb >= 10 {
        got.push("guestbook_10");
    }
    Ok(got)
}

/// Earned badges (new ones are stored with the day they were first seen).
async fn badges_of(st: &AppState, user: &str) -> ApiResult<Value> {
    for b in compute_badges(st, user).await? {
        sqlx::query("INSERT INTO ios_badges (user_id, badge) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(user).bind(b).execute(&st.db).await?;
    }
    let rows: Vec<(String, chrono::NaiveDateTime)> = sqlx::query_as("SELECT badge, earned_at FROM ios_badges WHERE user_id = $1 ORDER BY earned_at").bind(user).fetch_all(&st.db).await?;
    Ok(Value::Array(
        rows.into_iter()
            .filter_map(|(b, at)| BADGES.iter().find(|(id, _)| *id == b).map(|(id, t)| json!({"id": id, "title": t, "earned_at": at.and_utc().to_rfc3339()})))
            .collect(),
    ))
}

async fn badges(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if blocked(&st, &u.id, &id).await? {
        return Err(AppError::not_found("User not found"));
    }
    rate_limit(&u.id, "badges", 120, Duration::from_secs(3600))?;
    Ok(Json(badges_of(&st, &id).await?))
}

// ---- taste match ------------------------------------------------------------------------------

/// Taste Match: weighted overlap of the two listeners' top artists over
/// 90 days (cosine of play counts), songs both played 3+ times, and the
/// other person's favourites you've never played.
async fn taste_between(st: &AppState, me: &str, them: &str, with_lists: bool) -> ApiResult<Value> {
    let q = "SELECT LOWER(artist), COUNT(*) FROM ios_play_history WHERE user_id = $1 AND artist IS NOT NULL AND artist <> '' AND played_at > NOW() - INTERVAL '90 days' GROUP BY 1 ORDER BY 2 DESC LIMIT 200";
    let a: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(q).bind(me).fetch_all(&st.db).await?.into_iter().collect();
    let b: HashMap<String, i64> = sqlx::query_as::<_, (String, i64)>(q).bind(them).fetch_all(&st.db).await?.into_iter().collect();
    let score = taste_score(&a, &b);
    let mut shared: Vec<(&String, i64)> = a.iter().filter_map(|(k, v)| b.get(k).map(|w| (k, v.min(w).to_owned()))).collect();
    shared.sort_by(|x, y| y.1.cmp(&x.1));
    let mut out = json!({"score": score, "shared_artists": shared.iter().take(8).map(|(k, _)| k.as_str()).collect::<Vec<_>>()});
    if with_lists {
        let both: Vec<(String, String)> = sqlx::query_as(
            "SELECT MIN(a.title), COALESCE(MIN(a.artist), '') FROM ios_play_history a WHERE a.user_id = $1 AND a.played_at > NOW() - INTERVAL '180 days' GROUP BY LOWER(a.title) HAVING COUNT(*) >= 3 \
             INTERSECT SELECT MIN(b.title), COALESCE(MIN(b.artist), '') FROM ios_play_history b WHERE b.user_id = $2 AND b.played_at > NOW() - INTERVAL '180 days' GROUP BY LOWER(b.title) HAVING COUNT(*) >= 3 LIMIT 20",
        )
        .bind(me)
        .bind(them)
        .fetch_all(&st.db)
        .await?;
        let theirs: Vec<(String, String, i64)> = sqlx::query_as(
            "SELECT MIN(title), COALESCE(MIN(artist), ''), COUNT(*) FROM ios_play_history h WHERE user_id = $2 AND played_at > NOW() - INTERVAL '90 days' \
             AND NOT EXISTS (SELECT 1 FROM ios_play_history m WHERE m.user_id = $1 AND LOWER(m.title) = LOWER(h.title)) GROUP BY LOWER(title) ORDER BY 3 DESC LIMIT 15",
        )
        .bind(me)
        .bind(them)
        .fetch_all(&st.db)
        .await?;
        out["both_love"] = json!(both.into_iter().map(|(t, a)| json!({"title": t, "artist": a})).collect::<Vec<_>>());
        out["you_might_like"] = json!(theirs.into_iter().map(|(t, a, _)| json!({"title": t, "artist": a})).collect::<Vec<_>>());
    }
    Ok(out)
}

/// 0…100: cosine similarity of artist play counts (square-rooted, so one
/// obsession doesn't dominate).
pub(crate) fn taste_score(a: &HashMap<String, i64>, b: &HashMap<String, i64>) -> u32 {
    let f = |v: i64| (v.max(0) as f64).sqrt();
    let dot: f64 = a.iter().filter_map(|(k, v)| b.get(k).map(|w| f(*v) * f(*w))).sum();
    let na: f64 = a.values().map(|v| f(*v).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = b.values().map(|v| f(*v).powi(2)).sum::<f64>().sqrt();
    if na == 0.0 || nb == 0.0 {
        return 0;
    }
    ((dot / (na * nb)).clamp(0.0, 1.0) * 100.0).round() as u32
}

async fn taste(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if blocked(&st, &u.id, &id).await? || !is_friend(&st, &u.id, &id).await? {
        return Err(AppError::not_found("Not available"));
    }
    rate_limit(&u.id, "taste", 120, Duration::from_secs(3600))?;
    Ok(Json(taste_between(&st, &u.id, &id, true).await?))
}

// ---- close friends ----------------------------------------------------------------------------

async fn close_list(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT friend_id FROM ios_close_friends WHERE user_id = $1").bind(&u.id).fetch_all(&st.db).await?;
    Ok(Json(json!(ids)))
}

async fn close_add(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if !is_friend(&st, &u.id, &id).await? {
        return Err(AppError::bad_request("Only friends can be Close Friends"));
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_close_friends WHERE user_id = $1").bind(&u.id).fetch_one(&st.db).await?;
    if n >= 50 {
        return Err(AppError::bad_request("Up to 50 Close Friends"));
    }
    sqlx::query("INSERT INTO ios_close_friends (user_id, friend_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(&u.id).bind(&id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

async fn close_remove(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM ios_close_friends WHERE user_id = $1 AND friend_id = $2").bind(&u.id).bind(&id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

/// A close friend dropped a song or opened a room: tell the friends who
/// marked *them* close and turned that alert on (quiet hours respected,
/// one alert per sender per 10 minutes).
pub(crate) async fn close_friend_alert(st: &AppState, from: &str, kind: &str, what: &str) {
    if crate::routes::social_plus::is_ghost(st, from).await {
        return;
    }
    let key = format!("alert|{from}|{kind}");
    if RATE.get(&key).is_some() {
        return;
    }
    RATE.set_ttl(key, 1, Duration::from_secs(600));
    let rows: Vec<(String, Value)> = sqlx::query_as(
        "SELECT c.user_id, COALESCE(e.alerts, '{}'::jsonb) FROM ios_close_friends c LEFT JOIN ios_profile_ext e ON e.user_id = c.user_id WHERE c.friend_id = $1",
    )
    .bind(from)
    .fetch_all(&st.db)
    .await
    .unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    let name = display_name(st, from).await;
    let hour = chrono::Utc::now().format("%H").to_string().parse::<i64>().unwrap_or(12);
    for (to, alerts) in rows {
        if alerts.get(kind).and_then(Value::as_bool) != Some(true) {
            continue;
        }
        // Quiet hours in UTC hours [from, to) the app converts from local time.
        if let (Some(qf), Some(qt)) = (alerts.get("quiet_from").and_then(Value::as_i64), alerts.get("quiet_to").and_then(Value::as_i64)) {
            let quiet = if qf <= qt { hour >= qf && hour < qt } else { hour >= qf || hour < qt };
            if quiet {
                continue;
            }
        }
        if matches!(blocked(st, from, &to).await, Ok(true)) {
            continue;
        }
        let body = match kind {
            "room" => format!("{name} opened a listening room — join with code {what}"),
            _ => format!("{name} dropped “{what}”"),
        };
        let _ = st.create_notification(&to, "close_friend", "Close Friends", &body, json!({"from": from, "kind": kind}), false).await;
    }
}

// ---- moments ----------------------------------------------------------------------------------

#[derive(Deserialize)]
struct MomentQ {
    track_key: String,
}

fn track_key_ok(k: &str) -> ApiResult<String> {
    let k = k.trim().to_lowercase();
    if k.is_empty() || k.len() > 200 {
        return Err(AppError::bad_request("track_key"));
    }
    Ok(k)
}

async fn moments(State(st): State<AppState>, u: User, Q(q): Q<MomentQ>) -> ApiResult<Json<Value>> {
    let key = track_key_ok(&q.track_key)?;
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('id', m.id, 'at_secs', m.at_secs, 'emoji', m.emoji, 'body', m.body, 'mine', m.user_id = $2, \
           'user', json_build_object('user_id', u.id, 'username', u.username, 'display_name', u.display_name), 'created_at', lumi_iso(m.created_at)) \
         FROM ios_social_moments m JOIN ios_users u ON u.id = m.user_id \
         WHERE m.track_key = $1 AND (m.user_id = $2 OR (EXISTS (SELECT 1 FROM ios_social_friends f WHERE f.user_id = $2 AND f.friend_id = m.user_id) \
           AND NOT EXISTS (SELECT 1 FROM ios_social_mutes x WHERE x.user_id = $2 AND x.muted_id = m.user_id))) \
         ORDER BY m.at_secs LIMIT 200",
    )
    .bind(&key)
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(rows)))
}

#[derive(Deserialize)]
struct MomentIn {
    track_key: String,
    at_secs: f64,
    emoji: Option<String>,
    body: Option<String>,
}

async fn moment_post(State(st): State<AppState>, u: User, J(b): J<MomentIn>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "moment", 60, Duration::from_secs(3600))?;
    let key = track_key_ok(&b.track_key)?;
    if !(b.at_secs.is_finite() && (0.0..86_400.0).contains(&b.at_secs)) {
        return Err(AppError::bad_request("at_secs"));
    }
    let emoji = clean_text(b.emoji.as_deref(), 16, false)?;
    let body = clean_text(b.body.as_deref(), 140, false)?;
    if emoji.is_none() && body.is_none() {
        return Err(AppError::bad_request("A reaction needs an emoji or a few words"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO ios_social_moments (id, user_id, track_key, at_secs, emoji, body) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(&id)
        .bind(&u.id)
        .bind(&key)
        .bind(b.at_secs)
        .bind(emoji)
        .bind(body)
        .execute(&st.db)
        .await?;
    Ok(Json(json!({"id": id})))
}

async fn moment_delete(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM ios_social_moments WHERE id = $1 AND user_id = $2").bind(&id).bind(&u.id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

// ---- weekly challenges ------------------------------------------------------------------------

const THEMES: &[&str] = &[
    "A song that sounds like summer",
    "Your favourite opening 10 seconds",
    "A song in a language you don't speak",
    "The best song from before you were born",
    "A song for a long drive at night",
    "An underrated B-side",
    "A song that never fails to cheer you up",
    "The best cover version",
    "A song with an incredible bass line",
    "Something to dance to in the kitchen",
    "A song you'd play at a wedding",
    "The perfect rainy-day song",
    "A song from a video game or film",
    "An instrumental that says everything",
    "A song you discovered this month",
    "The best duet",
];

pub(crate) fn iso_week(d: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let w = d.iso_week();
    format!("{}W{:02}", w.year() % 10_000, w.week())
}

pub(crate) fn theme_for(week: &str) -> &'static str {
    let h = week.bytes().fold(5381u64, |h, b| h.wrapping_mul(33) ^ b as u64);
    THEMES[(h % THEMES.len() as u64) as usize]
}

async fn challenge(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let today = chrono::Utc::now().date_naive();
    let week = iso_week(today);
    let last = iso_week(today - chrono::Duration::days(7));
    sqlx::query("INSERT INTO ios_challenges (week, theme) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(&week).bind(theme_for(&week)).execute(&st.db).await?;
    let theme: String = sqlx::query_scalar("SELECT theme FROM ios_challenges WHERE week = $1").bind(&week).fetch_one(&st.db).await?;
    let entries_q = "SELECT json_build_object('user_id', e.user_id, 'name', COALESCE(NULLIF(u.display_name, ''), u.username), 'title', e.title, 'artist', e.artist, 'track_url', e.track_url, \
           'source_track_id', e.source_track_id, 'votes', (SELECT COUNT(*) FROM ios_challenge_votes v WHERE v.week = e.week AND v.entry_user_id = e.user_id)) \
         FROM ios_challenge_entries e JOIN ios_users u ON u.id = e.user_id \
         WHERE e.week = $1 AND (e.user_id = $2 OR EXISTS (SELECT 1 FROM ios_social_friends f WHERE f.user_id = $2 AND f.friend_id = e.user_id)) ORDER BY e.created_at";
    let entries: Vec<Value> = sqlx::query_scalar(entries_q).bind(&week).bind(&u.id).fetch_all(&st.db).await?;
    let mut last_entries: Vec<Value> = sqlx::query_scalar(entries_q).bind(&last).bind(&u.id).fetch_all(&st.db).await?;
    last_entries.sort_by_key(|e| std::cmp::Reverse(e["votes"].as_i64().unwrap_or(0)));
    let my_vote: Option<String> = sqlx::query_scalar("SELECT entry_user_id FROM ios_challenge_votes WHERE week = $1 AND voter_id = $2").bind(&week).bind(&u.id).fetch_optional(&st.db).await?;
    let last_theme: Option<String> = sqlx::query_scalar("SELECT theme FROM ios_challenges WHERE week = $1").bind(&last).fetch_optional(&st.db).await?;
    Ok(Json(json!({"week": week, "theme": theme, "entries": entries, "my_vote": my_vote,
        "last_week": {"week": last, "theme": last_theme, "results": last_entries.into_iter().take(5).collect::<Vec<_>>()}})))
}

#[derive(Deserialize)]
struct EntryIn {
    title: String,
    artist: Option<String>,
    track_url: Option<String>,
    source_track_id: Option<String>,
}

async fn challenge_entry(State(st): State<AppState>, u: User, J(b): J<EntryIn>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "challenge_entry", 20, Duration::from_secs(3600))?;
    let week = iso_week(chrono::Utc::now().date_naive());
    let title = clean_text(Some(&b.title), 300, false)?.ok_or_else(|| AppError::bad_request("Pick a song"))?;
    sqlx::query(
        "INSERT INTO ios_challenge_entries (week, user_id, title, artist, track_url, source_track_id) VALUES ($1, $2, $3, $4, $5, $6) \
         ON CONFLICT (week, user_id) DO UPDATE SET title = EXCLUDED.title, artist = EXCLUDED.artist, track_url = EXCLUDED.track_url, source_track_id = EXCLUDED.source_track_id, created_at = NOW()",
    )
    .bind(&week)
    .bind(&u.id)
    .bind(title)
    .bind(clean_text(b.artist.as_deref(), 300, false)?)
    .bind(b.track_url.filter(|t| t.len() <= 2000 && t.starts_with("http")))
    .bind(b.source_track_id.map(|s| s.chars().take(160).collect::<String>()))
    .execute(&st.db)
    .await?;
    // Changing your entry clears votes for the old one.
    sqlx::query("DELETE FROM ios_challenge_votes WHERE week = $1 AND entry_user_id = $2").bind(&week).bind(&u.id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct VoteIn {
    user_id: String,
}

async fn challenge_vote(State(st): State<AppState>, u: User, J(b): J<VoteIn>) -> ApiResult<Json<Value>> {
    let week = iso_week(chrono::Utc::now().date_naive());
    if b.user_id == u.id {
        return Err(AppError::bad_request("Vote for someone else's song"));
    }
    if !is_friend(&st, &u.id, &b.user_id).await? {
        return Err(AppError::forbidden("Vote for a friend's song"));
    }
    let exists: Option<i32> = sqlx::query_scalar("SELECT 1 FROM ios_challenge_entries WHERE week = $1 AND user_id = $2").bind(&week).bind(&b.user_id).fetch_optional(&st.db).await?;
    if exists.is_none() {
        return Err(AppError::not_found("No entry"));
    }
    sqlx::query("INSERT INTO ios_challenge_votes (week, voter_id, entry_user_id) VALUES ($1, $2, $3) ON CONFLICT (week, voter_id) DO UPDATE SET entry_user_id = EXCLUDED.entry_user_id")
        .bind(&week)
        .bind(&u.id)
        .bind(&b.user_id)
        .execute(&st.db)
        .await?;
    Ok(Json(json!({"ok": true})))
}

// ---- inbox, mutes, reports, streaks -----------------------------------------------------------

async fn inbox(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let drops: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('type', 'drop', 'id', d.id, 'kind', d.kind, 'title', d.title, 'artist', d.artist, 'track_url', d.track_url, 'source_track_id', d.source_track_id, \
           'start_secs', d.start_secs, 'note', d.note, 'emoji', d.emoji, 'seen', d.seen_at IS NOT NULL, 'at', lumi_iso(d.created_at), \
           'from', json_build_object('user_id', u.id, 'username', u.username, 'display_name', u.display_name)) \
         FROM ios_social_drops d JOIN ios_users u ON u.id = d.from_user_id \
         WHERE d.to_user_id = $1 AND d.created_at > NOW() - INTERVAL '30 days' \
           AND NOT EXISTS (SELECT 1 FROM ios_social_mutes m WHERE m.user_id = $1 AND m.muted_id = d.from_user_id) \
         ORDER BY d.created_at DESC LIMIT 100",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let requests: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('type', 'friend_request', 'id', r.id, 'at', lumi_iso(r.created_at), 'from', json_build_object('user_id', u.id, 'username', u.username, 'display_name', u.display_name)) \
         FROM ios_social_friend_requests r JOIN ios_users u ON u.id = r.from_user_id WHERE r.to_user_id = $1 AND r.status = 'pending' ORDER BY r.created_at DESC LIMIT 50",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await
    .unwrap_or_default();
    let guestbook: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('type', 'guestbook', 'id', c.id, 'body', c.body, 'song', c.song, 'at', lumi_iso(c.created_at), 'from', json_build_object('user_id', a.id, 'username', a.username, 'display_name', a.display_name)) \
         FROM ios_social_profile_comments c JOIN ios_users a ON a.id = c.author_user_id WHERE c.profile_user_id = $1 AND NOT c.approved ORDER BY c.created_at DESC LIMIT 50",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let mut all: Vec<Value> = drops.into_iter().chain(requests).chain(guestbook).collect();
    all.sort_by(|a, b| b["at"].as_str().unwrap_or("").cmp(a["at"].as_str().unwrap_or("")));
    let unread = all.iter().filter(|v| v["type"] != "drop" || v["seen"] == false).count();
    Ok(Json(json!({"items": all, "unread": unread})))
}

async fn mutes(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let ids: Vec<String> = sqlx::query_scalar("SELECT muted_id FROM ios_social_mutes WHERE user_id = $1").bind(&u.id).fetch_all(&st.db).await?;
    Ok(Json(json!(ids)))
}

async fn mute(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if id == u.id {
        return Err(AppError::bad_request("You can't mute yourself"));
    }
    sqlx::query("INSERT INTO ios_social_mutes (user_id, muted_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(&u.id).bind(&id).execute(&st.db).await.map_err(db)?;
    Ok(Json(json!({"ok": true})))
}

async fn unmute(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM ios_social_mutes WHERE user_id = $1 AND muted_id = $2").bind(&u.id).bind(&id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct ReportIn {
    user_id: String,
    kind: String,
    target_id: Option<String>,
    reason: Option<String>,
    #[serde(default)]
    block: bool,
}

async fn report(State(st): State<AppState>, u: User, J(b): J<ReportIn>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "report", 20, Duration::from_secs(86_400))?;
    if !matches!(b.kind.as_str(), "profile" | "guestbook" | "moment" | "drop" | "status" | "room" | "challenge") {
        return Err(AppError::bad_request("kind"));
    }
    let reason = clean_text(b.reason.as_deref(), 280, true)?;
    sqlx::query("INSERT INTO ios_social_reports (id, reporter_id, target_user_id, kind, target_id, reason) VALUES ($1, $2, $3, $4, $5, $6)")
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&u.id)
        .bind(&b.user_id)
        .bind(&b.kind)
        .bind(b.target_id.as_ref().map(|s| s.chars().take(64).collect::<String>()))
        .bind(reason)
        .execute(&st.db)
        .await?;
    // Reported content stops showing to the reporter right away.
    if let Some(t) = &b_target(&b) {
        match b.kind.as_str() {
            "moment" => {
                let _ = sqlx::query("INSERT INTO ios_social_mutes (user_id, muted_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(&u.id).bind(&b.user_id).execute(&st.db).await;
            }
            "guestbook" => {
                let _ = sqlx::query("UPDATE ios_social_profile_comments SET approved = FALSE WHERE id = $1 AND profile_user_id = $2").bind(t).bind(&u.id).execute(&st.db).await;
            }
            _ => {}
        }
    }
    if b.block {
        let _ = sqlx::query("INSERT INTO ios_social_blocks (user_id, blocked_id) VALUES ($1, $2) ON CONFLICT DO NOTHING").bind(&u.id).bind(&b.user_id).execute(&st.db).await;
        let _ = sqlx::query("DELETE FROM ios_social_friends WHERE (user_id = $1 AND friend_id = $2) OR (user_id = $2 AND friend_id = $1)").bind(&u.id).bind(&b.user_id).execute(&st.db).await;
    }
    Ok(Json(json!({"ok": true})))
}

fn b_target(b: &ReportIn) -> Option<String> {
    b.target_id.clone()
}

/// Share streaks: days in a row on which you and a friend each sent the
/// other a song (or opened one they sent).
async fn streaks(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, chrono::NaiveDate)> = sqlx::query_as(
        "SELECT CASE WHEN from_user_id = $1 THEN to_user_id ELSE from_user_id END, created_at::date FROM ios_social_drops \
         WHERE (from_user_id = $1 OR (to_user_id = $1 AND seen_at IS NOT NULL)) AND created_at > NOW() - INTERVAL '120 days' GROUP BY 1, 2 ORDER BY 2 DESC",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let mut by: HashMap<String, Vec<chrono::NaiveDate>> = HashMap::new();
    for (f, d) in rows {
        by.entry(f).or_default().push(d);
    }
    let today = chrono::Utc::now().date_naive();
    let mut out: Vec<Value> = Vec::new();
    for (f, mut days) in by {
        days.dedup();
        let n = streak(&days, today);
        if n >= 2 {
            out.push(json!({"user_id": f, "name": display_name(&st, &f).await, "days": n}));
        }
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["days"].as_u64().unwrap_or(0)));
    Ok(Json(Value::Array(out)))
}

/// Friends of friends who opted in, ranked by Taste Match.
async fn suggestions(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "suggestions", 30, Duration::from_secs(3600))?;
    let me_on: Option<bool> = sqlx::query_scalar("SELECT discoverable FROM ios_profile_ext WHERE user_id = $1").bind(&u.id).fetch_optional(&st.db).await?;
    if me_on != Some(true) {
        return Ok(Json(json!({"opted_in": false, "people": []})));
    }
    let cands: Vec<(String, i64)> = sqlx::query_as(
        "SELECT f2.friend_id, COUNT(*) FROM ios_social_friends f1 JOIN ios_social_friends f2 ON f2.user_id = f1.friend_id \
         JOIN ios_profile_ext e ON e.user_id = f2.friend_id AND e.discoverable \
         WHERE f1.user_id = $1 AND f2.friend_id <> $1 \
           AND NOT EXISTS (SELECT 1 FROM ios_social_friends x WHERE x.user_id = $1 AND x.friend_id = f2.friend_id) \
           AND NOT EXISTS (SELECT 1 FROM ios_social_blocks b WHERE (b.user_id = $1 AND b.blocked_id = f2.friend_id) OR (b.user_id = f2.friend_id AND b.blocked_id = $1)) \
         GROUP BY 1 ORDER BY 2 DESC LIMIT 25",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let mut people = Vec::new();
    for (id, mutual) in cands {
        let t = taste_between(&st, &u.id, &id, false).await?;
        people.push(json!({"user_id": id, "name": display_name(&st, &id).await, "mutual_friends": mutual, "taste": t}));
    }
    people.sort_by_key(|p| std::cmp::Reverse(p["taste"]["score"].as_u64().unwrap_or(0) * 10 + p["mutual_friends"].as_u64().unwrap_or(0)));
    Ok(Json(json!({"opted_in": true, "people": people})))
}

#[derive(Deserialize)]
struct ArtistQ {
    name: String,
}

/// This week's plays of one artist among you and friends who opted in.
async fn artist_board(State(st): State<AppState>, u: User, Q(q): Q<ArtistQ>) -> ApiResult<Json<Value>> {
    let name = q.name.trim().to_lowercase();
    if name.is_empty() || name.len() > 200 {
        return Err(AppError::bad_request("name"));
    }
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT h.user_id, COUNT(*) FROM ios_play_history h LEFT JOIN ios_profile_ext e ON e.user_id = h.user_id \
         WHERE LOWER(h.artist) = $2 AND h.played_at > NOW() - INTERVAL '7 days' \
           AND (h.user_id = $1 OR (COALESCE(e.leaderboards, FALSE) AND EXISTS (SELECT 1 FROM ios_social_friends f WHERE f.user_id = $1 AND f.friend_id = h.user_id))) \
         GROUP BY 1 ORDER BY 2 DESC LIMIT 20",
    )
    .bind(&u.id)
    .bind(&name)
    .fetch_all(&st.db)
    .await?;
    let mut out = Vec::new();
    for (i, (id, n)) in rows.into_iter().enumerate() {
        out.push(json!({"rank": i + 1, "user_id": id, "name": display_name(&st, &id).await, "plays": n, "me": id == u.id}));
    }
    Ok(Json(Value::Array(out)))
}

// ---- collaborative playlist credits -----------------------------------------------------------

async fn can_see_playlist(st: &AppState, user: &str, pid: &str) -> ApiResult<bool> {
    let r: Option<i32> = sqlx::query_scalar(
        "SELECT 1 FROM ios_user_playlists p WHERE p.id = $2 AND (p.user_id = $1 OR EXISTS (SELECT 1 FROM ios_playlist_collaborators c WHERE c.playlist_id = p.id AND c.user_id = $1))",
    )
    .bind(user)
    .bind(pid)
    .fetch_optional(&st.db)
    .await?;
    Ok(r.is_some())
}

async fn playlist_credits(State(st): State<AppState>, u: User, Path(pid): Path<String>) -> ApiResult<Json<Value>> {
    if !can_see_playlist(&st, &u.id, &pid).await? {
        return Err(AppError::not_found("Playlist not found"));
    }
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('track_id', t.id, 'added_by', m.added_by, 'added_by_name', COALESCE(NULLIF(a.display_name, ''), a.username), 'likes', COALESCE(m.likes, '[]'::jsonb), \
           'liked', COALESCE(m.likes, '[]'::jsonb) ? $2) \
         FROM ios_playlist_tracks t LEFT JOIN ios_playlist_track_meta m ON m.track_id = t.id LEFT JOIN ios_users a ON a.id = m.added_by WHERE t.playlist_id = $1",
    )
    .bind(&pid)
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(rows)))
}

async fn playlist_mark_added(State(st): State<AppState>, u: User, Path((pid, tid)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    if !can_see_playlist(&st, &u.id, &pid).await? {
        return Err(AppError::not_found("Playlist not found"));
    }
    sqlx::query("INSERT INTO ios_playlist_track_meta (track_id, added_by) SELECT $1, $2 WHERE EXISTS (SELECT 1 FROM ios_playlist_tracks WHERE id = $1 AND playlist_id = $3) ON CONFLICT (track_id) DO NOTHING")
        .bind(&tid)
        .bind(&u.id)
        .bind(&pid)
        .execute(&st.db)
        .await?;
    // Batched change note for the other collaborators (one per 10 minutes per playlist).
    let key = format!("pl_change|{pid}");
    if RATE.get(&key).is_none() {
        RATE.set_ttl(key, 1, Duration::from_secs(600));
        let others: Vec<String> = sqlx::query_scalar(
            "SELECT user_id FROM ios_playlist_collaborators WHERE playlist_id = $1 AND user_id <> $2 UNION SELECT user_id FROM ios_user_playlists WHERE id = $1 AND user_id <> $2",
        )
        .bind(&pid)
        .bind(&u.id)
        .fetch_all(&st.db)
        .await
        .unwrap_or_default();
        let name = display_name(&st, &u.id).await;
        let pname: String = sqlx::query_scalar("SELECT name FROM ios_user_playlists WHERE id = $1").bind(&pid).fetch_optional(&st.db).await?.unwrap_or_default();
        for o in others {
            let _ = st.create_notification(&o, "playlist_change", "Shared playlist", &format!("{name} added songs to {pname}"), json!({"playlist_id": pid}), false).await;
        }
    }
    Ok(Json(json!({"ok": true})))
}

async fn playlist_like(State(st): State<AppState>, u: User, Path((pid, tid)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    if !can_see_playlist(&st, &u.id, &pid).await? {
        return Err(AppError::not_found("Playlist not found"));
    }
    sqlx::query("INSERT INTO ios_playlist_track_meta (track_id) SELECT $1 WHERE EXISTS (SELECT 1 FROM ios_playlist_tracks WHERE id = $1 AND playlist_id = $2) ON CONFLICT DO NOTHING")
        .bind(&tid)
        .bind(&pid)
        .execute(&st.db)
        .await?;
    let liked: Option<bool> = sqlx::query_scalar(
        "UPDATE ios_playlist_track_meta SET likes = CASE WHEN likes ? $2 THEN likes - $2 ELSE likes || to_jsonb($2::text) END WHERE track_id = $1 RETURNING likes ? $2",
    )
    .bind(&tid)
    .bind(&u.id)
    .fetch_optional(&st.db)
    .await?;
    Ok(Json(json!({"liked": liked.unwrap_or(false)})))
}

// ---- room rules -------------------------------------------------------------------------------

async fn room_host(st: &AppState, code: &str) -> ApiResult<(String, String)> {
    sqlx::query_as("SELECT id, host_user_id FROM ios_listen_rooms WHERE room_code = $1").bind(code.to_uppercase()).fetch_optional(&st.db).await?.ok_or_else(|| AppError::not_found("Room not found"))
}

async fn room_rules_get(State(st): State<AppState>, _u: User, Path(code): Path<String>) -> ApiResult<Json<Value>> {
    let r: Option<(i32, i32, bool)> = sqlx::query_as("SELECT max_adds_per_guest, skip_votes, friends_only FROM ios_room_rules WHERE code = $1").bind(code.to_uppercase()).fetch_optional(&st.db).await?;
    let (m, s, f) = r.unwrap_or((5, 0, false));
    Ok(Json(json!({"max_adds_per_guest": m, "skip_votes": s, "friends_only": f})))
}

#[derive(Deserialize)]
struct RulesIn {
    max_adds_per_guest: Option<i32>,
    skip_votes: Option<i32>,
    friends_only: Option<bool>,
}

async fn room_rules_set(State(st): State<AppState>, u: User, Path(code): Path<String>, J(b): J<RulesIn>) -> ApiResult<Json<Value>> {
    let (_, host) = room_host(&st, &code).await?;
    if host != u.id {
        return Err(AppError::forbidden("Only the host sets the rules"));
    }
    sqlx::query(
        "INSERT INTO ios_room_rules (code, max_adds_per_guest, skip_votes, friends_only) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (code) DO UPDATE SET max_adds_per_guest = EXCLUDED.max_adds_per_guest, skip_votes = EXCLUDED.skip_votes, friends_only = EXCLUDED.friends_only",
    )
    .bind(code.to_uppercase())
    .bind(b.max_adds_per_guest.unwrap_or(5).clamp(1, 50))
    .bind(b.skip_votes.unwrap_or(0).clamp(0, 50))
    .bind(b.friends_only.unwrap_or(false))
    .execute(&st.db)
    .await?;
    Ok(Json(json!({"ok": true})))
}

/// Called by the room queue before a guest adds a song.
pub(crate) async fn room_add_allowed(st: &AppState, code: &str, room_id: &str, user: &str) -> ApiResult<()> {
    let r: Option<(i32, bool)> = sqlx::query_as("SELECT max_adds_per_guest, friends_only FROM ios_room_rules WHERE code = $1").bind(code.to_uppercase()).fetch_optional(&st.db).await?;
    let Some((max, friends_only)) = r else { return Ok(()) };
    let host: String = sqlx::query_scalar("SELECT host_user_id FROM ios_listen_rooms WHERE id = $1").bind(room_id).fetch_one(&st.db).await?;
    if host == user {
        return Ok(());
    }
    if friends_only && !is_friend(st, &host, user).await? {
        return Err(AppError::forbidden("This room only takes songs from the host's friends"));
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_room_queue WHERE room_id = $1 AND added_by_user_id = $2").bind(room_id).bind(user).fetch_one(&st.db).await?;
    if n >= max as i64 {
        return Err(AppError::new(429, format!("The host allows {max} songs per guest")));
    }
    Ok(())
}

// ---- devices ----------------------------------------------------------------------------------

fn device_header(h: &HeaderMap) -> Option<String> {
    h.get("x-lumi-device").and_then(|v| v.to_str().ok()).map(|s| s.trim().chars().take(64).collect::<String>()).filter(|s| !s.is_empty())
}

/// 401 for a device the account signed out remotely.
async fn check_device(st: &AppState, user: &str, device: Option<&str>) -> ApiResult<()> {
    let Some(d) = device else { return Ok(()) };
    let revoked: Option<bool> = sqlx::query_scalar("SELECT revoked FROM ios_devices WHERE user_id = $1 AND device_id = $2").bind(user).bind(d).fetch_optional(&st.db).await?;
    if revoked == Some(true) {
        return Err(AppError::unauthorized("This device was signed out from another device"));
    }
    let _ = sqlx::query("UPDATE ios_devices SET last_seen = NOW() WHERE user_id = $1 AND device_id = $2").bind(user).bind(d).execute(&st.db).await;
    Ok(())
}

#[derive(Deserialize)]
struct DeviceIn {
    device_id: String,
    name: Option<String>,
    model: Option<String>,
    platform: Option<String>,
}

async fn device_register(State(st): State<AppState>, u: User, J(b): J<DeviceIn>) -> ApiResult<Json<Value>> {
    let id: String = b.device_id.trim().chars().take(64).collect();
    if id.len() < 8 {
        return Err(AppError::bad_request("device_id"));
    }
    let existed: Option<bool> = sqlx::query_scalar("SELECT revoked FROM ios_devices WHERE user_id = $1 AND device_id = $2").bind(&u.id).bind(&id).fetch_optional(&st.db).await?;
    if existed == Some(true) {
        return Err(AppError::unauthorized("This device was signed out from another device"));
    }
    let name = clean_text(b.name.as_deref(), 80, false)?.unwrap_or_default();
    let model: String = b.model.unwrap_or_default().chars().take(80).collect();
    sqlx::query(
        "INSERT INTO ios_devices (user_id, device_id, name, model, platform) VALUES ($1, $2, $3, $4, $5) \
         ON CONFLICT (user_id, device_id) DO UPDATE SET model = EXCLUDED.model, platform = EXCLUDED.platform, last_seen = NOW(), \
           name = CASE WHEN ios_devices.name = '' THEN EXCLUDED.name ELSE ios_devices.name END",
    )
    .bind(&u.id)
    .bind(&id)
    .bind(&name)
    .bind(&model)
    .bind(b.platform.unwrap_or_default().chars().take(16).collect::<String>())
    .execute(&st.db)
    .await?;
    if existed.is_none() {
        // A new device on the account: tell every other one.
        let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_devices WHERE user_id = $1").bind(&u.id).fetch_one(&st.db).await?;
        if n > 1 {
            let what = if name.is_empty() { model.clone() } else { format!("{name} ({model})") };
            let _ = st
                .create_notification(&u.id, "new_device", "New sign-in", &format!("Your Lumisound account was just used on {what}. Not you? Sign it out in Settings → Devices."), json!({"device_id": id}), false)
                .await;
        }
    }
    Ok(Json(json!({"ok": true, "new": existed.is_none()})))
}

async fn devices(State(st): State<AppState>, u: User, h: HeaderMap) -> ApiResult<Json<Value>> {
    let me = device_header(&h);
    let rows: Vec<(String, String, String, String, chrono::NaiveDateTime, chrono::NaiveDateTime)> = sqlx::query_as(
        "SELECT device_id, name, model, platform, first_seen, last_seen FROM ios_devices WHERE user_id = $1 AND NOT revoked ORDER BY last_seen DESC",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|r| json!({"device_id": r.0, "name": r.1, "model": r.2, "platform": r.3, "first_seen": r.4.and_utc().to_rfc3339(), "last_seen": r.5.and_utc().to_rfc3339(), "this_device": me.as_deref() == Some(r.0.as_str())}))
            .collect(),
    )))
}

#[derive(Deserialize)]
struct RenameIn {
    name: String,
}

async fn device_rename(State(st): State<AppState>, u: User, Path(id): Path<String>, J(b): J<RenameIn>) -> ApiResult<Json<Value>> {
    let name = clean_text(Some(&b.name), 80, false)?.unwrap_or_default();
    sqlx::query("UPDATE ios_devices SET name = $3 WHERE user_id = $1 AND device_id = $2").bind(&u.id).bind(&id).bind(name).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

async fn device_revoke(State(st): State<AppState>, u: User, h: HeaderMap, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    if device_header(&h).as_deref() == Some(id.as_str()) {
        return Err(AppError::bad_request("Sign out of this device from its own settings"));
    }
    let n = sqlx::query("UPDATE ios_devices SET revoked = TRUE WHERE user_id = $1 AND device_id = $2").bind(&u.id).bind(&id).execute(&st.db).await?.rows_affected();
    if n == 0 {
        return Err(AppError::not_found("Device not found"));
    }
    st.live.push(&u.id, &json!({"type": "device_revoked", "device_id": id}));
    Ok(Json(json!({"ok": true})))
}

// ---- delta sync -------------------------------------------------------------------------------

const SYNC_KINDS: &[&str] = &["playlist", "favorite", "pref", "extra", "eq", "boost", "profile_look", "download_set", "sound_profile", "vault", "queue", "history"];

#[derive(Deserialize)]
struct SinceQ {
    since: Option<i64>,
    limit: Option<i64>,
}

async fn sync_pull(State(st): State<AppState>, u: User, h: HeaderMap, Q(q): Q<SinceQ>) -> ApiResult<Json<Value>> {
    check_device(&st, &u.id, device_header(&h).as_deref()).await?;
    let since = q.since.unwrap_or(0).max(0);
    let limit = q.limit.unwrap_or(500).clamp(1, 2000);
    let rows: Vec<(String, String, i64, bool, Option<Value>, Option<String>)> = sqlx::query_as(
        "SELECT kind, key, version, deleted, body, device_id FROM ios_sync_records WHERE user_id = $1 AND version > $2 ORDER BY version LIMIT $3",
    )
    .bind(&u.id)
    .bind(since)
    .bind(limit)
    .fetch_all(&st.db)
    .await?;
    let clock: i64 = sqlx::query_scalar("SELECT version FROM ios_sync_clock WHERE user_id = $1").bind(&u.id).fetch_optional(&st.db).await?.unwrap_or(0);
    let more = rows.len() as i64 == limit;
    let last = rows.last().map(|r| r.2).unwrap_or(since);
    Ok(Json(json!({
        "version": if more { last } else { clock.max(last) },
        "more": more,
        "records": rows.into_iter().map(|r| json!({"kind": r.0, "key": r.1, "version": r.2, "deleted": r.3, "body": r.4, "device_id": r.5})).collect::<Vec<_>>(),
    })))
}

#[derive(Deserialize)]
struct Change {
    kind: String,
    key: String,
    #[serde(default)]
    deleted: bool,
    body: Option<Value>,
    /// The version this device last saw for the record (0 = new).
    #[serde(default)]
    base_version: i64,
}

#[derive(Deserialize)]
struct PushIn {
    device_id: Option<String>,
    op_id: String,
    changes: Vec<Change>,
}

/// Playlist merge when two devices changed one playlist: the server's
/// order, then songs only the device has, in the device's order; a name
/// change from the device wins.
pub(crate) fn merge_playlist(server: &Value, device: &Value) -> Value {
    let ids = |v: &Value| v.get("songs").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut out: Vec<Value> = ids(server);
    let have: HashSet<String> = out.iter().map(|v| v.to_string()).collect();
    for s in ids(device) {
        if !have.contains(&s.to_string()) {
            out.push(s);
        }
    }
    let mut merged = server.clone();
    if let Some(obj) = merged.as_object_mut() {
        obj.insert("songs".into(), Value::Array(out));
        if let Some(n) = device.get("name") {
            obj.insert("name".into(), n.clone());
        }
    }
    merged
}

async fn sync_push(State(st): State<AppState>, u: User, h: HeaderMap, J(b): J<PushIn>) -> ApiResult<Json<Value>> {
    let device = b.device_id.clone().or_else(|| device_header(&h));
    check_device(&st, &u.id, device.as_deref()).await?;
    rate_limit(&u.id, "sync_push", 600, Duration::from_secs(3600))?;
    let op: String = b.op_id.trim().chars().take(64).collect();
    if op.len() < 8 {
        return Err(AppError::bad_request("op_id"));
    }
    if b.changes.len() > 500 {
        return Err(AppError::bad_request("Up to 500 changes per push"));
    }
    // A retried push answers with the first result: never applied twice.
    if let Some(prev) = sqlx::query_scalar::<_, Value>("SELECT result FROM ios_sync_ops WHERE user_id = $1 AND op_id = $2").bind(&u.id).bind(&op).fetch_optional(&st.db).await? {
        return Ok(Json(prev));
    }
    for c in &b.changes {
        if !SYNC_KINDS.contains(&c.kind.as_str()) || c.key.is_empty() || c.key.len() > 200 {
            return Err(AppError::bad_request(format!("Unknown record {}", c.kind)));
        }
        if let Some(body) = &c.body {
            small_json(body, 512 * 1024)?;
        }
    }
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO ios_sync_clock (user_id, version) VALUES ($1, 0) ON CONFLICT DO NOTHING").bind(&u.id).execute(&mut *tx).await?;
    let base: i64 = sqlx::query_scalar("SELECT version FROM ios_sync_clock WHERE user_id = $1 FOR UPDATE").bind(&u.id).fetch_one(&mut *tx).await?;
    let mut v = base;
    let mut applied = Vec::new();
    let mut conflicts = Vec::new();
    for c in b.changes {
        v += 1;
        let cur: Option<(i64, Option<Value>, bool)> = sqlx::query_as("SELECT version, body, deleted FROM ios_sync_records WHERE user_id = $1 AND kind = $2 AND key = $3")
            .bind(&u.id)
            .bind(&c.kind)
            .bind(&c.key)
            .fetch_optional(&mut *tx)
            .await?;
        let mut body = c.body.clone();
        let mut deleted = c.deleted;
        if let Some((cv, Some(server_body), server_deleted)) = &cur
            && *cv > c.base_version
            && c.base_version > 0
            && c.kind == "playlist"
            && !*server_deleted
            && !c.deleted
            && let Some(dev) = &c.body
        {
            let merged = merge_playlist(server_body, dev);
            let cid = uuid::Uuid::new_v4().to_string();
            sqlx::query("INSERT INTO ios_sync_conflicts (id, user_id, kind, key, server_body, device_body, merged_body, device_id) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)")
                .bind(&cid)
                .bind(&u.id)
                .bind(&c.kind)
                .bind(&c.key)
                .bind(server_body)
                .bind(dev)
                .bind(&merged)
                .bind(&device)
                .execute(&mut *tx)
                .await?;
            conflicts.push(json!({"id": cid, "kind": c.kind, "key": c.key}));
            body = Some(merged);
            deleted = false;
        }
        sqlx::query(
            "INSERT INTO ios_sync_records (user_id, kind, key, version, deleted, body, device_id, updated_at) VALUES ($1, $2, $3, $4, $5, $6, $7, NOW()) \
             ON CONFLICT (user_id, kind, key) DO UPDATE SET version = EXCLUDED.version, deleted = EXCLUDED.deleted, body = EXCLUDED.body, device_id = EXCLUDED.device_id, updated_at = NOW()",
        )
        .bind(&u.id)
        .bind(&c.kind)
        .bind(&c.key)
        .bind(v)
        .bind(deleted)
        .bind(if deleted { None } else { body })
        .bind(&device)
        .execute(&mut *tx)
        .await?;
        applied.push(json!({"kind": c.kind, "key": c.key, "version": v}));
    }
    sqlx::query("UPDATE ios_sync_clock SET version = $2 WHERE user_id = $1").bind(&u.id).bind(v).execute(&mut *tx).await?;
    let result = json!({"version": v, "applied": applied, "conflicts": conflicts});
    sqlx::query("INSERT INTO ios_sync_ops (user_id, op_id, result) VALUES ($1, $2, $3)").bind(&u.id).bind(&op).bind(&result).execute(&mut *tx).await?;
    tx.commit().await?;
    // Live: every other signed-in device pulls now (no polling).
    st.live.push(&u.id, &json!({"type": "sync_changed", "version": v, "device_id": device}));
    // Housekeeping on the first push of the day: today's restore point, old ops and snapshots go.
    let (st2, uid) = (st.clone(), u.id.clone());
    tokio::spawn(async move {
        let _ = take_snapshot(&st2, &uid).await;
        let _ = sqlx::query("DELETE FROM ios_sync_ops WHERE user_id = $1 AND created_at < NOW() - INTERVAL '14 days'").bind(&uid).execute(&st2.db).await;
        let _ = sqlx::query("DELETE FROM ios_sync_snapshots WHERE user_id = $1 AND day < CURRENT_DATE - 30").bind(&uid).execute(&st2.db).await;
        let _ = sqlx::query("DELETE FROM ios_sync_records WHERE user_id = $1 AND deleted AND updated_at < NOW() - INTERVAL '90 days'").bind(&uid).execute(&st2.db).await;
    });
    Ok(Json(result))
}

async fn sync_status(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let clock: i64 = sqlx::query_scalar("SELECT version FROM ios_sync_clock WHERE user_id = $1").bind(&u.id).fetch_optional(&st.db).await?.unwrap_or(0);
    let by_kind: Vec<(String, i64, Option<chrono::NaiveDateTime>)> =
        sqlx::query_as("SELECT kind, COUNT(*) FILTER (WHERE NOT deleted), MAX(updated_at) FROM ios_sync_records WHERE user_id = $1 GROUP BY kind").bind(&u.id).fetch_all(&st.db).await?;
    let devs: Vec<(String, String, chrono::NaiveDateTime)> =
        sqlx::query_as("SELECT device_id, COALESCE(NULLIF(name, ''), model), last_seen FROM ios_devices WHERE user_id = $1 AND NOT revoked ORDER BY last_seen DESC").bind(&u.id).fetch_all(&st.db).await?;
    let open: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_sync_conflicts WHERE user_id = $1 AND NOT resolved").bind(&u.id).fetch_one(&st.db).await?;
    Ok(Json(json!({
        "version": clock,
        "kinds": by_kind.into_iter().map(|(k, n, at)| json!({"kind": k, "count": n, "updated": at.map(|a| a.and_utc().to_rfc3339())})).collect::<Vec<_>>(),
        "devices": devs.into_iter().map(|(id, n, at)| json!({"device_id": id, "name": n, "last_seen": at.and_utc().to_rfc3339()})).collect::<Vec<_>>(),
        "open_conflicts": open,
    })))
}

async fn conflicts(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('id', id, 'kind', kind, 'key', key, 'server', server_body, 'device', device_body, 'merged', merged_body, 'device_id', device_id, 'at', lumi_iso(created_at)) \
         FROM ios_sync_conflicts WHERE user_id = $1 AND NOT resolved ORDER BY created_at DESC LIMIT 50",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(rows)))
}

#[derive(Deserialize)]
struct ResolveIn {
    /// "merged" (keep), "server", "device", or a custom body.
    choice: String,
    body: Option<Value>,
}

async fn conflict_resolve(State(st): State<AppState>, u: User, Path(id): Path<String>, J(b): J<ResolveIn>) -> ApiResult<Json<Value>> {
    let row: Option<(String, String, Option<Value>, Option<Value>, Option<Value>)> =
        sqlx::query_as("SELECT kind, key, server_body, device_body, merged_body FROM ios_sync_conflicts WHERE id = $1 AND user_id = $2 AND NOT resolved")
            .bind(&id)
            .bind(&u.id)
            .fetch_optional(&st.db)
            .await?;
    let (kind, key, server, device, merged) = row.ok_or_else(|| AppError::not_found("Conflict not found"))?;
    let body = match b.choice.as_str() {
        "merged" => merged,
        "server" => server,
        "device" => device,
        "custom" => Some(small_json(b.body.as_ref().ok_or_else(|| AppError::bad_request("body"))?, 512 * 1024)?),
        _ => return Err(AppError::bad_request("choice")),
    };
    let mut tx = st.db.begin().await?;
    let v: i64 = sqlx::query_scalar("UPDATE ios_sync_clock SET version = version + 1 WHERE user_id = $1 RETURNING version").bind(&u.id).fetch_one(&mut *tx).await?;
    sqlx::query("UPDATE ios_sync_records SET body = $4, version = $5, deleted = FALSE, updated_at = NOW() WHERE user_id = $1 AND kind = $2 AND key = $3")
        .bind(&u.id)
        .bind(&kind)
        .bind(&key)
        .bind(&body)
        .bind(v)
        .execute(&mut *tx)
        .await?;
    sqlx::query("UPDATE ios_sync_conflicts SET resolved = TRUE WHERE id = $1").bind(&id).execute(&mut *tx).await?;
    tx.commit().await?;
    st.live.push(&u.id, &json!({"type": "sync_changed", "version": v}));
    Ok(Json(json!({"ok": true, "version": v})))
}

async fn take_snapshot(st: &AppState, user: &str) -> ApiResult<bool> {
    let n = sqlx::query(
        "INSERT INTO ios_sync_snapshots (id, user_id, day, records) \
         SELECT $2, $1, CURRENT_DATE, COALESCE(json_agg(json_build_object('kind', kind, 'key', key, 'body', body))::jsonb, '[]'::jsonb) FROM ios_sync_records WHERE user_id = $1 AND NOT deleted \
         ON CONFLICT (user_id, day) DO NOTHING",
    )
    .bind(user)
    .bind(uuid::Uuid::new_v4().to_string())
    .execute(&st.db)
    .await?
    .rows_affected();
    Ok(n > 0)
}

async fn snapshots(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<(String, chrono::NaiveDate, i32)> =
        sqlx::query_as("SELECT id, day, jsonb_array_length(records) FROM ios_sync_snapshots WHERE user_id = $1 ORDER BY day DESC LIMIT 31").bind(&u.id).fetch_all(&st.db).await?;
    Ok(Json(Value::Array(rows.into_iter().map(|(id, d, n)| json!({"id": id, "day": d.to_string(), "records": n})).collect())))
}

async fn snapshot_now(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "snapshot", 10, Duration::from_secs(86_400))?;
    // Replace today's point with the current state.
    sqlx::query("DELETE FROM ios_sync_snapshots WHERE user_id = $1 AND day = CURRENT_DATE").bind(&u.id).execute(&st.db).await?;
    take_snapshot(&st, &u.id).await?;
    Ok(Json(json!({"ok": true})))
}

async fn snapshot_restore(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "restore", 10, Duration::from_secs(86_400))?;
    let recs: Value = sqlx::query_scalar("SELECT records FROM ios_sync_snapshots WHERE id = $1 AND user_id = $2")
        .bind(&id)
        .bind(&u.id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| AppError::not_found("Restore point not found"))?;
    // Save the present first, so a restore can itself be undone.
    sqlx::query("DELETE FROM ios_sync_snapshots WHERE user_id = $1 AND day = CURRENT_DATE AND id <> $2").bind(&u.id).bind(&id).execute(&st.db).await?;
    take_snapshot(&st, &u.id).await?;
    let v = write_records(&st, &u.id, recs.as_array().cloned().unwrap_or_default(), true).await?;
    Ok(Json(json!({"ok": true, "version": v})))
}

/// Replaces (or adds to) the account's records; every change gets a new
/// version so devices pull it. `replace`: records not in `recs` are deleted.
async fn write_records(st: &AppState, user: &str, recs: Vec<Value>, replace: bool) -> ApiResult<i64> {
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO ios_sync_clock (user_id, version) VALUES ($1, 0) ON CONFLICT DO NOTHING").bind(user).execute(&mut *tx).await?;
    let mut v: i64 = sqlx::query_scalar("SELECT version FROM ios_sync_clock WHERE user_id = $1 FOR UPDATE").bind(user).fetch_one(&mut *tx).await?;
    let mut keep: HashSet<(String, String)> = HashSet::new();
    for r in recs.iter().take(50_000) {
        let (Some(kind), Some(key)) = (r.get("kind").and_then(Value::as_str), r.get("key").and_then(Value::as_str)) else { continue };
        if !SYNC_KINDS.contains(&kind) || key.is_empty() || key.len() > 200 {
            continue;
        }
        v += 1;
        keep.insert((kind.to_string(), key.to_string()));
        sqlx::query(
            "INSERT INTO ios_sync_records (user_id, kind, key, version, deleted, body, device_id) VALUES ($1, $2, $3, $4, FALSE, $5, 'restore') \
             ON CONFLICT (user_id, kind, key) DO UPDATE SET version = EXCLUDED.version, deleted = FALSE, body = EXCLUDED.body, device_id = 'restore', updated_at = NOW()",
        )
        .bind(user)
        .bind(kind)
        .bind(key)
        .bind(v)
        .bind(r.get("body"))
        .execute(&mut *tx)
        .await?;
    }
    if replace {
        let all: Vec<(String, String)> = sqlx::query_as("SELECT kind, key FROM ios_sync_records WHERE user_id = $1 AND NOT deleted").bind(user).fetch_all(&mut *tx).await?;
        for (k, key) in all {
            if !keep.contains(&(k.clone(), key.clone())) {
                v += 1;
                sqlx::query("UPDATE ios_sync_records SET deleted = TRUE, body = NULL, version = $4, updated_at = NOW() WHERE user_id = $1 AND kind = $2 AND key = $3")
                    .bind(user)
                    .bind(&k)
                    .bind(&key)
                    .bind(v)
                    .execute(&mut *tx)
                    .await?;
            }
        }
    }
    sqlx::query("UPDATE ios_sync_clock SET version = $2 WHERE user_id = $1").bind(user).bind(v).execute(&mut *tx).await?;
    tx.commit().await?;
    st.live.push(user, &json!({"type": "sync_changed", "version": v}));
    Ok(v)
}

// ---- handoff ----------------------------------------------------------------------------------

async fn handoff_get(State(st): State<AppState>, u: User, h: HeaderMap) -> ApiResult<Json<Value>> {
    let me = device_header(&h);
    let r: Option<(String, Value, chrono::NaiveDateTime)> =
        sqlx::query_as("SELECT device_id, state, updated_at FROM ios_handoff WHERE user_id = $1 AND updated_at > NOW() - INTERVAL '12 hours'").bind(&u.id).fetch_optional(&st.db).await?;
    Ok(Json(match r {
        Some((d, s, at)) if me.as_deref() != Some(d.as_str()) => {
            let name: Option<String> = sqlx::query_scalar("SELECT COALESCE(NULLIF(name, ''), model) FROM ios_devices WHERE user_id = $1 AND device_id = $2").bind(&u.id).bind(&d).fetch_optional(&st.db).await?;
            json!({"device_id": d, "device_name": name, "state": s, "updated_at": at.and_utc().to_rfc3339()})
        }
        _ => Value::Null,
    }))
}

async fn handoff_put(State(st): State<AppState>, u: User, h: HeaderMap, J(state): J<Value>) -> ApiResult<Json<Value>> {
    let d = device_header(&h).ok_or_else(|| AppError::bad_request("X-Lumi-Device header"))?;
    check_device(&st, &u.id, Some(&d)).await?;
    rate_limit(&u.id, "handoff", 240, Duration::from_secs(3600))?;
    let state = small_json(&state, 64 * 1024)?;
    sqlx::query("INSERT INTO ios_handoff (user_id, device_id, state, updated_at) VALUES ($1, $2, $3, NOW()) ON CONFLICT (user_id) DO UPDATE SET device_id = EXCLUDED.device_id, state = EXCLUDED.state, updated_at = NOW()")
        .bind(&u.id)
        .bind(&d)
        .bind(&state)
        .execute(&st.db)
        .await?;
    st.live.push(&u.id, &json!({"type": "handoff", "device_id": d}));
    Ok(Json(json!({"ok": true})))
}

// ---- export / import --------------------------------------------------------------------------

async fn export(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "export", 5, Duration::from_secs(86_400))?;
    let records: Vec<Value> = sqlx::query_scalar("SELECT json_build_object('kind', kind, 'key', key, 'body', body) FROM ios_sync_records WHERE user_id = $1 AND NOT deleted")
        .bind(&u.id)
        .fetch_all(&st.db)
        .await?;
    let playlists: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('id', p.id, 'name', p.name, 'tracks', (SELECT COALESCE(json_agg(json_build_object('title', t.title, 'artist', t.artist, 'album', t.album, 'track_url', t.track_url) ORDER BY t.position), '[]') FROM ios_playlist_tracks t WHERE t.playlist_id = p.id)) \
         FROM ios_user_playlists p WHERE p.user_id = $1",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let history: Vec<Value> = sqlx::query_scalar(
        "SELECT json_build_object('title', title, 'artist', artist, 'played_at', lumi_iso(played_at), 'seconds', listen_seconds) FROM ios_play_history WHERE user_id = $1 ORDER BY played_at DESC LIMIT 20000",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let profile = ext_json(ext_row(&st, &u.id).await?);
    Ok(Json(json!({"format": "lumisound-account", "version": 1, "exported_at": chrono::Utc::now().to_rfc3339(), "profile": profile,
        "records": records, "playlists": playlists, "history": history})))
}

async fn import(State(st): State<AppState>, u: User, J(b): J<Value>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "import", 5, Duration::from_secs(86_400))?;
    if b.get("format").and_then(Value::as_str) != Some("lumisound-account") {
        return Err(AppError::bad_request("Not a Lumisound account export"));
    }
    let recs = b.get("records").and_then(Value::as_array).cloned().unwrap_or_default();
    // Import adds and updates; it never deletes what's already here.
    let v = write_records(&st, &u.id, recs, false).await?;
    Ok(Json(json!({"ok": true, "version": v})))
}

// ---- EQ preset gallery ------------------------------------------------------------------------

#[derive(Deserialize)]
struct SortQ {
    sort: Option<String>,
}

fn preset_json_sql() -> &'static str {
    "json_build_object('id', p.id, 'name', p.name, 'body', p.body, 'public', p.public, 'rating', CASE WHEN p.rating_count > 0 THEN p.rating_sum::float / p.rating_count END, \
       'ratings', p.rating_count, 'by', COALESCE(NULLIF(u.display_name, ''), u.username), 'mine', p.user_id = $1, 'created_at', lumi_iso(p.created_at))"
}

async fn eq_presets(State(st): State<AppState>, u: User, Q(q): Q<SortQ>) -> ApiResult<Json<Value>> {
    let order = if q.sort.as_deref() == Some("new") { "p.created_at DESC" } else { "(p.rating_sum + 3.0 * 3) / (p.rating_count + 3) DESC, p.created_at DESC" };
    let rows: Vec<Value> = sqlx::query_scalar(&format!(
        "SELECT {} FROM ios_eq_presets p JOIN ios_users u ON u.id = p.user_id WHERE p.public \
         AND NOT EXISTS (SELECT 1 FROM ios_social_blocks b WHERE (b.user_id = $1 AND b.blocked_id = p.user_id) OR (b.user_id = p.user_id AND b.blocked_id = $1)) ORDER BY {order} LIMIT 100",
        preset_json_sql()
    ))
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(Value::Array(rows)))
}

async fn eq_presets_mine(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<Value> = sqlx::query_scalar(&format!("SELECT {} FROM ios_eq_presets p JOIN ios_users u ON u.id = p.user_id WHERE p.user_id = $1 ORDER BY p.created_at DESC", preset_json_sql()))
        .bind(&u.id)
        .fetch_all(&st.db)
        .await?;
    Ok(Json(Value::Array(rows)))
}

#[derive(Deserialize)]
struct PresetIn {
    name: String,
    body: Value,
    #[serde(default)]
    public: bool,
}

/// A preset body: `{"bands": [{"type","freq","gain","q","placement"?,"dynamic"?}], "preamp"?}`,
/// at most 16 bands, every number finite and in range.
pub(crate) fn preset_body_ok(v: &Value) -> bool {
    let Some(bands) = v.get("bands").and_then(Value::as_array) else { return false };
    if bands.is_empty() || bands.len() > 16 {
        return false;
    }
    bands.iter().all(|b| {
        let f = b.get("freq").and_then(Value::as_f64).unwrap_or(-1.0);
        let g = b.get("gain").and_then(Value::as_f64).unwrap_or(99.0);
        let q = b.get("q").and_then(Value::as_f64).unwrap_or(-1.0);
        (10.0..=22_000.0).contains(&f) && (-24.0..=24.0).contains(&g) && (0.05..=20.0).contains(&q)
    })
}

async fn eq_preset_post(State(st): State<AppState>, u: User, J(b): J<PresetIn>) -> ApiResult<Json<Value>> {
    rate_limit(&u.id, "eq_preset", 30, Duration::from_secs(86_400))?;
    let name = clean_text(Some(&b.name), 60, false)?.ok_or_else(|| AppError::bad_request("Name the preset"))?;
    let body = small_json(&b.body, 8 * 1024)?;
    if !preset_body_ok(&body) {
        return Err(AppError::bad_request("That preset isn't valid"));
    }
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ios_eq_presets WHERE user_id = $1").bind(&u.id).fetch_one(&st.db).await?;
    if n >= 100 {
        return Err(AppError::bad_request("Up to 100 presets"));
    }
    let id = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO ios_eq_presets (id, user_id, name, body, public) VALUES ($1, $2, $3, $4, $5)").bind(&id).bind(&u.id).bind(name).bind(body).bind(b.public).execute(&st.db).await?;
    Ok(Json(json!({"id": id})))
}

/// One preset: public, mine, or sent to me by a friend.
async fn eq_preset_get(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    let row: Option<Value> = sqlx::query_scalar(&format!(
        "SELECT {} FROM ios_eq_presets p JOIN ios_users u ON u.id = p.user_id WHERE p.id = $2 AND (p.public OR p.user_id = $1 \
         OR EXISTS (SELECT 1 FROM ios_social_drops d WHERE d.kind = 'eq' AND d.to_user_id = $1 AND d.source_track_id = p.id))",
        preset_json_sql()
    ))
    .bind(&u.id)
    .bind(&id)
    .fetch_optional(&st.db)
    .await?;
    row.map(Json).ok_or_else(|| AppError::not_found("Preset not found"))
}
async fn eq_preset_delete(State(st): State<AppState>, u: User, Path(id): Path<String>) -> ApiResult<Json<Value>> {
    sqlx::query("DELETE FROM ios_eq_presets WHERE id = $1 AND user_id = $2").bind(&id).bind(&u.id).execute(&st.db).await?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct RateIn {
    stars: i32,
}

async fn eq_preset_rate(State(st): State<AppState>, u: User, Path(id): Path<String>, J(b): J<RateIn>) -> ApiResult<Json<Value>> {
    let stars = b.stars.clamp(1, 5);
    let owner: Option<String> = sqlx::query_scalar("SELECT user_id FROM ios_eq_presets WHERE id = $1 AND public").bind(&id).fetch_optional(&st.db).await?;
    match owner {
        None => return Err(AppError::not_found("Preset not found")),
        Some(o) if o == u.id => return Err(AppError::bad_request("You can't rate your own preset")),
        _ => {}
    }
    let mut tx = st.db.begin().await?;
    let prev: Option<i32> = sqlx::query_scalar("SELECT stars FROM ios_eq_preset_ratings WHERE preset_id = $1 AND user_id = $2").bind(&id).bind(&u.id).fetch_optional(&mut *tx).await?;
    sqlx::query("INSERT INTO ios_eq_preset_ratings (preset_id, user_id, stars) VALUES ($1, $2, $3) ON CONFLICT (preset_id, user_id) DO UPDATE SET stars = EXCLUDED.stars")
        .bind(&id)
        .bind(&u.id)
        .bind(stars)
        .execute(&mut *tx)
        .await?;
    match prev {
        Some(p) => sqlx::query("UPDATE ios_eq_presets SET rating_sum = rating_sum - $2 + $3 WHERE id = $1").bind(&id).bind(p).bind(stars).execute(&mut *tx).await?,
        None => sqlx::query("UPDATE ios_eq_presets SET rating_sum = rating_sum + $2, rating_count = rating_count + 1 WHERE id = $1").bind(&id).bind(stars).execute(&mut *tx).await?,
    };
    tx.commit().await?;
    Ok(Json(json!({"ok": true})))
}

async fn eq_preset_send(State(st): State<AppState>, u: User, Path((id, friend)): Path<(String, String)>) -> ApiResult<Json<Value>> {
    if blocked(&st, &u.id, &friend).await? || !is_friend(&st, &u.id, &friend).await? {
        return Err(AppError::forbidden("Send presets to friends"));
    }
    rate_limit(&u.id, "eq_send", 30, Duration::from_secs(3600))?;
    let name: String = sqlx::query_scalar("SELECT name FROM ios_eq_presets WHERE id = $1 AND (user_id = $2 OR public)")
        .bind(&id)
        .bind(&u.id)
        .fetch_optional(&st.db)
        .await?
        .ok_or_else(|| AppError::not_found("Preset not found"))?;
    // Delivered as a drop of kind "eq" (the preset id rides in source_track_id).
    sqlx::query("INSERT INTO ios_social_drops (id, from_user_id, to_user_id, kind, title, source_track_id) VALUES ($1, $2, $3, 'eq', $4, $5)")
        .bind(uuid::Uuid::new_v4().to_string())
        .bind(&u.id)
        .bind(&friend)
        .bind(&name)
        .bind(&id)
        .execute(&st.db)
        .await?;
    let from = display_name(&st, &u.id).await;
    let _ = st.create_notification(&friend, "eq_preset", "EQ preset", &format!("{from} sent you the EQ preset “{name}”"), json!({"preset_id": id}), false).await;
    Ok(Json(json!({"ok": true})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_cleaning() {
        assert_eq!(clean_text(Some("  hi   there \n"), 20, false).unwrap().as_deref(), Some("hi there"));
        assert!(clean_text(Some("see https://x.y"), 50, false).is_err());
        assert!(clean_text(Some("see https://x.y"), 50, true).is_ok());
        assert!(clean_text(Some(&"a".repeat(13)), 50, false).is_err());
        assert!(clean_text(Some(&"ab".repeat(30)), 50, false).is_err(), "too long");
        assert_eq!(clean_text(Some("   "), 10, false).unwrap(), None);
    }

    #[test]
    fn streak_counts_from_today_or_yesterday() {
        let d = |n: i64| chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap() - chrono::Duration::days(n);
        let today = d(0);
        assert_eq!(streak(&[d(0), d(1), d(2), d(4)], today), 3);
        assert_eq!(streak(&[d(1), d(2)], today), 2, "today not played yet");
        assert_eq!(streak(&[d(2), d(3)], today), 0);
        assert_eq!(streak(&[], today), 0);
    }

    #[test]
    fn taste_score_is_symmetric_and_bounded() {
        let a: HashMap<String, i64> = [("x".into(), 10), ("y".into(), 5)].into();
        let b: HashMap<String, i64> = [("x".into(), 20), ("z".into(), 5)].into();
        let s = taste_score(&a, &b);
        assert_eq!(s, taste_score(&b, &a));
        assert!(s > 0 && s < 100);
        assert_eq!(taste_score(&a, &a), 100);
        assert_eq!(taste_score(&a, &HashMap::new()), 0);
    }

    #[test]
    fn playlist_merge_keeps_both_sides() {
        let server = json!({"name": "Mix", "songs": ["a", "b", "c"]});
        let device = json!({"name": "Mix 2", "songs": ["a", "d", "b"]});
        let m = merge_playlist(&server, &device);
        assert_eq!(m["songs"], json!(["a", "b", "c", "d"]));
        assert_eq!(m["name"], "Mix 2");
    }

    #[test]
    fn preset_bodies_are_checked() {
        assert!(preset_body_ok(&json!({"bands": [{"type": "peak", "freq": 1000, "gain": 3, "q": 1.0}]})));
        assert!(!preset_body_ok(&json!({"bands": []})));
        assert!(!preset_body_ok(&json!({"bands": [{"freq": 5, "gain": 3, "q": 1}]})));
        assert!(!preset_body_ok(&json!({"bands": [{"freq": 100, "gain": 40, "q": 1}]})));
    }

    #[test]
    fn weekly_theme_is_stable() {
        let w = iso_week(chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap());
        assert_eq!(w, "2026W51");
        assert_eq!(theme_for(&w), theme_for("2026W51"));
    }
}
