//! Party Requests: the host's app starts a party; guests open
//! `/party/<code>` (a Rust/WASM page, `partyweb` crate) without an account,
//! search YouTube Music and request songs. Requests wait for the host's
//! yes / no, or go straight in with auto-accept. Guests are limited per
//! browser and per network; only songs the page's own search returned can
//! be requested, so a guest can't put made-up titles in front of the host.

use crate::auth::{User, client_ip};
use crate::cache::TtlCache;
use crate::error::{ApiResult, AppError};
use crate::extract::{J, Q, invalid};
use crate::state::AppState;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;
use std::sync::LazyLock;
use std::time::Duration;

static WASM_JS: &[u8] = include_bytes!("../../static/partyweb/lumi_partyweb.js");
static WASM_BIN: &[u8] = include_bytes!("../../static/partyweb/lumi_partyweb_bg.wasm");
const INIT: &str = r#"import init from "/party-web/lumi_partyweb.js"; init();"#;
/// A party with no activity for this long has ended.
const IDLE_HOURS: i32 = 12;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/user/party", get(current).post(start).delete(stop))
        .route("/user/party/requests", get(requests))
        .route("/user/party/requests/{id}", post(answer))
        .route("/user/party/now-playing", post(now_playing))
        .route("/party/{code}", get(page))
        .route("/party/{code}/state", get(guest_state))
        .route("/party/{code}/search", get(guest_search))
        .route("/party/{code}/request", post(guest_request))
        .route("/party-web/lumi_partyweb.js", get(|| async { asset(WASM_JS, "text/javascript") }))
        .route("/party-web/lumi_partyweb_bg.wasm", get(|| async { asset(WASM_BIN, "application/wasm") }))
}

fn asset(bytes: &'static [u8], ct: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "public, max-age=3600")], bytes).into_response()
}

fn new_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let u = uuid::Uuid::new_v4();
    u.as_bytes().iter().take(6).map(|b| ALPHABET[*b as usize % ALPHABET.len()] as char).collect()
}

fn code_ok(c: &str) -> bool {
    c.len() == 6 && c.chars().all(|x| x.is_ascii_uppercase() || x.is_ascii_digit())
}

fn info(code: &str, name: &str, auto: bool, limit: i32) -> Value {
    json!({"code": code, "url": format!("{}/party/{code}", super::passkeys::origin()), "name": name, "auto_accept": auto, "per_guest_limit": limit})
}

type PartyRow = (String, String, bool, i32, Option<String>, Option<String>);

async fn party_of_user(st: &AppState, user: &str) -> Option<PartyRow> {
    sqlx::query_as(&format!("SELECT code, name, auto_accept, per_guest_limit, now_title, now_artist FROM ios_parties WHERE user_id = $1 AND updated_at > NOW() - INTERVAL '{IDLE_HOURS} hours'"))
        .bind(user)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten()
}

async fn party_by_code(st: &AppState, code: &str) -> ApiResult<(String, String, bool, i32, Option<String>, Option<String>)> {
    if !code_ok(code) {
        return Err(AppError::not_found("This party has ended"));
    }
    sqlx::query_as(&format!("SELECT user_id, name, auto_accept, per_guest_limit, now_title, now_artist FROM ios_parties WHERE code = $1 AND updated_at > NOW() - INTERVAL '{IDLE_HOURS} hours'"))
        .bind(code)
        .fetch_optional(&st.db)
        .await
        .map_err(|e| AppError::new(500, e.to_string()))?
        .ok_or_else(|| AppError::not_found("This party has ended"))
}

#[derive(Deserialize)]
struct StartIn {
    name: Option<String>,
    #[serde(default)]
    auto_accept: bool,
    per_guest_limit: Option<i32>,
}

async fn start(State(st): State<AppState>, u: User, J(b): J<StartIn>) -> ApiResult<Json<Value>> {
    let name: String = b.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).unwrap_or("Party").chars().take(60).collect();
    let limit = b.per_guest_limit.unwrap_or(3).clamp(1, 20);
    let existing = party_of_user(&st, &u.id).await.map(|p| p.0);
    let code = existing.unwrap_or_else(new_code);
    sqlx::query(
        "INSERT INTO ios_parties (user_id, code, name, auto_accept, per_guest_limit, updated_at) VALUES ($1, $2, $3, $4, $5, NOW())
         ON CONFLICT (user_id) DO UPDATE SET code = EXCLUDED.code, name = EXCLUDED.name, auto_accept = EXCLUDED.auto_accept, per_guest_limit = EXCLUDED.per_guest_limit, updated_at = NOW()",
    )
    .bind(&u.id)
    .bind(&code)
    .bind(&name)
    .bind(b.auto_accept)
    .bind(limit)
    .execute(&st.db)
    .await
    .map_err(|e| AppError::new(500, e.to_string()))?;
    Ok(Json(info(&code, &name, b.auto_accept, limit)))
}

async fn current(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    Ok(Json(party_of_user(&st, &u.id).await.map(|p| info(&p.0, &p.1, p.2, p.3)).unwrap_or(Value::Null)))
}

async fn stop(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let _ = sqlx::query("DELETE FROM ios_party_requests WHERE user_id = $1").bind(&u.id).execute(&st.db).await;
    let _ = sqlx::query("DELETE FROM ios_parties WHERE user_id = $1").bind(&u.id).execute(&st.db).await;
    Ok(Json(json!({"ok": true})))
}

type ReqRow = (String, String, String, String, f64, Option<String>, String, String, chrono::NaiveDateTime);

fn req_json(r: ReqRow) -> Value {
    json!({"id": r.0, "video_id": r.1, "title": r.2, "artist": r.3, "duration": r.4, "thumbnail_url": r.5, "guest": r.6, "status": r.7, "created": r.8.and_utc().timestamp() as f64})
}

async fn requests(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let rows: Vec<ReqRow> = sqlx::query_as(
        "SELECT id, video_id, title, artist, duration, thumbnail_url, guest, status, created_at FROM ios_party_requests WHERE user_id = $1 AND created_at > NOW() - INTERVAL '24 hours' ORDER BY created_at DESC LIMIT 300",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await
    .map_err(|e| AppError::new(500, e.to_string()))?;
    Ok(Json(Value::Array(rows.into_iter().map(req_json).collect())))
}

#[derive(Deserialize)]
struct AnswerIn {
    status: String,
}

async fn answer(State(st): State<AppState>, u: User, Path(id): Path<String>, J(b): J<AnswerIn>) -> ApiResult<Json<Value>> {
    if !matches!(b.status.as_str(), "accepted" | "declined" | "played") {
        return Err(invalid("status", "accepted, declined or played"));
    }
    let r = sqlx::query("UPDATE ios_party_requests SET status = $1 WHERE id = $2 AND user_id = $3").bind(&b.status).bind(&id).bind(&u.id).execute(&st.db).await.map_err(|e| AppError::new(500, e.to_string()))?;
    if r.rows_affected() == 0 {
        return Err(AppError::not_found("Request not found"));
    }
    let _ = sqlx::query("UPDATE ios_parties SET updated_at = NOW() WHERE user_id = $1").bind(&u.id).execute(&st.db).await;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct NowIn {
    title: String,
    artist: String,
}

async fn now_playing(State(st): State<AppState>, u: User, J(b): J<NowIn>) -> ApiResult<Json<Value>> {
    let t: String = b.title.chars().take(200).collect();
    let a: String = b.artist.chars().take(200).collect();
    let _ = sqlx::query("UPDATE ios_parties SET now_title = $1, now_artist = $2, updated_at = NOW() WHERE user_id = $3").bind(t).bind(a).bind(&u.id).execute(&st.db).await;
    Ok(Json(json!({"ok": true})))
}

// ---- Guests ---------------------------------------------------------------------------------

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn page(State(st): State<AppState>, Path(code): Path<String>) -> Response {
    let party = party_by_code(&st, &code).await.ok();
    let (title, body) = match &party {
        Some(p) => (
            p.1.clone(),
            r#"<header><p class="kicker">Lumisound Party</p><h1 id="name"></h1><p id="now" class="dim"></p></header>
<label id="who-row">Your name<input id="who" maxlength="30" autocomplete="nickname" placeholder="So the host knows who asked"></label>
<form id="search-form"><input id="q" type="search" placeholder="Search for a song" autocomplete="off" enterkeyhint="search"><button type="submit">Search</button></form>
<p id="msg" class="msg"></p>
<ul id="results"></ul>
<h2>Coming up</h2>
<ul id="queue" class="queue"></ul>"#
                .to_string(),
        ),
        None => ("Party ended".into(), "<h1>This party has ended</h1><p class=\"dim\">Ask the host for a new code.</p>".into()),
    };
    let html = Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{t}</title>
<style>
:root{{color-scheme:dark}}body{{margin:0;min-height:100vh;background:radial-gradient(circle at 20% 0%,#3a1f5f,#0b0a14 55%);font:16px/1.45 -apple-system,system-ui,sans-serif;color:#eee}}
main{{width:min(560px,94vw);margin:0 auto;padding:22px 0 60px}}.kicker{{margin:0;color:#c9a7ff;font-weight:700;font-size:13px;letter-spacing:.08em;text-transform:uppercase}}
h1{{margin:4px 0;font-size:28px}}h2{{font-size:18px;margin:26px 0 8px}}.dim{{color:#aab}}label{{display:block;margin:14px 0;font-size:14px;color:#ccd}}
input{{display:block;width:100%;box-sizing:border-box;margin-top:6px;padding:12px;border-radius:12px;border:1px solid #ffffff26;background:#0e0d1a;color:#fff;font-size:16px}}
form{{display:flex;gap:8px}}form input{{margin:0}}button{{padding:12px 16px;border-radius:12px;border:0;background:linear-gradient(135deg,#8b5cf6,#ec4899);color:#fff;font-size:15px;font-weight:600}}
button:disabled{{opacity:.45}}ul{{list-style:none;margin:0;padding:0}}li{{display:flex;align-items:center;gap:12px;padding:10px;border-radius:14px;background:#16142acc;margin:8px 0}}
li img{{width:48px;height:48px;border-radius:8px;object-fit:cover;flex:none}}li .t{{flex:1;min-width:0}}li .t b,li .t span{{display:block;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}}
li .t span{{color:#aab;font-size:14px}}li button{{flex:none;padding:9px 12px}}.msg{{min-height:1.2em;color:#ffd27a}}.queue li{{background:#ffffff0d}}
</style></head><body><main data-code="{c}">{body}</main><script type="module">{INIT}</script></body></html>"#,
        t = esc(&title),
        c = esc(&code)
    ));
    let csp = format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-{}'; connect-src 'self'; style-src 'unsafe-inline'; img-src 'self' https://*.googleusercontent.com https://i.ytimg.com data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, Sha256::digest(INIT.as_bytes()))
    );
    ([(header::CONTENT_SECURITY_POLICY, csp), (header::CACHE_CONTROL, "no-store".to_string())], html).into_response()
}

async fn guest_state(State(st): State<AppState>, Path(code): Path<String>) -> ApiResult<Json<Value>> {
    let (user, name, auto, limit, now_t, now_a) = party_by_code(&st, &code).await?;
    let queue: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT title, artist, guest FROM ios_party_requests WHERE user_id = $1 AND status IN ('accepted', 'pending') AND created_at > NOW() - INTERVAL '6 hours' ORDER BY created_at ASC LIMIT 30",
    )
    .bind(&user)
    .fetch_all(&st.db)
    .await
    .unwrap_or_default();
    Ok(Json(json!({
        "name": name,
        "auto_accept": auto,
        "per_guest_limit": limit,
        "now": now_t.map(|t| json!({"title": t, "artist": now_a.unwrap_or_default()})),
        "queue": queue.into_iter().map(|(t, a, g)| json!({"title": t, "artist": a, "guest": g})).collect::<Vec<_>>(),
    })))
}

/// Songs a guest's search returned (video id -> song), so a request can
/// only be for one of them.
static OFFERED: LazyLock<TtlCache<String, Value>> = LazyLock::new(|| TtlCache::new(Duration::from_secs(3600), 20_000));

#[derive(Deserialize)]
struct GuestSearchQ {
    q: Option<String>,
}

async fn guest_search(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(code): Path<String>, Q(q): Q<GuestSearchQ>) -> ApiResult<Json<Value>> {
    party_by_code(&st, &code).await?;
    let query = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty() && s.len() <= 120).ok_or_else(|| invalid("q", "Field required"))?;
    let ip = client_ip(&headers, Some(peer));
    if !st.rate_allow(&format!("party-search:{ip}"), 40, Duration::from_secs(600)) {
        return Err(AppError::new(429, "Slow down a little, then search again"));
    }
    let songs = crate::ytmusic::search(&st.http, query, 15).await.ok_or_else(|| AppError::new(503, "Search isn't answering right now"))?;
    for s in &songs {
        if let Some(id) = s["id"].as_str() {
            OFFERED.set(format!("{code}:{id}"), s.clone());
        }
    }
    Ok(Json(Value::Array(
        songs.into_iter().map(|s| json!({"id": s["id"], "title": s["title"], "artist": s["artist"], "duration": s["duration_seconds"], "thumbnail_url": s["thumbnail_url"]})).collect(),
    )))
}

#[derive(Deserialize)]
struct GuestRequestIn {
    video_id: String,
    guest: Option<String>,
    /// Random id the page keeps in this browser.
    guest_key: String,
}

async fn guest_request(State(st): State<AppState>, ConnectInfo(peer): ConnectInfo<SocketAddr>, headers: HeaderMap, Path(code): Path<String>, J(b): J<GuestRequestIn>) -> ApiResult<Json<Value>> {
    let (user, _name, auto, limit, _, _) = party_by_code(&st, &code).await?;
    let song = OFFERED.get(&format!("{code}:{}", b.video_id)).ok_or_else(|| AppError::bad_request("Search for the song again, then request it"))?;
    let key: String = b.guest_key.chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect();
    if key.len() < 16 {
        return Err(invalid("guest_key", "Too short"));
    }
    let ip = client_ip(&headers, Some(peer));
    let window = Duration::from_secs(600);
    if !st.rate_allow(&format!("party-req:{code}:{key}"), limit as usize, window) || !st.rate_allow(&format!("party-req-ip:{code}:{ip}"), limit as usize * 4, window) {
        return Err(AppError::new(429, format!("That's {limit} requests in 10 minutes — give the others a turn")));
    }
    let dup: Option<(String,)> = sqlx::query_as("SELECT id FROM ios_party_requests WHERE user_id = $1 AND video_id = $2 AND status IN ('pending', 'accepted') AND created_at > NOW() - INTERVAL '6 hours'")
        .bind(&user)
        .bind(&b.video_id)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten();
    if dup.is_some() {
        return Err(AppError::new(409, "Someone already asked for that one"));
    }
    let pending: (i64,) = sqlx::query_as("SELECT COUNT(*) FROM ios_party_requests WHERE user_id = $1 AND status = 'pending'").bind(&user).fetch_one(&st.db).await.unwrap_or((0,));
    if pending.0 >= 100 {
        return Err(AppError::new(429, "The host has a lot of requests waiting — try again soon"));
    }
    let guest: String = b.guest.as_deref().map(str::trim).filter(|g| !g.is_empty()).unwrap_or("A guest").chars().filter(|c| !c.is_control()).take(30).collect();
    let id = uuid::Uuid::new_v4().simple().to_string();
    let status = if auto { "accepted" } else { "pending" };
    let title = song["title"].as_str().unwrap_or("").to_string();
    let artist = song["artist"].as_str().unwrap_or("").to_string();
    sqlx::query("INSERT INTO ios_party_requests (id, user_id, video_id, title, artist, duration, thumbnail_url, guest, guest_key, status) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10)")
        .bind(&id)
        .bind(&user)
        .bind(&b.video_id)
        .bind(&title)
        .bind(&artist)
        .bind(song["duration_seconds"].as_f64().unwrap_or(0.0))
        .bind(song["thumbnail_url"].as_str())
        .bind(&guest)
        .bind(&key)
        .bind(status)
        .execute(&st.db)
        .await
        .map_err(|e| AppError::new(500, e.to_string()))?;
    let event = json!({"type": "party_request", "id": id, "title": title, "artist": artist, "guest": guest, "status": status});
    st.push_live(&user, event.clone());
    let st2 = st.clone();
    tokio::spawn(async move {
        let body = format!("{guest} asked for {title} — {artist}");
        st2.send_push_best_effort(&user, "party_request", "Party request", &body, &event, false).await;
    });
    Ok(Json(json!({"ok": true, "status": status})))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes() {
        let c = new_code();
        assert!(code_ok(&c), "{c}");
        assert!(!code_ok("abc123"));
        assert!(!code_ok("ABCD1"));
    }
}
