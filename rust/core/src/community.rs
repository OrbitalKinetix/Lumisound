//! The community Discord server card every app shows ("Join us on
//! Discord"): server icon, name, description, members online / in total,
//! and the invite link. Same data and rules as the websites' panels.
//!
//! The numbers come from Discord's public invite endpoint
//! (`/invites/<code>?with_counts=true`, no token). [`community_info`]
//! answers at once (the last fetch, or the built-in name and description
//! before the first one); [`community_refresh`] fetches when the last
//! answer is older than 5 minutes, so opening a screen repeatedly costs
//! Discord nothing. The apps' views only lay this out.

use serde_json::Value;
use std::sync::{LazyLock, RwLock};
use std::time::{Duration, Instant};

/// The invite every app opens.
pub const INVITE_CODE: &str = "udtjMxjzuE";
const FRESH: Duration = Duration::from_secs(300);

/// The card's content. `members`/`online` are None until Discord answered.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CommunityInfo {
    pub name: String,
    pub description: String,
    /// 128 px server icon on Discord's CDN.
    pub icon_url: Option<String>,
    pub members: Option<u64>,
    pub online: Option<u64>,
    pub invite_url: String,
    /// "15 online", "16 members" ready to show (empty before the first fetch).
    pub online_label: String,
    pub members_label: String,
    /// Two-letter monogram for when there's no icon.
    pub initials: String,
    /// Unix seconds of the last good fetch (0 = built-in text only).
    pub updated_at: i64,
}

fn fallback() -> CommunityInfo {
    finish(CommunityInfo {
        name: "Midnight Gravity Observatory".into(),
        description: "A laid-back hangout for good chats, great music and game nights. Pull up a chair and make yourself at home.".into(),
        icon_url: None,
        members: None,
        online: None,
        invite_url: format!("https://discord.gg/{INVITE_CODE}"),
        online_label: String::new(),
        members_label: String::new(),
        initials: String::new(),
        updated_at: 0,
    })
}

fn finish(mut c: CommunityInfo) -> CommunityInfo {
    c.online_label = c.online.map(|n| format!("{} online", count_label(n))).unwrap_or_default();
    c.members_label = c.members.map(|n| format!("{} {}", count_label(n), if n == 1 { "member" } else { "members" })).unwrap_or_default();
    c.initials = c.name.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect::<String>().to_uppercase();
    c
}

static STATE: LazyLock<RwLock<Option<(Instant, CommunityInfo)>>> = LazyLock::new(|| RwLock::new(None));

/// 16 -> "16", 1234 -> "1,234", 12345 -> "12.3k", 2500000 -> "2.5M".
#[uniffi::export]
pub fn community_count_label(n: u64) -> String {
    count_label(n)
}

fn count_label(n: u64) -> String {
    match n {
        0..=9_999 => {
            let s = n.to_string();
            if s.len() > 3 { format!("{},{}", &s[..s.len() - 3], &s[s.len() - 3..]) } else { s }
        }
        10_000..=999_999 => format!("{:.1}k", n as f64 / 1000.0).replace(".0k", "k"),
        _ => format!("{:.1}M", n as f64 / 1_000_000.0).replace(".0M", "M"),
    }
}

/// Discord descriptions are often typed without a space after a full stop
/// ("home.Chat"); this puts one back.
fn tidy(s: &str) -> String {
    let chars: Vec<char> = s.trim().chars().collect();
    let mut out = String::with_capacity(s.len() + 8);
    for (i, c) in chars.iter().enumerate() {
        out.push(*c);
        let prev_lower = i > 0 && chars[i - 1].is_lowercase();
        if matches!(c, '.' | '!' | '?') && prev_lower && chars.get(i + 1).is_some_and(|n| n.is_uppercase()) {
            out.push(' ');
        }
    }
    out
}

/// Discord's invite JSON -> the card.
pub fn parse_invite(v: &Value, now: i64) -> Option<CommunityInfo> {
    let g = v.get("guild")?;
    let id = g.get("id")?.as_str()?;
    let icon_url = g.get("icon").and_then(Value::as_str).map(|h| format!("https://cdn.discordapp.com/icons/{id}/{h}.png?size=128"));
    let description = g.get("description").and_then(Value::as_str).or_else(|| v.pointer("/profile/description").and_then(Value::as_str)).map(tidy).unwrap_or_default();
    let n = |k: &str, alt: &str| v.get(k).and_then(Value::as_u64).or_else(|| v.pointer(alt).and_then(Value::as_u64));
    let code = v.get("code").and_then(Value::as_str).unwrap_or(INVITE_CODE);
    Some(finish(CommunityInfo {
        name: g.get("name")?.as_str()?.trim().to_string(),
        description,
        icon_url,
        members: n("approximate_member_count", "/profile/member_count"),
        online: n("approximate_presence_count", "/profile/online_count"),
        invite_url: format!("https://discord.gg/{code}"),
        online_label: String::new(),
        members_label: String::new(),
        initials: String::new(),
        updated_at: now,
    }))
}

/// The card as it stands (never waits on the network).
#[uniffi::export]
pub fn community_info() -> CommunityInfo {
    STATE.read().unwrap_or_else(|e| e.into_inner()).as_ref().map(|(_, c)| c.clone()).unwrap_or_else(fallback)
}

/// The invite link (for share sheets and QR codes).
#[uniffi::export]
pub fn community_invite_url() -> String {
    community_info().invite_url
}

fn is_fresh() -> bool {
    STATE.read().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|(t, _)| t.elapsed() < FRESH)
}

async fn fetch() -> Option<CommunityInfo> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(10)).build().ok()?;
    let resp = client.get(format!("https://discord.com/api/v10/invites/{INVITE_CODE}?with_counts=true")).header("User-Agent", "VoxeliseApps (community card, 1.0)").send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: Value = resp.json().await.ok()?;
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    parse_invite(&v, now)
}

/// Fetches the live numbers unless the last fetch is under 5 minutes old,
/// then returns the card (the previous one if Discord can't be reached).
#[uniffi::export]
pub async fn community_refresh() -> CommunityInfo {
    if is_fresh() {
        return community_info();
    }
    if let Some(c) = crate::on_rt(fetch()).await {
        *STATE.write().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), c));
    }
    community_info()
}

/// The invite as a QR module grid (row-major, `true` = dark) for screens
/// that can't open links (Apple TV): the app only draws the squares.
#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct CommunityQr {
    pub size: u32,
    pub dark: Vec<bool>,
}

#[uniffi::export]
pub fn community_invite_qr() -> Option<CommunityQr> {
    use qrcode::{Color, EcLevel, QrCode};
    let code = QrCode::with_error_correction_level(community_invite_url().as_bytes(), EcLevel::M).ok()?;
    Some(CommunityQr { size: code.width() as u32, dark: code.to_colors().into_iter().map(|c| c == Color::Dark).collect() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_discords_invite_reply() {
        let v: Value = serde_json::from_str(
            r#"{"code":"udtjMxjzuE","guild":{"id":"1574955719332200588","name":"Midnight Gravity Observatory","icon":"f59370f415f7369db2eeb755e2af4485",
            "description":"Make yourself at home.Chat, chill."},"approximate_member_count":16,"approximate_presence_count":15}"#,
        )
        .unwrap();
        let c = parse_invite(&v, 1).unwrap();
        assert_eq!(c.name, "Midnight Gravity Observatory");
        assert_eq!(c.description, "Make yourself at home. Chat, chill.");
        assert_eq!(c.icon_url.as_deref(), Some("https://cdn.discordapp.com/icons/1574955719332200588/f59370f415f7369db2eeb755e2af4485.png?size=128"));
        assert_eq!((c.online_label.as_str(), c.members_label.as_str()), ("15 online", "16 members"));
        assert_eq!(c.initials, "MG");
        assert_eq!(c.invite_url, "https://discord.gg/udtjMxjzuE");
    }

    #[test]
    fn labels() {
        assert_eq!(count_label(1234), "1,234");
        assert_eq!(count_label(12_000), "12k");
        assert_eq!(count_label(2_500_000), "2.5M");
        assert_eq!(fallback().members_label, "");
        assert_eq!(community_info().invite_url, "https://discord.gg/udtjMxjzuE");
        let qr = community_invite_qr().unwrap();
        assert!(qr.size >= 21 && qr.dark.len() == (qr.size * qr.size) as usize && qr.dark[0]);
    }
}
