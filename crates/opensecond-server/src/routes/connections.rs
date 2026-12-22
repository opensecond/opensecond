//! `/api/connections` (ADR 0046): every connection in one list with the week's numbers, one
//! connection with what waits on it, its change and disconnect, its action ledger and its
//! dependency links, and the live `connection.*` events. A signed-in device only.

use std::convert::Infallible;
use std::time::Duration;

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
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
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::connections::{Added, ConnectionError};

/// Asks proxies (nginx) not to buffer the stream.
const NO_BUFFERING: (HeaderName, &str) = (HeaderName::from_static("x-accel-buffering"), "no");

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
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    query: Result<Query<ConnectionsQuery>, QueryRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Query(query)) = query else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "space is a Space id; kind is app, mcp, ai or device.",
        );
    };
    match app.connections().list(&app, &query).await {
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
pub(super) async fn get(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match app.connections().detail(&app, &id).await {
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
pub(super) async fn patch(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<ConnectionPatch>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    let change = match body {
        Ok(Valid(change)) => change,
        Err(error) => return error.into_response(),
    };
    match app.connections().patch(&app, &id, &change).await {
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
pub(super) async fn delete(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match app.connections().delete(&app, &id).await {
        Ok(()) => {
            app.notify_onboarding_changed().await;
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
pub(super) async fn dependencies(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match app.connections().dependency_links(&id).await {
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
pub(super) async fn activity(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<ConnectionActivityQuery>, QueryRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    let before = query.ok().and_then(|Query(q)| q.before);
    match app.connections().activity(&id, before).await {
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
pub(super) async fn events(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let keep_alive = KeepAlive::new()
        .interval(Duration::from_secs(PING_INTERVAL_SECS))
        .text("ping");
    let stream = changes(app.connections().subscribe(), app.stopping().clone());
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
pub(super) async fn reauth(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such connection.");
    };
    match app.connections().reauth(&id).await {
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
pub(super) async fn oauth_start(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ConnectionStart>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let start = match body {
        Ok(Valid(start)) => start,
        Err(error) => return error.into_response(),
    };
    match app.connections().start_app(&start).await {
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
pub(super) async fn oauth_callback(
    State(app): State<AppState>,
    query: Result<Query<OAuthCallbackQuery>, QueryRejection>,
) -> Response {
    let query = query.map_or_default(|Query(q)| q);
    callback_page(&app, &query).await
}

/// The page the owner's browser lands on after a provider's consent screen.
pub(crate) async fn callback_page(app: &AppState, query: &OAuthCallbackQuery) -> Response {
    match app.connections().callback(app, query).await {
        Ok(id) => {
            app.notify_onboarding_changed().await;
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
pub(super) async fn flow(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such flow.");
    };
    match app.connections().flow(&id) {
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
pub(super) async fn mcp_probe(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<McpProbeRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let request = match body {
        Ok(Valid(request)) => request,
        Err(error) => return error.into_response(),
    };
    match app.connections().probe(&request).await {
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
pub(super) async fn mcp_add(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<McpAddRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let request = match body {
        Ok(Valid(request)) => request,
        Err(error) => return error.into_response(),
    };
    match app.connections().add_mcp(&app, &request).await {
        Ok(Added::Ready(view)) => {
            app.notify_onboarding_changed().await;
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
pub(super) async fn imap_connect(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ImapConnectRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let request = match body {
        Ok(Valid(request)) => request,
        Err(error) => return error.into_response(),
    };
    match app.connections().connect_imap(&app, &request).await {
        Ok(view) => {
            app.notify_onboarding_changed().await;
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
pub(super) async fn get_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    match app.connections().get_routing(&app, &connector).await {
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
pub(super) async fn put_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<ConnectorRoutingWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    let request = match body {
        Ok(Valid(request)) => request,
        Err(error) => return error.into_response(),
    };
    match app
        .connections()
        .put_routing(&app, &connector, &request)
        .await
    {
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
pub(super) async fn patch_routing(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<ConnectorRoutingPatch>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(connector)) = path else {
        return refusal(StatusCode::BAD_REQUEST, "Invalid connector slug.");
    };
    let request = match body {
        Ok(Valid(request)) => request,
        Err(error) => return error.into_response(),
    };
    match app
        .connections()
        .patch_routing(&app, &connector, &request)
        .await
    {
        Ok(view) => Json(view).into_response(),
        Err(error) => failure(&error),
    }
}

pub(super) fn failure(error: &ConnectionError) -> Response {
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
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            );
        }
        ConnectionError::Database(err) => {
            tracing::error!(error = %err, "a connections request failed");
            return refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            );
        }
    };
    refusal(status, &error.to_string())
}

pub(super) fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}
