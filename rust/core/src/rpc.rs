//! Settings > "Discord on your computer": the desktop Rich Presence
//! companion's downloads and its one-time setup code (2026-11-30). The PC
//! program trades the code for its own token, so nobody types a password
//! on the computer.

use crate::client::ApiClient;
use crate::error::CoreResult;
use serde_json::Value;
use std::sync::Arc;

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RpcDownloads {
    pub available: bool,
    pub version: String,
    pub windows_url: Option<String>,
    pub linux_url: Option<String>,
    pub macos_url: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RpcSetupCode {
    /// "K7QM-4XPA": shown big, typed into the PC program.
    pub code: String,
    /// Seconds it stays valid (15 min).
    pub expires_in: u32,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).filter(|x| !x.is_empty()).map(str::to_string)
}

pub(crate) fn parse_downloads(v: &Value) -> RpcDownloads {
    RpcDownloads {
        available: v.get("available").and_then(Value::as_bool).unwrap_or(false),
        version: s(v, "version").unwrap_or_default(),
        windows_url: s(v, "windows_url"),
        linux_url: s(v, "linux_url"),
        macos_url: s(v, "macos_url"),
    }
}

/// The newest companion release (bridge GET /rpc/latest).
#[uniffi::export]
pub async fn rpc_downloads(client: Arc<ApiClient>) -> CoreResult<RpcDownloads> {
    let body = client.request("/rpc/latest".into(), "GET".into(), None, Some(15.0)).await?;
    Ok(parse_downloads(&serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null)))
}

/// A fresh setup code for this account (replaces the previous one).
#[uniffi::export]
pub async fn rpc_setup_code(client: Arc<ApiClient>) -> CoreResult<RpcSetupCode> {
    let body = client.request("/user/rpc/setup-code".into(), "POST".into(), Some(b"{}".to_vec()), Some(15.0)).await?;
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    Ok(RpcSetupCode { code: s(&v, "code").unwrap_or_default(), expires_in: v.get("expires_in").and_then(Value::as_u64).unwrap_or(900) as u32 })
}

/// "Expires in 14:32" for the code card.
#[uniffi::export]
pub fn rpc_code_countdown(seconds_left: i64) -> String {
    if seconds_left <= 0 {
        return "Expired -- get a new code".into();
    }
    format!("Expires in {}:{:02}", seconds_left / 60, seconds_left % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_downloads_and_countdown() {
        let v = serde_json::json!({"available": true, "version": "2.3.0", "windows_url": "https://x/w.zip", "linux_url": "", "macos_url": null});
        let d = parse_downloads(&v);
        assert!(d.available);
        assert_eq!(d.windows_url.as_deref(), Some("https://x/w.zip"));
        assert_eq!(d.linux_url, None);
        assert_eq!(rpc_code_countdown(872), "Expires in 14:32");
        assert!(rpc_code_countdown(0).starts_with("Expired"));
    }
}
