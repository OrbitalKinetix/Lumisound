//! LumiEQ Auto Selection's learned model (src/eqtrain.rs).

use crate::auth::{Admin, User};
use crate::error::ApiResult;
use crate::extract::Q;
use crate::state::AppState;
use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn routes() -> Router<AppState> {
    Router::new().route("/api/eq/model", get(model_route)).route("/api/eq/model/retrain", post(retrain_route))
}

#[derive(Deserialize)]
struct ModelQ {
    /// The revision the app already has: answered with no model when current.
    have: Option<u64>,
}

async fn model_route(State(st): State<AppState>, _u: User, Q(q): Q<ModelQ>) -> ApiResult<Json<Value>> {
    let m = crate::eqtrain::current(&st).await;
    let revision = m.as_ref().map_or(0, |m| m.revision);
    let model = m.filter(|m| q.have.is_none_or(|h| m.revision > h));
    Ok(Json(json!({"revision": revision, "model": model})))
}

/// Retrains now (admin), whether or not the library changed.
async fn retrain_route(State(st): State<AppState>, _a: Admin) -> ApiResult<Json<Value>> {
    let m = crate::eqtrain::check(&st, true).await.map_err(|e| crate::error::AppError::internal(e.to_string()))?;
    let current = crate::eqtrain::current(&st).await;
    Ok(Json(json!({
        "trained": m.is_some(),
        "revision": current.as_ref().map(|m| m.revision),
        "tracks": current.as_ref().map(|m| m.tracks),
        "families": current.as_ref().map(|m| m.families.iter().map(|f| json!({"size": f.size, "prior": f.prior, "votes": f.votes})).collect::<Vec<_>>()),
    })))
}
