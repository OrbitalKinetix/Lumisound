//! App side of the 2026-11-30 social additions: Ghost session requests,
//! the Weekly Friends Recap (decoded into records for the card), and the
//! friends-listening snapshot the Lock Screen / Home Screen widget reads
//! from the App Group (the widget can't reach the network or this core).

use serde_json::{json, Value};

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct GhostState {
    pub enabled: bool,
    /// ISO-8601, None when off.
    pub until: Option<String>,
}

/// Body for `PUT /user/ghost`. `hours` None = until turned off.
#[uniffi::export]
pub fn ghost_request_body(enabled: bool, hours: Option<f64>) -> Vec<u8> {
    json!({ "enabled": enabled, "hours": hours }).to_string().into_bytes()
}

#[uniffi::export]
pub fn ghost_parse(body: Vec<u8>) -> GhostState {
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    GhostState { enabled: v["enabled"].as_bool().unwrap_or(false), until: v["until"].as_str().map(str::to_string) }
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RecapTrack {
    pub title: String,
    pub artist: String,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct RecapPerson {
    pub user_id: String,
    pub name: String,
    pub avatar_url: Option<String>,
    pub plays: u32,
    pub minutes: u32,
    pub top_track: Option<RecapTrack>,
    pub top_artist: Option<String>,
    /// Artist overlap with you, 0…100.
    pub match_percent: u32,
    pub shared_tracks: Vec<RecapTrack>,
}

#[derive(uniffi::Record, Clone, Debug, PartialEq)]
pub struct FriendsRecap {
    pub you: RecapPerson,
    /// Most plays first; friends who played nothing are left out.
    pub friends: Vec<RecapPerson>,
    pub best_match: Option<String>,
    /// One line for the card ("You and Sam matched 62% this week").
    pub headline: String,
    pub week_ending: String,
}

fn track(v: &Value) -> Option<RecapTrack> {
    Some(RecapTrack { title: v["title"].as_str()?.to_string(), artist: v["artist"].as_str().unwrap_or("").to_string() })
}

fn person(v: &Value, fallback_name: &str) -> RecapPerson {
    let name = v["display_name"].as_str().filter(|s| !s.is_empty()).or(v["username"].as_str()).unwrap_or(fallback_name).to_string();
    RecapPerson {
        user_id: v["user_id"].as_str().unwrap_or("").to_string(),
        name,
        avatar_url: v["avatar_url"].as_str().map(str::to_string),
        plays: v["plays"].as_u64().unwrap_or(0) as u32,
        minutes: v["minutes"].as_u64().unwrap_or(0) as u32,
        top_track: track(&v["top_track"]),
        top_artist: v["top_artist"].as_str().map(str::to_string),
        match_percent: v["match"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0) as u32,
        shared_tracks: v["shared_tracks"].as_array().map(|a| a.iter().filter_map(track).collect()).unwrap_or_default(),
    }
}

/// `GET /api/social/recap/weekly` -> the card's data. None if unreadable.
#[uniffi::export]
pub fn friends_recap_parse(body: Vec<u8>) -> Option<FriendsRecap> {
    let v: Value = serde_json::from_slice(&body).ok()?;
    let you = person(&v["you"], "You");
    let friends: Vec<RecapPerson> = v["friends"].as_array()?.iter().map(|f| person(f, "Friend")).filter(|p| p.plays > 0).collect();
    let best_id = v["best_match"]["user_id"].as_str();
    let best = best_id.and_then(|id| friends.iter().find(|f| f.user_id == id));
    let headline = match (best, friends.len()) {
        (_, 0) => "None of your friends listened this week — share a song to get things going.".to_string(),
        (Some(b), _) => format!("You and {} matched {}% this week", b.name, b.match_percent),
        (None, n) => format!("{n} friend{} listened this week", if n == 1 { "" } else { "s" }),
    };
    Some(FriendsRecap { you, best_match: best.map(|b| b.name.clone()), friends, headline, week_ending: v["week_ending"].as_str().unwrap_or("").to_string() })
}

/// JSON for the widget: up to `max` friends playing right now, most
/// recently seen first, with display names from the friends list.
/// `friends`: `GET /api/social/friends`; `presence`: `GET
/// /api/social/presence/friends`. Written by the app into the App Group.
#[uniffi::export]
pub fn friends_widget_snapshot(friends: Vec<u8>, presence: Vec<u8>, max: u32, now: f64) -> String {
    let f: Value = serde_json::from_slice(&friends).unwrap_or(Value::Null);
    let p: Value = serde_json::from_slice(&presence).unwrap_or(Value::Null);
    let names: std::collections::HashMap<&str, &str> = f["friends"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let id = x["user_id"].as_str()?;
                    let name = x["nickname"].as_str().filter(|s| !s.is_empty()).or(x["display_name"].as_str().filter(|s| !s.is_empty())).or(x["username"].as_str())?;
                    Some((id, name))
                })
                .collect()
        })
        .unwrap_or_default();
    let mut playing: Vec<&Value> = p["presence"].as_array().map(|a| a.iter().filter(|x| x["is_playing"].as_bool() == Some(true) && x["now_playing_title"].is_string()).collect()).unwrap_or_default();
    playing.sort_by(|a, b| b["last_seen_at"].as_str().unwrap_or("").cmp(a["last_seen_at"].as_str().unwrap_or("")));
    let items: Vec<Value> = playing
        .into_iter()
        .filter_map(|x| {
            let id = x["user_id"].as_str()?;
            Some(json!({
                "user_id": id,
                "name": names.get(id).copied().unwrap_or("Friend"),
                "title": x["now_playing_title"],
                "artist": x["now_playing_artist"],
                "artwork": x["now_playing_artwork_url"],
            }))
        })
        .take(max.clamp(1, 8) as usize)
        .collect();
    json!({ "updated": now, "friends": items }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghost_round_trip() {
        assert_eq!(String::from_utf8(ghost_request_body(true, Some(2.0))).unwrap(), r#"{"enabled":true,"hours":2.0}"#);
        let g = ghost_parse(br#"{"enabled":true,"until":"2026-12-01T10:00:00+00:00"}"#.to_vec());
        assert!(g.enabled && g.until.is_some());
        assert!(!ghost_parse(b"garbage".to_vec()).enabled);
    }

    #[test]
    fn recap_headline_and_order() {
        let body = json!({
            "you": {"plays": 40, "minutes": 130, "top_track": {"title": "A", "artist": "X"}, "top_artist": "X"},
            "friends": [
                {"user_id": "1", "username": "sam", "display_name": "Sam", "plays": 25, "minutes": 80, "match": 62.0, "shared_tracks": [{"title": "A", "artist": "X"}]},
                {"user_id": "2", "username": "kai", "plays": 0, "minutes": 0, "match": 0.0, "shared_tracks": []}
            ],
            "best_match": {"user_id": "1", "match": 62.0},
            "week_ending": "2026-11-30"
        });
        let r = friends_recap_parse(body.to_string().into_bytes()).unwrap();
        assert_eq!(r.friends.len(), 1);
        assert_eq!(r.headline, "You and Sam matched 62% this week");
        assert_eq!(r.friends[0].shared_tracks.len(), 1);
    }

    #[test]
    fn widget_snapshot_names_and_filters() {
        let friends = json!({"friends": [{"user_id": "1", "username": "sam", "display_name": "Sam", "nickname": null}, {"user_id": "2", "username": "kai", "nickname": "K"}]});
        let presence = json!({"presence": [
            {"user_id": "1", "is_playing": true, "now_playing_title": "Song", "now_playing_artist": "Art", "last_seen_at": "2026-11-30T10:00:00"},
            {"user_id": "2", "is_playing": true, "now_playing_title": "Other", "last_seen_at": "2026-11-30T11:00:00"},
            {"user_id": "3", "is_playing": false, "now_playing_title": null}
        ]});
        let s: Value = serde_json::from_str(&friends_widget_snapshot(friends.to_string().into_bytes(), presence.to_string().into_bytes(), 4, 1.0)).unwrap();
        let list = s["friends"].as_array().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["name"], "K");
        assert_eq!(list[1]["name"], "Sam");
    }
}
