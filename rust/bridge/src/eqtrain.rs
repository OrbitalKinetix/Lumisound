//! LumiEQ Auto Selection's self-training (2026-12-07): a background job that
//! learns the cloud library's tonal families (`lumisound_media::eqmodel`)
//! from every measured upload and retrains itself as new uploads are
//! measured (the background analyser writes `spectral_profile`). The apps
//! fetch the model from `GET /api/eq/model`; it holds family centres and
//! vote counts only (no titles, track ids or accounts).
//!
//! Retrains when there is no model, when enough new tracks have been
//! measured since the last one (50, or 3%), or once a week when anything
//! changed. A new model replaces the old one only if it passes the checks
//! in `acceptable` (known version, enough tracks and families, sane values,
//! and not a collapse: a library that shrank by more than half keeps the
//! model it had until an admin looks).

use crate::state::AppState;
use lumisound_media::eqmodel::{self, EqModel, Sample};
use serde_json::{Value, json};
use std::time::Duration;

const CHECK_EVERY: Duration = Duration::from_secs(6 * 3600);
const FIRST_CHECK_AFTER: Duration = Duration::from_secs(120);
const MIN_NEW_TRACKS: i64 = 50;
const MIN_NEW_SHARE: f64 = 0.03;
const MAX_AGE_SECS: f64 = 7.0 * 86400.0;

pub fn spawn(st: &AppState) {
    let st = st.clone();
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_CHECK_AFTER).await;
        loop {
            match check(&st, false).await {
                Ok(Some(m)) => tracing::info!("eqtrain: trained revision {} on {} tracks, {} families", m.revision, m.tracks, m.families.len()),
                Ok(None) => {}
                Err(e) => tracing::warn!("eqtrain: {e}"),
            }
            tokio::time::sleep(CHECK_EVERY).await;
        }
    });
}

/// The stored model, if any.
pub async fn current(st: &AppState) -> Option<EqModel> {
    let v: Option<Value> = sqlx::query_scalar("SELECT model FROM ios_eq_model WHERE id = 1").fetch_optional(&st.db).await.ok().flatten();
    v.and_then(|v| serde_json::from_value::<EqModel>(v).ok()).filter(EqModel::valid)
}

/// Whether the library changed enough to retrain (`measured`: tracks with a
/// spectral profile now).
pub fn due(model: Option<&EqModel>, measured: i64, now: f64) -> bool {
    let Some(m) = model else { return measured >= eqmodel::MIN_TRACKS as i64 };
    let trained = m.tracks as i64;
    let changed = (measured - trained).abs();
    changed >= MIN_NEW_TRACKS.max((trained as f64 * MIN_NEW_SHARE).ceil() as i64) || (changed > 0 && now - m.trained_at >= MAX_AGE_SECS)
}

/// A new model may replace the old one.
pub fn acceptable(new: &EqModel, old: Option<&EqModel>) -> Result<(), String> {
    if !new.valid() {
        return Err("model failed validation".into());
    }
    if (new.tracks as usize) < eqmodel::MIN_TRACKS {
        return Err(format!("only {} tracks", new.tracks));
    }
    if let Some(o) = old.filter(|o| new.tracks * 2 < o.tracks) {
        return Err(format!("library shrank from {} to {} tracks; keeping revision {}", o.tracks, new.tracks, o.revision));
    }
    Ok(())
}

/// Retrains when due (or `force`); returns the model it stored.
pub async fn check(st: &AppState, force: bool) -> anyhow::Result<Option<EqModel>> {
    let measured: i64 = sqlx::query_scalar("SELECT count(*) FROM ios_user_music_metadata WHERE spectral_profile IS NOT NULL").fetch_one(&st.db).await?;
    let old = current(st).await;
    let now = chrono::Utc::now().timestamp() as f64;
    if !force && !due(old.as_ref(), measured, now) {
        return Ok(None);
    }
    let rows: Vec<(String, Option<String>, Option<String>)> =
        sqlx::query_as("SELECT spectral_profile, title, artist FROM ios_user_music_metadata WHERE spectral_profile IS NOT NULL").fetch_all(&st.db).await?;
    let samples: Vec<Sample> = rows
        .into_iter()
        .filter_map(|(sp, title, artist)| {
            let v: Vec<f64> = serde_json::from_str(&sp).ok()?;
            let profile: [f64; 10] = v.try_into().ok()?;
            Some(Sample { profile, title: title.unwrap_or_default(), artist: artist.unwrap_or_default() })
        })
        .collect();
    let started = std::time::Instant::now();
    let Some(mut model) = tokio::task::spawn_blocking(move || eqmodel::train(&samples, 0x1u64 << 40 | 0x4c55_4d49)).await? else {
        return Ok(None);
    };
    if let Err(why) = acceptable(&model, old.as_ref()) {
        tracing::warn!("eqtrain: not publishing: {why}");
        crate::db::log_event(&st.db, "eq", "model_rejected", None, "warn", &why, None).await;
        return Ok(None);
    }
    model.revision = old.as_ref().map_or(0, |o| o.revision) + 1;
    model.trained_at = now;
    sqlx::query(
        "INSERT INTO ios_eq_model (id, revision, model, tracks, trained_at) VALUES (1, $1, $2, $3, NOW()) \
         ON CONFLICT (id) DO UPDATE SET revision = EXCLUDED.revision, model = EXCLUDED.model, tracks = EXCLUDED.tracks, trained_at = NOW()",
    )
    .bind(model.revision as i64)
    .bind(serde_json::to_value(&model)?)
    .bind(model.tracks as i32)
    .execute(&st.db)
    .await?;
    let learned: Vec<Value> = model.families.iter().map(|f| json!({"size": f.size, "prior": f.prior})).collect();
    crate::db::log_event(
        &st.db,
        "eq",
        "model_trained",
        None,
        "info",
        &format!("Auto EQ model revision {} trained on {} tracks ({} families) in {} ms", model.revision, model.tracks, model.families.len(), started.elapsed().as_millis()),
        Some(json!({"revision": model.revision, "tracks": model.tracks, "families": learned})),
    )
    .await;
    Ok(Some(model))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(tracks: u32, trained_at: f64) -> EqModel {
        let f = |c: f64| eqmodel::Family { centre: [c; 10], size: tracks / 2, votes: Default::default(), prior: None };
        EqModel { version: eqmodel::MODEL_VERSION, revision: 3, trained_at, tracks, median: [0.0; 10], families: vec![f(0.0), f(5.0)] }
    }

    #[test]
    fn retrains_when_the_library_has_grown() {
        assert!(!due(None, 299, 0.0), "too few to train");
        assert!(due(None, 300, 0.0));
        let m = model(5000, 1000.0);
        assert!(!due(Some(&m), 5100, 2000.0), "100 new of 5000 is under 3%");
        assert!(due(Some(&m), 5150, 2000.0));
        assert!(!due(Some(&m), 5000, 1000.0 + MAX_AGE_SECS * 2.0), "nothing changed");
        assert!(due(Some(&m), 5001, 1000.0 + MAX_AGE_SECS), "a week old and something changed");
    }

    #[test]
    fn a_collapsed_library_keeps_the_old_model() {
        let old = model(5000, 0.0);
        assert!(acceptable(&model(4000, 0.0), Some(&old)).is_ok());
        assert!(acceptable(&model(2000, 0.0), Some(&old)).is_err());
        assert!(acceptable(&model(200, 0.0), None).is_err());
        let mut bad = model(5000, 0.0);
        bad.median[0] = f64::NAN;
        assert!(acceptable(&bad, None).is_err());
    }
}
