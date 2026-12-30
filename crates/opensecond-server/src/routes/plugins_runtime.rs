//! Hot-reloadable drop-in runtime extension endpoints (`/api/plugins/runtime/*`).

use axum::Json;
use axum::extract::{Path, State};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::SignedIn;
use crate::plugins::runtime_loader::RuntimeExtensionsPage;

/// Lists discovered drop-in runtime extensions, their UI slots, capabilities, and health status.
#[utoipa::path(
    get,
    path = "/api/plugins/runtime",
    tag = "plugins",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "Discovered drop-in runtime extensions and their health status",
            body = RuntimeExtensionsPage
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<RuntimeExtensionsPage>, ApiError> {
    SignedIn::acting(device)?;
    Ok(Json(app.runtime_extensions().list()))
}

/// Re-scans the configured runtime extensions directory on disk and returns the updated list.
#[utoipa::path(
    post,
    path = "/api/plugins/runtime/reload",
    tag = "plugins",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "Reloaded drop-in runtime extensions from disk",
            body = RuntimeExtensionsPage
        ),
        (
            status = 401,
            description = "No signed-in device",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn reload(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<RuntimeExtensionsPage>, ApiError> {
    SignedIn::acting(device)?;
    let loader = app.runtime_extensions().clone();
    let page = tokio::task::spawn_blocking(move || loader.reload())
        .await
        .map_err(|_| ApiError::Internal)?;
    Ok(Json(page))
}

/// Returns the validated declarative Tier-1 JSON view document for a runtime extension.
#[utoipa::path(
    get,
    path = "/api/plugins/runtime/{id}/view",
    tag = "plugins",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Runtime extension identifier")),
    responses(
        (
            status = 200,
            description = "Validated declarative Tier-1 JSON view document",
            body = serde_json::Value
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (
            status = 404,
            description = "Runtime extension or view document not found",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn view(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    SignedIn::acting(device)?;
    let doc = app
        .runtime_extensions()
        .view_document(&id)
        .ok_or(ApiError::NotFound)?;
    Ok(Json(doc))
}
