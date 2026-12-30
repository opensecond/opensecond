//! The Goals Compass's routes: the Compass (`GET /api/goals/compass`), a goal's links
//! (`GET`, `POST`, `PUT`, `DELETE /api/goals/{id}/links`), its deadline and snooze
//! (`PATCH /api/goals/{id}`) and a drift nudge's snooze (`POST /api/goals/{id}/nudge/snooze`).
//! Reading needs what the state needs; a change needs a signed-in device. Every change is
//! announced as a `goals` event on `GET /api/live`.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::goals::{
    GoalCompass, GoalLinkKind, GoalLinkWrite, GoalLinks, GoalLinksPut, GoalPatch, SnoozeNudge,
};
use opensecond_api::tasks::Goal;
use serde::de::DeserializeOwned;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Viewer};
use crate::services::tasks::TaskError;

/// A refusal ready to send: boxed, as a route's helpers hand it back whole.
type Refusal = Box<Response>;

/// The refusal of a goal that doesn't exist.
const NO_SUCH_GOAL: &str = "no such goal";

/// A refusal: `{ error }` with its status.
fn refusal(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(text))).into_response()
}

/// A task error as these routes answer it: a rule's refusal is 400 with its words, a fault is
/// logged and 500.
fn answer(error: TaskError) -> Response {
    match error {
        TaskError::Refused(text) => refusal(StatusCode::BAD_REQUEST, text),
        other @ TaskError::Db(_) => {
            tracing::error!(error = %other, "a goal route failed");
            ApiError::Internal.into_response()
        }
    }
}

/// The goal from the path, when there is such a goal; else the answer to give.
async fn goal(app: &AppState, path: Result<Path<i64>, PathRejection>) -> Result<i64, Refusal> {
    let Ok(Path(id)) = path else {
        return Err(Box::new(refusal(StatusCode::NOT_FOUND, NO_SUCH_GOAL)));
    };
    match app.tasks().has_goal(id).await {
        Ok(true) => Ok(id),
        Ok(false) => Err(Box::new(refusal(StatusCode::NOT_FOUND, NO_SUCH_GOAL))),
        Err(error) => Err(Box::new(answer(error))),
    }
}

/// A signed-in device, as a change needs one in either mode.
fn acting(device: Result<SignedIn, ApiError>) -> Result<(), Refusal> {
    SignedIn::acting(device)
        .map(|_| ())
        .map_err(|error| Box::new(error.into_response()))
}

/// The body read as `T`; a missing or empty body reads as its default when `empty` is given.
fn body<T: DeserializeOwned>(
    body: Result<JsonBody, Invalid>,
    empty: Option<T>,
) -> Result<T, Refusal> {
    match body {
        Ok(JsonBody(value)) => serde_json::from_value(value)
            .map_err(|error| Box::new(refusal(StatusCode::BAD_REQUEST, error.to_string()))),
        Err(invalid) => empty.ok_or_else(|| Box::new(ApiError::from(invalid).into_response())),
    }
}

/// The owner's goals, ranked, each with its links (Spaces, Channels, task subtrees), its
/// momentum over the last 8 weeks (every task done that serves it: tagged with it, or in a
/// linked Space, Channel or subtree), its open tasks and nearest deadline, and the drift
/// nudges in front of the owner now (a top goal, or one due soon, with no step this week while
/// work went elsewhere; a snoozed goal raises none until its snooze passes).
#[utoipa::path(
    get,
    path = "/api/goals/compass",
    tag = "goals",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The Goals Compass", body = GoalCompass),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn compass(State(app): State<AppState>, _viewer: Viewer) -> Response {
    match app.tasks().compass().await {
        Ok(compass) => Json(compass).into_response(),
        Err(error) => answer(error),
    }
}

/// A goal's links, with what each points at by name.
#[utoipa::path(
    get,
    path = "/api/goals/{id}/links",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id")),
    responses(
        (status = 200, description = "Its links", body = GoalLinks),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn links(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    match app.tasks().goal_links(id).await {
        Ok(links) => Json(links).into_response(),
        Err(error) => answer(error),
    }
}

/// Links a goal to a Space, a Channel or a task (with every task under it): their finished
/// work counts toward it from now on. Linking twice is one link.
#[utoipa::path(
    post,
    path = "/api/goals/{id}/links",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id")),
    request_body = GoalLinkWrite,
    responses(
        (status = 200, description = "Its links now", body = GoalLinks),
        (status = 400, description = "A kind it doesn't take, or a target that isn't there", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn link(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    request: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(answer) = acting(device) {
        return *answer;
    }
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    let write: GoalLinkWrite = match body(request, None) {
        Ok(write) => write,
        Err(answer) => return *answer,
    };
    match app.tasks().link_goal(id, &write).await {
        Ok(links) => Json(links).into_response(),
        Err(error) => answer(error),
    }
}

/// Replaces a goal's links with the list given (empty: none). Nothing changes when one of
/// them isn't there.
#[utoipa::path(
    put,
    path = "/api/goals/{id}/links",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id")),
    request_body = GoalLinksPut,
    responses(
        (status = 200, description = "Its links now", body = GoalLinks),
        (status = 400, description = "A kind it doesn't take, or a target that isn't there", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn set_links(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    request: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(answer) = acting(device) {
        return *answer;
    }
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    let put: GoalLinksPut = match body(request, None) {
        Ok(put) => put,
        Err(answer) => return *answer,
    };
    match app.tasks().set_goal_links(id, &put.links).await {
        Ok(links) => Json(links).into_response(),
        Err(error) => answer(error),
    }
}

/// `DELETE /api/goals/{id}/links`'s query: the link to remove (or give it as the body).
#[derive(Debug, Clone, Default, serde::Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct LinkQuery {
    /// `space`, `channel` or `task`.
    #[serde(default, rename = "targetKind")]
    target_kind: Option<String>,
    /// The Space's, Channel's or task's id.
    #[serde(default, rename = "targetId")]
    target_id: Option<String>,
}

/// Unlinks a goal from a Space, a Channel or a task, named by the query (`targetKind`,
/// `targetId`) or the body (`{ targetKind, targetId }`). Unlinking what wasn't linked changes
/// nothing.
#[utoipa::path(
    delete,
    path = "/api/goals/{id}/links",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id"), LinkQuery),
    request_body(content = Option<GoalLinkWrite>, description = "The link, when the query doesn't name it"),
    responses(
        (status = 200, description = "Its links now", body = GoalLinks),
        (status = 400, description = "No link named, or a kind it doesn't take", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn unlink(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<LinkQuery>, QueryRejection>,
    request: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(answer) = acting(device) {
        return *answer;
    }
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    let query = query.map_or_else(|_| LinkQuery::default(), |Query(q)| q);
    let write = match (query.target_kind, query.target_id) {
        (Some(kind), Some(target)) => GoalLinkWrite {
            target_kind: GoalLinkKind::from(kind.as_str()),
            target_id: target,
        },
        _ => match body::<GoalLinkWrite>(request, None) {
            Ok(write) => write,
            Err(_) => {
                return refusal(
                    StatusCode::BAD_REQUEST,
                    "say which link: ?targetKind=&targetId= or { targetKind, targetId }",
                );
            }
        },
    };
    match app.tasks().unlink_goal(id, &write).await {
        Ok(links) => Json(links).into_response(),
        Err(error) => answer(error),
    }
}

/// Changes a goal: its title, why, rank, label, deadline, or when its drift nudges come back
/// (`null` clears an optional one).
#[utoipa::path(
    patch,
    path = "/api/goals/{id}",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id")),
    request_body = GoalPatch,
    responses(
        (status = 200, description = "The goal now", body = Goal),
        (status = 400, description = "A day or a time it can't read", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn patch(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    request: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(answer) = acting(device) {
        return *answer;
    }
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    let change: GoalPatch = match body(request, None) {
        Ok(change) => change,
        Err(answer) => return *answer,
    };
    match app.tasks().patch_goal(id, &change).await {
        Ok(goal) => Json(goal).into_response(),
        Err(error) => answer(error),
    }
}

/// Snoozes a goal's drift nudges until a day or an instant (left out: a week from now).
#[utoipa::path(
    post,
    path = "/api/goals/{id}/nudge/snooze",
    tag = "goals",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The goal's id")),
    request_body(content = Option<SnoozeNudge>, description = "Until when; no body: a week"),
    responses(
        (status = 200, description = "The goal, with its `nudgeSnoozedUntil`", body = Goal),
        (status = 400, description = "A time it can't read", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such goal", body = ErrorBody),
    )
)]
pub(super) async fn snooze(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    request: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(answer) = acting(device) {
        return *answer;
    }
    let id = match goal(&app, path).await {
        Ok(id) => id,
        Err(answer) => return *answer,
    };
    let snooze: SnoozeNudge = match body(request, Some(SnoozeNudge::default())) {
        Ok(snooze) => snooze,
        Err(answer) => return *answer,
    };
    match app.tasks().snooze_nudge(id, snooze.until.as_deref()).await {
        Ok(goal) => Json(goal).into_response(),
        Err(error) => answer(error),
    }
}
