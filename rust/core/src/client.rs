//! Bridge API client: base URL + bearer token, JSON in/out, FastAPI error
//! bodies, retries for idempotent GETs, 401 -> `CoreError::Unauthorized`.
//! Swift's AccountService/StreamingService route every request through here.

use crate::error::{CoreError, CoreResult};
use crate::{on_rt, retry};
use std::sync::{Arc, RwLock};
use std::time::Duration;

pub const DEFAULT_TIMEOUT_SECS: f64 = 20.0;

#[derive(uniffi::Record, Clone, Debug)]
pub struct HttpResponse {
    pub status: u16,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HttpHeader {
    pub name: String,
    pub value: String,
}

#[derive(uniffi::Record, Clone, Debug)]
pub struct HttpExchange {
    pub status: u16,
    pub headers: Vec<HttpHeader>,
    pub body: Vec<u8>,
    /// Final URL after redirects.
    pub url: String,
}

#[derive(uniffi::Object)]
pub struct ApiClient {
    base: RwLock<String>,
    token: RwLock<Option<String>>,
    api_key: RwLock<Option<String>>,
    http: reqwest::Client,
}

pub(crate) fn http_client() -> reqwest::Client {
    // connect_timeout (2026-12-14): a request made without its own timeout
    // could wait on an unreachable bridge (captive Wi-Fi, server down) until
    // iOS killed the task. Requests keep their own overall timeouts.
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .pool_idle_timeout(Duration::from_secs(90))
        .tcp_keepalive(Duration::from_secs(30))
        .user_agent(concat!("Lumisound-Core/", env!("CARGO_PKG_VERSION")))
        .build()
        .expect("http client")
}

fn join(base: &str, path: &str) -> String {
    let base = base.trim_matches('/');
    let url = if path.starts_with('/') { format!("{base}{path}") } else { format!("{base}/{path}") };
    encode_query_plus(&url).into_owned()
}

/// Hosts of the bridge(s) the app talks to (set from `ApiClient`).
static BRIDGE_HOSTS: RwLock<Vec<String>> = RwLock::new(Vec::new());

fn host_of(url: &str) -> Option<String> {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase))
}

fn remember_bridge(base: &str) {
    if let Some(h) = host_of(base) {
        let mut v = BRIDGE_HOSTS.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        if !v.contains(&h) {
            v.push(h);
        }
    }
}

/// Register a bridge base URL used outside `ApiClient` (StreamingService's
/// configurable bridge), so its query strings get the '+' fix too.
#[uniffi::export]
pub fn client_register_bridge(base_url: String) {
    remember_bridge(&base_url);
}

/// Swift's URLComponents leaves a literal '+' in query values, and the bridge
/// (like any form decoder) reads '+' as a space: "Goku + Vegeta.opus" was
/// stored as "Goku   Vegeta.opus", so the backup never matched it and
/// re-uploaded it on every pass. Spaces are always sent as %20, so a raw '+'
/// in a bridge query is always a real plus: send it as %2B.
pub(crate) fn encode_query_plus(url: &str) -> std::borrow::Cow<'_, str> {
    let Some(q) = url.find('?') else { return url.into() };
    let end = url[q..].find('#').map_or(url.len(), |i| q + i);
    if !url[q..end].contains('+') {
        return url.into();
    }
    format!("{}{}{}", &url[..q], url[q..end].replace('+', "%2B"), &url[end..]).into()
}

/// `encode_query_plus` for requests to the bridge only (other services may
/// use '+' for spaces on purpose).
fn bridge_url(url: &str) -> std::borrow::Cow<'_, str> {
    let is_bridge = host_of(url).is_some_and(|h| BRIDGE_HOSTS.read().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&h));
    if is_bridge { encode_query_plus(url) } else { url.into() }
}

/// FastAPI `{"detail": "..."}` (string) or a generic message.
pub(crate) fn error_for(status: u16, body: &[u8]) -> CoreError {
    if status == 401 {
        return CoreError::Unauthorized;
    }
    let detail = serde_json::from_slice::<serde_json::Value>(body).ok().and_then(|v| v.get("detail").and_then(|d| d.as_str()).map(str::to_string));
    CoreError::Http { status, message: detail.unwrap_or_else(|| format!("Server error (HTTP {status})")) }
}

#[uniffi::export]
impl ApiClient {
    #[uniffi::constructor]
    pub fn new(base_url: String) -> Arc<Self> {
        remember_bridge(&base_url);
        Arc::new(Self { base: RwLock::new(base_url), token: RwLock::new(None), api_key: RwLock::new(None), http: http_client() })
    }

    pub fn set_base_url(&self, url: String) {
        remember_bridge(&url);
        *self.base.write().unwrap_or_else(std::sync::PoisonError::into_inner) = url;
    }

    pub fn base_url(&self) -> String {
        self.base.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    pub fn set_token(&self, token: Option<String>) {
        *self.token.write().unwrap_or_else(std::sync::PoisonError::into_inner) = token.filter(|t| !t.is_empty());
    }

    pub fn has_token(&self) -> bool {
        self.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).is_some()
    }

    /// Shared bridge API key (X-API-Key) for the public /api routes.
    pub fn set_api_key(&self, key: Option<String>) {
        *self.api_key.write().unwrap_or_else(std::sync::PoisonError::into_inner) = key.filter(|k| !k.is_empty());
    }

    /// Authenticated JSON request. GETs retry up to 3 times on transient
    /// failures; writes never retry (could double-apply). Returns the body.
    pub async fn request(&self, path: String, method: String, body: Option<Vec<u8>>, timeout_secs: Option<f64>) -> CoreResult<Vec<u8>> {
        let attempts = if method.eq_ignore_ascii_case("GET") { 3 } else { 1 };
        self.request_with_retry(path, method, body, timeout_secs, attempts, 0.4).await
    }

    /// `request` with an explicit retry budget (for idempotent bulk writes
    /// like the inventory replace).
    pub async fn request_with_retry(&self, path: String, method: String, body: Option<Vec<u8>>, timeout_secs: Option<f64>, max_attempts: u32, base_delay: f64) -> CoreResult<Vec<u8>> {
        let (http, url, tok, key) = (self.http.clone(), join(&self.base_url(), &path), self.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone(), self.api_key.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        let timeout = Duration::from_secs_f64(timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS).max(1.0));
        let method = reqwest::Method::from_bytes(method.to_uppercase().as_bytes()).map_err(|_| CoreError::invalid("bad method"))?;
        on_rt(async move {
            retry::with_retry(max_attempts, base_delay, || {
                let mut rq = http.request(method.clone(), &url).timeout(timeout);
                if let Some(t) = &tok {
                    rq = rq.bearer_auth(t);
                }
                if let Some(k) = &key {
                    rq = rq.header("X-API-Key", k);
                }
                if let Some(b) = &body {
                    rq = rq.header("Content-Type", "application/json").body(b.clone());
                }
                async move {
                    let r = rq.send().await?;
                    let status = r.status().as_u16();
                    let bytes = r.bytes().await?.to_vec();
                    if !(200..300).contains(&status) {
                        return Err(error_for(status, &bytes));
                    }
                    Ok(bytes)
                }
            })
            .await
        })
        .await
    }

    /// Raw request for callers that need status + content type (uploads,
    /// file downloads that are not JSON). Never retried.
    pub async fn send_raw(&self, path: String, method: String, body: Option<Vec<u8>>, content_type: Option<String>, timeout_secs: Option<f64>) -> CoreResult<HttpResponse> {
        let (http, url, tok, key) = (self.http.clone(), join(&self.base_url(), &path), self.token.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone(), self.api_key.read().unwrap_or_else(std::sync::PoisonError::into_inner).clone());
        let timeout = Duration::from_secs_f64(timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS).max(1.0));
        let method = reqwest::Method::from_bytes(method.to_uppercase().as_bytes()).map_err(|_| CoreError::invalid("bad method"))?;
        on_rt(async move {
            let mut rq = http.request(method, &url).timeout(timeout);
            if let Some(t) = &tok {
                rq = rq.bearer_auth(t);
            }
            if let Some(k) = &key {
                rq = rq.header("X-API-Key", k);
            }
            if let Some(b) = body {
                rq = rq.header("Content-Type", content_type.unwrap_or_else(|| "application/octet-stream".into())).body(b);
            }
            let r = rq.send().await?;
            let status = r.status().as_u16();
            let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
            Ok(HttpResponse { status, body: r.bytes().await?.to_vec(), content_type: ct })
        })
        .await
    }
}

static SHARED: std::sync::LazyLock<reqwest::Client> = std::sync::LazyLock::new(http_client);

fn build(method: &str, url: &str, headers: &[HttpHeader], timeout_secs: f64) -> CoreResult<reqwest::RequestBuilder> {
    let m = reqwest::Method::from_bytes(method.to_uppercase().as_bytes()).map_err(|_| CoreError::invalid("bad method"))?;
    let mut rq = SHARED.request(m, bridge_url(url).as_ref()).timeout(Duration::from_secs_f64(timeout_secs.max(1.0)));
    for h in headers {
        rq = rq.header(&h.name, &h.value);
    }
    Ok(rq)
}

async fn exchange(rq: reqwest::RequestBuilder) -> CoreResult<HttpExchange> {
    let r = rq.send().await?;
    let status = r.status().as_u16();
    let url = r.url().to_string();
    let headers = r.headers().iter().filter_map(|(k, v)| Some(HttpHeader { name: k.as_str().to_string(), value: v.to_str().ok()?.to_string() })).collect();
    let body = r.bytes().await?.to_vec();
    Ok(HttpExchange { status, headers, body, url })
}

/// One HTTP exchange for an arbitrary request (any status is returned, not
/// thrown) — the transport behind Swift's `Core.data(for:)`.
#[uniffi::export]
pub async fn http_send(method: String, url: String, headers: Vec<HttpHeader>, body: Option<Vec<u8>>, timeout_secs: f64) -> CoreResult<HttpExchange> {
    on_rt(async move {
        // Bridge GETs the bridge tags with an ETag (library, playlists,
        // favorites, settings, ...): revalidate instead of re-downloading.
        let key = (method.eq_ignore_ascii_case("GET") && body.is_none()).then(|| etag::key(&url, &headers)).flatten();
        let cached = key.as_deref().and_then(etag::get);
        let mut rq = build(&method, &url, &headers, timeout_secs)?;
        if let Some(c) = &cached {
            rq = rq.header("If-None-Match", &c.etag);
        }
        if let Some(b) = body {
            rq = rq.body(b);
        }
        let mut ex = exchange(rq).await?;
        if let Some(k) = &key {
            if ex.status == 304 {
                if let Some(c) = cached {
                    // Same answer as last time: hand back the stored one.
                    ex.status = 200;
                    ex.body = c.body;
                    ex.headers = c.headers;
                }
            } else if ex.status == 200 {
                etag::put(k, &ex);
            }
        }
        Ok(ex)
    })
    .await
}

/// Validator cache for `http_send`: (ETag, body, headers) of the last 200 per
/// bridge GET URL + credentials, in memory and in the blob cache, so a cold
/// launch revalidates too. Bodies over 6 MB aren't kept.
mod etag {
    use super::{HttpExchange, HttpHeader};
    use serde::{Deserialize, Serialize};
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};

    const NS: &str = "http_etag";
    const MAX_BODY: usize = 6 * 1024 * 1024;
    const MEM_CAP: usize = 48 * 1024 * 1024;

    #[derive(Clone, Serialize, Deserialize)]
    pub struct Entry {
        pub etag: String,
        pub body: Vec<u8>,
        pub headers: Vec<(String, String)>,
    }

    pub struct Hit {
        pub etag: String,
        pub body: Vec<u8>,
        pub headers: Vec<HttpHeader>,
    }

    static MEM: LazyLock<Mutex<(HashMap<String, Entry>, usize)>> = LazyLock::new(Default::default);

    /// Cache key for a request to the bridge: URL + who is asking (a
    /// different account must never get this account's cached body).
    pub fn key(url: &str, headers: &[HttpHeader]) -> Option<String> {
        let host = super::host_of(url)?;
        if !super::BRIDGE_HOSTS.read().unwrap_or_else(std::sync::PoisonError::into_inner).contains(&host) {
            return None;
        }
        let who: String = headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case("authorization") || h.name.eq_ignore_ascii_case("x-account-token"))
            .map(|h| format!("{}={}", h.name.to_ascii_lowercase(), h.value))
            .collect::<Vec<_>>()
            .join("&");
        Some(crate::sha256_hex(format!("{url}\n{who}")))
    }

    pub fn get(key: &str) -> Option<Hit> {
        let e = MEM.lock().unwrap_or_else(std::sync::PoisonError::into_inner).0.get(key).cloned().or_else(|| {
            let b = crate::blobcache::blob_cache_get(NS.into(), key.into())?;
            serde_json::from_slice::<Entry>(&b).ok()
        })?;
        Some(Hit { etag: e.etag, body: e.body, headers: e.headers.into_iter().map(|(name, value)| HttpHeader { name, value }).collect() })
    }

    pub fn put(key: &str, ex: &HttpExchange) {
        let Some(tag) = ex.headers.iter().find(|h| h.name.eq_ignore_ascii_case("etag")).map(|h| h.value.clone()) else { return };
        if ex.body.len() > MAX_BODY {
            return;
        }
        let e = Entry { etag: tag, body: ex.body.clone(), headers: ex.headers.iter().map(|h| (h.name.clone(), h.value.clone())).collect() };
        if let Ok(b) = serde_json::to_vec(&e) {
            crate::blobcache::blob_cache_put(NS.into(), key.into(), b);
        }
        let mut m = MEM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let size = e.body.len();
        if m.1 + size > MEM_CAP {
            m.0.clear();
            m.1 = 0;
        }
        if let Some(old) = m.0.insert(key.to_string(), e) {
            m.1 = m.1.saturating_sub(old.body.len());
        }
        m.1 += size;
    }

    /// Forget everything (sign-out).
    pub fn clear() {
        let mut m = MEM.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        m.0.clear();
        m.1 = 0;
        crate::blobcache::blob_cache_clear(NS.into());
    }
}

/// Drop cached bridge answers (call on sign-out).
#[uniffi::export]
pub fn http_cache_clear() {
    etag::clear();
}

/// Like `http_send`, streaming the body from a file (uploads never load the
/// whole track into memory).
#[uniffi::export]
pub async fn http_upload_file(method: String, url: String, headers: Vec<HttpHeader>, file_path: String, timeout_secs: f64) -> CoreResult<HttpExchange> {
    on_rt(async move {
        let f = tokio::fs::File::open(&file_path).await?;
        let len = f.metadata().await?.len();
        let stream = tokio_util::io::ReaderStream::with_capacity(f, 256 * 1024);
        let rq = build(&method, &url, &headers, timeout_secs)?.header("Content-Length", len).body(reqwest::Body::wrap_stream(stream));
        exchange(rq).await
    })
    .await
}

/// Result of `http_download_file`: the body went to `file_path`, not memory.
#[derive(uniffi::Record, Clone, Debug)]
pub struct HttpDownload {
    pub status: u16,
    pub headers: Vec<HttpHeader>,
    pub url: String,
    pub file_path: String,
    pub bytes: u64,
}

/// Streams a response body straight to `dest_path` (created/truncated) — the
/// transport behind Swift's `Core.download(for:)`. Any status is returned; the
/// file holds whatever body the server sent. A failed transfer removes the
/// partial file.
#[uniffi::export]
pub async fn http_download_file(method: String, url: String, headers: Vec<HttpHeader>, body: Option<Vec<u8>>, dest_path: String, timeout_secs: f64) -> CoreResult<HttpDownload> {
    on_rt(async move { download_to(method, url, headers, body, dest_path, timeout_secs).await }).await
}

/// GET `url` into `dest_path` on the current runtime (stream cache).
pub(crate) async fn http_download_to(url: &str, headers: &[HttpHeader], dest_path: &str, timeout_secs: f64) -> CoreResult<HttpDownload> {
    download_to("GET".into(), url.to_string(), headers.to_vec(), None, dest_path.to_string(), timeout_secs).await
}

/// Streams the body to `dest_path`. GET downloads are resumable (D3,
/// 2026-12-18): if the connection drops mid-body and the server takes byte
/// ranges, up to 3 more requests continue from the last byte written
/// (`Range` + `If-Range` with the first response's ETag / Last-Modified, so
/// a changed file restarts instead of being spliced). The transfer rate
/// follows the user's cap (`dlplus::bandwidth_cap_bps`, D12).
async fn download_to(method: String, url: String, headers: Vec<HttpHeader>, body: Option<Vec<u8>>, dest_path: String, timeout_secs: f64) -> CoreResult<HttpDownload> {
    use futures_util::StreamExt;
    use tokio::io::AsyncWriteExt;
    if let Some(parent) = std::path::Path::new(&dest_path).parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let resumable = method.eq_ignore_ascii_case("GET") && body.is_none();
    let mut written = 0u64;
    let mut first: Option<(u16, String, Vec<HttpHeader>)> = None;
    let mut validator: Option<String> = None;
    let mut attempt = 0u32;
    let started = std::time::Instant::now();
    loop {
        let mut hs = headers.clone();
        if written > 0 {
            hs.push(HttpHeader { name: "Range".into(), value: format!("bytes={written}-") });
            if let Some(v) = &validator {
                hs.push(HttpHeader { name: "If-Range".into(), value: v.clone() });
            }
        }
        let mut rq = build(&method, &url, &hs, timeout_secs)?;
        if let Some(b) = body.clone() {
            rq = rq.body(b);
        }
        let r = match rq.send().await {
            Ok(r) => r,
            Err(e) if written > 0 && attempt < 3 => {
                attempt += 1;
                tokio::time::sleep(std::time::Duration::from_millis(500 * attempt as u64)).await;
                let _ = e;
                continue;
            }
            Err(e) => {
                let _ = tokio::fs::remove_file(&dest_path).await;
                return Err(e.into());
            }
        };
        let status = r.status().as_u16();
        let hdrs: Vec<HttpHeader> = r.headers().iter().filter_map(|(k, v)| Some(HttpHeader { name: k.as_str().to_string(), value: v.to_str().ok()?.to_string() })).collect();
        // A resume answered with the whole file (or a changed one): start over.
        let append = written > 0 && status == 206;
        if written > 0 && !append {
            written = 0;
        }
        if first.is_none() {
            let h = |n: &str| hdrs.iter().find(|x| x.name.eq_ignore_ascii_case(n)).map(|x| x.value.clone());
            let ranges = h("accept-ranges").is_some_and(|v| v.eq_ignore_ascii_case("bytes"));
            validator = if ranges { h("etag").filter(|e| !e.starts_with("W/")).or_else(|| h("last-modified")) } else { None };
            first = Some((status, r.url().to_string(), hdrs.clone()));
        }
        let can_resume = resumable && validator.is_some() && (200..300).contains(&status);
        let result: CoreResult<u64> = async {
            let f = if append { tokio::fs::OpenOptions::new().append(true).open(&dest_path).await? } else { tokio::fs::File::create(&dest_path).await? };
            let mut w = tokio::io::BufWriter::with_capacity(256 * 1024, f);
            let mut stream = r.bytes_stream();
            let mut n = 0u64;
            let cap = crate::dlplus::bandwidth_cap_bps();
            let t0 = std::time::Instant::now();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk?;
                n += chunk.len() as u64;
                w.write_all(&chunk).await?;
                if cap > 0 {
                    // Sleep until the average rate is back under the cap.
                    let ahead = n as f64 / cap as f64 - t0.elapsed().as_secs_f64();
                    if ahead > 0.02 {
                        tokio::time::sleep(std::time::Duration::from_secs_f64(ahead.min(2.0))).await;
                    }
                }
            }
            w.flush().await?;
            Ok(n)
        }
        .await;
        match result {
            Ok(n) => {
                written += n;
                let (st0, url0, h0) = first.take().unwrap_or((status, url.clone(), hdrs));
                crate::dlplus::note_transfer(written, started.elapsed().as_secs_f64(), attempt);
                return Ok(HttpDownload { status: if append { st0 } else { status }, headers: h0, url: url0, file_path: dest_path, bytes: written });
            }
            Err(e) => {
                let have = tokio::fs::metadata(&dest_path).await.map(|m| m.len()).unwrap_or(0);
                if can_resume && attempt < 3 && have > 0 {
                    attempt += 1;
                    written = have;
                    tokio::time::sleep(std::time::Duration::from_millis(500 * attempt as u64)).await;
                    continue;
                }
                let _ = tokio::fs::remove_file(&dest_path).await;
                return Err(e);
            }
        }
    }
}

#[cfg(test)]
mod download_tests {
    use super::*;

    #[test]
    fn plus_in_bridge_queries_is_encoded() {
        assert_eq!(encode_query_plus("https://b.x/u?filename=a + b.mp3&x=1#f+g"), "https://b.x/u?filename=a %2B b.mp3&x=1#f+g");
        assert_eq!(encode_query_plus("https://b.x/a+b?q=c"), "https://b.x/a+b?q=c");
        assert_eq!(join("https://b.x/", "/user/music/upload?filename=A+B.mp3"), "https://b.x/user/music/upload?filename=A%2BB.mp3");
        let _c = ApiClient::new("https://bridge.example".into());
        assert_eq!(bridge_url("https://bridge.example/u?f=a+b"), "https://bridge.example/u?f=a%2Bb");
        assert_eq!(bridge_url("https://itunes.apple.com/search?term=a+b"), "https://itunes.apple.com/search?term=a+b");
    }

    #[test]
    fn download_streams_to_file() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = l.local_addr().unwrap().port();
            tokio::spawn(async move {
                use tokio::io::{AsyncReadExt, AsyncWriteExt};
                let (mut s, _) = l.accept().await.unwrap();
                let mut buf = [0u8; 1024];
                let _ = s.read(&mut buf).await;
                let body = vec![7u8; 300_000];
                s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: audio/mp4\r\n\r\n", body.len()).as_bytes()).await.unwrap();
                s.write_all(&body).await.unwrap();
            });
            let dir = std::env::temp_dir().join(format!("lmsdl-{}", uuid::Uuid::new_v4()));
            let dest = dir.join("a.bin").to_string_lossy().to_string();
            let d = http_download_file("GET".into(), format!("http://127.0.0.1:{port}/x"), vec![], None, dest.clone(), 10.0).await.unwrap();
            assert_eq!(d.status, 200);
            assert_eq!(d.bytes, 300_000);
            assert_eq!(std::fs::metadata(&dest).unwrap().len(), 300_000);
            assert!(d.headers.iter().any(|h| h.name == "content-type" && h.value == "audio/mp4"));
            let _ = std::fs::remove_dir_all(dir);
        });
    }
}
