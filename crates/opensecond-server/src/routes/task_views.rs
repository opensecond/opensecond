//! The Tasks list's filters and views: a filter's tasks with each value's count
//! (`POST /api/tasks/query`), typed words read as a filter (`POST /api/tasks/parse`), and the
//! views, built in and saved (`GET`/`POST /api/task-views`, `PATCH`/`DELETE
//! /api/task-views/{id}`).

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::task_filter::{
    NewTaskView, ParseRequest, ParsedFilter, TaskQueryAnswer, TaskQueryRequest, TaskView,
    TaskViewPatch, TaskViews,
};

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid, Viewer};
use crate::services::tasks::TaskError;

fn refusal(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(text))).into_response()
}

fn answer(error: TaskError) -> Response {
    match error {
        TaskError::Refused(text) => refusal(StatusCode::BAD_REQUEST, text),
        other @ TaskError::Db(_) => {
            tracing::error!(error = %other, "a task view route failed");
            ApiError::Internal.into_response()
        }
    }
}

fn view_id(path: Result<Path<String>, PathRejection>) -> Option<i64> {
    let Ok(Path(id)) = path else { return None };
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| id.parse::<i64>().ok())
        .flatten()
}

/// The tasks a filter keeps.
#[utoipa::path(
    post,
    path = "/api/tasks/query",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = TaskQueryRequest,
    responses(
        (status = 200, description = "The tasks kept, sorted, with each value's count", body = TaskQueryAnswer),
        (status = 400, description = "Not a query", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn query(
    State(app): State<AppState>,
    _viewer: Viewer,
    body: Result<Valid<TaskQueryRequest>, Invalid>,
) -> Response {
    let request = match body {
        Ok(Valid(request)) => request,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app.tasks().query(&request).await {
        Ok(found) => Json(found).into_response(),
        Err(error) => answer(error),
    }
}

/// Typed words read as a filter to offer, never applied on their own.
#[utoipa::path(
    post,
    path = "/api/tasks/parse",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = ParseRequest,
    responses(
        (status = 200, description = "The filter the words make, and the words left", body = ParsedFilter),
        (status = 400, description = "No text, or over 500 characters", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn parse(
    State(app): State<AppState>,
    _viewer: Viewer,
    body: Result<Valid<ParseRequest>, Invalid>,
) -> Response {
    let request = match body {
        Ok(Valid(request)) => request,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app
        .tasks()
        .parse(&request.text, request.quick, app.guard().judge())
        .await
    {
        Ok(parsed) => Json(parsed).into_response(),
        Err(error) => answer(error),
    }
}

/// The views, built in and saved, with their counts.
#[utoipa::path(
    get,
    path = "/api/task-views",
    tag = "tasks",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Every view with its count", body = TaskViews),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn list(State(app): State<AppState>, _viewer: Viewer) -> Response {
    match app.tasks().views().await {
        Ok(views) => Json(views).into_response(),
        Err(error) => answer(error),
    }
}

/// Saves a view.
#[utoipa::path(
    post,
    path = "/api/task-views",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = NewTaskView,
    responses(
        (status = 200, description = "The view saved", body = TaskView),
        (status = 400, description = "No name, or one over 80 characters", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    _device: SignedIn,
    body: Result<Valid<NewTaskView>, Invalid>,
) -> Response {
    let new = match body {
        Ok(Valid(new)) => new,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    if new.name.trim().is_empty() {
        return refusal(StatusCode::BAD_REQUEST, "give the view a name");
    }
    match app.tasks().save_view(&new).await {
        Ok(view) => Json(view).into_response(),
        Err(error) => answer(error),
    }
}

/// Changes a saved view: its name, filter, order, pin or place.
#[utoipa::path(
    patch,
    path = "/api/task-views/{id}",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The saved view's number")),
    request_body = TaskViewPatch,
    responses(
        (status = 200, description = "The view, changed", body = TaskView),
        (status = 400, description = "A blank name, or one over 80 characters", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "No such saved view (built-in views can't be changed)", body = ErrorBody),
    )
)]
pub(super) async fn change(
    State(app): State<AppState>,
    _device: SignedIn,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<TaskViewPatch>, Invalid>,
) -> Response {
    let Some(id) = view_id(path) else {
        return refusal(StatusCode::NOT_FOUND, "no such view");
    };
    let wanted = match body {
        Ok(Valid(wanted)) => wanted,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    if wanted.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
        return refusal(StatusCode::BAD_REQUEST, "a view's name can't be blank");
    }
    match app.tasks().change_view(id, &wanted).await {
        Ok(Some(view)) => Json(view).into_response(),
        Ok(None) => refusal(StatusCode::NOT_FOUND, "no such view"),
        Err(error) => answer(error),
    }
}

/// Drops a saved view.
#[utoipa::path(
    delete,
    path = "/api/task-views/{id}",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The saved view's number")),
    responses(
        (status = 200, description = "Dropped", body = OkReply),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "No such saved view", body = ErrorBody),
    )
)]
pub(super) async fn drop(
    State(app): State<AppState>,
    _device: SignedIn,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let Some(id) = view_id(path) else {
        return refusal(StatusCode::NOT_FOUND, "no such view");
    };
    match app.tasks().drop_view(id).await {
        Ok(true) => Json(OkReply::OK).into_response(),
        Ok(false) => refusal(StatusCode::NOT_FOUND, "no such view"),
        Err(error) => answer(error),
    }
}
