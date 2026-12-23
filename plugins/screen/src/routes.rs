//! Live-screen session, single-use token, and `Selkies` signaling routes (`/api/screen/sessions/*`).

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::live_screen::{
    CloseScreenSessionResponse, CreateScreenSessionRequest, CreateScreenSessionResponse,
    ScreenControlActionRequest, ScreenControlActionResponse, ScreenSessionSnapshot,
    ScreenSessionsPage, ScreenSignalRequest, ScreenSignalResponse,
};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::ScreenPluginState;
use crate::service::{LiveScreenError, LiveScreenService};

fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}

fn internal_error() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on the server.",
    )
}

fn service_or_500(state: &ScreenPluginState) -> Result<&LiveScreenService, Box<Response>> {
    state.service().ok_or_else(|| {
        tracing::error!("screen plugin route called before service binding");
        Box::new(internal_error())
    })
}

fn fail(err: &LiveScreenError) -> Response {
    if let LiveScreenError::Internal(why) = err {
        tracing::error!(error = %why, "live-screen request failed");
        return internal_error();
    }
    let status = match err {
        LiveScreenError::BadRequest(_) => StatusCode::BAD_REQUEST,
        LiveScreenError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
        LiveScreenError::Forbidden(_) => StatusCode::FORBIDDEN,
        LiveScreenError::NotFound => StatusCode::NOT_FOUND,
        LiveScreenError::Conflict(_) => StatusCode::CONFLICT,
        LiveScreenError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
    };
    refusal(status, &err.to_string())
}

fn parse_valid_body<T>(raw: Result<Bytes, BytesRejection>) -> Result<T, Box<Response>>
where
    T: DeserializeOwned + garde::Validate<Context = ()>,
{
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(refusal(
                StatusCode::PAYLOAD_TOO_LARGE,
                "The request is too large.",
            ))
        } else {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                "The request body could not be read.",
            ))
        }
    })?;
    let value = if bytes.iter().all(u8::is_ascii_whitespace) {
        Value::Object(Map::new())
    } else {
        serde_json::from_slice(&bytes).map_err(|err| {
            Box::new(refusal(
                StatusCode::BAD_REQUEST,
                &format!("Not a request this route takes: {err}"),
            ))
        })?
    };
    let parsed: T = serde_json::from_value(value).map_err(|err| {
        Box::new(refusal(
            StatusCode::BAD_REQUEST,
            &format!("Not a request this route takes: {err}"),
        ))
    })?;
    if let Err(report) = parsed.validate() {
        let message = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        return Err(Box::new(refusal(StatusCode::BAD_REQUEST, &message)));
    }
    Ok(parsed)
}

/// List live-screen sessions after expiring stale viewer leases.
#[utoipa::path(
    get,
    path = "/api/screen/sessions",
    tag = "live-screen",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Tracked live-screen sessions", body = ScreenSessionsPage),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
async fn list(State(state): State<ScreenPluginState>) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    Json(service.list().await).into_response()
}

/// Open a live-screen session bound strictly to a loopback or Unix-socket display target and mint
/// a single-use `HMAC-SHA256` viewer token.
#[utoipa::path(
    post,
    path = "/api/screen/sessions",
    tag = "live-screen",
    security(("bearer" = [])),
    request_body = CreateScreenSessionRequest,
    responses(
        (status = 201, description = "Live-screen session created with single-use viewer token", body = CreateScreenSessionResponse),
        (status = 400, description = "Invalid identifier, endpoint bind, or token policy", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
async fn create(
    State(state): State<ScreenPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: CreateScreenSessionRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.create_session(request).await {
        Ok(response) => (StatusCode::CREATED, Json(response)).into_response(),
        Err(err) => fail(&err),
    }
}

/// Read one live-screen session snapshot.
#[utoipa::path(
    get,
    path = "/api/screen/sessions/{id}",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    responses(
        (status = 200, description = "Live-screen session snapshot", body = ScreenSessionSnapshot),
        (status = 400, description = "Malformed session identifier", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
    )
)]
async fn get(State(state): State<ScreenPluginState>, Path(id): Path<String>) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.get(&id).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(err) => fail(&err),
    }
}

/// Redeem a single-use viewer token and exchange validated `Selkies` `WebRTC` signaling messages.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/signal",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenSignalRequest,
    responses(
        (status = 200, description = "Signaling message accepted", body = ScreenSignalResponse),
        (status = 400, description = "Invalid signaling payload, forbidden mode action, or sequence regression", body = ErrorBody),
        (status = 401, description = "Missing sign-in or invalid/expired viewer token", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Replayed viewer token, unattached viewer, or closed session", body = ErrorBody),
    )
)]
async fn signal(
    State(state): State<ScreenPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: ScreenSignalRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.signal(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => fail(&err),
    }
}

/// Instantly grant the human owner input control, preempting any active agent controller.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/takeover",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenControlActionRequest,
    responses(
        (status = 200, description = "Owner took input control", body = ScreenControlActionResponse),
        (status = 400, description = "Malformed request", body = ErrorBody),
        (status = 401, description = "Missing sign-in or invalid/expired viewer token", body = ErrorBody),
        (status = 403, description = "Caller is not the interactive human owner", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Viewer not attached, replayed token, or closed session", body = ErrorBody),
    )
)]
async fn takeover(
    State(state): State<ScreenPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: ScreenControlActionRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.takeover(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => fail(&err),
    }
}

/// Release human-owner input control and restore the previously preempted controller if eligible.
#[utoipa::path(
    post,
    path = "/api/screen/sessions/{id}/handback",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    request_body = ScreenControlActionRequest,
    responses(
        (status = 200, description = "Owner handed input control back", body = ScreenControlActionResponse),
        (status = 400, description = "Malformed request", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 403, description = "Caller is not the human owner", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
        (status = 409, description = "Owner does not hold control or session closed", body = ErrorBody),
    )
)]
async fn handback(
    State(state): State<ScreenPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: ScreenControlActionRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.handback(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => fail(&err),
    }
}

/// Close a live-screen session, revoking input control and stopping the display sidecar.
#[utoipa::path(
    delete,
    path = "/api/screen/sessions/{id}",
    tag = "live-screen",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Live-screen session identifier")),
    responses(
        (status = 200, description = "Live-screen session closed", body = CloseScreenSessionResponse),
        (status = 400, description = "Malformed session identifier", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Live-screen session not found", body = ErrorBody),
    )
)]
async fn close(State(state): State<ScreenPluginState>, Path(id): Path<String>) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.close(&id).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => fail(&err),
    }
}

pub(crate) fn router(state: ScreenPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(list, create))
        .routes(routes!(get, close))
        .routes(routes!(signal))
        .routes(routes!(takeover))
        .routes(routes!(handback))
        .with_state(state)
}
