//! `POST /api/runners/{machine}/setup-engine` and `GET .../setup-engine/{job_id}`: guided setup
//! of an engine on a device; `PUT /api/account/lite-token`: the apps' sign-in for Ember Lite,
//! held in memory.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use std::sync::Arc;

use opensecond_api::engine_setup::{
    EngineSetupErrorCode, EngineSetupJob, EngineSetupRequest, LiteTokenReply, LiteTokenRequest,
};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{JsonBody, SignedIn, Viewer};
use crate::services::engine_setup::{AppSpaces, SetupError, SpaceBinder};

/// Starts setting up an engine (the Antigravity CLI, Claude Code, or the Codex CLI, with their
/// sign-in) on a device, with no terminal: the job's steps follow at
/// `GET .../setup-engine/{job_id}`. A `spaceId` or `spaces` selected before signing in binds the
/// engine's accounts on the device to those Spaces once it is ready.
#[utoipa::path(
    post,
    path = "/api/runners/{machine}/setup-engine",
    tag = "runners",
    security(("bearer" = [])),
    params(("machine" = String, Path, description = "The device's runner")),
    request_body = EngineSetupRequest,
    responses(
        (status = 200, description = "The setup job, started", body = EngineSetupJob),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "No such device", body = ErrorBody),
        (status = 409, description = "A setup runs on the device already", body = ErrorBody),
        (status = 422, description = "unknown_space: a selected Space doesn't exist; nothing started", body = ErrorBody),
    )
)]
pub(super) async fn start(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(machine): Path<String>,
    body: Result<JsonBody, crate::extract::Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let Ok(request) = serde_json::from_value::<EngineSetupRequest>(value) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "The body must be { engine: \"claude\" | \"codex\" | \"antigravity\" | \"acp\", \
             spaceId?, spaces? }",
        );
    };
    if !app.runners().is_runner(&machine) {
        return refused(StatusCode::NOT_FOUND, "No such device");
    }
    // The Spaces are checked before anything starts, so a wrong one signs nothing in.
    let spaces = request.wanted_spaces();
    let Some(connections) = app.connections() else {
        return refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "Connections service unavailable.",
        );
    };
    match connections.unknown_spaces(&spaces).await {
        Ok(unknown) if unknown.is_empty() => {}
        Ok(unknown) => {
            let ids: Vec<String> = unknown.iter().map(ToString::to_string).collect();
            return refused(
                StatusCode::UNPROCESSABLE_ENTITY,
                &format!(
                    "{}: no Space {}.",
                    EngineSetupErrorCode::UnknownSpace.as_str(),
                    ids.join(", ")
                ),
            );
        }
        Err(error) => {
            tracing::error!(%error, "reading the Spaces for an engine setup");
            return refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            );
        }
    }
    let label = app.runners().place(&machine);
    let binder: Option<Arc<dyn SpaceBinder>> =
        (!spaces.is_empty()).then(|| Arc::new(AppSpaces(app.clone())) as Arc<dyn SpaceBinder>);
    match app
        .engine_setup()
        .start(&machine, &label, request.engine, spaces, binder)
    {
        Ok(job) => Json(job).into_response(),
        Err(error) => setup_failure(&error),
    }
}

/// A guided setup job's steps, and where it is.
#[utoipa::path(
    get,
    path = "/api/runners/{machine}/setup-engine/{job_id}",
    tag = "runners",
    security(("bearer" = [])),
    params(
        ("machine" = String, Path, description = "The device's runner"),
        ("job_id" = String, Path, description = "The job"),
    ),
    responses(
        (status = 200, description = "The setup job", body = EngineSetupJob),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such job", body = ErrorBody),
    )
)]
pub(super) async fn job(
    State(app): State<AppState>,
    _viewer: Viewer,
    Path((machine, job_id)): Path<(String, String)>,
) -> Response {
    match app.engine_setup().job(&machine, &job_id) {
        Ok(job) => Json(job).into_response(),
        Err(error) => setup_failure(&error),
    }
}

/// The app's fresh sign-in, for Ember Lite: held in memory only (never saved), used by Focus
/// and guided setup, forgotten after a while or on `null`.
#[utoipa::path(
    put,
    path = "/api/account/lite-token",
    tag = "auth",
    security(("bearer" = [])),
    request_body = LiteTokenRequest,
    responses(
        (status = 200, description = "Whether a sign-in is held now", body = LiteTokenReply),
        (status = 400, description = "A body the route refuses", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn lite_token(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, crate::extract::Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let JsonBody(value) = match body {
        Ok(body) => body,
        Err(error) => return error.into_response(),
    };
    let Ok(request) = serde_json::from_value::<LiteTokenRequest>(value) else {
        return refused(StatusCode::BAD_REQUEST, "The body must be { token }");
    };
    let signed_in = app.ember_lite().set_token(request.token.as_deref());
    Json(LiteTokenReply { signed_in }).into_response()
}

fn refused(status: StatusCode, message: &str) -> Response {
    (status, Json(ErrorBody::new(message))).into_response()
}

fn setup_failure(error: &SetupError) -> Response {
    match error {
        SetupError::NotFound(why) => refused(StatusCode::NOT_FOUND, why),
        SetupError::Busy(_) => refused(StatusCode::CONFLICT, &error.to_string()),
    }
}
