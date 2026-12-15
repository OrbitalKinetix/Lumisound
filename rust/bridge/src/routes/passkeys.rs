//! Passkeys for Lumisound accounts (2026-11-30, same design as Nyxframe's
//! and SwarmPanel's).
//!
//! The apps are sideloaded (free Apple ID), so they can't carry the
//! Associated Domains entitlement in-app passkeys need. Instead the app opens
//! `/app-auth?state=..&challenge=..[&mode=create]` in Apple's sign-in sheet
//! (ASWebAuthenticationSession), where Safari's passkeys (iCloud Keychain)
//! work. The page (`authweb` crate, Rust/WASM) signs in with a passkey -- or
//! a password (+2FA) and then makes one -- and redirects to
//! `lumisound://auth?code=..&state=..`; the app trades the one-time code and
//! its PKCE verifier for a session (`POST /auth/app-code`).
//!
//! Table ios_passkeys (migration 0009). Challenges and codes live in memory
//! for a few minutes. The account's id (a UUID) is the WebAuthn user handle.

use super::account::{new_session, note_device, user_json};
use crate::auth::User;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};
use webauthn_rs::prelude::*;

const CHALLENGE_TTL: Duration = Duration::from_secs(300);
const APP_CODE_TTL: Duration = Duration::from_secs(120);
const APP_REDIRECTS: &[&str] = &["lumisound://auth"];

static WASM_JS: &[u8] = include_bytes!("../../static/authweb/lumi_authweb.js");
static WASM_BIN: &[u8] = include_bytes!("../../static/authweb/lumi_authweb_bg.wasm");

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/app-auth", get(page))
        .route("/auth-web/lumi_authweb.js", get(|| async { asset(WASM_JS, "text/javascript") }))
        .route("/auth-web/lumi_authweb_bg.wasm", get(|| async { asset(WASM_BIN, "application/wasm") }))
        .route("/auth/passkeys", get(list))
        .route("/auth/passkeys/register/start", post(register_start))
        .route("/auth/passkeys/register/finish", post(register_finish))
        .route("/auth/passkeys/{id}/delete", post(delete_one))
        .route("/auth/passkeys/login/start", post(login_start))
        .route("/auth/passkeys/login/finish", post(login_finish))
        .route("/auth/app-handoff", post(app_handoff))
        .route("/auth/app-code", post(app_code))
}

fn asset(bytes: &'static [u8], ct: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "public, max-age=3600")], bytes).into_response()
}

struct Expiring<T> {
    at: Instant,
    v: T,
}

struct Store<T>(Mutex<HashMap<String, Expiring<T>>>);

impl<T> Store<T> {
    fn new() -> Self {
        Store(Mutex::new(HashMap::new()))
    }
    fn put(&self, k: String, v: T, ttl: Duration) {
        let mut m = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.retain(|_, e| e.at > Instant::now());
        if m.len() < 5000 {
            m.insert(k, Expiring { at: Instant::now() + ttl, v });
        }
    }
    fn take(&self, k: &str) -> Option<T> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(k).filter(|e| e.at > Instant::now()).map(|e| e.v)
    }
}

static REG: LazyLock<Store<(String, PasskeyRegistration)>> = LazyLock::new(Store::new);
static AUTH: LazyLock<Store<DiscoverableAuthentication>> = LazyLock::new(Store::new);
static APP_CODES: LazyLock<Store<(String, String)>> = LazyLock::new(Store::new);
static WEBAUTHN: LazyLock<Mutex<Option<std::sync::Arc<Webauthn>>>> = LazyLock::new(Default::default);

pub(crate) fn origin() -> String {
    std::env::var("BRIDGE_PUBLIC_URL").ok().filter(|o| !o.is_empty()).unwrap_or_else(|| "https://lumisound-bridge.xenusanimations.studio".into()).trim_end_matches('/').to_string()
}

fn webauthn() -> ApiResult<std::sync::Arc<Webauthn>> {
    if let Some(w) = WEBAUTHN.lock().unwrap_or_else(std::sync::PoisonError::into_inner).as_ref() {
        return Ok(w.clone());
    }
    let url = Url::parse(&origin()).map_err(|_| AppError::new(503, "Passkeys aren't set up on this server."))?;
    let rp = url.host_str().ok_or_else(|| AppError::new(503, "Passkeys aren't set up on this server."))?.to_string();
    let w = std::sync::Arc::new(WebauthnBuilder::new(&rp, &url).and_then(|b| b.rp_name("Lumisound").build()).map_err(|e| AppError::new(503, format!("Passkeys unavailable: {e}")))?);
    *WEBAUTHN.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(w.clone());
    Ok(w)
}

fn rand_token(n: usize) -> String {
    let v: Vec<u8> = (0..n).map(|_| rand::random::<u8>()).collect();
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, v)
}

pub fn pkce_challenge(verifier: &str) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, Sha256::digest(verifier.as_bytes()))
}

fn cred_key(id: &CredentialID) -> String {
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, id.as_ref())
}

async fn passkeys_of(st: &AppState, user: &str) -> Vec<(i64, Passkey)> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, passkey::text FROM ios_passkeys WHERE user_id = $1").bind(user).fetch_all(&st.db).await.unwrap_or_default();
    rows.into_iter().filter_map(|(id, pk)| Some((id, serde_json::from_str::<Passkey>(&pk).ok()?))).collect()
}

async fn rows(st: &AppState, user: &str) -> Vec<Value> {
    let r: Vec<(i64, String, chrono::NaiveDateTime, Option<chrono::NaiveDateTime>)> =
        sqlx::query_as("SELECT id, name, created_at, last_used_at FROM ios_passkeys WHERE user_id = $1 ORDER BY created_at").bind(user).fetch_all(&st.db).await.unwrap_or_default();
    r.into_iter().map(|(id, name, c, l)| json!({ "id": id, "name": name, "created_at": c.to_string(), "last_used_at": l.map(|x| x.to_string()) })).collect()
}

fn body_str(b: &Value, k: &str) -> String {
    b.get(k).and_then(Value::as_str).unwrap_or("").to_string()
}

async fn list(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    Ok(Json(json!({ "passkeys": rows(&st, &u.id).await })))
}

async fn register_start(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    if !st.rate_allow(&format!("passkey-reg:{}", u.id), 20, Duration::from_secs(600)) {
        return Err(AppError::new(429, "Too many tries -- wait a few minutes."));
    }
    let handle = Uuid::parse_str(&u.id).map_err(|_| AppError::bad_request("This account can't have passkeys."))?;
    let name: Option<(String,)> = sqlx::query_as("SELECT username FROM ios_users WHERE id = $1").bind(&u.id).fetch_optional(&st.db).await?;
    let name = name.map(|n| n.0).unwrap_or_else(|| "Lumisound".into());
    let existing: Vec<CredentialID> = passkeys_of(&st, &u.id).await.into_iter().map(|(_, p)| p.cred_id().clone()).collect();
    let (ccr, state) = webauthn()?.start_passkey_registration(handle, &name, &name, Some(existing)).map_err(|e| AppError::bad_request(format!("Could not start: {e}")))?;
    let challenge = rand_token(18);
    REG.put(challenge.clone(), (u.id.clone(), state), CHALLENGE_TTL);
    let mut opts = serde_json::to_value(&ccr).unwrap_or(Value::Null);
    if let Some(pk) = opts.get_mut("publicKey") {
        pk["authenticatorSelection"]["residentKey"] = json!("required");
        pk["authenticatorSelection"]["requireResidentKey"] = json!(true);
    }
    Ok(Json(json!({ "challenge_id": challenge, "options": opts })))
}

async fn register_finish(State(st): State<AppState>, u: User, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    let (owner, state) = REG.take(&body_str(&b, "challenge_id")).ok_or_else(|| AppError::bad_request("That passkey request expired. Try again."))?;
    if owner != u.id {
        return Err(AppError::forbidden("That passkey request belongs to another account."));
    }
    let cred: RegisterPublicKeyCredential = serde_json::from_value(b.get("credential").cloned().unwrap_or(Value::Null)).map_err(|e| AppError::bad_request(format!("Bad credential: {e}")))?;
    let pk = webauthn()?.finish_passkey_registration(&cred, &state).map_err(|e| AppError::bad_request(format!("The passkey couldn't be verified: {e}")))?;
    let name: String = body_str(&b, "name").trim().chars().take(60).collect();
    let name = if name.is_empty() { "Passkey".to_string() } else { name };
    sqlx::query("INSERT INTO ios_passkeys (user_id, cred_id, passkey, name) VALUES ($1, $2, $3::jsonb, $4)")
        .bind(&u.id)
        .bind(cred_key(pk.cred_id()))
        .bind(serde_json::to_string(&pk).unwrap_or_default())
        .bind(&name)
        .execute(&st.db)
        .await
        .map_err(|e| if e.to_string().contains("duplicate") { AppError::bad_request("This passkey is already registered.") } else { AppError::from(e) })?;
    crate::db::log_event(&st.db, "auth", "passkey_added", Some(&u.id), "info", &name, None).await;
    Ok(Json(json!({ "ok": true, "passkeys": rows(&st, &u.id).await })))
}

async fn delete_one(State(st): State<AppState>, u: User, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let n = sqlx::query("DELETE FROM ios_passkeys WHERE id = $1 AND user_id = $2").bind(id).bind(&u.id).execute(&st.db).await?.rows_affected();
    if n == 0 {
        return Err(AppError::not_found("Passkey not found."));
    }
    Ok(Json(json!({ "ok": true, "passkeys": rows(&st, &u.id).await })))
}

fn client_key(h: &HeaderMap) -> String {
    h.get("cf-connecting-ip").or_else(|| h.get("x-forwarded-for")).and_then(|v| v.to_str().ok()).unwrap_or("?").split(',').next().unwrap_or("?").trim().to_string()
}

async fn login_start(State(st): State<AppState>, h: HeaderMap) -> ApiResult<Json<Value>> {
    if !st.rate_allow(&format!("passkey-login:{}", client_key(&h)), 30, Duration::from_secs(600)) {
        return Err(AppError::new(429, "Too many tries -- wait a few minutes."));
    }
    let (rcr, state) = webauthn()?.start_discoverable_authentication().map_err(|e| AppError::bad_request(format!("Could not start: {e}")))?;
    let challenge = rand_token(18);
    AUTH.put(challenge.clone(), state, CHALLENGE_TTL);
    let mut options = serde_json::to_value(&rcr).unwrap_or(Value::Null);
    if let Some(o) = options.as_object_mut() {
        o.remove("mediation");
    }
    Ok(Json(json!({ "challenge_id": challenge, "options": options })))
}

/// The account a passkey assertion proves.
async fn verify(st: &AppState, b: &Value) -> ApiResult<String> {
    let state = AUTH.take(&body_str(b, "challenge_id")).ok_or_else(|| AppError::bad_request("That sign-in request expired. Try again."))?;
    let cred: PublicKeyCredential = serde_json::from_value(b.get("credential").cloned().unwrap_or(Value::Null)).map_err(|e| AppError::bad_request(format!("Bad credential: {e}")))?;
    let w = webauthn()?;
    let (handle, cred_id) = w.identify_discoverable_authentication(&cred).map_err(|_| AppError::unauthorized("Unknown passkey."))?;
    let user = handle.to_string();
    let Some((row, mut pk)) = passkeys_of(st, &user).await.into_iter().find(|(_, p)| p.cred_id().as_ref() == cred_id) else {
        return Err(AppError::unauthorized("This passkey isn't registered (it may have been removed)."));
    };
    let res = w.finish_discoverable_authentication(&cred, state, &[DiscoverableKey::from(&pk)]).map_err(|_| AppError::unauthorized("The passkey couldn't be verified."))?;
    if res.needs_update() {
        pk.update_credential(&res);
    }
    let _ = sqlx::query("UPDATE ios_passkeys SET passkey = $1::jsonb, last_used_at = NOW() WHERE id = $2").bind(serde_json::to_string(&pk).unwrap_or_default()).bind(row).execute(&st.db).await;
    Ok(user)
}

async fn session(st: &AppState, user: &str, device: &str) -> ApiResult<Value> {
    let token = new_session(st, user, device).await?;
    sqlx::query("UPDATE ios_users SET last_login = NOW() WHERE id = $1").bind(user).execute(&st.db).await?;
    note_device(st, user, device).await?;
    let u = user_json(st, user, true).await?.ok_or_else(|| AppError::unauthorized("This account isn't active."))?;
    crate::db::log_event(&st.db, "auth", "login_success", Some(user), "info", &format!("passkey device={device}"), None).await;
    Ok(json!({ "user": u, "token": token }))
}

fn app_request(v: &Value) -> Option<(String, String, String)> {
    let g = |k: &str| v.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let (state, challenge) = (g("state")?, g("challenge")?);
    let redirect = g("redirect").unwrap_or_else(|| APP_REDIRECTS[0].into());
    (APP_REDIRECTS.contains(&redirect.as_str()) && (8..=128).contains(&state.len()) && (43..=128).contains(&challenge.len())).then_some((state, challenge, redirect))
}

fn finish_app(user: &str, state: &str, challenge: &str, redirect: &str) -> String {
    let code = rand_token(24);
    APP_CODES.put(code.clone(), (user.to_string(), challenge.to_string()), APP_CODE_TTL);
    format!("{redirect}?code={}&state={}", urlencoding::encode(&code), urlencoding::encode(state))
}

async fn login_finish(State(st): State<AppState>, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    let user = verify(&st, &b).await?;
    if let Some(a) = b.get("app").filter(|v| v.is_object()) {
        let (state, challenge, redirect) = app_request(a).ok_or_else(|| AppError::bad_request("This app sign-in link is not valid."))?;
        return Ok(Json(json!({ "ok": true, "redirect": finish_app(&user, &state, &challenge, &redirect) })));
    }
    Ok(Json(session(&st, &user, "Passkey sign-in").await?))
}

/// A signed-in page (password just used, or a passkey just made) hands the account to the app.
async fn app_handoff(u: User, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    let (state, challenge, redirect) = b.get("app").and_then(app_request).ok_or_else(|| AppError::bad_request("This app sign-in link is not valid."))?;
    Ok(Json(json!({ "ok": true, "redirect": finish_app(&u.id, &state, &challenge, &redirect) })))
}

async fn app_code(State(st): State<AppState>, h: HeaderMap, Json(b): Json<Value>) -> ApiResult<Json<Value>> {
    if !st.rate_allow(&format!("app-code:{}", client_key(&h)), 30, Duration::from_secs(600)) {
        return Err(AppError::new(429, "Too many tries -- wait a few minutes."));
    }
    let (user, challenge) = APP_CODES.take(&body_str(&b, "code")).ok_or_else(|| AppError::bad_request("This sign-in code expired or was already used."))?;
    if pkce_challenge(&body_str(&b, "code_verifier")) != challenge {
        return Err(AppError::bad_request("This sign-in code doesn't match the app that asked for it."));
    }
    let device = body_str(&b, "device_name");
    Ok(Json(session(&st, &user, if device.is_empty() { "iPhone (passkey)" } else { &device }).await?))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// GET /app-auth: the page the app opens. All behaviour is in the authweb
/// WASM module; this only carries the app's request.
async fn page(Query(q): Query<HashMap<String, String>>) -> Response {
    let app = json!({ "state": q.get("state"), "challenge": q.get("challenge"), "redirect": q.get("redirect") });
    let valid = app_request(&app).is_some();
    let create = q.get("mode").map(String::as_str) == Some("create");
    let title = if create { "Make a passkey" } else { "Sign in to Lumisound" };
    let body = if !valid {
        "<h1>This link isn't valid</h1><p>Open sign-in again from the app.</p>".to_string()
    } else {
        format!(
            r#"<h1>{title}</h1>
<p class="sub">{sub}</p>
<button id="pk-login" class="primary" hidden>🔑 Sign in with a passkey</button>
<p id="pk-missing" class="dim" hidden>This device can't use passkeys here; sign in with your password.</p>
<form id="pw-form">
  <label>Email or username<input name="username" autocomplete="username" required></label>
  <label>Password<input name="password" type="password" autocomplete="current-password" required></label>
  <label id="code-row" hidden>Authentication code<input name="code" inputmode="numeric" autocomplete="one-time-code"></label>
  <button type="submit">Sign in with password</button>
</form>
<div id="pk-create" hidden>
  <p>Signed in. Save a passkey for this account (it syncs with iCloud Keychain); next time it's one tap.</p>
  <label>Name<input id="pk-name" value="iPhone" maxlength="60"></label>
  <button id="pk-register" class="primary">🔑 Make a passkey</button>
  <button id="pk-skip">Not now, back to the app</button>
</div>
<p id="err" class="err"></p>"#,
            sub = if create { "Sign in once (passkey or password), then save a passkey for next time." } else { "Use your passkey, or your email/username and password." }
        )
    };
    let html = Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>{title}</title>
<style>
:root{{color-scheme:dark}}body{{margin:0;min-height:100vh;display:grid;place-items:center;background:radial-gradient(circle at 30% 10%,#2a1f4f,#0b0a14 60%);font:16px/1.45 -apple-system,system-ui,sans-serif;color:#eee}}
main{{width:min(420px,92vw);background:#16142acc;border:1px solid #ffffff1f;border-radius:20px;padding:26px;box-shadow:0 20px 60px #0008}}
h1{{margin:0 0 6px;font-size:24px}}.sub,.dim{{color:#aab}}label{{display:block;margin:12px 0;font-size:14px;color:#ccd}}
input{{display:block;width:100%;box-sizing:border-box;margin-top:6px;padding:12px;border-radius:12px;border:1px solid #ffffff26;background:#0e0d1a;color:#fff;font-size:16px}}
button{{width:100%;margin-top:10px;padding:13px;border-radius:12px;border:1px solid #ffffff2a;background:#25223f;color:#fff;font-size:16px;font-weight:600}}
button.primary{{background:linear-gradient(135deg,#8b5cf6,#ec4899);border:0}}button:disabled{{opacity:.5}}.err{{color:#ff8a9a;min-height:1.2em}}
</style></head><body><main data-app="{app}" data-create="{create}">{body}</main>
<script type="module">{INIT}</script></body></html>"#,
        app = esc(&app.to_string())
    ));
    // The bridge's default policy is `default-src 'none'`: this page needs its
    // own WASM, the one-line init script (by hash) and its own API.
    let csp = format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-{}'; connect-src 'self'; style-src 'unsafe-inline'; img-src 'self' data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, Sha256::digest(INIT.as_bytes()))
    );
    ([(header::CONTENT_SECURITY_POLICY, csp), (header::CACHE_CONTROL, "no-store".to_string())], html).into_response()
}

const INIT: &str = r#"import init from "/auth-web/lumi_authweb.js"; init();"#;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn app_requests_are_checked() {
        let ch = pkce_challenge("verifier-verifier-verifier-verifier-verifier");
        assert!(app_request(&json!({ "state": "abcdefgh12", "challenge": ch })).is_some());
        assert!(app_request(&json!({ "state": "abcdefgh12", "challenge": ch, "redirect": "https://evil/cb" })).is_none());
        let url = finish_app("u1", "abcdefgh12", &ch, "lumisound://auth");
        assert!(url.starts_with("lumisound://auth?code="));
        assert_eq!(pkce_challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }
}
