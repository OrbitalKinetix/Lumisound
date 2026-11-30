//! The bridge's `/app-auth` page in the browser (2026-11-30). The apps open
//! it in Apple's sign-in sheet: sign in with a passkey, or with a password
//! (+2FA) and then -- `data-create` -- save a passkey; then the account is
//! handed to the app (`lumisound://auth?code=..`). The bridge sends WebAuthn
//! options with base64url byte strings; navigator.credentials takes and gives
//! ArrayBuffers, so both directions are converted here.

use js_sys::{Array, Reflect, Uint8Array};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlElement, HtmlInputElement, RequestInit};

fn win() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn q(sel: &str) -> Option<Element> {
    win().document()?.query_selector(sel).ok().flatten()
}
fn hide(sel: &str, h: bool) {
    if let Some(e) = q(sel).and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
        e.set_hidden(h);
    }
}
fn say(msg: &str) {
    if let Some(e) = q("#err") {
        e.set_text_content(Some(msg));
    }
}
fn input(name: &str) -> String {
    q(&format!("[name={name}]")).and_then(|e| e.dyn_into::<HtmlInputElement>().ok()).map(|i| i.value()).unwrap_or_default()
}
fn on(sel: &str, ev: &str, f: impl FnMut(web_sys::Event) + 'static) {
    if let Some(e) = q(sel) {
        let c = Closure::<dyn FnMut(web_sys::Event)>::new(f);
        let _ = e.add_event_listener_with_callback(ev, c.as_ref().unchecked_ref());
        c.forget();
    }
}
fn busy(sel: &str, on: bool) {
    if let Some(e) = q(sel) {
        let _ = if on { e.set_attribute("disabled", "") } else { e.remove_attribute("disabled") };
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64url_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..c.len() + 1 {
            out.push(B64[((n >> (18 - 6 * i)) & 63) as usize] as char);
        }
    }
    out
}

pub fn b64url_decode(s: &str) -> Vec<u8> {
    let v: Vec<u32> = s
        .bytes()
        .filter_map(|c| {
            Some(match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'-' | b'+' => 62,
                b'_' | b'/' => 63,
                _ => return None,
            } as u32)
        })
        .collect();
    let mut out = vec![];
    for c in v.chunks(4) {
        let mut n = 0u32;
        for (i, x) in c.iter().enumerate() {
            n |= x << (18 - 6 * i);
        }
        for i in 0..c.len().saturating_sub(1) {
            out.push((n >> (16 - 8 * i)) as u8);
        }
    }
    out
}

fn get(o: &JsValue, k: &str) -> JsValue {
    Reflect::get(o, &JsValue::from_str(k)).unwrap_or(JsValue::UNDEFINED)
}
fn set(o: &JsValue, k: &str, v: &JsValue) {
    let _ = Reflect::set(o, &JsValue::from_str(k), v);
}
fn buf(v: &JsValue) -> JsValue {
    Uint8Array::from(b64url_decode(&v.as_string().unwrap_or_default()).as_slice()).buffer().into()
}
fn b64(v: &JsValue) -> Value {
    if v.is_undefined() || v.is_null() { Value::Null } else { Value::String(b64url_encode(&Uint8Array::new(v).to_vec())) }
}

fn js_options(opts: &Value) -> Result<JsValue, String> {
    let o = js_sys::JSON::parse(&opts.to_string()).map_err(|_| "Bad options".to_string())?;
    let pk = get(&o, "publicKey");
    set(&pk, "challenge", &buf(&get(&pk, "challenge")));
    let user = get(&pk, "user");
    if user.is_object() {
        set(&user, "id", &buf(&get(&user, "id")));
    }
    for list in ["excludeCredentials", "allowCredentials"] {
        let a = get(&pk, list);
        if Array::is_array(&a) {
            for c in Array::from(&a).iter() {
                set(&c, "id", &buf(&get(&c, "id")));
            }
        }
    }
    Ok(o)
}

fn credential_json(cred: &JsValue) -> Value {
    let resp = get(cred, "response");
    let mut r = serde_json::Map::new();
    for k in ["clientDataJSON", "attestationObject", "authenticatorData", "signature", "userHandle"] {
        let v = get(&resp, k);
        if !v.is_undefined() {
            r.insert(k.into(), b64(&v));
        }
    }
    json!({ "id": get(cred, "id").as_string(), "rawId": b64(&get(cred, "rawId")), "type": "public-key", "response": Value::Object(r), "extensions": {} })
}

async fn credentials(method: &str, opts: JsValue) -> Result<JsValue, String> {
    let creds = get(&win().navigator(), "credentials");
    let f: js_sys::Function = get(&creds, method).dyn_into().map_err(|_| "Passkeys aren't available here".to_string())?;
    let p: js_sys::Promise = f.call1(&creds, &opts).map_err(|_| "Passkeys aren't available".to_string())?.dyn_into().map_err(|_| "Passkeys aren't available".to_string())?;
    JsFuture::from(p).await.map_err(|e| match get(&e, "name").as_string().unwrap_or_default().as_str() {
        "NotAllowedError" => "Cancelled".to_string(),
        "InvalidStateError" => "This passkey is already saved".to_string(),
        _ => get(&e, "message").as_string().unwrap_or_else(|| "Passkey failed".into()),
    })
}

async fn post(path: &str, body: Value, token: Option<&str>) -> Result<Value, String> {
    let init = RequestInit::new();
    init.set_method("POST");
    let headers = web_sys::Headers::new().map_err(|_| "headers")?;
    let _ = headers.set("Content-Type", "application/json");
    if let Some(t) = token {
        let _ = headers.set("Authorization", &format!("Bearer {t}"));
    }
    init.set_headers(&headers);
    init.set_body(&JsValue::from_str(&body.to_string()));
    let resp: web_sys::Response = JsFuture::from(win().fetch_with_str_and_init(path, &init)).await.map_err(|_| "Couldn't reach Lumisound.".to_string())?.dyn_into().map_err(|_| "Bad response")?;
    let text = JsFuture::from(resp.text().map_err(|_| "Bad response")?).await.ok().and_then(|t| t.as_string()).unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if !resp.ok() {
        return Err(v.get("detail").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("HTTP {}", resp.status())));
    }
    Ok(v)
}

struct Page {
    app: Value,
    create: bool,
    /// Session from the password sign-in on this page (Bearer).
    token: Option<String>,
    pending_2fa: Option<String>,
}

type St = Rc<RefCell<Page>>;

async fn to_app(st: &St) -> Result<(), String> {
    let (app, token) = { let p = st.borrow(); (p.app.clone(), p.token.clone()) };
    let token = token.ok_or("Sign in first.")?;
    let r = post("/auth/app-handoff", json!({ "app": app }), Some(&token)).await?;
    // This page's own sign-in isn't needed any more (the app gets its own).
    let _ = post("/auth/logout", json!({}), Some(&token)).await;
    if let Some(to) = r.get("redirect").and_then(Value::as_str) {
        let _ = win().location().set_href(to);
    }
    Ok(())
}

async fn passkey_login(st: St) -> Result<(), String> {
    let app = st.borrow().app.clone();
    let start = post("/auth/passkeys/login/start", json!({}), None).await?;
    let cred = credentials("get", js_options(&start["options"])?).await?;
    let fin = post("/auth/passkeys/login/finish", json!({ "challenge_id": start["challenge_id"], "credential": credential_json(&cred), "app": app }), None).await?;
    if let Some(to) = fin.get("redirect").and_then(Value::as_str) {
        let _ = win().location().set_href(to);
    }
    Ok(())
}

async fn password_login(st: St) -> Result<(), String> {
    let pending = st.borrow().pending_2fa.clone();
    let r = match pending {
        Some(p) => post("/auth/2fa/login", json!({ "pending_token": p, "code": input("code"), "device_name": "Passkey setup (web)" }), None).await?,
        None => post("/auth/login", json!({ "username": input("username"), "password": input("password"), "device_name": "Passkey setup (web)" }), None).await?,
    };
    if r.get("requires_2fa").and_then(Value::as_bool) == Some(true) {
        st.borrow_mut().pending_2fa = r.get("pending_token").and_then(Value::as_str).map(str::to_string);
        hide("#code-row", false);
        say("Enter the code from your authenticator app.");
        return Ok(());
    }
    let token = r.get("token").and_then(Value::as_str).ok_or("Lumisound didn't return a session.")?.to_string();
    st.borrow_mut().token = Some(token);
    if st.borrow().create && supported() {
        hide("#pw-form", true);
        hide("#pk-login", true);
        hide("#pk-create", false);
        say("");
        Ok(())
    } else {
        to_app(&st).await
    }
}

async fn register(st: St) -> Result<(), String> {
    let token = st.borrow().token.clone().ok_or("Sign in first.")?;
    let name = q("#pk-name").and_then(|e| e.dyn_into::<HtmlInputElement>().ok()).map(|i| i.value()).unwrap_or_default();
    let start = post("/auth/passkeys/register/start", json!({}), Some(&token)).await?;
    let cred = credentials("create", js_options(&start["options"])?).await?;
    post("/auth/passkeys/register/finish", json!({ "challenge_id": start["challenge_id"], "credential": credential_json(&cred), "name": name }), Some(&token)).await?;
    to_app(&st).await
}

fn supported() -> bool {
    Reflect::has(&win(), &JsValue::from_str("PublicKeyCredential")).unwrap_or(false) && win().is_secure_context()
}

fn run(st: &St, sel: &'static str, f: fn(St) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>>>>) {
    let st = st.clone();
    on(sel, if sel == "#pw-form" { "submit" } else { "click" }, move |e| {
        e.prevent_default();
        let st = st.clone();
        busy(sel, true);
        spawn_local(async move {
            say("");
            if let Err(e) = f(st).await {
                if e != "Cancelled" {
                    say(&e);
                }
            }
            busy(sel, false);
        });
    });
}

#[wasm_bindgen(start)]
pub fn start() {
    let Some(main) = q("main[data-app]") else { return };
    let app: Value = main.get_attribute("data-app").and_then(|a| serde_json::from_str(&a).ok()).unwrap_or(Value::Null);
    let create = main.get_attribute("data-create").as_deref() == Some("true");
    let st: St = Rc::new(RefCell::new(Page { app, create, token: None, pending_2fa: None }));
    let ok = supported();
    hide("#pk-login", !ok);
    hide("#pk-missing", ok);
    run(&st, "#pk-login", |s| Box::pin(passkey_login(s)));
    run(&st, "#pw-form", |s| Box::pin(password_login(s)));
    run(&st, "#pk-register", |s| Box::pin(register(s)));
    run(&st, "#pk-skip", |s| Box::pin(async move { to_app(&s).await }));
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64url_round_trips() {
        for n in 0..40u8 {
            let v: Vec<u8> = (0..n).map(|i| i.wrapping_mul(31).wrapping_add(n)).collect();
            assert_eq!(super::b64url_decode(&super::b64url_encode(&v)), v);
        }
    }
}
