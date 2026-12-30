//! `/api/connections` (ADR 0046): every connection in one list with the week's numbers, one
//! connection with what waits on it, its change and disconnect, its action ledger and its
//! dependency links, OAuth sign-in flows, generic MCP server setup, multi-account routing,
//! IMAP connect delegation, and the live `connection.*` events.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::{BytesRejection, PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderName, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use futures_util::Stream;
use opensecond_api::connections::{
    CONNECTION_AUTH_EXPIRED_EVENT, CONNECTION_CHANGED_EVENT, CONNECTION_FLOW_EVENT,
    CONNECTION_RECOVERED_EVENT, CONNECTION_REMOVED_EVENT, CONNECTION_ROUTING_CHANGED_EVENT,
    ConnectionActivityPage, ConnectionActivityQuery, ConnectionDependenciesPage, ConnectionEvent,
    ConnectionFlow, ConnectionPatch, ConnectionStart, ConnectionView, ConnectionsPage,
    ConnectionsQuery, ConnectorRoutingPatch, ConnectorRoutingView, ConnectorRoutingWrite,
    ImapConnectRequest, McpAddRequest, McpProbe, McpProbeRequest, OAuthCallbackQuery,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::live::PING_INTERVAL_SECS;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::SignedIn;
use crate::services::connections::{Added, ConnectionError, ConnectionService};

/// Asks proxies (nginx) not to buffer the stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

/// Builds a JSON error response with `status` and `error` message.
#[must_use]
pub(crate) fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}

pub(crate) fn internal_error() -> Response {
    refusal(
        StatusCode::INTERNAL_SERVER_ERROR,
        "Something went wrong on the server.",
    )
}

/// Maps a [`ConnectionError`] to its HTTP status and JSON error response.
pub(crate) fn failure(error: &ConnectionError) -> Response {
    let status = match error {
        ConnectionError::NotFound => StatusCode::NOT_FOUND,
        ConnectionError::Invalid(_) => StatusCode::BAD_REQUEST,
        ConnectionError::FixedCore(_)
        | ConnectionError::Conflict(_)
        | ConnectionError::NeedsOk(_) => StatusCode::CONFLICT,
        ConnectionError::UnknownGroup(_) | ConnectionError::Refused(_) => {
            StatusCode::UNPROCESSABLE_ENTITY
        }
        ConnectionError::Upstream(_) => StatusCode::BAD_GATEWAY,
        ConnectionError::Store(why) => {
            tracing::error!(error = %why, "a connections request failed in the vault");
            return internal_error();
        }
        ConnectionError::Database(err) => {
            tracing::error!(error = %err, "a connections request failed");
            return internal_error();
        }
    };
    refusal(status, &error.to_string())
}

pub(crate) fn parse_valid_body<T>(raw: Result<Bytes, BytesRejection>) -> Result<T, Box<Response>>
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

/// Every connection (apps, MCP servers, AI accounts and pools, devices) with its state, health,
/// Spaces, group policies and actions this week, and the week's numbers from the action ledger.
#[utoipa::path(
    get,
    path = "/api/connections",
    tag = "connections",
    security(("bearer" = [])),
    params(ConnectionsQuery),
    responses(
        (status = 200, description = "The connections and the week's numbers", body = ConnectionsPage),
        (status = 400, description = "Query parameters it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    query: Result<Query<ConnectionsQuery>, QueryRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Query(query)) = query else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "space is a Space id; kind is app, mcp, ai or device.",
        );
    };
    match service.list(&query).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// One connection, with what waits on it in detail (`impact`): its open tasks, their steps
/// that used it or that it blocked, and the routines that read through it.
#[utoipa::path(
    get,
    path = "/api/connections/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id (`chrome:3`, `github:work`)")),
    responses(
        (status = 200, description = "The connection, with its impact", body = ConnectionView),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
    )
)]
pub(crate) async fn get(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match service.detail(&id).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Changes a connection: its label, pause, snooze, Spaces, scope and group policies, each
/// where it lives. Signing in again later keeps all of it.
#[utoipa::path(
    patch,
    path = "/api/connections/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id")),
    request_body = ConnectionPatch,
    responses(
        (status = 200, description = "The connection as it is now", body = ConnectionView),
        (status = 400, description = "A change it doesn't take (an unknown Space, a bad instant)", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
        (status = 409, description = "fixed_core: a fixed-core group (paying, sending as the owner) set to allow", body = ErrorBody),
        (status = 422, description = "A group the connection doesn't have, or an unknown policy", body = ErrorBody),
    )
)]
pub(crate) async fn patch(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    let change = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.patch(&id, &change).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Disconnects a connection where it lives and forgets its Spaces, policies and lifecycle;
/// its action ledger stays.
#[utoipa::path(
    delete,
    path = "/api/connections/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id")),
    responses(
        (status = 204, description = "Disconnected: its tokens revoked at the provider where it takes that, its secrets deleted from the vault, its Spaces and policies forgotten; its ledger stays"),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
        (status = 409, description = "It is disconnected where it is set up (an AI account, the Mac, a legacy account)", body = ErrorBody),
    )
)]
pub(crate) async fn delete(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match service.delete(&id).await {
        Ok(()) => {
            service.notify_onboarding_changed().await;
            StatusCode::NO_CONTENT.into_response()
        }
        Err(error) => failure(&error),
    }
}

/// What waits on a connection: its dependency links, each a task, plan step or routine that
/// needs one of its capabilities, `declared` by a routine or `observed` by the gate.
#[utoipa::path(
    get,
    path = "/api/connections/{id}/dependencies",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id")),
    responses(
        (status = 200, description = "Its links, by subject", body = ConnectionDependenciesPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
    )
)]
pub(crate) async fn dependencies(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match service.dependency_links(&id).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// A connection's action ledger: every gate decision on it, refusals included, newest first.
#[utoipa::path(
    get,
    path = "/api/connections/{id}/activity",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id"), ConnectionActivityQuery),
    responses(
        (status = 200, description = "The rows, newest first", body = ConnectionActivityPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
    )
)]
pub(crate) async fn activity(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<ConnectionActivityQuery>, QueryRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    let before = query.ok().and_then(|Query(q)| q.before);
    match service.activity(&id, before).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// The live stream: a `connection.changed` event (its data a `ConnectionEvent` with the
/// connection as it is now) when a connection's pause, label, Spaces or policies change,
/// `connection.removed` when one is disconnected, `connection.flow` as a sign-in goes,
/// `connection.auth_expired` when a sign-in expires (its Needs-you item up, the steps waiting
/// on it blocked) and `connection.recovered` when one that was out works again (the item
/// withdrawn, the steps it blocked resumed).
#[utoipa::path(
    get,
    path = "/api/connections/events",
    tag = "connections",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "A text/event-stream of connection.changed, connection.removed, connection.flow, connection.auth_expired and connection.recovered events",
            content_type = "text/event-stream",
            body = ConnectionEvent
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn events(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    let stream = changes(service.subscribe(), service.stopping());
    ([NO_BUFFERING], Sse::new(stream).keep_alive(keep_alive)).into_response()
}

/// Each change from now on, until the channel closes or `stopping` is cancelled.
fn changes(
    receiver: broadcast::Receiver<ConnectionEvent>,
    stopping: CancellationToken,
) -> impl Stream<Item = Result<Event, Infallible>> {
    futures_util::stream::unfold(
        (receiver, stopping),
        |(mut receiver, stopping)| async move {
            loop {
                tokio::select! {
                    recv = receiver.recv() => match recv {
                        Ok(event) => {
                            let name = if let Some(lifecycle) = &event.lifecycle {
                                if lifecycle.event == "recovered" {
                                    CONNECTION_RECOVERED_EVENT
                                } else {
                                    CONNECTION_AUTH_EXPIRED_EVENT
                                }
                            } else if event.flow.is_some() {
                                CONNECTION_FLOW_EVENT
                            } else if event.routing.is_some() {
                                CONNECTION_ROUTING_CHANGED_EVENT
                            } else if event.connection.is_some() {
                                CONNECTION_CHANGED_EVENT
                            } else {
                                CONNECTION_REMOVED_EVENT
                            };
                            let json = serde_json::to_string(&event).unwrap_or_else(|_| "null".to_owned());
                            return Some((Ok(Event::default().event(name).data(json)), (receiver, stopping)));
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {}
                        Err(broadcast::error::RecvError::Closed) => return None,
                    },
                    () = stopping.cancelled() => return None,
                }
            }
        },
    )
}

#[utoipa::path(
    post,
    path = "/api/connections/{id}/reauth",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id")),
    responses(
        (status = 200, description = "The sign-in flow: send the owner to authorizeUrl", body = ConnectionFlow),
        (status = 400, description = "No OAuth client to sign in with", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such connection", body = ErrorBody),
        (status = 409, description = "It signs in where it is set up, not here", body = ErrorBody),
    )
)]
pub(crate) async fn reauth(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match service.reauth(&id).await {
        Ok(flow) => Json(flow).into_response(),
        Err(error) => failure(&error),
    }
}

#[utoipa::path(
    post,
    path = "/api/connections/oauth/start",
    tag = "connections",
    security(("bearer" = [])),
    request_body = ConnectionStart,
    responses(
        (status = 202, description = "The sign-in flow: send the owner to authorizeUrl", body = ConnectionFlow),
        (status = 400, description = "An app not signed in here, a bad name, an unknown Space, or no OAuth client", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn oauth_start(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let start = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.start_app(&start).await {
        Ok(flow) => (StatusCode::ACCEPTED, Json(flow)).into_response(),
        Err(error) => failure(&error),
    }
}

#[utoipa::path(
    get,
    path = "/api/connections/oauth/callback",
    tag = "connections",
    params(OAuthCallbackQuery),
    responses(
        (status = 200, description = "Signed in: the tokens are sealed in the vault", body = String, content_type = "text/html"),
        (status = 400, description = "Nothing was saved: the provider refused, or the flow waited too long", body = String, content_type = "text/html"),
        (status = 404, description = "No sign-in this server started has that state", body = String, content_type = "text/html"),
        (status = 502, description = "The provider's token endpoint refused the code", body = String, content_type = "text/html"),
    )
)]
pub(crate) async fn oauth_callback(
    State(app): State<AppState>,
    query: Result<Query<OAuthCallbackQuery>, QueryRejection>,
) -> Response {
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let query = query.map_or_default(|Query(q)| q);
    callback_page(service, &query).await
}

/// The page the owner's browser lands on after a provider's consent screen.
pub(crate) async fn callback_page(
    service: &ConnectionService,
    query: &OAuthCallbackQuery,
) -> Response {
    match service.callback(query).await {
        Ok(id) => {
            service.notify_onboarding_changed().await;
            html(
                200,
                &format!(
                    "<h2>Signed in</h2><p>{} is connected. You can close this page.</p>",
                    escape(&id)
                ),
            )
        }
        Err(error) => {
            let status = match &error {
                ConnectionError::NotFound => 404,
                ConnectionError::Upstream(_) => 502,
                ConnectionError::Database(_) | ConnectionError::Store(_) => 500,
                _ => 400,
            };
            let words = if status == 500 {
                "The sign-in couldn't be saved.".to_owned()
            } else {
                error.to_string()
            };
            html(
                status,
                &format!("<h2>Not signed in</h2><p>{}</p>", escape(&words)),
            )
        }
    }
}

/// An HTML response page in the server's frame, never cached or forwarded as a referrer.
fn html(status: u16, body: &str) -> Response {
    use axum::http::{HeaderValue, StatusCode, header};
    use axum::response::IntoResponse as _;

    let page = format!(
        "<!doctype html><meta name=viewport content=\"width=device-width\"><title>OpenSecond</title>\
         <body style=\"font:17px system-ui,-apple-system,sans-serif;max-width:520px;\
         margin:40px auto;padding:0 16px;text-align:center\">{body}"
    );
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, page).into_response();
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[utoipa::path(
    get,
    path = "/api/connections/flows/{flowId}",
    tag = "connections",
    security(("bearer" = [])),
    params(("flowId" = String, Path, description = "The flow's id")),
    responses(
        (status = 200, description = "The flow as it is now", body = ConnectionFlow),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such flow (or it ended long ago)", body = ErrorBody),
    )
)]
pub(crate) async fn flow(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such flow.");
    };
    match service.flow(&id) {
        Some(flow) => Json(flow).into_response(),
        None => refusal(StatusCode::NOT_FOUND, "No such flow."),
    }
}

#[utoipa::path(
    post,
    path = "/api/connections/mcp/probe",
    tag = "connections",
    security(("bearer" = [])),
    request_body = McpProbeRequest,
    responses(
        (status = 200, description = "What the server is and offers; nothing was saved", body = McpProbe),
        (status = 400, description = "Not one server (a url or a command), or a command not run here", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 422, description = "An address never reached: not https, or private, loopback or link-local", body = ErrorBody),
        (status = 502, description = "The server couldn't be reached or answered wrong", body = ErrorBody),
    )
)]
pub(crate) async fn mcp_probe(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let request = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.probe(&request).await {
        Ok(probe) => Json(probe).into_response(),
        Err(error) => failure(&error),
    }
}

#[utoipa::path(
    post,
    path = "/api/connections/mcp",
    tag = "connections",
    security(("bearer" = [])),
    request_body = McpAddRequest,
    responses(
        (status = 201, description = "Added and connected", body = ConnectionView),
        (status = 202, description = "Added; it signs in first: send the owner to authorizeUrl", body = ConnectionFlow),
        (status = 400, description = "Not one server, a server that takes a key and got none, or an unknown Space", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 409, description = "install_needs_ok: a local command runs only with confirmInstall; or the name is taken", body = ErrorBody),
        (status = 422, description = "An address never reached: not https, or private, loopback or link-local", body = ErrorBody),
        (status = 502, description = "The server couldn't be reached, refused the key, or refused the client registration", body = ErrorBody),
    )
)]
pub(crate) async fn mcp_add(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let request = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.add_mcp(&request).await {
        Ok(Added::Ready(view)) => {
            service.notify_onboarding_changed().await;
            (StatusCode::CREATED, Json(*view)).into_response()
        }
        Ok(Added::SignIn(flow)) => (StatusCode::ACCEPTED, Json(flow)).into_response(),
        Err(error) => failure(&error),
    }
}

/// Validates and connects an `IMAP`/`SMTP` mailbox using an app-specific password sealed in
/// the vault.
#[utoipa::path(
    post,
    path = "/api/connections/imap",
    tag = "connections",
    security(("bearer" = [])),
    request_body = ImapConnectRequest,
    responses(
        (status = 201, description = "Connected; app password sealed in the vault and folders discovered", body = ConnectionView),
        (status = 400, description = "Invalid preset, TLS endpoint, scope, unknown Space, or rejected credentials", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 502, description = "The mail server could not be reached", body = ErrorBody),
    )
)]
pub(crate) async fn imap_connect(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Some(external) = service.external_connectors() else {
        return refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "The connections plugin is disabled.",
        );
    };
    let request = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match external.connect_imap(&request).await {
        Ok(view) => {
            service.notify_onboarding_changed().await;
            (StatusCode::CREATED, Json(view)).into_response()
        }
        Err(error) => failure(&error),
    }
}

/// Reads the multi-account routing rules for `connector`, hydrated with live accounts.
#[utoipa::path(
    get,
    path = "/api/connections/connectors/{connector}/routing",
    tag = "connections",
    security(("bearer" = [])),
    params(("connector" = String, Path, description = "Connector slug (`gmail`, `outlook`, `slack`)")),
    responses(
        (status = 200, description = "The connector's multi-account routing rules", body = ConnectorRoutingView),
        (status = 400, description = "Malformed connector slug", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn get_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    match service.get_routing(&connector).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Replaces the multi-account routing rules for `connector`.
#[utoipa::path(
    put,
    path = "/api/connections/connectors/{connector}/routing",
    tag = "connections",
    security(("bearer" = [])),
    params(("connector" = String, Path, description = "Connector slug (`gmail`, `outlook`, `slack`)")),
    request_body = ConnectorRoutingWrite,
    responses(
        (status = 200, description = "The updated routing rules", body = ConnectorRoutingView),
        (status = 400, description = "Malformed connector slug or invalid connection/project mapping", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn put_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    let request = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.put_routing(&connector, &request).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Partially updates the multi-account routing rules for `connector` (e.g. setting a project
/// default from an inline chat account picker).
#[utoipa::path(
    patch,
    path = "/api/connections/connectors/{connector}/routing",
    tag = "connections",
    security(("bearer" = [])),
    params(("connector" = String, Path, description = "Connector slug (`gmail`, `outlook`, `slack`)")),
    request_body = ConnectorRoutingPatch,
    responses(
        (status = 200, description = "The updated routing rules", body = ConnectorRoutingView),
        (status = 400, description = "Malformed connector slug or invalid connection/project mapping", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn patch_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    if let Err(err) = crate::routes::acting(device) {
        return err.into_response();
    }
    let Some(service) = app.connections() else {
        tracing::error!("connections route called before service initialization");
        return internal_error();
    };
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    let request = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.patch_routing(&connector, &request).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

/// Core `/api/connections/*` router (excluding the plugin-owned browse endpoints).
pub(super) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new()
        .routes(routes!(list))
        .routes(routes!(events))
        .routes(routes!(get, patch, delete))
        .routes(routes!(activity))
        .routes(routes!(dependencies))
        .routes(routes!(reauth))
        .routes(routes!(oauth_start))
        .routes(routes!(oauth_callback))
        .routes(routes!(flow))
        .routes(routes!(mcp_probe))
        .routes(routes!(mcp_add))
        .routes(routes!(imap_connect))
        .routes(routes!(get_routing, put_routing, patch_routing))
}
