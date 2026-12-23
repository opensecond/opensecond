//! Browse (ADR 0046): `/api/connections/catalog` (everything the owner can connect, by
//! category and intent, with its status in a Space), `/api/connections/requests` ("Requested
//! by you") and `/api/connections/suggestions` (ranked from the Space's ledger, with "Try
//! asking" prompts). A signed-in device only.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::connection_catalog::{
    CatalogPage, CatalogQuery, ConnectorRequestView, ConnectorRequestWrite, ConnectorRequestsPage,
    SuggestionsPage, SuggestionsQuery,
};
use opensecond_api::error::ErrorBody;

use super::{failure, internal_error, parse_valid_body, refusal};
use crate::ConnectionsPluginState;
use crate::service::ConnectionError;

/// The Browse catalog: the connector library's apps, well-known remote MCP servers, and the
/// AI accounts and devices, each with its sign-in, action groups (and the policies they start
/// at), "Try asking" prompts and whether it is connected in the Space. `category` keeps one
/// category; `q` keeps the entries every word of it matches (by name, tags, what they can do
/// or the prompts), best match first.
#[utoipa::path(
    get,
    path = "/api/connections/catalog",
    tag = "connections",
    security(("bearer" = [])),
    params(CatalogQuery),
    responses(
        (status = 200, description = "The catalog, its categories with their counts, and the status in the Space", body = CatalogPage),
        (status = 400, description = "An unknown category or Space, or a parameter it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn catalog(
    State(state): State<ConnectionsPluginState>,
    query: Result<Query<CatalogQuery>, QueryRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("connections plugin route called before service binding");
        return internal_error();
    };
    let Ok(Query(query)) = query else {
        return failure(&ConnectionError::Invalid(
            "category is a category id, q is text and space is a Space id.".to_owned(),
        ));
    };
    match service.catalog(&query).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// The connectors suggested for a Space, best first, each with why (calls refused there for
/// want of it, the kind of work the Space does, what it works with, its Channels); and "Try
/// asking" prompts for the connections usable from the Space.
#[utoipa::path(
    get,
    path = "/api/connections/suggestions",
    tag = "connections",
    security(("bearer" = [])),
    params(SuggestionsQuery),
    responses(
        (status = 200, description = "The suggestions and prompts", body = SuggestionsPage),
        (status = 400, description = "An unknown Space, or a parameter it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn suggestions(
    State(state): State<ConnectionsPluginState>,
    query: Result<Query<SuggestionsQuery>, QueryRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("connections plugin route called before service binding");
        return internal_error();
    };
    let Ok(Query(query)) = query else {
        return failure(&ConnectionError::Invalid("space is a Space id.".to_owned()));
    };
    match service.suggestions(query.space).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// Requested apps and MCP servers ("Requested by you"), newest first.
#[utoipa::path(
    get,
    path = "/api/connections/requests",
    tag = "connections",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every request, newest first", body = ConnectorRequestsPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn requests(State(state): State<ConnectionsPluginState>) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("connections plugin route called before service binding");
        return internal_error();
    };
    match service.requests().await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// Asks for an app or MCP server that isn't in the catalog yet.
#[utoipa::path(
    post,
    path = "/api/connections/requests",
    tag = "connections",
    security(("bearer" = [])),
    request_body = ConnectorRequestWrite,
    responses(
        (status = 201, description = "Requested", body = ConnectorRequestView),
        (status = 400, description = "No name, an address that isn't https://, or an unknown category", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(crate) async fn request(
    State(state): State<ConnectionsPluginState>,
    raw: Result<axum::body::Bytes, axum::extract::rejection::BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("connections plugin route called before service binding");
        return internal_error();
    };
    let write = match parse_valid_body(raw) {
        Ok(v) => v,
        Err(response) => return *response,
    };
    match service.add_request(&write).await {
        Ok(made) => (StatusCode::CREATED, Json(made)).into_response(),
        Err(error) => failure(&error),
    }
}

/// Withdraws a request.
#[utoipa::path(
    delete,
    path = "/api/connections/requests/{id}",
    tag = "connections",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The request's id")),
    responses(
        (status = 204, description = "Withdrawn"),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such request", body = ErrorBody),
    )
)]
pub(crate) async fn withdraw(
    State(state): State<ConnectionsPluginState>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("connections plugin route called before service binding");
        return internal_error();
    };
    let Ok(Path(id)) = path else {
        return refusal(StatusCode::NOT_FOUND, "No such request.");
    };
    match service.delete_request(id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(ConnectionError::NotFound) => refusal(StatusCode::NOT_FOUND, "No such request."),
        Err(error) => failure(&error),
    }
}
