//! `GET` [`opensecond_api::paths::PLUGINS`] and `PATCH` [`opensecond_api::paths::BUILTIN_PLUGIN`]:
//! registered microkernel plugins, health, routes, declarative UI slots, and live enable/disable.

use axum::Json;
use axum::extract::{Path, State};
use opensecond_api::error::ErrorBody;
use opensecond_api::plugins::{
    PluginsPage, UpdateBuiltinPluginRequest, UpdateBuiltinPluginResponse,
};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid, Viewer};

use super::acting;

/// Registered microkernel plugins, their capabilities, mounted route prefixes, UI slot
/// descriptors, and live health.
#[utoipa::path(
    get,
    path = "/api/plugins",
    tag = "plugins",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "Registered microkernel plugins, their health, routes, and UI slots",
            body = PluginsPage
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn list(State(app): State<AppState>, _viewer: Viewer) -> Json<PluginsPage> {
    let plugins = app.plugins().list().await;
    Json(PluginsPage { plugins })
}

/// Enables or disables a built-in official extension live without restarting the server.
#[utoipa::path(
    patch,
    path = "/api/plugins/builtin/{id}",
    tag = "plugins",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Built-in extension identifier")),
    request_body = UpdateBuiltinPluginRequest,
    responses(
        (
            status = 200,
            description = "Updated extension descriptor and refreshed full plugin list",
            body = UpdateBuiltinPluginResponse
        ),
        (status = 400, description = "Malformed request body", body = ErrorBody),
        (status = 401, description = "Sign-in is required to change extensions", body = ErrorBody),
        (status = 404, description = "Built-in extension not found", body = ErrorBody),
    )
)]
pub(super) async fn update_builtin(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<UpdateBuiltinPluginRequest>, Invalid>,
) -> Result<Json<UpdateBuiltinPluginResponse>, ApiError> {
    acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let Some(plugin) = app
        .plugins()
        .set_plugin_enabled(&id, request.enabled)
        .await
        .map_err(|err| {
            tracing::error!(plugin = %id, %err, "failed to toggle built-in plugin");
            ApiError::Internal
        })?
    else {
        return Err(ApiError::NotFound);
    };
    let plugins = app.plugins().list().await;
    Ok(Json(UpdateBuiltinPluginResponse { plugin, plugins }))
}
