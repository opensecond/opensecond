//! `/api/spaces` (ADR 0045 and 0046): the owner's Spaces (`GET`, `POST`) and one Space
//! (`PATCH`, `DELETE`). The Personal Space is never deleted. A signed-in device only.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::spaces::{SpacePatch, SpaceView, SpaceWrite, SpacesPage};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::connections::{internal_error, parse_valid_body, refusal};
use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::SignedIn;
use crate::services::connections::SpaceError;

/// Every Space, the Personal Space first.
#[utoipa::path(
    get,
    path = "/api/spaces",
    tag = "spaces",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every Space", body = SpacesPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("spaces route called before connections service initialization");
        return internal_error();
    };
    match service.spaces().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&SpaceError::Database(error)),
    }
}

/// Makes a shared Space.
#[utoipa::path(
    post,
    path = "/api/spaces",
    tag = "spaces",
    security(("bearer" = [])),
    request_body = SpaceWrite,
    responses(
        (status = 201, description = "The new Space", body = SpaceView),
        (status = 400, description = "A name, short name or colour it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("spaces route called before connections service initialization");
        return internal_error();
    };
    let write = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.create_space(&write).await {
        Ok(space) => {
            service.notify_onboarding_changed().await;
            (StatusCode::CREATED, Json(space)).into_response()
        }
        Err(error) => failure(&SpaceError::Database(error)),
    }
}

/// Changes a Space: each field given replaces its own; an empty string clears an optional one.
#[utoipa::path(
    patch,
    path = "/api/spaces/{id}",
    tag = "spaces",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The Space's id")),
    request_body = SpacePatch,
    responses(
        (status = 200, description = "The Space as it is now", body = SpaceView),
        (status = 400, description = "A name, short name or colour it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such Space", body = ErrorBody),
    )
)]
pub(crate) async fn update(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    raw: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("spaces route called before connections service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such Space.");
    };
    let change = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.update_space(id, &change).await {
        Ok(space) => Json(space).into_response(),
        Err(error) => failure(&error),
    }
}

/// Deletes a Space and its bindings. The Personal Space, and a Space rooms still belong to,
/// are never deleted.
#[utoipa::path(
    delete,
    path = "/api/spaces/{id}",
    tag = "spaces",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The Space's id")),
    responses(
        (status = 204, description = "Deleted"),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such Space", body = ErrorBody),
        (status = 409, description = "The Personal Space, or a Space rooms still belong to", body = ErrorBody),
    )
)]
pub(crate) async fn delete(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("spaces route called before connections service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such Space.");
    };
    match service.delete_space(id).await {
        Ok(()) => {
            service.notify_onboarding_changed().await;
            app.plugins()
                .hooks()
                .on_space_deleted(opensecond_plugin_sdk::SpaceDeletedEvent {
                    space_id: opensecond_core::SpaceId::new(id),
                    occurred_at: app.clock().now(),
                });
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(&error),
    }
}

fn failure(error: &SpaceError) -> Response {
    let status = match error {
        SpaceError::NotFound => StatusCode::NOT_FOUND,
        SpaceError::Conflict(_) => StatusCode::CONFLICT,
        SpaceError::Database(err) => {
            tracing::error!(error = %err, "a Space request failed");
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            );
        }
    };
    refusal(status, &error.to_string())
}

/// Core `/api/spaces` router.
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(update, delete))
}
