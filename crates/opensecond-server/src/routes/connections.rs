//! `/api/connections` (ADR 0046): every connection in one list with the week's numbers, one
//! connection, its change and disconnect, its action ledger, and the live
//! `connection.changed` / `connection.removed` events. A signed-in device only.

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
    CONNECTION_CHANGED_EVENT, CONNECTION_REMOVED_EVENT, ConnectionActivityPage,
    ConnectionActivityQuery, ConnectionEvent, ConnectionPatch, ConnectionView, ConnectionsPage,
    ConnectionsQuery,
};
use opensecond_api::error::ErrorBody;
use opensecond_api::live::PING_INTERVAL_SECS;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::connections::ConnectionError;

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

/// One connection.
#[utoipa::path(
    get,
    path = "/api/connections/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "The connection's id (`chrome:3`, `github:work`)")),
    responses(
        (status = 200, description = "The connection", body = ConnectionView),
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
    match app.connections().get(&app, &id).await {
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
        (status = 204, description = "Disconnected"),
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
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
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
/// connection as it is now) when a connection's pause, label, Spaces or policies change, and
/// `connection.removed` when one is disconnected.
#[utoipa::path(
    get,
    path = "/api/connections/events",
    tag = "connections",
    security(("bearer" = [])),
    responses(
        (
            status = 200,
            description = "A text/event-stream of connection.changed and connection.removed events",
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
                            let name = if event.connection.is_some() {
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

fn failure(error: &ConnectionError) -> Response {
    let status = match error {
        ConnectionError::NotFound => StatusCode::NOT_FOUND,
        ConnectionError::Invalid(_) => StatusCode::BAD_REQUEST,
        ConnectionError::FixedCore(_) | ConnectionError::Conflict(_) => StatusCode::CONFLICT,
        ConnectionError::UnknownGroup(_) => StatusCode::UNPROCESSABLE_ENTITY,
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

fn refusal(status: StatusCode, error: &str) -> Response {
    (status, Json(ErrorBody::new(error))).into_response()
}
