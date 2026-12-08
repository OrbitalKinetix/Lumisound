//! GET /web: Lumisound Web Player. The page is a shell; all behaviour is the
//! `webplayer` crate (Rust/WASM), embedded here like the auth page's.

use crate::state::AppState;
use axum::Router;
use axum::http::header;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use sha2::{Digest, Sha256};

static WASM_JS: &[u8] = include_bytes!("../../static/webplayer/lumi_webplayer.js");
static WASM_BIN: &[u8] = include_bytes!("../../static/webplayer/lumi_webplayer_bg.wasm");
const INIT: &str = r#"import init from "/web-assets/lumi_webplayer.js"; init();"#;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/web", get(page))
        .route("/web/", get(page))
        .route("/web-assets/lumi_webplayer.js", get(|| async { asset(WASM_JS, "text/javascript") }))
        .route("/web-assets/lumi_webplayer_bg.wasm", get(|| async { asset(WASM_BIN, "application/wasm") }))
}

fn asset(bytes: &'static [u8], ct: &'static str) -> Response {
    ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "public, max-age=3600")], bytes).into_response()
}

const BODY: &str = r#"<section id="signin" hidden>
  <h1>Lumisound</h1><p class="dim">Your cloud library in the browser.</p>
  <form id="signin-form">
    <label>Email or username<input id="username" autocomplete="username" required></label>
    <label>Password<input id="password" type="password" autocomplete="current-password" required></label>
    <label id="code-row" hidden>Authentication code<input id="code" inputmode="numeric" autocomplete="one-time-code"></label>
    <button type="submit" class="primary">Sign in</button>
  </form>
  <p id="err" class="err"></p>
  <p class="dim small">Songs you upload to the Cloud Library in the app play here.</p>
</section>
<div id="player-app" hidden>
  <aside><h2>Lumisound</h2><ul id="playlists"></ul><button id="signout" class="ghost">Sign out</button></aside>
  <section class="main">
    <header><div><h1 id="view-title">Songs</h1><p id="count" class="dim"></p></div>
      <div class="tools"><input id="search" type="search" placeholder="Search songs, artists, albums" autocomplete="off"><button id="shuffle">Shuffle</button></div></header>
    <ul id="list"></ul>
  </section>
  <footer>
    <img id="np-art" alt="" hidden>
    <div class="np"><b id="np-title">Nothing playing</b><span id="np-artist" class="dim"></span><span id="msg" class="err"></span></div>
    <div class="ctl"><button id="prev" aria-label="Previous">⏮</button><button id="play" class="primary" aria-label="Play">▶</button><button id="next" aria-label="Next">⏭</button></div>
    <div class="bar"><span id="pos">0:00</span><input id="seek" type="range" min="0" max="1000" value="0" step="1"><span id="dur">0:00</span></div>
    <input id="volume" type="range" min="0" max="1" step="0.01" value="1" aria-label="Volume">
  </footer>
  <audio id="audio" preload="auto"></audio>
</div>"#;

const STYLE: &str = r#":root{color-scheme:dark}*{box-sizing:border-box}body{margin:0;background:#0b0a14;color:#eee;font:15px/1.45 -apple-system,system-ui,sans-serif}
#signin{width:min(420px,92vw);margin:12vh auto;background:#16142acc;border:1px solid #ffffff1f;border-radius:20px;padding:26px}
h1{margin:0 0 4px;font-size:26px}h2{margin:0 0 14px;font-size:20px;background:linear-gradient(135deg,#a78bfa,#f472b6);-webkit-background-clip:text;color:transparent}
.dim{color:#aab}.small{font-size:13px}.err{color:#ff8a9a}label{display:block;margin:12px 0;font-size:14px;color:#ccd}
input{display:block;width:100%;margin-top:6px;padding:11px;border-radius:12px;border:1px solid #ffffff26;background:#0e0d1a;color:#fff;font-size:15px}
button{padding:10px 14px;border-radius:12px;border:1px solid #ffffff2a;background:#25223f;color:#fff;font-size:15px;font-weight:600;cursor:pointer}
button.primary{background:linear-gradient(135deg,#8b5cf6,#ec4899);border:0}button.ghost{background:none;margin-top:auto}
#player-app:not([hidden]){display:grid;grid-template-columns:220px 1fr;grid-template-rows:1fr auto;height:100vh}
aside{grid-row:1;padding:20px;border-right:1px solid #ffffff14;display:flex;flex-direction:column;overflow:auto}
#playlists{list-style:none;padding:0;margin:0}.pl{padding:8px 10px;border-radius:10px;cursor:pointer;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.pl:hover{background:#ffffff12}
.main{overflow:auto;padding:20px 24px}.main header{display:flex;justify-content:space-between;align-items:flex-end;gap:16px;flex-wrap:wrap;margin-bottom:12px}
.tools{display:flex;gap:8px;align-items:center}.tools input{margin:0;width:280px}
#list{list-style:none;padding:0;margin:0}.row{display:flex;align-items:center;gap:14px;padding:8px 10px;border-radius:10px;cursor:pointer}.row:hover{background:#ffffff0f}
.row .n{width:34px;color:#778;text-align:right;font-size:13px}.row .t{flex:1;min-width:0}.row .t b,.row .t span{display:block;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}.row .t span{color:#aab;font-size:13px}.row .d{color:#889;font-size:13px}
footer{grid-column:1/3;display:grid;grid-template-columns:56px minmax(140px,1fr) auto minmax(200px,2fr) 110px;gap:14px;align-items:center;padding:12px 18px;background:#14122a;border-top:1px solid #ffffff14}
#np-art{width:56px;height:56px;border-radius:8px;object-fit:cover}.np{min-width:0;display:flex;flex-direction:column}.np b,.np span{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.ctl{display:flex;gap:8px}.bar{display:flex;align-items:center;gap:10px;font-size:13px;color:#aab}.bar input,#volume{margin:0;padding:0;accent-color:#c084fc}
@media(max-width:760px){#player-app:not([hidden]){grid-template-columns:1fr}aside{display:none}footer{grid-template-columns:48px 1fr auto;grid-template-rows:auto auto}.bar{grid-column:1/4}#volume{display:none}.tools input{width:100%}}"#;

async fn page() -> Response {
    let html = Html(format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Lumisound Web Player</title><style>{STYLE}</style></head>
<body>{BODY}<script type="module">{INIT}</script></body></html>"#
    ));
    let csp = format!(
        "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-{}'; connect-src 'self'; media-src 'self' blob:; style-src 'unsafe-inline'; img-src 'self' blob: data:; base-uri 'none'; form-action 'none'; frame-ancestors 'none'",
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, Sha256::digest(INIT.as_bytes()))
    );
    ([(header::CONTENT_SECURITY_POLICY, csp), (header::CACHE_CONTROL, "no-store".to_string())], html).into_response()
}
