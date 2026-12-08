//! Party Requests (host side): start a party, show its QR code, and let
//! guests without the app request songs from a web page on the bridge
//! (`/party/<code>`, Rust/WASM). Requests wait for the host's yes / no, or
//! go straight to the queue with auto-accept. The bridge rate-limits guests.

use serde::{Deserialize, Serialize};

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PartyInfo {
    pub code: String,
    /// The page guests open (also in the QR code).
    pub url: String,
    pub name: String,
    pub auto_accept: bool,
    /// Requests per guest per 10 minutes.
    pub per_guest_limit: u32,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PartyRequest {
    pub id: String,
    pub video_id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub duration: f64,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    pub guest: String,
    /// "pending", "accepted", "declined", "played".
    pub status: String,
    pub created: f64,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct PartyQr {
    pub size: u32,
    pub dark: Vec<bool>,
}

async fn call(method: &'static str, path: String, body: Option<serde_json::Value>) -> Option<Vec<u8>> {
    let res = crate::on_rt(async move { crate::bridge::call(method, &path, body.and_then(|b| serde_json::to_vec(&b).ok()), 20.0).await }).await;
    match res {
        Ok((s, b)) if (200..300).contains(&s) => Some(b),
        _ => None,
    }
}

/// Start (or reopen) this account's party.
#[uniffi::export]
pub async fn party_start(name: String, auto_accept: bool, per_guest_limit: u32) -> Option<PartyInfo> {
    let b = call("POST", "/user/party".into(), Some(serde_json::json!({"name": name, "auto_accept": auto_accept, "per_guest_limit": per_guest_limit.clamp(1, 20)}))).await?;
    serde_json::from_slice(&b).ok()
}

/// The running party, if any.
#[uniffi::export]
pub async fn party_current() -> Option<PartyInfo> {
    let b = call("GET", "/user/party".into(), None).await?;
    serde_json::from_slice::<Option<PartyInfo>>(&b).ok().flatten()
}

#[uniffi::export]
pub async fn party_stop() -> bool {
    call("DELETE", "/user/party".into(), None).await.is_some()
}

/// Requests, newest first (pending ones on top).
#[uniffi::export]
pub async fn party_requests() -> Vec<PartyRequest> {
    let Some(b) = call("GET", "/user/party/requests".into(), None).await else { return Vec::new() };
    let mut v: Vec<PartyRequest> = serde_json::from_slice(&b).unwrap_or_default();
    v.sort_by(|a, b| (a.status != "pending").cmp(&(b.status != "pending")).then(b.created.total_cmp(&a.created)));
    v
}

/// Accept / decline a request; "played" once it's in the queue.
#[uniffi::export]
pub async fn party_answer(request_id: String, status: String) -> bool {
    if !matches!(status.as_str(), "accepted" | "declined" | "played") {
        return false;
    }
    call("POST", format!("/user/party/requests/{}", urlencoding::encode(&request_id)), Some(serde_json::json!({"status": status}))).await.is_some()
}

/// Tell guests what's playing (shown on their page).
#[uniffi::export]
pub fn party_now_playing(title: String, artist: String) {
    crate::RT.spawn(async move {
        let _ = call("POST", "/user/party/now-playing".into(), Some(serde_json::json!({"title": title, "artist": artist}))).await;
    });
}

/// The party page as a QR grid (row-major, true = dark).
#[uniffi::export]
pub fn party_qr(url: String) -> Option<PartyQr> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(url.as_bytes(), EcLevel::M).ok()?;
    Some(PartyQr { size: code.width() as u32, dark: code.to_colors().into_iter().map(|c| c == Color::Dark).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_grid() {
        let q = party_qr("https://example.org/party/ABCD12".into()).unwrap();
        assert_eq!(q.dark.len(), (q.size * q.size) as usize);
    }

    #[test]
    fn parses_requests() {
        let v: Vec<PartyRequest> = serde_json::from_str(r#"[{"id":"1","video_id":"x","title":"T","artist":"A","guest":"Sam","status":"pending","created":5}]"#).unwrap();
        assert_eq!(v[0].guest, "Sam");
    }
}
