//! Profiles and social, 2026-12-18 (client side of the bridge's
//! `routes/plus.rs`). Typed records for every screen, so Swift only draws.
//!
//! Also here, as pure logic:
//! * **Listen Along** — `listen_along_step` decides, from a friend's
//!   presence and this player's state, whether to start their song, seek to
//!   their position (drift over 2.5 s), keep going, or stop.
//! * **Presence heartbeat** — the body the app sends every interval now
//!   carries the track and position (`presence_heartbeat`, replaces the
//!   Swift-built request).
//! * **Profile theme from artwork** — two accent colours picked from a cover
//!   (`profile_theme_from_artwork`, k-means on a 48 px thumbnail).
//! * **Share card QR** and the profile deep link.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub(crate) async fn call(method: &'static str, path: String, body: Option<Value>) -> Result<Vec<u8>, String> {
    let res = crate::on_rt(async move { crate::bridge::call(method, &path, body.and_then(|b| serde_json::to_vec(&b).ok()), 20.0).await }).await;
    match res {
        Ok((s, b)) if (200..300).contains(&s) => Ok(b),
        Ok((_, b)) => Err(serde_json::from_slice::<Value>(&b).ok().and_then(|v| v["detail"].as_str().or(v["error"].as_str()).map(str::to_string)).unwrap_or_else(|| "Something went wrong".into())),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn enc(s: &str) -> String {
    urlencoding::encode(s).into_owned()
}

fn parse<T: for<'de> Deserialize<'de> + Default>(b: Result<Vec<u8>, String>) -> T {
    b.ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

// ---- records ----------------------------------------------------------------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ShowcaseSlot {
    /// top_songs, obsession, playlist, fingerprint, badges, latest_drop, stats, anthem
    pub kind: String,
    #[serde(rename = "ref", default)]
    pub reference: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PrivacyEntry {
    /// showcase, now_playing, stats, badges, status, anthem, guestbook, playlists, taste
    pub section: String,
    /// everyone, friends, close, me
    pub level: String,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ProfileStatus {
    pub text: String,
    #[serde(default)]
    pub emoji: Option<String>,
    /// RFC 3339; None = until cleared.
    #[serde(default)]
    pub expires: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ProfileTheme {
    /// "#RRGGBB"
    pub main: String,
    pub sub: String,
    /// The song the colours came from (file_key / source id).
    #[serde(default)]
    pub song_key: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Anthem {
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub source_track_id: Option<String>,
    #[serde(default)]
    pub track_url: Option<String>,
    /// Where the 15 s preview starts (the chorus).
    #[serde(default)]
    pub start_secs: f64,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ProfileLook {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub frame: Option<String>,
    #[serde(default)]
    pub decoration: Option<String>,
    #[serde(default)]
    pub effect: Option<String>,
    #[serde(default)]
    pub theme: Option<ProfileTheme>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct AlertPrefs {
    /// A close friend dropped a song.
    #[serde(default)]
    pub drop: bool,
    /// A close friend opened a listening room.
    #[serde(default)]
    pub room: bool,
    /// Quiet hours (UTC hours; the app converts from local time). None = off.
    #[serde(default)]
    pub quiet_from: Option<i64>,
    #[serde(default)]
    pub quiet_to: Option<i64>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct ProfileExt {
    pub showcase: Vec<ShowcaseSlot>,
    pub privacy: Vec<PrivacyEntry>,
    pub status: Option<ProfileStatus>,
    pub theme: Option<ProfileTheme>,
    pub anthem: Option<Anthem>,
    pub looks: Vec<ProfileLook>,
    pub active_look: Option<String>,
    pub discoverable: bool,
    pub leaderboards: bool,
    pub read_receipts: bool,
    pub alerts: AlertPrefs,
}

fn privacy_from(v: &Value) -> Vec<PrivacyEntry> {
    let mut out: Vec<PrivacyEntry> = v.as_object().map(|o| o.iter().map(|(k, l)| PrivacyEntry { section: k.clone(), level: l.as_str().unwrap_or("friends").into() }).collect()).unwrap_or_default();
    out.sort_by(|a, b| a.section.cmp(&b.section));
    out
}

fn ext_from(v: &Value) -> ProfileExt {
    let get = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    ProfileExt {
        showcase: serde_json::from_value(get("showcase")).unwrap_or_default(),
        privacy: privacy_from(&get("privacy")),
        status: serde_json::from_value(get("status")).ok().flatten(),
        theme: serde_json::from_value(get("theme")).ok().flatten(),
        anthem: serde_json::from_value(get("anthem")).ok().flatten(),
        looks: serde_json::from_value(get("looks")).unwrap_or_default(),
        active_look: get("active_look").as_str().map(str::to_string),
        discoverable: get("discoverable").as_bool().unwrap_or(false),
        leaderboards: get("leaderboards").as_bool().unwrap_or(false),
        read_receipts: get("read_receipts").as_bool().unwrap_or(true),
        alerts: serde_json::from_value(get("alerts")).unwrap_or_default(),
    }
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Badge {
    pub id: String,
    pub title: String,
    pub earned_at: String,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PersonRef {
    pub user_id: String,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub display_name: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SongRef {
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub source_track_id: Option<String>,
    #[serde(default)]
    pub track_url: Option<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct GuestbookEntry {
    pub id: String,
    pub body: String,
    pub song: Option<SongRef>,
    pub author: PersonRef,
    pub created_at: String,
}

fn guestbook_from(v: &Value) -> GuestbookEntry {
    GuestbookEntry {
        id: v["id"].as_str().unwrap_or("").into(),
        body: v["body"].as_str().unwrap_or("").into(),
        song: serde_json::from_value(v["song"].clone()).ok(),
        author: serde_json::from_value(v["author"].clone()).unwrap_or_default(),
        created_at: v["created_at"].as_str().unwrap_or("").into(),
    }
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct FriendNowPlaying {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub track_url: Option<String>,
    #[serde(default)]
    pub source_track_id: Option<String>,
    #[serde(default)]
    pub position_secs: Option<f64>,
    #[serde(default)]
    pub duration_secs: Option<f64>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ArtistCount {
    pub artist: String,
    pub plays: i64,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct SongCount {
    pub title: String,
    #[serde(default)]
    pub artist: String,
    pub plays: i64,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct DayCount {
    pub day: String,
    pub plays: i64,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ListenStats {
    #[serde(default)]
    pub plays: i64,
    #[serde(default)]
    pub minutes: i64,
    #[serde(default)]
    pub artists: i64,
    #[serde(default)]
    pub active_days: i64,
    #[serde(default)]
    pub top_artists: Vec<ArtistCount>,
    #[serde(default)]
    pub top_songs: Vec<SongCount>,
    #[serde(default)]
    pub biggest_day: Option<DayCount>,
    #[serde(default)]
    pub new_artists: i64,
    #[serde(default)]
    pub streak_days: u32,
    /// Rewind only: "2026-11" / "2026".
    #[serde(default)]
    pub period: Option<String>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct TasteMatch {
    #[serde(default)]
    pub score: u32,
    #[serde(default)]
    pub shared_artists: Vec<String>,
    #[serde(default)]
    pub both_love: Vec<SongRef>,
    #[serde(default)]
    pub you_might_like: Vec<SongRef>,
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct PinnedPlaylist {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub songs: i64,
    /// First song titles (the app draws the mosaic from its own library).
    #[serde(default)]
    pub covers: Vec<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct ProfilePage {
    /// everyone, friend, close, me
    pub relation: String,
    pub display_name: String,
    pub showcase: Vec<ShowcaseSlot>,
    pub status: Option<ProfileStatus>,
    pub anthem: Option<Anthem>,
    pub theme: Option<ProfileTheme>,
    pub badges: Vec<Badge>,
    pub guestbook: Vec<GuestbookEntry>,
    pub now_playing: Option<FriendNowPlaying>,
    pub stats: Option<ListenStats>,
    pub taste: Option<TasteMatch>,
    pub pinned_playlists: Vec<PinnedPlaylist>,
}

// ---- profile calls ----------------------------------------------------------------------------

#[uniffi::export]
pub async fn profile_me() -> Option<ProfileExt> {
    let b = call("GET", "/api/profile2/me".into(), None).await.ok()?;
    serde_json::from_slice::<Value>(&b).ok().map(|v| ext_from(&v))
}

/// What to change (None fields stay as they are).
#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct ProfileEdit {
    pub showcase: Option<Vec<ShowcaseSlot>>,
    pub privacy: Option<Vec<PrivacyEntry>>,
    /// Some(None) clears the status.
    pub status: Option<Option<StatusEdit>>,
    pub theme: Option<ProfileTheme>,
    pub anthem: Option<Anthem>,
    pub looks: Option<Vec<ProfileLook>>,
    pub active_look: Option<String>,
    pub discoverable: Option<bool>,
    pub leaderboards: Option<bool>,
    pub read_receipts: Option<bool>,
    pub alerts: Option<AlertPrefs>,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct StatusEdit {
    pub text: String,
    pub emoji: Option<String>,
    /// 1…168; None = until cleared.
    pub hours: Option<f64>,
}

#[derive(uniffi::Record, Clone, Debug, Default)]
pub struct ProfileSaveResult {
    pub profile: Option<ProfileExt>,
    pub error: Option<String>,
}

pub(crate) fn edit_body(e: &ProfileEdit) -> Value {
    let mut m = serde_json::Map::new();
    if let Some(v) = &e.showcase {
        m.insert("showcase".into(), json!(v.iter().take(6).collect::<Vec<_>>()));
    }
    if let Some(v) = &e.privacy {
        m.insert("privacy".into(), Value::Object(v.iter().map(|p| (p.section.clone(), json!(p.level))).collect()));
    }
    if let Some(s) = &e.status {
        m.insert("status".into(), s.as_ref().map(|s| json!({"text": s.text, "emoji": s.emoji, "hours": s.hours})).unwrap_or(Value::Null));
    }
    if let Some(v) = &e.theme {
        m.insert("theme".into(), json!(v));
    }
    if let Some(v) = &e.anthem {
        m.insert("anthem".into(), json!(v));
    }
    if let Some(v) = &e.looks {
        m.insert("looks".into(), json!(v.iter().take(12).collect::<Vec<_>>()));
    }
    if let Some(v) = &e.active_look {
        m.insert("active_look".into(), json!(v));
    }
    for (k, v) in [("discoverable", e.discoverable), ("leaderboards", e.leaderboards), ("read_receipts", e.read_receipts)] {
        if let Some(v) = v {
            m.insert(k.into(), json!(v));
        }
    }
    if let Some(a) = &e.alerts {
        m.insert("alerts".into(), json!(a));
    }
    Value::Object(m)
}

#[uniffi::export]
pub async fn profile_save(edit: ProfileEdit) -> ProfileSaveResult {
    match call("PUT", "/api/profile2/me".into(), Some(edit_body(&edit))).await {
        Ok(b) => ProfileSaveResult { profile: serde_json::from_slice::<Value>(&b).ok().map(|v| ext_from(&v)), error: None },
        Err(e) => ProfileSaveResult { profile: None, error: Some(e) },
    }
}

#[uniffi::export]
pub async fn profile_view(user_id: String) -> Option<ProfilePage> {
    let b = call("GET", format!("/api/profile2/user/{}", enc(&user_id)), None).await.ok()?;
    let v: Value = serde_json::from_slice(&b).ok()?;
    Some(ProfilePage {
        relation: v["relation"].as_str().unwrap_or("everyone").into(),
        display_name: v["display_name"].as_str().unwrap_or("").into(),
        showcase: serde_json::from_value(v["showcase"].clone()).unwrap_or_default(),
        status: serde_json::from_value(v["status"].clone()).ok().flatten(),
        anthem: serde_json::from_value(v["anthem"].clone()).ok().flatten(),
        theme: serde_json::from_value(v["theme"].clone()).ok().flatten(),
        badges: serde_json::from_value(v["badges"].clone()).unwrap_or_default(),
        guestbook: v["guestbook"].as_array().map(|a| a.iter().map(guestbook_from).collect()).unwrap_or_default(),
        now_playing: serde_json::from_value(v["now_playing"].clone()).ok().flatten(),
        stats: serde_json::from_value(v["stats"].clone()).ok(),
        taste: serde_json::from_value(v["taste"].clone()).ok(),
        pinned_playlists: serde_json::from_value(v["pinned_playlists"].clone()).unwrap_or_default(),
    })
}

/// "week", "month", "year" or "all".
#[uniffi::export]
pub async fn profile_stats(range: String) -> Option<ListenStats> {
    call("GET", format!("/api/profile2/stats?range={}", enc(&range)), None).await.ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// "2026-11" or "2026".
#[uniffi::export]
pub async fn profile_rewind(period: String) -> Option<ListenStats> {
    call("GET", format!("/api/profile2/rewind?period={}", enc(&period)), None).await.ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Rewind periods to offer: the last 12 months and the last 2 years.
#[uniffi::export]
pub fn rewind_periods(now_unix: f64) -> Vec<String> {
    use chrono::{Datelike, TimeZone};
    let now = chrono::Utc.timestamp_opt(now_unix as i64, 0).single().unwrap_or_else(chrono::Utc::now);
    let (mut y, mut m) = (now.year(), now.month());
    let mut out = Vec::new();
    for _ in 0..12 {
        out.push(format!("{y}-{m:02}"));
        if m == 1 {
            y -= 1;
            m = 12;
        } else {
            m -= 1;
        }
    }
    out.push(format!("{}", now.year()));
    out.push(format!("{}", now.year() - 1));
    out
}

#[uniffi::export]
pub async fn profile_badges(user_id: String) -> Vec<Badge> {
    parse(call("GET", format!("/api/profile2/badges/{}", enc(&user_id)), None).await)
}

#[uniffi::export]
pub async fn taste_match(user_id: String) -> Option<TasteMatch> {
    call("GET", format!("/api/profile2/taste/{}", enc(&user_id)), None).await.ok().and_then(|b| serde_json::from_slice(&b).ok())
}

/// Sign a friend's guestbook (waits for their approval). Returns an error message.
#[uniffi::export]
pub async fn guestbook_sign(user_id: String, body: Option<String>, song: Option<SongRef>) -> Option<String> {
    call("POST", format!("/api/profile2/user/{}/guestbook", enc(&user_id)), Some(json!({"body": body, "song": song}))).await.err()
}

#[uniffi::export]
pub async fn guestbook_pending() -> Vec<GuestbookEntry> {
    let v: Vec<Value> = parse(call("GET", "/api/profile2/guestbook/pending".into(), None).await);
    v.iter().map(guestbook_from).collect()
}

#[uniffi::export]
pub async fn guestbook_answer(comment_id: String, approve: bool) -> bool {
    call("POST", format!("/api/profile2/guestbook/{}/{}", enc(&comment_id), if approve { "approve" } else { "reject" }), None).await.is_ok()
}

#[uniffi::export]
pub async fn close_friends() -> Vec<String> {
    parse(call("GET", "/api/social/close-friends".into(), None).await)
}

#[uniffi::export]
pub async fn close_friend_set(user_id: String, close: bool) -> Option<String> {
    call(if close { "PUT" } else { "DELETE" }, format!("/api/social/close-friends/{}", enc(&user_id)), None).await.err()
}

// ---- artwork theme ----------------------------------------------------------------------------

/// Two accent colours ("#RRGGBB") from a cover image's bytes: the most
/// common vivid colour and a second distinct one. None for unreadable art.
#[uniffi::export]
pub fn profile_theme_from_artwork(image: Vec<u8>, song_key: Option<String>) -> Option<ProfileTheme> {
    let (a, b) = lumisound_media::artwork::palette2(&image)?;
    let hex = |c: [u8; 3]| format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
    Some(ProfileTheme { main: hex(a), sub: hex(b), song_key })
}

// ---- share card -------------------------------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct ShareCard {
    /// Opens the profile in Lumisound.
    pub link: String,
    pub qr_size: u32,
    pub qr_dark: Vec<bool>,
}

#[uniffi::export]
pub fn profile_share_card(user_id: String) -> Option<ShareCard> {
    let link = format!("lumisound://profile/{}", enc(&user_id));
    let code = qrcode::QrCode::with_error_correction_level(link.as_bytes(), qrcode::EcLevel::M).ok()?;
    let size = code.width() as u32;
    let dark = code.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect();
    Some(ShareCard { link, qr_size: size, qr_dark: dark })
}

/// "lumisound://profile/<id>" → the user id.
#[uniffi::export]
pub fn profile_link_user(url: String) -> Option<String> {
    let rest = url.strip_prefix("lumisound://profile/")?;
    let id = urlencoding::decode(rest.split(['?', '#']).next()?).ok()?.into_owned();
    (!id.is_empty() && id.len() <= 64).then_some(id)
}

// ---- presence heartbeat + Listen Along --------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct PresenceNow {
    /// The app's song id (vault check).
    pub song_id: Option<String>,
    pub is_playing: bool,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub artwork_url: Option<String>,
    pub source_track_id: Option<String>,
    pub track_url: Option<String>,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub going_offline: bool,
}

pub(crate) fn presence_body(p: &PresenceNow) -> Value {
    if p.going_offline {
        return json!({"is_playing": false, "now_playing_title": null, "now_playing_artist": null, "going_offline": true});
    }
    let playing = p.is_playing && p.title.is_some();
    // Vault songs never leave the phone (Private Vault promise).
    let hidden = p.song_id.clone().is_some_and(crate::extras::vault_contains);
    if hidden {
        return json!({"is_playing": false, "now_playing_title": null, "now_playing_artist": null, "going_offline": false});
    }
    json!({
        "is_playing": playing,
        "now_playing_title": p.title,
        "now_playing_artist": p.artist.as_deref().filter(|a| !a.is_empty()),
        "now_playing_artwork_url": p.artwork_url,
        "going_offline": false,
        "track_url": p.track_url.as_deref().filter(|u| u.starts_with("https://") || u.starts_with("http://")),
        "source_track_id": p.source_track_id,
        "position_secs": p.position_secs.filter(|v| v.is_finite() && *v >= 0.0),
        "duration_secs": p.duration_secs.filter(|v| v.is_finite() && *v > 0.0),
    })
}

/// The presence heartbeat (and the "going offline" signal), best effort.
#[uniffi::export]
pub async fn presence_heartbeat(now: PresenceNow) -> bool {
    call("POST", "/api/social/presence".into(), Some(presence_body(&now))).await.is_ok()
}

#[uniffi::export]
pub async fn listen_along_peek(user_id: String) -> Option<FriendNowPlaying> {
    let b = call("GET", format!("/api/social/listen-along/{}", enc(&user_id)), None).await.ok()?;
    serde_json::from_slice::<Option<FriendNowPlaying>>(&b).ok().flatten()
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct LocalPlayback {
    pub source_track_id: Option<String>,
    pub title: Option<String>,
    pub position_secs: f64,
    pub is_playing: bool,
}

#[derive(uniffi::Enum, Clone, Debug, PartialEq)]
pub enum ListenAlongAction {
    /// Play this song from `position_secs`.
    Start { song: SongRef, position_secs: f64 },
    Seek { position_secs: f64 },
    Keep,
    /// The friend stopped or went away: leave (the app shows a note).
    Stop { reason: String },
}

/// Drift (s) before the follower seeks to catch up.
const LISTEN_DRIFT: f64 = 2.5;

#[uniffi::export]
pub fn listen_along_step(remote: Option<FriendNowPlaying>, local: LocalPlayback) -> ListenAlongAction {
    let Some(r) = remote else { return ListenAlongAction::Stop { reason: "They stopped listening".into() } };
    let same = match (&r.source_track_id, &local.source_track_id) {
        (Some(a), Some(b)) => a == b,
        _ => r.title.as_deref().map(str::to_lowercase) == local.title.as_deref().map(str::to_lowercase) && r.title.is_some(),
    };
    let pos = r.position_secs.unwrap_or(0.0).max(0.0);
    if !same {
        if r.source_track_id.is_none() && r.track_url.is_none() {
            return ListenAlongAction::Stop { reason: "They're playing something only on their phone".into() };
        }
        return ListenAlongAction::Start {
            song: SongRef { title: r.title.clone().unwrap_or_default(), artist: r.artist.clone(), source_track_id: r.source_track_id.clone(), track_url: r.track_url.clone() },
            position_secs: pos,
        };
    }
    if r.position_secs.is_some() && (local.position_secs - pos).abs() > LISTEN_DRIFT {
        return ListenAlongAction::Seek { position_secs: pos };
    }
    ListenAlongAction::Keep
}

// ---- moments (timestamped reactions) ----------------------------------------------------------

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct Moment {
    pub id: String,
    pub at_secs: f64,
    pub emoji: Option<String>,
    pub body: Option<String>,
    pub mine: bool,
    pub user: PersonRef,
    pub created_at: String,
}

/// The key moments are filed under: the source id when there is one,
/// else "title|artist" lower-cased (same song across libraries).
#[uniffi::export]
pub fn moment_track_key(source_track_id: Option<String>, title: String, artist: Option<String>) -> String {
    match source_track_id.filter(|s| !s.is_empty()) {
        Some(s) => s.to_lowercase(),
        None => format!("{}|{}", title.trim().to_lowercase(), artist.unwrap_or_default().trim().to_lowercase()).chars().take(200).collect(),
    }
}

#[uniffi::export]
pub async fn moments_for(track_key: String) -> Vec<Moment> {
    let v: Vec<Value> = parse(call("GET", format!("/api/social/moments?track_key={}", enc(&track_key)), None).await);
    v.into_iter()
        .map(|m| Moment {
            id: m["id"].as_str().unwrap_or("").into(),
            at_secs: m["at_secs"].as_f64().unwrap_or(0.0),
            emoji: m["emoji"].as_str().map(str::to_string),
            body: m["body"].as_str().map(str::to_string),
            mine: m["mine"].as_bool().unwrap_or(false),
            user: serde_json::from_value(m["user"].clone()).unwrap_or_default(),
            created_at: m["created_at"].as_str().unwrap_or("").into(),
        })
        .collect()
}

#[uniffi::export]
pub async fn moment_add(track_key: String, at_secs: f64, emoji: Option<String>, body: Option<String>) -> Option<String> {
    call("POST", "/api/social/moments".into(), Some(json!({"track_key": track_key, "at_secs": at_secs, "emoji": emoji, "body": body}))).await.err()
}

#[uniffi::export]
pub async fn moment_delete(id: String) -> bool {
    call("DELETE", format!("/api/social/moments/{}", enc(&id)), None).await.is_ok()
}

/// Marker positions (0…1) on a seek bar for moments, merged when closer
/// than `min_gap` (so a dense song doesn't draw a solid bar).
#[uniffi::export]
pub fn moment_markers(at_secs: Vec<f64>, duration_secs: f64, min_gap: f64) -> Vec<f64> {
    if !(duration_secs.is_finite() && duration_secs > 0.0) {
        return Vec::new();
    }
    let mut xs: Vec<f64> = at_secs.into_iter().filter(|t| t.is_finite() && *t >= 0.0 && *t <= duration_secs).map(|t| t / duration_secs).collect();
    xs.sort_by(f64::total_cmp);
    let mut out: Vec<f64> = Vec::new();
    for x in xs {
        if out.last().is_none_or(|l| x - l >= min_gap) {
            out.push(x);
        }
    }
    out
}

// ---- challenges, inbox, mutes, reports, streaks, suggestions, boards --------------------------

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ChallengeEntry {
    pub user_id: String,
    #[serde(default)]
    pub name: String,
    pub title: String,
    #[serde(default)]
    pub artist: Option<String>,
    #[serde(default)]
    pub track_url: Option<String>,
    #[serde(default)]
    pub source_track_id: Option<String>,
    #[serde(default)]
    pub votes: i64,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct Challenge {
    pub week: String,
    pub theme: String,
    pub entries: Vec<ChallengeEntry>,
    pub my_vote: Option<String>,
    pub last_theme: Option<String>,
    pub last_results: Vec<ChallengeEntry>,
}

#[uniffi::export]
pub async fn challenge_current() -> Option<Challenge> {
    let b = call("GET", "/api/social/challenge".into(), None).await.ok()?;
    let v: Value = serde_json::from_slice(&b).ok()?;
    Some(Challenge {
        week: v["week"].as_str().unwrap_or("").into(),
        theme: v["theme"].as_str().unwrap_or("").into(),
        entries: serde_json::from_value(v["entries"].clone()).unwrap_or_default(),
        my_vote: v["my_vote"].as_str().map(str::to_string),
        last_theme: v["last_week"]["theme"].as_str().map(str::to_string),
        last_results: serde_json::from_value(v["last_week"]["results"].clone()).unwrap_or_default(),
    })
}

#[uniffi::export]
pub async fn challenge_enter(song: SongRef) -> Option<String> {
    call("POST", "/api/social/challenge/entry".into(), Some(json!(song))).await.err()
}

#[uniffi::export]
pub async fn challenge_vote(user_id: String) -> Option<String> {
    call("POST", "/api/social/challenge/vote".into(), Some(json!({"user_id": user_id}))).await.err()
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct InboxItem {
    /// drop, friend_request, guestbook
    pub kind: String,
    pub id: String,
    /// song / vibe / eq for drops.
    pub drop_kind: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub note: Option<String>,
    pub emoji: Option<String>,
    pub source_track_id: Option<String>,
    pub track_url: Option<String>,
    pub start_secs: Option<f64>,
    pub seen: bool,
    pub at: String,
    pub from: PersonRef,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct Inbox {
    pub items: Vec<InboxItem>,
    pub unread: u32,
}

pub(crate) fn inbox_from(v: &Value) -> Inbox {
    let items = v["items"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|i| InboxItem {
                    kind: i["type"].as_str().unwrap_or("").into(),
                    id: i["id"].as_str().unwrap_or("").into(),
                    drop_kind: i["kind"].as_str().map(str::to_string),
                    title: i["title"].as_str().map(str::to_string).or_else(|| i["song"]["title"].as_str().map(str::to_string)),
                    artist: i["artist"].as_str().map(str::to_string),
                    note: i["note"].as_str().or(i["body"].as_str()).map(str::to_string),
                    emoji: i["emoji"].as_str().map(str::to_string),
                    source_track_id: i["source_track_id"].as_str().map(str::to_string),
                    track_url: i["track_url"].as_str().map(str::to_string),
                    start_secs: i["start_secs"].as_f64(),
                    seen: i["seen"].as_bool().unwrap_or(i["type"] != "drop"),
                    at: i["at"].as_str().unwrap_or("").into(),
                    from: serde_json::from_value(i["from"].clone()).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();
    Inbox { items, unread: v["unread"].as_u64().unwrap_or(0) as u32 }
}

#[uniffi::export]
pub async fn social_inbox() -> Inbox {
    let v: Value = parse(call("GET", "/api/social/inbox".into(), None).await);
    inbox_from(&v)
}

/// Send a song from a moment (the existing drop, with a start point).
#[uniffi::export]
pub async fn drop_send_from_moment(to_user_id: String, song: SongRef, start_secs: Option<f64>, note: Option<String>) -> Option<String> {
    call(
        "POST",
        "/api/social/drops".into(),
        Some(json!({"to_user_id": to_user_id, "kind": "song", "title": song.title, "artist": song.artist, "source_track_id": song.source_track_id,
            "track_url": song.track_url, "note": note, "start_secs": start_secs})),
    )
    .await
    .err()
}

#[uniffi::export]
pub async fn social_mutes() -> Vec<String> {
    parse(call("GET", "/api/social/mutes".into(), None).await)
}

#[uniffi::export]
pub async fn social_mute(user_id: String, muted: bool) -> bool {
    call(if muted { "PUT" } else { "DELETE" }, format!("/api/social/mutes/{}", enc(&user_id)), None).await.is_ok()
}

/// kind: profile, guestbook, moment, drop, status, room, challenge.
#[uniffi::export]
pub async fn social_report(user_id: String, kind: String, target_id: Option<String>, reason: Option<String>, block: bool) -> Option<String> {
    call("POST", "/api/social/report".into(), Some(json!({"user_id": user_id, "kind": kind, "target_id": target_id, "reason": reason, "block": block}))).await.err()
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct ShareStreak {
    pub user_id: String,
    pub name: String,
    pub days: u32,
}

#[uniffi::export]
pub async fn share_streaks() -> Vec<ShareStreak> {
    parse(call("GET", "/api/social/streaks".into(), None).await)
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct FriendSuggestion {
    pub user_id: String,
    pub name: String,
    pub mutual_friends: i64,
    pub taste: u32,
    pub shared_artists: Vec<String>,
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct Suggestions {
    pub opted_in: bool,
    pub people: Vec<FriendSuggestion>,
}

#[uniffi::export]
pub async fn friend_suggestions2() -> Suggestions {
    let v: Value = parse(call("GET", "/api/social/suggestions2".into(), None).await);
    Suggestions {
        opted_in: v["opted_in"].as_bool().unwrap_or(false),
        people: v["people"]
            .as_array()
            .map(|a| {
                a.iter()
                    .map(|p| FriendSuggestion {
                        user_id: p["user_id"].as_str().unwrap_or("").into(),
                        name: p["name"].as_str().unwrap_or("").into(),
                        mutual_friends: p["mutual_friends"].as_i64().unwrap_or(0),
                        taste: p["taste"]["score"].as_u64().unwrap_or(0) as u32,
                        shared_artists: serde_json::from_value(p["taste"]["shared_artists"].clone()).unwrap_or_default(),
                    })
                    .collect()
            })
            .unwrap_or_default(),
    }
}

#[derive(uniffi::Record, Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct BoardRow {
    pub rank: u32,
    pub user_id: String,
    pub name: String,
    pub plays: i64,
    #[serde(default)]
    pub me: bool,
}

#[uniffi::export]
pub async fn artist_leaderboard(artist: String) -> Vec<BoardRow> {
    parse(call("GET", format!("/api/social/leaderboard/artist?name={}", enc(&artist)), None).await)
}

#[derive(uniffi::Record, Clone, Debug, Default, PartialEq)]
pub struct PlaylistCredit {
    pub track_id: String,
    pub added_by: Option<String>,
    pub added_by_name: Option<String>,
    pub likes: u32,
    pub liked: bool,
}

#[uniffi::export]
pub async fn playlist_credits(playlist_id: String) -> Vec<PlaylistCredit> {
    let v: Vec<Value> = parse(call("GET", format!("/api/social/playlist/{}/credits", enc(&playlist_id)), None).await);
    v.into_iter()
        .map(|c| PlaylistCredit {
            track_id: c["track_id"].as_str().unwrap_or("").into(),
            added_by: c["added_by"].as_str().map(str::to_string),
            added_by_name: c["added_by_name"].as_str().map(str::to_string),
            likes: c["likes"].as_array().map(|a| a.len() as u32).unwrap_or(0),
            liked: c["liked"].as_bool().unwrap_or(false),
        })
        .collect()
}

#[uniffi::export]
pub async fn playlist_mark_added(playlist_id: String, track_id: String) -> bool {
    call("POST", format!("/api/social/playlist/{}/track/{}/added", enc(&playlist_id), enc(&track_id)), None).await.is_ok()
}

/// Toggle a like; returns the new state.
#[uniffi::export]
pub async fn playlist_like_toggle(playlist_id: String, track_id: String) -> Option<bool> {
    let b = call("POST", format!("/api/social/playlist/{}/track/{}/like", enc(&playlist_id), enc(&track_id)), None).await.ok()?;
    serde_json::from_slice::<Value>(&b).ok()?["liked"].as_bool()
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RoomRules {
    pub max_adds_per_guest: u32,
    pub skip_votes: u32,
    pub friends_only: bool,
}

#[uniffi::export]
pub async fn room_rules(code: String) -> RoomRules {
    let v: Value = parse(call("GET", format!("/rooms/{}/rules", enc(&code)), None).await);
    RoomRules {
        max_adds_per_guest: v["max_adds_per_guest"].as_u64().unwrap_or(5) as u32,
        skip_votes: v["skip_votes"].as_u64().unwrap_or(0) as u32,
        friends_only: v["friends_only"].as_bool().unwrap_or(false),
    }
}

#[uniffi::export]
pub async fn room_rules_set(code: String, rules: RoomRules) -> Option<String> {
    call(
        "PUT",
        format!("/rooms/{}/rules", enc(&code)),
        Some(json!({"max_adds_per_guest": rules.max_adds_per_guest, "skip_votes": rules.skip_votes, "friends_only": rules.friends_only})),
    )
    .await
    .err()
}

/// Skip when `votes` reach the rule (0 = votes never skip).
#[uniffi::export]
pub fn room_should_skip(rules: RoomRules, skip_votes_now: u32) -> bool {
    rules.skip_votes > 0 && skip_votes_now >= rules.skip_votes
}

// ---- Duo Mix ----------------------------------------------------------------------------------

#[derive(Serialize, Deserialize, Default)]
struct DuoCache {
    /// friend id -> (day, songs)
    mixes: std::collections::HashMap<String, (String, Vec<SongRef>)>,
}

/// Today's Duo Mix with a friend: the existing blend (songs from both of
/// your tastes), shuffled with a seed of the day so it changes daily but
/// stays put within one day, cached until tomorrow.
#[uniffi::export]
pub async fn duo_mix(friend_id: String, today: String) -> Vec<SongRef> {
    let ns = "duo_mix";
    let cache: DuoCache = crate::store::load(ns);
    if let Some((day, songs)) = cache.mixes.get(&friend_id)
        && day == &today
    {
        return songs.clone();
    }
    let Ok(b) = call("GET", format!("/api/social/blend/{}", enc(&friend_id)), None).await else { return Vec::new() };
    let v: Value = serde_json::from_slice(&b).unwrap_or(Value::Null);
    let list = v["tracks"].as_array().or(v["songs"].as_array()).or(v.as_array()).cloned().unwrap_or_default();
    let mut songs: Vec<SongRef> = list
        .iter()
        .filter_map(|t| {
            Some(SongRef {
                title: t["title"].as_str()?.to_string(),
                artist: t["artist"].as_str().map(str::to_string),
                source_track_id: t["source_track_id"].as_str().map(str::to_string),
                track_url: t["track_url"].as_str().map(str::to_string),
            })
        })
        .collect();
    duo_shuffle(&mut songs, &format!("{friend_id}|{today}"));
    songs.truncate(50);
    let mut cache: DuoCache = crate::store::load(ns);
    cache.mixes.retain(|_, (d, _)| d == &today);
    cache.mixes.insert(friend_id, (today, songs.clone()));
    crate::store::save(ns, &cache);
    songs
}

pub(crate) fn duo_shuffle<T>(v: &mut [T], seed: &str) {
    let mut s = seed.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
    for i in (1..v.len()).rev() {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        v.swap(i, (s % (i as u64 + 1)) as usize);
    }
}

/// The profile's on/off privacy switches (Share now playing, Allow guestbook
/// messages) and the per-section levels are one setting: flipping a switch
/// moves its section with it, so the two can never disagree. Off is "Only
/// me"; on keeps a level the listener chose, or "Friends" when it was off.
#[uniffi::export]
pub fn privacy_follow_switch(current: Vec<PrivacyEntry>, section: String, on: bool) -> Vec<PrivacyEntry> {
    let prev = current.iter().find(|e| e.section == section).map(|e| e.level.clone());
    let level = match (on, prev.as_deref()) {
        (false, _) => "me".to_string(),
        (true, Some(l)) if l != "me" && ["everyone", "friends", "close"].contains(&l) => l.to_string(),
        (true, _) => "friends".to_string(),
    };
    let mut out: Vec<PrivacyEntry> = current.into_iter().filter(|e| e.section != section).collect();
    out.push(PrivacyEntry { section, level });
    out
}

/// Sections whose level the profile editor shows as a menu. The two that
/// have their own switch (now playing, guestbook) are left out so each
/// setting has one control.
#[uniffi::export]
pub fn privacy_menu_sections() -> Vec<String> {
    ["stats", "activity", "playlists", "badges", "showcase"].iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn privacy_switch_and_levels_stay_in_step() {
        let cur = vec![PrivacyEntry { section: "now_playing".into(), level: "close".into() }, PrivacyEntry { section: "stats".into(), level: "everyone".into() }];
        let off = privacy_follow_switch(cur.clone(), "now_playing".into(), false);
        assert_eq!(off.iter().find(|e| e.section == "now_playing").unwrap().level, "me");
        assert_eq!(off.iter().filter(|e| e.section == "now_playing").count(), 1);
        assert_eq!(off.iter().find(|e| e.section == "stats").unwrap().level, "everyone");
        // Back on: a level that was chosen stays; from "me" it becomes Friends.
        assert_eq!(privacy_follow_switch(cur, "now_playing".into(), true).iter().find(|e| e.section == "now_playing").unwrap().level, "close");
        assert_eq!(privacy_follow_switch(off, "now_playing".into(), true).iter().find(|e| e.section == "now_playing").unwrap().level, "friends");
        assert_eq!(privacy_follow_switch(vec![], "guestbook".into(), true)[0].level, "friends");
        assert!(!privacy_menu_sections().iter().any(|s| s == "now_playing" || s == "guestbook"));
    }

    #[test]
    fn listen_along_decisions() {
        let remote = FriendNowPlaying { title: Some("Song".into()), source_track_id: Some("youtube:a".into()), position_secs: Some(60.0), ..Default::default() };
        let idle = LocalPlayback::default();
        assert!(matches!(listen_along_step(Some(remote.clone()), idle), ListenAlongAction::Start { position_secs, .. } if position_secs == 60.0));
        let close = LocalPlayback { source_track_id: Some("youtube:a".into()), position_secs: 61.0, is_playing: true, ..Default::default() };
        assert_eq!(listen_along_step(Some(remote.clone()), close), ListenAlongAction::Keep);
        let far = LocalPlayback { source_track_id: Some("youtube:a".into()), position_secs: 50.0, is_playing: true, ..Default::default() };
        assert_eq!(listen_along_step(Some(remote.clone()), far), ListenAlongAction::Seek { position_secs: 60.0 });
        assert!(matches!(listen_along_step(None, LocalPlayback::default()), ListenAlongAction::Stop { .. }));
        let local_only = FriendNowPlaying { title: Some("Mine".into()), ..Default::default() };
        assert!(matches!(listen_along_step(Some(local_only), LocalPlayback::default()), ListenAlongAction::Stop { .. }));
    }

    #[test]
    fn markers_merge_close_moments() {
        let m = moment_markers(vec![10.0, 10.5, 50.0, -3.0, f64::NAN, 300.0], 100.0, 0.02);
        assert_eq!(m, vec![0.1, 0.5]);
        assert!(moment_markers(vec![1.0], 0.0, 0.02).is_empty());
    }

    #[test]
    fn track_keys_and_links() {
        assert_eq!(moment_track_key(Some("YouTube:Ab".into()), "x".into(), None), "youtube:ab");
        assert_eq!(moment_track_key(None, " Song ".into(), Some("Artist".into())), "song|artist");
        assert_eq!(profile_link_user("lumisound://profile/abc-123?x=1".into()).as_deref(), Some("abc-123"));
        assert_eq!(profile_link_user("https://x/profile/a".into()), None);
        let card = profile_share_card("abc".into()).unwrap();
        assert_eq!(card.qr_dark.len() as u32, card.qr_size * card.qr_size);
    }

    #[test]
    fn edit_body_only_sends_changes() {
        let b = edit_body(&ProfileEdit { discoverable: Some(true), status: Some(None), ..Default::default() });
        assert_eq!(b, json!({"discoverable": true, "status": null}));
        let b = edit_body(&ProfileEdit { privacy: Some(vec![PrivacyEntry { section: "stats".into(), level: "close".into() }]), ..Default::default() });
        assert_eq!(b, json!({"privacy": {"stats": "close"}}));
    }

    #[test]
    fn presence_body_carries_position_and_hides_offline() {
        let p = PresenceNow { is_playing: true, title: Some("T".into()), position_secs: Some(12.5), duration_secs: Some(200.0), source_track_id: Some("youtube:x".into()), ..Default::default() };
        let b = presence_body(&p);
        assert_eq!(b["position_secs"], 12.5);
        assert_eq!(b["is_playing"], true);
        let off = presence_body(&PresenceNow { going_offline: true, ..Default::default() });
        assert_eq!(off["going_offline"], true);
        let bad = presence_body(&PresenceNow { track_url: Some("javascript:x".into()), title: Some("T".into()), ..Default::default() });
        assert!(bad["track_url"].is_null());
    }

    #[test]
    fn rewind_periods_and_duo_shuffle() {
        let p = rewind_periods(1_797_465_600.0); // 2026-12-18
        assert_eq!(p[0], "2026-12");
        assert_eq!(p[11], "2026-01");
        assert_eq!(p[12], "2026");
        let mut a: Vec<u32> = (0..20).collect();
        let mut b = a.clone();
        duo_shuffle(&mut a, "x|2026-12-18");
        duo_shuffle(&mut b, "x|2026-12-18");
        assert_eq!(a, b);
        let mut c: Vec<u32> = (0..20).collect();
        duo_shuffle(&mut c, "x|2026-12-19");
        assert_ne!(a, c);
    }

    #[test]
    fn inbox_parses_all_kinds() {
        let v = json!({"unread": 2, "items": [
            {"type": "drop", "id": "1", "kind": "song", "title": "A", "seen": false, "start_secs": 30.0, "at": "2026-12-18T00:00:00Z", "from": {"user_id": "u"}},
            {"type": "guestbook", "id": "2", "body": "hi", "song": {"title": "B"}, "at": "2026-12-17T00:00:00Z", "from": {"user_id": "v"}}
        ]});
        let i = inbox_from(&v);
        assert_eq!(i.unread, 2);
        assert_eq!(i.items[0].start_secs, Some(30.0));
        assert!(!i.items[0].seen);
        assert_eq!(i.items[1].title.as_deref(), Some("B"));
        assert_eq!(i.items[1].note.as_deref(), Some("hi"));
    }
}
