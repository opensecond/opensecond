//! `GET /api/sync`: 1-RTT cursor-based delta sync envelope with weak `ETag` / `304 Not Modified`.

use axum::Json;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::sync::{SyncQuery, SyncResponse};
use opensecond_core::RoomId;
use opensecond_core::http_encoding::{ContentEncoding, negotiate_encoding};
use opensecond_core::sync::{clamp_sync_limit, normalize_room_list};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::DeviceSessionOnly;
use crate::services::sync::{SyncBuildOutcome, SyncRequest, SyncServiceError};

const CACHE_CONTROL: &str = "private, no-cache";
const VARY_VALUE: &str = "accept-encoding, x-opensecond-zstd-dict";

/// Returns a bootstrap snapshot (`since=0` or omitted), incremental delta page, or full-reset
/// envelope (`reset: true`) when `since` fell behind retention or moved ahead of server head.
///
/// Rejects MCP runner/agent execution tokens fail-closed (`403`) and unauthenticated calls (`401`)
/// in both auth modes.
#[utoipa::path(
    get,
    path = "/api/sync",
    tag = "state",
    security(("bearer" = [])),
    params(SyncQuery),
    responses(
        (
            status = 200,
            description = "Bootstrap, delta, or reset sync envelope",
            body = SyncResponse,
            headers(
                ("etag" = String, description = "Weak sync ETag for conditional requests"),
                ("x-opensecond-zstd-dict" = Option<String>, description = "Static Zstd dictionary version used when negotiated")
            )
        ),
        (
            status = 304,
            description = "Unchanged since the supplied weak ETag",
            headers(("etag" = String, description = "Weak sync ETag for conditional requests"))
        ),
        (
            status = 400,
            description = "Invalid rooms list, zero limit, or malformed asAgent parameter",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device session",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Execution token rejected or requested scope denied",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn sync(
    State(app): State<AppState>,
    _device: DeviceSessionOnly,
    headers: HeaderMap,
    query: Result<Query<SyncQuery>, QueryRejection>,
) -> Response {
    let Ok(Query(params)) = query else {
        return bad_request("Invalid sync query parameters.");
    };
    if params.limit == Some(0) {
        return bad_request("limit must be at least 1.");
    }
    let requested_rooms = match parse_rooms_csv(params.rooms.as_deref()) {
        Ok(rooms) => rooms,
        Err(msg) => return bad_request(msg),
    };
    let since = params.since.unwrap_or(0);
    let limit = clamp_sync_limit(params.limit);
    let access_scope = match app
        .sync()
        .resolve_access_scope(params.as_agent.as_deref(), &requested_rooms)
        .await
    {
        Ok(scope) => scope,
        Err(SyncServiceError::InvalidAgent(msg)) => return bad_request(msg),
        Err(SyncServiceError::Denied(msg)) => return forbidden(msg),
        Err(SyncServiceError::Database(err)) => {
            tracing::error!(error = %err, "sync scope resolution failed");
            return ApiError::Internal.into_response();
        }
    };
    let if_none_match = headers
        .get(opensecond_api::headers::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok());
    let encoding = negotiate_encoding(
        headers
            .get(header::ACCEPT_ENCODING)
            .and_then(|v| v.to_str().ok()),
    );
    let dict_v1_requested = crate::services::sync_dict::requests_dict_v1(
        headers
            .get(opensecond_api::headers::OPENSECOND_ZSTD_DICT)
            .and_then(|v| v.to_str().ok()),
    );
    let include_summaries = params.include_summaries.unwrap_or(false);
    match Box::pin(app.sync().build_sync(SyncRequest {
        since,
        requested_rooms,
        limit,
        if_none_match,
        access_scope: &access_scope,
        rooms_limit: params.rooms_limit,
        messages_per_room: params.messages_per_room,
        include_summaries,
    }))
    .await
    {
        Ok(SyncBuildOutcome::NotModified { etag }) => {
            let mut builder = Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::CACHE_CONTROL, CACHE_CONTROL)
                .header(header::VARY, VARY_VALUE);
            if let Ok(tag) = HeaderValue::from_str(&etag) {
                builder = builder.header(header::ETAG, tag);
            }
            builder
                .body(axum::body::Body::empty())
                .unwrap_or_else(|_| ApiError::Internal.into_response())
        }
        Ok(SyncBuildOutcome::Envelope { cached }) => {
            encode_sync_envelope(&cached, encoding, dict_v1_requested)
        }
        Err(SyncServiceError::InvalidAgent(msg)) => bad_request(msg),
        Err(SyncServiceError::Denied(msg)) => forbidden(msg),
        Err(SyncServiceError::Database(err)) => {
            tracing::error!(error = %err, "building sync envelope failed");
            ApiError::Internal.into_response()
        }
    }
}

fn encode_sync_envelope(
    cached: &crate::services::sync::CachedSyncBody,
    encoding: ContentEncoding,
    dict_v1_requested: bool,
) -> Response {
    let (body, content_encoding, used_dict) = match encoding {
        ContentEncoding::Zstd if dict_v1_requested => match cached.zstd_dict_v1_bytes() {
            Some(bytes) => (
                bytes,
                Some("zstd"),
                Some(opensecond_api::headers::OPENSECOND_ZSTD_DICT_V1),
            ),
            None => match cached.zstd_bytes() {
                Some(bytes) => (bytes, Some("zstd"), None),
                None => (cached.body.clone(), None, None),
            },
        },
        ContentEncoding::Zstd => match cached.zstd_bytes() {
            Some(bytes) => (bytes, Some("zstd"), None),
            None => (cached.body.clone(), None, None),
        },
        ContentEncoding::Gzip => match cached.gzip_bytes() {
            Some(bytes) => (bytes, Some("gzip"), None),
            None => (cached.body.clone(), None, None),
        },
        ContentEncoding::Identity => (cached.body.clone(), None, None),
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, CACHE_CONTROL)
        .header(header::VARY, VARY_VALUE);
    if let Ok(tag) = HeaderValue::from_str(&cached.etag) {
        builder = builder.header(header::ETAG, tag);
    }
    if let Some(value) = content_encoding {
        builder = builder.header(header::CONTENT_ENCODING, value);
    }
    if let Some(dict_ver) = used_dict {
        builder = builder.header(opensecond_api::headers::OPENSECOND_ZSTD_DICT, dict_ver);
    }
    builder
        .body(axum::body::Body::from(body))
        .unwrap_or_else(|_| ApiError::Internal.into_response())
}

fn parse_rooms_csv(raw: Option<&str>) -> Result<Vec<RoomId>, String> {
    let Some(csv) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let mut parsed = Vec::new();
    for part in csv.split(',') {
        let token = part.trim();
        if token.is_empty() {
            return Err("rooms contains an empty entry.".to_owned());
        }
        let id = token
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("invalid room id '{token}' in rooms parameter."))?;
        parsed.push(RoomId::new(id));
    }
    Ok(normalize_room_list(&parsed))
}

fn bad_request(message: impl Into<String>) -> Response {
    (StatusCode::BAD_REQUEST, Json(ErrorBody::new(message))).into_response()
}

fn forbidden(message: impl Into<String>) -> Response {
    (StatusCode::FORBIDDEN, Json(ErrorBody::new(message))).into_response()
}
