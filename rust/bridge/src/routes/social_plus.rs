//! Social additions (2026-11-30):
//!
//! * **Ghost session** — `GET/PUT /user/ghost`: for a while (or until turned
//!   off) the listener is invisible: presence reads offline to friends, and
//!   plays aren't recorded, so nothing feeds taste, recommendations, streaks
//!   or scrobbles. Enforced here, so every client honours it.
//! * **Weekly Friends Recap** — `GET /api/social/recap/weekly`: the last 7
//!   days for you and each friend (plays, minutes, top track and artist),
//!   the songs you both played, and who matched your taste best.

use crate::auth::User;
use crate::error::ApiResult;
use crate::extract::J;
use crate::state::AppState;
use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

pub fn routes() -> Router<AppState> {
    Router::new().route("/user/ghost", get(get_ghost).put(set_ghost)).route("/api/social/recap/weekly", get(weekly_recap))
}

/// Is the user in a ghost session right now?
pub async fn is_ghost(st: &AppState, user: &str) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT EXISTS (SELECT 1 FROM ios_ghost_sessions WHERE user_id = $1 AND until > NOW())")
        .bind(user)
        .fetch_one(&st.db)
        .await
        .unwrap_or(false)
}

async fn ghost_state(st: &AppState, user: &str) -> ApiResult<Value> {
    let until: Option<chrono::NaiveDateTime> = sqlx::query_scalar("SELECT until FROM ios_ghost_sessions WHERE user_id = $1 AND until > NOW()").bind(user).fetch_optional(&st.db).await?;
    Ok(json!({ "enabled": until.is_some(), "until": until.map(|u| u.and_utc().to_rfc3339()) }))
}

async fn get_ghost(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    Ok(Json(ghost_state(&st, &u.id).await?))
}

#[derive(Deserialize)]
struct GhostBody {
    enabled: bool,
    /// How long (hours); None = until turned off (capped at 30 days).
    hours: Option<f64>,
}

async fn set_ghost(State(st): State<AppState>, u: User, J(b): J<GhostBody>) -> ApiResult<Json<Value>> {
    if b.enabled {
        let hours = b.hours.unwrap_or(24.0 * 30.0).clamp(0.25, 24.0 * 30.0);
        sqlx::query("INSERT INTO ios_ghost_sessions (user_id, until, started_at) VALUES ($1, NOW() + make_interval(secs => $2), NOW()) ON CONFLICT (user_id) DO UPDATE SET until = EXCLUDED.until, started_at = NOW()")
            .bind(&u.id)
            .bind(hours * 3600.0)
            .execute(&st.db)
            .await?;
        // Friends see you go offline right away.
        sqlx::query("UPDATE ios_presence_state SET is_online = FALSE, is_playing = FALSE, now_playing_title = NULL, now_playing_artist = NULL, now_playing_artwork_url = NULL WHERE user_id = $1")
            .bind(&u.id)
            .execute(&st.db)
            .await?;
        let ev = json!({"type": "presence", "user_id": u.id, "online": false, "is_playing": false, "now_playing_title": null, "now_playing_artist": null, "now_playing_artwork_url": null});
        let (st2, uid) = (st.clone(), u.id.clone());
        tokio::spawn(async move { st2.push_live_to_friends(&uid, ev).await });
    } else {
        sqlx::query("DELETE FROM ios_ghost_sessions WHERE user_id = $1").bind(&u.id).execute(&st.db).await?;
    }
    Ok(Json(ghost_state(&st, &u.id).await?))
}

struct Week {
    plays: i64,
    secs: i64,
    tracks: HashMap<String, (String, String, i64)>,
    artists: HashMap<String, i64>,
}

fn norm(s: &str) -> String {
    s.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

async fn week_of(st: &AppState, ids: &[String]) -> ApiResult<HashMap<String, Week>> {
    let rows: Vec<(String, String, Option<String>, Option<i32>)> = sqlx::query_as(
        "SELECT user_id, title, artist, listen_seconds FROM ios_play_history WHERE user_id = ANY($1) AND played_at > NOW() - INTERVAL '7 days' AND title IS NOT NULL",
    )
    .bind(ids)
    .fetch_all(&st.db)
    .await?;
    let mut out: HashMap<String, Week> = HashMap::new();
    for (uid, title, artist, secs) in rows {
        let w = out.entry(uid).or_insert_with(|| Week { plays: 0, secs: 0, tracks: HashMap::new(), artists: HashMap::new() });
        w.plays += 1;
        w.secs += secs.unwrap_or(0).max(0) as i64;
        let artist = artist.unwrap_or_default();
        let key = format!("{}|{}", norm(&title), norm(&artist));
        w.tracks.entry(key).or_insert((title, artist.clone(), 0)).2 += 1;
        if !artist.is_empty() {
            *w.artists.entry(artist).or_default() += 1;
        }
    }
    Ok(out)
}

fn summary(w: Option<&Week>) -> Value {
    let Some(w) = w else { return json!({"plays": 0, "minutes": 0, "top_track": null, "top_artist": null}) };
    let top = w.tracks.values().max_by_key(|t| t.2);
    let artist = w.artists.iter().max_by_key(|a| a.1).map(|a| a.0.clone());
    json!({
        "plays": w.plays,
        "minutes": w.secs / 60,
        "top_track": top.map(|t| json!({"title": t.0, "artist": t.1, "plays": t.2})),
        "top_artist": artist,
    })
}

/// Artist overlap (Jaccard) between two weeks, 0…1.
fn match_score(a: &Week, b: &Week) -> f64 {
    let x: HashSet<String> = a.artists.keys().map(|k| norm(k)).collect();
    let y: HashSet<String> = b.artists.keys().map(|k| norm(k)).collect();
    let union = x.union(&y).count();
    if union == 0 { 0.0 } else { x.intersection(&y).count() as f64 / union as f64 }
}

async fn weekly_recap(State(st): State<AppState>, u: User) -> ApiResult<Json<Value>> {
    let friends: Vec<(String, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.avatar_url FROM ios_social_friends f JOIN ios_users u ON u.id = f.friend_id WHERE f.user_id = $1 AND u.is_active = TRUE",
    )
    .bind(&u.id)
    .fetch_all(&st.db)
    .await?;
    let mut ids: Vec<String> = friends.iter().map(|f| f.0.clone()).collect();
    ids.push(u.id.clone());
    let weeks = week_of(&st, &ids).await?;
    let mine = weeks.get(&u.id);
    let mut list = Vec::new();
    let mut best: Option<(f64, &str)> = None;
    for (id, username, display, avatar) in &friends {
        let w = weeks.get(id);
        let score = match (mine, w) {
            (Some(a), Some(b)) => match_score(a, b),
            _ => 0.0,
        };
        if w.is_some() && best.is_none_or(|b| score > b.0) {
            best = Some((score, id.as_str()));
        }
        // Songs you both played this week.
        let shared: Vec<Value> = match (mine, w) {
            (Some(a), Some(b)) => {
                let mut v: Vec<&(String, String, i64)> = a.tracks.iter().filter(|(k, _)| b.tracks.contains_key(*k)).map(|(_, t)| t).collect();
                v.sort_by_key(|t| std::cmp::Reverse(t.2));
                v.into_iter().take(3).map(|t| json!({"title": t.0, "artist": t.1})).collect()
            }
            _ => Vec::new(),
        };
        let mut s = summary(w);
        s["user_id"] = json!(id);
        s["username"] = json!(username);
        s["display_name"] = json!(display);
        s["avatar_url"] = json!(avatar);
        s["match"] = json!((score * 100.0).round());
        s["shared_tracks"] = json!(shared);
        list.push(s);
    }
    list.sort_by_key(|f| std::cmp::Reverse(f["plays"].as_i64().unwrap_or(0)));
    Ok(Json(json!({
        "you": summary(mine),
        "friends": list,
        "best_match": best.filter(|b| b.0 > 0.0).map(|b| json!({"user_id": b.1, "match": (b.0 * 100.0).round()})),
        "week_ending": chrono::Utc::now().date_naive().to_string(),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn week(artists: &[&str]) -> Week {
        Week { plays: 1, secs: 60, tracks: HashMap::new(), artists: artists.iter().map(|a| (a.to_string(), 1)).collect() }
    }

    #[test]
    fn taste_match_is_artist_overlap() {
        assert_eq!(match_score(&week(&["A", "B"]), &week(&["a", "b"])), 1.0);
        assert!((match_score(&week(&["A", "B"]), &week(&["B", "C"])) - 1.0 / 3.0).abs() < 1e-9);
        assert_eq!(match_score(&week(&[]), &week(&[])), 0.0);
        assert_eq!(norm("The Weeknd — Blinding Lights!"), "the weeknd blinding lights");
    }
}
