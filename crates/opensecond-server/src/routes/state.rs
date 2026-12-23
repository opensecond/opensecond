//! `GET /api/state?room=`: everything the app shows for a room, with an `ETag`.

use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::Response;
use opensecond_api::error::ErrorBody;
use opensecond_api::headers;
use opensecond_api::live::RoomQuery;
use opensecond_core::{ETag, RoomId};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{RoomParam, Viewer};
use crate::services::state::slim;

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
    if let Some(looking) = looking_at(&request) {
        app.presence()
            .looking(app.state().resolve(Some(looking)).await?);
    }
    let room = app.state().resolve(asked).await?;
    let is_slim = shape.is_ok_and(|Query(shape)| shape.is_slim());
    let mut state = app.state().state_for_shape(room, viewer, is_slim).await?;
    if is_slim {
        slim(&mut state);
    }
    let body = serde_json::to_vec(&state).map_err(ApiError::Encode)?;
    let tag = ETag::of(&body);
    let tag_header = HeaderValue::from_str(tag.as_str()).map_err(|_| ApiError::Internal)?;

    let unchanged = request
        .get(headers::IF_NONE_MATCH)
        .and_then(|held| held.to_str().ok())
        .is_some_and(|held| tag.matches_if_none_match(held));
    let mut response = if unchanged {
        Response::builder()
            .status(StatusCode::NOT_MODIFIED)
            .body(Body::empty())
    } else {
        Response::builder()
            .status(StatusCode::OK)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
    }
    .map_err(|_| ApiError::Internal)?;
    response.headers_mut().insert(header::ETAG, tag_header);
    Ok(response)
}

/// The room the [`headers::LOOKING`] header names (or its pre-rename spelling), when it names
/// one.
fn looking_at(request: &HeaderMap) -> Option<RoomId> {
    opensecond_api::wire::read_either(opensecond_api::wire::LOOKING_HEADERS, |name| {
        request.get(name)
    })?
    .to_str()
    .ok()?
    .trim()
    .parse::<i64>()
    .ok()
    .filter(|room| *room > 0)
    .map(RoomId::new)
}
