//! The bridge's `/party/<code>` page (2026-12-07): guests at a Lumisound
//! party search YouTube Music and request songs; the host's app answers.
//! No account: the page keeps a random guest key in this browser so the
//! bridge can limit requests per guest. Everything here is Rust; the only
//! JS is wasm-bindgen's loader and the one-line init the page carries.

use serde_json::{Value, json};
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlInputElement, RequestInit};

fn win() -> web_sys::Window {
    web_sys::window().unwrap()
}
fn doc() -> web_sys::Document {
    win().document().unwrap()
}
fn q(sel: &str) -> Option<Element> {
    doc().query_selector(sel).ok().flatten()
}
fn text(sel: &str, t: &str) {
    if let Some(e) = q(sel) {
        e.set_text_content(Some(t));
    }
}
fn input(sel: &str) -> Option<HtmlInputElement> {
    q(sel).and_then(|e| e.dyn_into::<HtmlInputElement>().ok())
}
fn on(target: &Element, ev: &str, f: impl FnMut(web_sys::Event) + 'static) {
    let c = Closure::<dyn FnMut(web_sys::Event)>::new(f);
    let _ = target.add_event_listener_with_callback(ev, c.as_ref().unchecked_ref());
    c.forget();
}
fn storage() -> Option<web_sys::Storage> {
    win().local_storage().ok().flatten()
}

/// "3:47" for 227 seconds.
pub fn clock(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    let s = secs.round() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// The random key this browser uses as a guest (kept in localStorage).
fn guest_key() -> String {
    const KEY: &str = "lumi-party-guest";
    if let Some(k) = storage().and_then(|s| s.get_item(KEY).ok().flatten()).filter(|k| k.len() >= 16) {
        return k;
    }
    let mut bytes = [0u8; 16];
    if let Ok(c) = win().crypto() {
        let _ = c.get_random_values_with_u8_array(&mut bytes);
    }
    let k: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    if let Some(s) = storage() {
        let _ = s.set_item(KEY, &k);
    }
    k
}

async fn call(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let init = RequestInit::new();
    init.set_method(method);
    if let Some(b) = body {
        let headers = web_sys::Headers::new().map_err(|_| "headers")?;
        let _ = headers.set("Content-Type", "application/json");
        init.set_headers(&headers);
        init.set_body(&JsValue::from_str(&b.to_string()));
    }
    let resp: web_sys::Response = JsFuture::from(win().fetch_with_str_and_init(path, &init)).await.map_err(|_| "Couldn't reach the party. Check your connection.".to_string())?.dyn_into().map_err(|_| "Bad response")?;
    let t = JsFuture::from(resp.text().map_err(|_| "Bad response")?).await.ok().and_then(|t| t.as_string()).unwrap_or_default();
    let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
    if !resp.ok() {
        return Err(v.get("detail").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| format!("Something went wrong ({})", resp.status())));
    }
    Ok(v)
}

fn song_row(title: &str, artist: &str, extra: &str, thumb: Option<&str>) -> Element {
    let li = doc().create_element("li").unwrap();
    if let Some(src) = thumb.filter(|s| s.starts_with("https://")) {
        let img = doc().create_element("img").unwrap();
        let _ = img.set_attribute("src", src);
        let _ = img.set_attribute("alt", "");
        let _ = img.set_attribute("loading", "lazy");
        let _ = li.append_child(&img);
    }
    let t = doc().create_element("div").unwrap();
    t.set_class_name("t");
    let b = doc().create_element("b").unwrap();
    b.set_text_content(Some(title));
    let s = doc().create_element("span").unwrap();
    s.set_text_content(Some(&if extra.is_empty() { artist.to_string() } else { format!("{artist} · {extra}") }));
    let _ = t.append_child(&b);
    let _ = t.append_child(&s);
    let _ = li.append_child(&t);
    li
}

struct Party {
    code: String,
    key: String,
}

async fn refresh(p: Rc<Party>) {
    let Ok(v) = call("GET", &format!("/party/{}/state", p.code), None).await else { return };
    text("#name", v["name"].as_str().unwrap_or("Party"));
    let now = v["now"].as_object().map(|n| format!("Now playing: {} — {}", n.get("title").and_then(Value::as_str).unwrap_or(""), n.get("artist").and_then(Value::as_str).unwrap_or(""))).unwrap_or_default();
    text("#now", &now);
    if let Some(ul) = q("#queue") {
        ul.set_inner_html("");
        let list = v["queue"].as_array().cloned().unwrap_or_default();
        if list.is_empty() {
            let li = doc().create_element("li").unwrap();
            li.set_text_content(Some("Nothing requested yet — be the first."));
            let _ = ul.append_child(&li);
        }
        for r in list {
            let row = song_row(r["title"].as_str().unwrap_or(""), r["artist"].as_str().unwrap_or(""), &format!("asked by {}", r["guest"].as_str().unwrap_or("a guest")), None);
            let _ = ul.append_child(&row);
        }
    }
}

fn show_results(p: Rc<Party>, list: Vec<Value>) {
    let Some(ul) = q("#results") else { return };
    ul.set_inner_html("");
    if list.is_empty() {
        text("#msg", "No songs found. Try the artist and title.");
    }
    for s in list {
        let id = s["id"].as_str().unwrap_or("").to_string();
        let row = song_row(s["title"].as_str().unwrap_or(""), s["artist"].as_str().unwrap_or(""), &clock(s["duration"].as_f64().unwrap_or(0.0)), s["thumbnail_url"].as_str());
        let btn = doc().create_element("button").unwrap();
        btn.set_text_content(Some("Request"));
        let p2 = p.clone();
        let b2 = btn.clone();
        on(&btn, "click", move |_| {
            let (p, b, id) = (p2.clone(), b2.clone(), id.clone());
            let _ = b.set_attribute("disabled", "");
            spawn_local(async move {
                let who = input("#who").map(|i| i.value()).unwrap_or_default();
                if let Some(s) = storage() {
                    let _ = s.set_item("lumi-party-name", &who);
                }
                match call("POST", &format!("/party/{}/request", p.code), Some(json!({"video_id": id, "guest": who, "guest_key": p.key}))).await {
                    Ok(v) => {
                        b.set_text_content(Some(if v["status"] == "accepted" { "Added ✓" } else { "Sent ✓" }));
                        text("#msg", if v["status"] == "accepted" { "Added to the queue." } else { "Sent to the host." });
                        refresh(p).await;
                    }
                    Err(e) => {
                        let _ = b.remove_attribute("disabled");
                        text("#msg", &e);
                    }
                }
            });
        });
        let _ = row.append_child(&btn);
        let _ = ul.append_child(&row);
    }
}

#[wasm_bindgen(start)]
pub fn start() {
    let Some(main) = q("main") else { return };
    let Some(code) = main.get_attribute("data-code") else { return };
    if q("#search-form").is_none() {
        return; // the party has ended
    }
    let p = Rc::new(Party { code, key: guest_key() });
    if let (Some(i), Some(name)) = (input("#who"), storage().and_then(|s| s.get_item("lumi-party-name").ok().flatten())) {
        i.set_value(&name);
    }
    let searching = Rc::new(RefCell::new(false));
    if let Some(form) = q("#search-form") {
        let p2 = p.clone();
        on(&form, "submit", move |e| {
            e.prevent_default();
            let query = input("#q").map(|i| i.value()).unwrap_or_default();
            if query.trim().is_empty() || *searching.borrow() {
                return;
            }
            *searching.borrow_mut() = true;
            text("#msg", "Searching…");
            let (p, busy) = (p2.clone(), searching.clone());
            spawn_local(async move {
                let path = format!("/party/{}/search?q={}", p.code, String::from(js_sys::encode_uri_component(query.trim())));
                match call("GET", &path, None).await {
                    Ok(v) => {
                        text("#msg", "");
                        show_results(p, v.as_array().cloned().unwrap_or_default());
                    }
                    Err(e) => text("#msg", &e),
                }
                *busy.borrow_mut() = false;
            });
        });
    }
    spawn_local(refresh(p.clone()));
    // Keep "now playing" and the queue fresh while the page is open.
    let tick = Closure::<dyn FnMut()>::new(move || {
        if doc().visibility_state() == web_sys::VisibilityState::Visible {
            spawn_local(refresh(p.clone()));
        }
    });
    let _ = win().set_interval_with_callback_and_timeout_and_arguments_0(tick.as_ref().unchecked_ref(), 15_000);
    tick.forget();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clocks() {
        assert_eq!(clock(227.0), "3:47");
        assert_eq!(clock(0.0), "");
    }
}
