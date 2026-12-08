//! Lumisound Web Player (2026-12-07): the cloud library and playlists in
//! any browser, at the bridge's `/web`. Sign in with the account's email /
//! username and password (+ 2FA code), browse songs and playlists, search,
//! and play with a queue, lock-screen / media-key controls and artwork.
//! Audio comes from `/user/music/web-stream` with a stream ticket (an
//! `<audio>` element can't send a Bearer header); the bridge unwraps
//! Lumisound Audio and locked files for the browser without re-encoding.
//!
//! Everything here is Rust; the only JS is wasm-bindgen's loader and the
//! one-line init the page carries.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlAudioElement, HtmlElement, HtmlInputElement, RequestInit};

fn win() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn doc() -> web_sys::Document {
    win().document().unwrap()
}
fn q(sel: &str) -> Option<Element> {
    doc().query_selector(sel).ok().flatten()
}
fn el(tag: &str, class: &str, text: &str) -> Element {
    let e = doc().create_element(tag).unwrap();
    if !class.is_empty() {
        e.set_class_name(class);
    }
    if !text.is_empty() {
        e.set_text_content(Some(text));
    }
    e
}
fn set_text(sel: &str, t: &str) {
    if let Some(e) = q(sel) {
        e.set_text_content(Some(t));
    }
}
fn hide(sel: &str, h: bool) {
    if let Some(e) = q(sel).and_then(|e| e.dyn_into::<HtmlElement>().ok()) {
        e.set_hidden(h);
    }
}
fn input(sel: &str) -> Option<HtmlInputElement> {
    q(sel).and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
}
fn on(target: &web_sys::EventTarget, ev: &str, f: impl FnMut(web_sys::Event) + 'static) {
    let c = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let _ = target.add_event_listener_with_callback(ev, c.as_ref().unchecked_ref());
    c.forget();
}
fn on_sel(sel: &str, ev: &str, f: impl FnMut(web_sys::Event) + 'static) {
    if let Some(e) = q(sel) {
        on(&e, ev, f);
    }
}
fn storage() -> Option<web_sys::Storage> {
    win().local_storage().ok().flatten()
}
fn audio() -> HtmlAudioElement {
    q("#audio").and_then(|e| e.dyn_into().ok()).unwrap()
}

const TOKEN_KEY: &str = "lumi-web-token";

/// "3:47" / "1:02:03".
pub fn clock(secs: f64) -> String {
    if !secs.is_finite() || secs < 0.0 {
        return "0:00".into();
    }
    let s = secs as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The file key a song has on every device: filename stem, lowercased,
/// without `.lms` and the audio extension (matches the apps' `file_key`).
pub fn file_key(name: &str) -> String {
    let n = name.rsplit('/').next().unwrap_or(name).to_lowercase();
    let n = n.strip_suffix(".lms").unwrap_or(&n).to_string();
    match n.rfind('.') {
        Some(i) if n.len() - i <= 5 => n[..i].to_string(),
        _ => n,
    }
}

fn norm(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Every word of the query appears in title, artist or album.
pub fn matches(t: &Track, query: &str) -> bool {
    let hay = format!("{} {} {}", t.title, t.artist, t.album).to_lowercase();
    query.to_lowercase().split_whitespace().all(|w| hay.contains(w))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub has_artwork: bool,
}

impl Track {
    fn from(v: &Value) -> Option<Track> {
        Some(Track {
            path: v["server_path"].as_str()?.to_string(),
            title: v["title"].as_str().unwrap_or("").to_string(),
            artist: v["artist"].as_str().unwrap_or("").to_string(),
            album: v["album"].as_str().unwrap_or("").to_string(),
            duration: v["duration"].as_f64().unwrap_or(0.0),
            has_artwork: v["has_artwork"].as_bool().unwrap_or(false),
        })
    }
}

/// Playlist entries → library tracks (by file key, else title + artist).
pub fn resolve_playlist(entries: &[Value], library: &[Track]) -> Vec<Track> {
    let by_key: std::collections::HashMap<String, &Track> = library.iter().map(|t| (file_key(&t.path), t)).collect();
    let by_name: std::collections::HashMap<String, &Track> = library.iter().map(|t| (format!("{}|{}", norm(&t.title), norm(&t.artist)), t)).collect();
    entries
        .iter()
        .filter_map(|e| {
            let key = e["local_song_id"].as_str().map(file_key);
            key.and_then(|k| by_key.get(&k).copied())
                .or_else(|| by_name.get(&format!("{}|{}", norm(e["title"].as_str().unwrap_or("")), norm(e["artist"].as_str().unwrap_or("")))).copied())
                .cloned()
        })
        .collect()
}

#[derive(Default)]
struct App {
    token: Option<String>,
    pending_2fa: Option<String>,
    ticket: Option<(String, f64)>,
    library: Vec<Track>,
    playlists: Vec<Value>,
    /// What the list shows now.
    view: Vec<Track>,
    queue: Vec<Track>,
    index: usize,
    art_url: Option<String>,
}

type Shared = Rc<RefCell<App>>;

async fn call(app: &Shared, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let init = RequestInit::new();
    init.set_method(method);
    let headers = web_sys::Headers::new().map_err(|_| "headers")?;
    if let Some(t) = app.borrow().token.clone() {
        let _ = headers.set("Authorization", &format!("Bearer {t}"));
    }
    if let Some(b) = body {
        let _ = headers.set("Content-Type", "application/json");
        init.set_body(&JsValue::from_str(&b.to_string()));
    }
    init.set_headers(&headers);
    let resp: web_sys::Response = JsFuture::from(win().fetch_with_str_and_init(path, &init)).await.map_err(|_| "Couldn't reach Lumisound.".to_string())?.dyn_into().map_err(|_| "Bad response")?;
    if resp.status() == 401 && path != "/auth/login" {
        sign_out(app);
        return Err("Signed out — sign in again.".into());
    }
    let t = JsFuture::from(resp.text().map_err(|_| "Bad response")?).await.ok().and_then(|t| t.as_string()).unwrap_or_default();
    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
    if !resp.ok() {
        return Err(v.get("detail").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("Something went wrong ({})", resp.status())));
    }
    Ok(v)
}

fn sign_out(app: &Shared) {
    if let Some(s) = storage() {
        let _ = s.remove_item(TOKEN_KEY);
    }
    let a = audio();
    let _ = a.pause();
    a.set_src("");
    *app.borrow_mut() = App::default();
    hide("#signin", false);
    hide("#player-app", true);
}

async fn ticket(app: &Shared) -> Option<String> {
    let now = js_sys::Date::now() / 1000.0;
    if let Some((t, exp)) = app.borrow().ticket.clone() {
        if exp - now > 600.0 {
            return Some(t);
        }
    }
    let v = call(app, "GET", "/api/stream/ticket", None).await.ok()?;
    let t = v["ticket"].as_str()?.to_string();
    app.borrow_mut().ticket = Some((t.clone(), now + v["expires_in"].as_f64().unwrap_or(3600.0)));
    Some(t)
}

fn enc(s: &str) -> String {
    String::from(js_sys::encode_uri_component(s))
}

fn render_list(app: &Shared) {
    let Some(ul) = q("#list") else { return };
    ul.set_inner_html("");
    let view = app.borrow().view.clone();
    set_text("#count", &format!("{} songs", view.len()));
    // Long libraries: draw the first 1500 rows (search narrows the rest).
    for (i, t) in view.iter().enumerate().take(1500) {
        let li = el("li", "row", "");
        let n = el("span", "n", &(i + 1).to_string());
        let text = el("div", "t", "");
        let _ = text.append_child(&el("b", "", &t.title));
        let _ = text.append_child(&el("span", "", &if t.album.is_empty() { t.artist.clone() } else { format!("{} · {}", t.artist, t.album) }));
        let d = el("span", "d", &if t.duration > 0.0 { clock(t.duration) } else { String::new() });
        let _ = li.append_child(&n);
        let _ = li.append_child(&text);
        let _ = li.append_child(&d);
        let app2 = app.clone();
        on(&li, "click", move |_| {
            let view = app2.borrow().view.clone();
            play_queue(&app2, view, i);
        });
        let _ = ul.append_child(&li);
    }
}

fn show_songs(app: &Shared, query: &str) {
    let view: Vec<Track> = app.borrow().library.iter().filter(|t| query.is_empty() || matches(t, query)).cloned().collect();
    app.borrow_mut().view = view;
    set_text("#view-title", if query.is_empty() { "Songs" } else { "Search" });
    render_list(app);
}

fn render_playlists(app: &Shared) {
    let Some(ul) = q("#playlists") else { return };
    ul.set_inner_html("");
    let lists = app.borrow().playlists.clone();
    let li = el("li", "pl active", "All songs");
    let app2 = app.clone();
    on(&li, "click", move |_| {
        if let Some(i) = input("#search") {
            i.set_value("");
        }
        show_songs(&app2, "");
    });
    let _ = ul.append_child(&li);
    for p in lists {
        let name = p["name"].as_str().unwrap_or("Playlist").to_string();
        let li = el("li", "pl", &name);
        let app2 = app.clone();
        on(&li, "click", move |_| {
            let entries = p["tracks"].as_array().cloned().unwrap_or_default();
            let tracks = resolve_playlist(&entries, &app2.borrow().library);
            let missing = entries.len().saturating_sub(tracks.len());
            app2.borrow_mut().view = tracks;
            set_text("#view-title", &name);
            render_list(&app2);
            if missing > 0 {
                set_text("#count", &format!("{} songs · {missing} not in your cloud library", entries.len() - missing));
            }
        });
        let _ = ul.append_child(&li);
    }
}

fn play_queue(app: &Shared, queue: Vec<Track>, index: usize) {
    {
        let mut a = app.borrow_mut();
        a.queue = queue;
        a.index = index;
    }
    play_current(app);
}

fn play_current(app: &Shared) {
    let Some(t) = ({
        let a = app.borrow();
        a.queue.get(a.index).cloned()
    }) else {
        return;
    };
    set_text("#np-title", &t.title);
    set_text("#np-artist", &t.artist);
    win().document().unwrap().set_title(&format!("{} — {}", t.title, t.artist));
    let app2 = app.clone();
    spawn_local(async move {
        let Some(tk) = ticket(&app2).await else {
            set_text("#msg", "Couldn't start playback. Sign in again.");
            return;
        };
        let a = audio();
        a.set_src(&format!("/user/music/web-stream?path={}&ticket={}", enc(&t.path), enc(&tk)));
        let _ = a.play();
        set_text("#msg", "");
        load_artwork(&app2, &t).await;
    });
}

/// Artwork needs the Bearer header: fetched, then shown from a blob URL.
async fn load_artwork(app: &Shared, t: &Track) {
    if let Some(old) = app.borrow_mut().art_url.take() {
        let _ = web_sys::Url::revoke_object_url(&old);
    }
    let img = q("#np-art").and_then(|e| e.dyn_into::<web_sys::HtmlImageElement>().ok());
    let mut url = None;
    if t.has_artwork {
        let init = RequestInit::new();
        let headers = web_sys::Headers::new().unwrap();
        if let Some(tok) = app.borrow().token.clone() {
            let _ = headers.set("Authorization", &format!("Bearer {tok}"));
        }
        init.set_headers(&headers);
        if let Ok(r) = JsFuture::from(win().fetch_with_str_and_init(&format!("/user/music/artwork?path={}", enc(&t.path)), &init)).await {
            let r: web_sys::Response = r.unchecked_into();
            if r.ok() {
                if let Some(b) = r.blob().ok().map(JsFuture::from) {
                    if let Ok(b) = b.await {
                        url = web_sys::Url::create_object_url_with_blob(&b.unchecked_into()).ok();
                    }
                }
            }
        }
    }
    if let Some(i) = &img {
        i.set_src(url.as_deref().unwrap_or(""));
        i.set_hidden(url.is_none());
    }
    media_session(t, url.as_deref());
    app.borrow_mut().art_url = url;
}

fn media_session_obj() -> Option<JsValue> {
    let ms = js_sys::Reflect::get(&win().navigator(), &JsValue::from_str("mediaSession")).ok()?;
    (!ms.is_undefined() && !ms.is_null()).then_some(ms)
}

/// Lock screen / Control Center metadata (`navigator.mediaSession`, reached
/// through Reflect: web-sys keeps it behind an unstable flag).
fn media_session(t: &Track, art: Option<&str>) {
    let Some(ms) = media_session_obj() else { return };
    let Ok(ctor) = js_sys::Reflect::get(&win(), &JsValue::from_str("MediaMetadata")) else { return };
    let Ok(ctor) = ctor.dyn_into::<js_sys::Function>() else { return };
    let init = js_sys::Object::new();
    let set = |o: &JsValue, k: &str, v: &JsValue| drop(js_sys::Reflect::set(o, &JsValue::from_str(k), v));
    set(&init, "title", &JsValue::from_str(&t.title));
    set(&init, "artist", &JsValue::from_str(&t.artist));
    set(&init, "album", &JsValue::from_str(&t.album));
    if let Some(src) = art {
        let img = js_sys::Object::new();
        set(&img, "src", &JsValue::from_str(src));
        set(&init, "artwork", &js_sys::Array::of1(&img));
    }
    if let Ok(m) = js_sys::Reflect::construct(&ctor, &js_sys::Array::of1(&init)) {
        set(&ms, "metadata", &m);
    }
}

fn step(app: &Shared, by: i64) {
    let ok = {
        let mut a = app.borrow_mut();
        let n = a.queue.len() as i64;
        let next = a.index as i64 + by;
        if n == 0 || next < 0 || next >= n {
            false
        } else {
            a.index = next as usize;
            true
        }
    };
    if ok {
        play_current(app);
    }
}

fn previous(app: &Shared) {
    let a = audio();
    if a.current_time() > 3.0 {
        a.set_current_time(0.0);
    } else {
        step(app, -1);
    }
}

fn wire_player(app: &Shared) {
    let a = audio();
    let app2 = app.clone();
    on(&a, "ended", move |_| step(&app2, 1));
    on(&a, "timeupdate", move |_| {
        let a = audio();
        let (t, d) = (a.current_time(), a.duration());
        set_text("#pos", &clock(t));
        set_text("#dur", &clock(if d.is_finite() { d } else { 0.0 }));
        if let Some(s) = input("#seek") {
            if !s.matches(":active").unwrap_or(false) && d.is_finite() && d > 0.0 {
                s.set_value(&format!("{:.1}", t / d * 1000.0));
            }
        }
    });
    on(&a, "play", |_| set_text("#play", "⏸"));
    on(&a, "pause", |_| set_text("#play", "▶"));
    on(&a, "error", |_| set_text("#msg", "This song couldn't be played in the browser."));
    on_sel("#play", "click", |_| {
        let a = audio();
        if a.paused() {
            let _ = a.play();
        } else {
            let _ = a.pause();
        }
    });
    let app2 = app.clone();
    on_sel("#next", "click", move |_| step(&app2, 1));
    let app2 = app.clone();
    on_sel("#prev", "click", move |_| previous(&app2));
    on_sel("#seek", "input", |_| {
        let a = audio();
        let d = a.duration();
        if let (Some(s), true) = (input("#seek"), d.is_finite()) {
            a.set_current_time(s.value().parse::<f64>().unwrap_or(0.0) / 1000.0 * d);
        }
    });
    on_sel("#volume", "input", |_| {
        if let Some(v) = input("#volume") {
            audio().set_volume(v.value().parse::<f64>().unwrap_or(1.0).clamp(0.0, 1.0));
        }
    });
    // Space = play / pause (outside text fields).
    on(&doc(), "keydown", |e| {
        let Some(k) = e.dyn_ref::<web_sys::KeyboardEvent>() else { return };
        let typing = doc().active_element().is_some_and(|a| a.tag_name() == "INPUT");
        if k.code() == "Space" && !typing {
            e.prevent_default();
            let a = audio();
            if a.paused() {
                let _ = a.play();
            } else {
                let _ = a.pause();
            }
        }
    });
    // Lock screen / media keys.
    if let Some(ms) = media_session_obj() {
        if let Ok(f) = js_sys::Reflect::get(&ms, &JsValue::from_str("setActionHandler")).and_then(|f| f.dyn_into::<js_sys::Function>()) {
            let handlers: [(&str, Rc<dyn Fn()>); 4] = [
                ("play", Rc::new(|| drop(audio().play()))),
                ("pause", Rc::new(|| drop(audio().pause()))),
                ("nexttrack", {
                    let a = app.clone();
                    Rc::new(move || step(&a, 1))
                }),
                ("previoustrack", {
                    let a = app.clone();
                    Rc::new(move || previous(&a))
                }),
            ];
            for (action, h) in handlers {
                let c = Closure::<dyn FnMut()>::new(move || h());
                let _ = f.call2(&ms, &JsValue::from_str(action), c.as_ref());
                c.forget();
            }
        }
    }
}

async fn load_library(app: Shared) {
    hide("#signin", true);
    hide("#player-app", false);
    set_text("#count", "Loading your library…");
    match call(&app, "GET", "/user/music", None).await {
        Ok(v) => {
            let tracks: Vec<Track> = v["tracks"].as_array().map(|a| a.iter().filter_map(Track::from).collect()).unwrap_or_default();
            app.borrow_mut().library = tracks;
            show_songs(&app, "");
            if app.borrow().library.is_empty() {
                set_text("#count", "Your cloud library is empty — upload songs from the app (Settings → Cloud Library).");
            }
        }
        Err(e) => set_text("#count", &e),
    }
    if let Ok(v) = call(&app, "GET", "/user/playlists", None).await {
        app.borrow_mut().playlists = v.as_array().cloned().unwrap_or_default();
        render_playlists(&app);
    }
}

fn signed_in(app: &Shared, token: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(TOKEN_KEY, token);
    }
    app.borrow_mut().token = Some(token.to_string());
    spawn_local(load_library(app.clone()));
}

fn wire_signin(app: &Shared) {
    let app2 = app.clone();
    on_sel("#signin-form", "submit", move |e| {
        e.prevent_default();
        let app = app2.clone();
        spawn_local(async move {
            set_text("#err", "");
            let pending = app.borrow().pending_2fa.clone();
            let r = if let Some(p) = pending {
                let code = input("#code").map(|i| i.value()).unwrap_or_default();
                call(&app, "POST", "/auth/2fa/login", Some(json!({"pending_token": p, "code": code.trim(), "device_name": "Web Player"}))).await
            } else {
                let user = input("#username").map(|i| i.value()).unwrap_or_default();
                let pass = input("#password").map(|i| i.value()).unwrap_or_default();
                call(&app, "POST", "/auth/login", Some(json!({"username": user.trim(), "password": pass, "device_name": "Web Player"}))).await
            };
            match r {
                Ok(v) if v["requires_2fa"].as_bool() == Some(true) => {
                    app.borrow_mut().pending_2fa = v["pending_token"].as_str().map(str::to_string);
                    hide("#code-row", false);
                    if let Some(c) = input("#code") {
                        let _ = c.focus();
                    }
                }
                Ok(v) => match v["token"].as_str() {
                    Some(t) => {
                        app.borrow_mut().pending_2fa = None;
                        if let Some(p) = input("#password") {
                            p.set_value("");
                        }
                        signed_in(&app, t);
                    }
                    None => set_text("#err", "Sign-in didn't work. Try again."),
                },
                Err(e) => set_text("#err", &e),
            }
        });
    });
    let app2 = app.clone();
    on_sel("#signout", "click", move |_| sign_out(&app2));
    let app2 = app.clone();
    on_sel("#search", "input", move |_| {
        let qv = input("#search").map(|i| i.value()).unwrap_or_default();
        show_songs(&app2, qv.trim());
    });
    let app2 = app.clone();
    on_sel("#shuffle", "click", move |_| {
        let mut v = app2.borrow().view.clone();
        // Fisher-Yates with the browser's random numbers.
        for i in (1..v.len()).rev() {
            let j = (js_sys::Math::random() * (i + 1) as f64) as usize;
            v.swap(i, j.min(i));
        }
        play_queue(&app2, v, 0);
    });
}

#[wasm_bindgen(start)]
pub fn start() {
    if q("#audio").is_none() {
        return;
    }
    let app: Shared = Rc::new(RefCell::new(App::default()));
    wire_signin(&app);
    wire_player(&app);
    match storage().and_then(|s| s.get_item(TOKEN_KEY).ok().flatten()) {
        Some(t) if !t.is_empty() => {
            app.borrow_mut().token = Some(t);
            spawn_local(load_library(app));
        }
        _ => {
            hide("#signin", false);
            hide("#player-app", true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(path: &str, title: &str, artist: &str) -> Track {
        Track { path: path.into(), title: title.into(), artist: artist.into(), album: "Discovery".into(), duration: 200.0, has_artwork: false }
    }

    #[test]
    fn keys_clock_and_search() {
        assert_eq!(file_key("Daft Punk - One More Time.opus.lms"), "daft punk - one more time");
        assert_eq!(file_key("music/Song.m4a"), "song");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock(227.0), "3:47");
        assert!(matches(&t("a.m4a", "One More Time", "Daft Punk"), "daft time"));
        assert!(!matches(&t("a.m4a", "One More Time", "Daft Punk"), "queen"));
    }

    #[test]
    fn playlists_resolve_to_library_songs() {
        let lib = vec![t("x/One More Time.opus.lms", "One More Time", "Daft Punk"), t("Aerodynamic.m4a", "Aerodynamic", "Daft Punk")];
        let entries = vec![
            json!({"local_song_id": "One More Time.opus.lms", "title": "?", "artist": "?"}),
            json!({"local_song_id": null, "title": "Aerodynamic", "artist": "DAFT PUNK"}),
            json!({"local_song_id": "Missing.mp3", "title": "Missing", "artist": "Nobody"}),
        ];
        let r = resolve_playlist(&entries, &lib);
        assert_eq!(r.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), vec!["One More Time", "Aerodynamic"]);
    }
}
