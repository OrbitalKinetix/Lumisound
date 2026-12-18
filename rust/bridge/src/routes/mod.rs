use crate::perf;
use crate::state::AppState;
use axum::Router;
use axum::middleware;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{Any, CorsLayer};

mod account;
pub mod admin;
pub mod admin_page;
pub mod stems;
pub mod ai;
pub mod discovery;
mod health;
pub mod integrations;
pub mod library;
mod live;
pub mod music;
pub mod social;
pub mod social_plus;
pub mod media;
pub mod radio;
pub mod haptics;
pub mod passkeys;
pub mod eq;
pub mod explore;
pub mod extras;
pub mod party;
pub mod plus;
pub mod webplayer;

pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(health::routes())
        .merge(account::routes())
        .merge(ai::routes())
        .merge(admin::routes())
        .merge(stems::routes())
        .merge(library::routes())
        .merge(discovery::routes())
        .merge(live::routes())
        .merge(music::routes())
        .merge(social::routes())
        .merge(social_plus::routes())
        .merge(integrations::routes())
        .merge(media::routes())
        .merge(radio::routes())
        .merge(haptics::routes())
        .merge(eq::routes())
        .merge(passkeys::routes())
        .merge(explore::routes())
        .merge(extras::routes())
        .merge(party::routes())
        .merge(plus::routes())
        .merge(webplayer::routes())
        .fallback(not_found)
        .method_not_allowed_fallback(method_not_allowed)
        .layer(axum::extract::DefaultBodyLimit::max(256 * 1024 * 1024))
        .layer(middleware::from_fn(perf::etag))
        // zstd/brotli for clients that offer them (smaller JSON for the same
        // CPU as gzip at these levels), gzip for the rest.
        .layer(
            CompressionLayer::new()
                .zstd(true)
                .br(true)
                .gzip(true)
                .quality(tower_http::CompressionLevel::Precise(4))
                .compress_when(perf::Compressible),
        )
        .route_layer(middleware::from_fn(crate::routestats::track))
        .layer(middleware::from_fn(perf::headers_and_timing))
        .layer(CorsLayer::new().allow_origin(Any).allow_methods(Any).allow_headers(Any))
        .with_state(state)
}

/// FastAPI's bodies for unknown paths / wrong methods.
async fn not_found() -> crate::error::AppError {
    crate::error::AppError::not_found("Not Found")
}

async fn method_not_allowed() -> crate::error::AppError {
    crate::error::AppError::new(405, "Method Not Allowed")
}
