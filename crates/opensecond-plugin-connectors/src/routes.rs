//! Typed `OpenApiRouter` HTTP endpoints mounted under `/api/plugins/jisr/*`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use opensecond_api::error::ErrorBody;
use opensecond_connector_github::WebhookHeaders;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    JisrConfigUpdateRequest, JisrConfigView, JisrConnectionView, JisrConnectorsResponse,
    JisrDeleteConnectionResponse, JisrEventsQuery, JisrEventsResponse, JisrStatusResponse,
    JisrSyncRequest, JisrSyncResponse, JisrUpsertConnectionRequest, JisrWebhookResponse,
};
use crate::service::{JisrOpError, JisrService};

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

pub(crate) fn router(service: JisrService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_status))
        .routes(routes!(post_config))
        .routes(routes!(get_connectors, post_connector))
        .routes(routes!(delete_connector))
        .routes(routes!(get_events))
        .routes(routes!(post_sync))
        .routes(routes!(post_github_webhook))
        .with_state(service)
}

fn map_op_err(err: JisrOpError) -> (StatusCode, Json<ErrorBody>) {
    match err {
        JisrOpError::NotFound(msg) => (StatusCode::NOT_FOUND, Json(ErrorBody::new(msg))),
        JisrOpError::BadRequest(msg) => (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))),
        JisrOpError::Unauthorized(msg) => (StatusCode::UNAUTHORIZED, Json(ErrorBody::new(msg))),
        JisrOpError::ServiceUnavailable(msg) => {
            (StatusCode::SERVICE_UNAVAILABLE, Json(ErrorBody::new(msg)))
        }
        JisrOpError::Internal(inner) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(ErrorBody::new(inner.to_string())),
        ),
    }
}

fn validate_dto<T: garde::Validate<Context = ()>>(
    value: &T,
) -> Result<(), (StatusCode, Json<ErrorBody>)> {
    value.validate().map_err(|report| {
        let msg = report
            .iter()
            .map(|(path, err)| format!("{path}: {err}"))
            .collect::<Vec<_>>()
            .join("; ");
        (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg)))
    })
}

/// Non-sensitive operational status, storage mode, connector summary, and telemetry for Jisr.
#[utoipa::path(
    get,
    path = "/status",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Jisr plugin status, configuration, and connector summary", body = JisrStatusResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_status(State(service): State<JisrService>) -> RouteResult<JisrStatusResponse> {
    service.status().await.map(Json).map_err(map_op_err)
}

/// Update Jisr plugin enablement, polling cadence, turn-context cap, or SQLite cursor path.
#[utoipa::path(
    post,
    path = "/config",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    request_body = JisrConfigUpdateRequest,
    responses(
        (status = 200, description = "Updated Jisr plugin configuration", body = JisrConfigView),
        (status = 400, description = "Invalid configuration values", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<JisrService>,
    Json(body): Json<JisrConfigUpdateRequest>,
) -> RouteResult<JisrConfigView> {
    validate_dto(&body)?;
    service
        .update_config(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// List available inbound connector manifests and configured connector instances with cursor/health state.
#[utoipa::path(
    get,
    path = "/connectors",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Available connector manifests and configured connections", body = JisrConnectorsResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_connectors(State(service): State<JisrService>) -> RouteResult<JisrConnectorsResponse> {
    service
        .list_connectors()
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Create or update an inbound GitHub connector configuration (stores env var names only, never secrets).
#[utoipa::path(
    post,
    path = "/connectors",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    request_body = JisrUpsertConnectionRequest,
    responses(
        (status = 200, description = "Configured inbound connector view", body = JisrConnectionView),
        (status = 400, description = "Invalid connector configuration or insecure API URL", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_connector(
    State(service): State<JisrService>,
    Json(body): Json<JisrUpsertConnectionRequest>,
) -> RouteResult<JisrConnectionView> {
    validate_dto(&body)?;
    service
        .upsert_connection(body)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Remove a configured inbound connector instance without dropping core server tables.
#[utoipa::path(
    delete,
    path = "/connectors/{connection_id}",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    params(("connection_id" = String, Path, description = "Configured connection identifier")),
    responses(
        (status = 200, description = "Connection deleted", body = JisrDeleteConnectionResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Connection not found", body = ErrorBody),
    )
)]
async fn delete_connector(
    State(service): State<JisrService>,
    Path(connection_id): Path<String>,
) -> RouteResult<JisrDeleteConnectionResponse> {
    service
        .delete_connection(&connection_id)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// List recent canonical inbound signal events persisted in Jisr SQLite (newest first).
#[utoipa::path(
    get,
    path = "/events",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    params(JisrEventsQuery),
    responses(
        (status = 200, description = "Recent normalized external signal events", body = JisrEventsResponse),
        (status = 400, description = "Invalid query parameter", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_events(
    State(service): State<JisrService>,
    Query(query): Query<JisrEventsQuery>,
) -> RouteResult<JisrEventsResponse> {
    validate_dto(&query)?;
    service
        .list_events(&query)
        .await
        .map(Json)
        .map_err(map_op_err)
}

/// Trigger a manual incremental cursor-pull cycle for one connection or all enabled connections.
#[utoipa::path(
    post,
    path = "/sync",
    tag = "jisr-plugin",
    security(("bearer" = [])),
    request_body = JisrSyncRequest,
    responses(
        (status = 200, description = "Manual sync cycle outcome per connection", body = JisrSyncResponse),
        (status = 400, description = "Invalid sync request", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "Requested connectionId does not exist", body = ErrorBody),
        (status = 503, description = "Jisr plugin is currently disabled", body = ErrorBody),
    )
)]
async fn post_sync(
    State(service): State<JisrService>,
    Json(body): Json<JisrSyncRequest>,
) -> RouteResult<JisrSyncResponse> {
    validate_dto(&body)?;
    service.sync(body).await.map(Json).map_err(map_op_err)
}

/// Receive and verify an inbound GitHub webhook via constant-time `X-Hub-Signature-256` HMAC-SHA256.
#[utoipa::path(
    post,
    path = "/webhooks/github/{connection_id}",
    tag = "jisr-plugin",
    params(("connection_id" = String, Path, description = "Target configured GitHub connection identifier")),
    request_body(
        content = String,
        content_type = "application/json",
        description = "Raw GitHub webhook JSON payload signed with X-Hub-Signature-256"
    ),
    responses(
        (status = 200, description = "Webhook signature verified and processed", body = JisrWebhookResponse),
        (status = 400, description = "Missing X-GitHub-Event header or invalid webhook payload", body = ErrorBody),
        (status = 401, description = "Missing, malformed, or mismatched X-Hub-Signature-256 or unknown connection", body = ErrorBody),
        (status = 503, description = "Jisr plugin or target connection is disabled", body = ErrorBody),
    )
)]
async fn post_github_webhook(
    State(service): State<JisrService>,
    Path(connection_id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> RouteResult<JisrWebhookResponse> {
    let header_pairs = headers
        .iter()
        .filter_map(|(name, val)| val.to_str().ok().map(|v| (name.as_str(), v)));
    let gh_headers = WebhookHeaders::from_pairs(header_pairs);
    service
        .ingest_github_webhook(&connection_id, gh_headers, &body)
        .await
        .map(Json)
        .map_err(map_op_err)
}
