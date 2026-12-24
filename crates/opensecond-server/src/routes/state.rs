//! `GET /api/state?room=`: everything the app shows for a room, with an `ETag`.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use opensecond_api::error::ErrorBody;
use opensecond_api::headers;
use opensecond_api::live::RoomQuery;
use opensecond_core::http_encoding::{ContentEncoding, negotiate_encoding};
use opensecond_core::{ETag, RoomId};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{RoomParam, Viewer};
use crate::services::state::{StateError, slim};
use crate::services::state_version::{BuiltState, CacheLookup, FlightTicket, StateShape};

/// Every `/api/state` response must be revalidated so version bumps take effect immediately.
const CACHE_CONTROL: &str = "private, no-cache";

/// Whether a request asks for the slim state.
#[derive(Debug, Default, serde::Deserialize)]
pub(super) struct Shape {
    slim: Option<String>,
}

impl Shape {
    /// `slim=1`; anything else is the whole state, as it is without it.
    fn is_slim(&self) -> bool {
        self.slim.as_deref() == Some("1")
    }
}

/// The state of a room. Sent back in `If-None-Match`, its `ETag` gets 304 while it is unchanged.
#[utoipa::path(
    get,
    path = "/api/state",
    tag = "state",
    security(("bearer" = [])),
    params(
        RoomQuery,
        (
            "slim" = Option<String>, Query,
            description = "`1`: without what a phone reads elsewhere (findings, the assistant's \
                           task bodies) or words itself (age labels)"
        ),
        (
            "if-none-match" = Option<String>, Header,
            description = "The ETag of the state the client holds"
        ),
        // `opensecond_api::wire::LOOKING_HEADER`; the macro takes only a literal name, and a test
        // checks the two agree.
        (
            "x-opensecond-looking" = Option<String>, Header,
            description = "The room on screen in front of the person, while it is"
        ),
    ),
    responses(
        (
            status = 200,
            description = "The room's state",
            body = opensecond_api::state::State,
            headers(("etag" = String, description = "The state's fingerprint (a weak tag)"))
        ),
        (
            status = 304,
            description = "Unchanged since the ETag sent",
            headers(("etag" = String, description = "The state's fingerprint (a weak tag)"))
        ),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn state(
    State(app): State<AppState>,
    Viewer(viewer): Viewer,
    RoomParam(asked): RoomParam,
    shape: Result<Query<Shape>, QueryRejection>,
    request: HeaderMap,
) -> Result<Response, ApiError> {
    let versioner = app.state().versioner();
    let db_version = versioner.db_version().await.map_err(StateError::from)?;
    let global = versioner.global_epoch();
    let room = app
        .state()
        .resolve_cached(asked, global, db_version)
        .await?;
    if let Some(looking) = looking_at(&request) {
        let looked = if looking == RoomId::MAIN {
            RoomId::MAIN
        } else if Some(looking) == asked {
            room
        } else {
            app.state()
                .resolve_cached(Some(looking), global, db_version)
                .await?
        };
        app.presence().looking(looked);
    }

    let is_slim = shape.is_ok_and(|Query(shape)| shape.is_slim());
    let state_shape = StateShape {
        room,
        authed: viewer.is_some(),
        is_slim,
    };
    let pre_stamp = app.state().stamp_with_db(state_shape, db_version).await;
    let if_none_match = request
        .get(headers::IF_NONE_MATCH)
        .and_then(|held| held.to_str().ok());
    let encoding = negotiate_encoding(
        request
            .get(header::ACCEPT_ENCODING)
            .and_then(|value| value.to_str().ok()),
    );

    match versioner.check_cached(state_shape, pre_stamp, if_none_match) {
        CacheLookup::NotModified(tag) => return not_modified(&tag),
        CacheLookup::FreshBody(built) => return respond_with(&built, if_none_match, encoding),
        CacheLookup::Miss => {}
    }

    let leader = match versioner.enter_flight(state_shape, pre_stamp) {
        FlightTicket::Leader(leader) => Some(leader),
        FlightTicket::Follower(rx) => {
            if let Some(built) = versioner.wait_flight(rx).await {
                return respond_with(&built, if_none_match, encoding);
            }
            None
        }
    };

    let mut state = app.state().state_for_shape(room, viewer, is_slim).await?;
    if is_slim {
        slim(&mut state);
    }
    let body = Bytes::from(serde_json::to_vec(&state).map_err(ApiError::Encode)?);
    let tag = ETag::of(&body);
    let built = Arc::new(BuiltState::new(tag, body));
    let post_stamp = app.state().current_stamp(state_shape).await?;
    versioner.store_if_unchanged(state_shape, pre_stamp, post_stamp, Arc::clone(&built));
    if let Some(leader) = leader {
        leader.finish(Arc::clone(&built));
    }
    respond_with(&built, if_none_match, encoding)
}

fn respond_with(
    built: &BuiltState,
    if_none_match: Option<&str>,
    encoding: ContentEncoding,
) -> Result<Response, ApiError> {
    if if_none_match.is_some_and(|held| built.etag.matches_if_none_match(held)) {
        return not_modified(&built.etag);
    }
    let tag_header = HeaderValue::from_str(built.etag.as_str()).map_err(|_| ApiError::Internal)?;
    let (body, content_encoding) = match encoding {
        ContentEncoding::Zstd => match built.zstd_bytes() {
            Some(bytes) => (bytes, Some("zstd")),
            None => (built.body.clone(), None),
        },
        ContentEncoding::Gzip => match built.gzip_bytes() {
            Some(bytes) => (bytes, Some("gzip")),
            None => (built.body.clone(), None),
        },
        ContentEncoding::Identity => (built.body.clone(), None),
    };
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::CACHE_CONTROL, CACHE_CONTROL)
        .header(header::ETAG, tag_header)
        .header(header::VARY, "accept-encoding");
    if let Some(value) = content_encoding {
        builder = builder.header(header::CONTENT_ENCODING, value);
    }
    builder
        .body(Body::from(body))
        .map_err(|_| ApiError::Internal)
}

fn not_modified(tag: &ETag) -> Result<Response, ApiError> {
    let tag_header = HeaderValue::from_str(tag.as_str()).map_err(|_| ApiError::Internal)?;
    Response::builder()
        .status(StatusCode::NOT_MODIFIED)
        .header(header::CACHE_CONTROL, CACHE_CONTROL)
        .header(header::ETAG, tag_header)
        .body(Body::empty())
        .map_err(|_| ApiError::Internal)
}

/// The room the [`headers::LOOKING`] header names, when it names one.
fn looking_at(request: &HeaderMap) -> Option<RoomId> {
    request
        .get(headers::LOOKING)?
        .to_str()
        .ok()?
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|room| *room > 0)
        .map(RoomId::new)
}
