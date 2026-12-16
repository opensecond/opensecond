//! The tasks' routes: any task by key or words (`GET /api/tasks`), one with its page
//! (`GET /api/tasks/{id}`), the person's rename of it (`PATCH /api/tasks/{id}`), their reply on
//! it (`POST /api/tasks/{id}/message`), a job a
//! program on this machine hands the assistant (`POST /api/tasks`), a program's own ask on a task
//! (`POST /api/tasks/{id}/ask`, `GET /api/tasks/{id}/answers`, `POST /api/tasks/{id}/ask/withdraw`),
//! what a task produced (`GET /api/artifacts/{id}`, `/thumb`) and the Scheduled page
//! (`GET /api/scheduled`).

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::AskId;
use opensecond_api::scheduled::ScheduledPage;
use opensecond_api::task_ask::{
    ProgramAskReply, ProgramAskRequest, TaskAnswer, TaskAnswers, WithdrawAskReply,
    WithdrawAskRequest,
};
use opensecond_api::task_message::{TaskMessageReply, TaskMessageRequest};
use opensecond_api::task_page::TaskPage;
use opensecond_api::task_rename::RenameTask;
use opensecond_api::task_search::FoundTasks;
use opensecond_api::tasks::{Issue, NewTaskReply, NewTaskRequest};
use opensecond_core::RoomId;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{ArtifactId, TaskId, Who};
use serde_json::Value;

use super::uploads::{empty, send};
use crate::app::AppState;
use crate::convert::timestamp_to_api;
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid, Viewer, carries_program_key};
use crate::services::tasks::{AskInput, MessageFile, TaskError, TasksQuery};
use crate::services::uploads::Served;

/// The longest reply on a task's page, in characters (a task's brief's limit).
const MESSAGE_MAX: usize = opensecond_core::task::BODY_MAX;

/// The most files a reply on a task's page takes.
const MESSAGE_FILES_MAX: usize = 20;

/// The refusal of a program route without the program key.
const PROGRAMS_USE_THE_KEY: &str = "programs use the key";

/// The refusal of a task that doesn't exist.
const NO_SUCH_TASK: &str = "no such task";

/// A refusal: `{ error }` with its status.
fn refusal(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(text))).into_response()
}

/// A task error as these routes answer it: a rule's refusal is 400 with its words, a fault is
/// logged and 500.
fn answer(error: TaskError) -> Response {
    match error {
        TaskError::Refused(text) => refusal(StatusCode::BAD_REQUEST, text),
        other => {
            tracing::error!(error = %other, "a task route failed");
            ApiError::Internal.into_response()
        }
    }
}

/// A task's number from the path: digits only.
fn task_id(path: Result<Path<String>, PathRejection>) -> Option<TaskId> {
    let Ok(Path(id)) = path else { return None };
    (!id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
        .then(|| id.parse::<i64>().ok())
        .flatten()
        .map(TaskId::new)
}

/// Any task, done and canceled ones too: by key (`q=` a key or its number) or words of its
/// title and description, then the newest; filtered by Space (`spaceId`), Channel
/// (`channelId`), statuses and owner, and by the legacy project (`none`: no project) and area;
/// `closed=1` only done and canceled ones, `archived=1` only canceled ones.
#[utoipa::path(
    get,
    path = "/api/tasks",
    tag = "tasks",
    security(("bearer" = [])),
    params(TasksQuery),
    responses(
        (status = 200, description = "The tasks found, at most `limit` (50; 200 at most)", body = FoundTasks),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    _viewer: Viewer,
    query: Result<Query<TasksQuery>, QueryRejection>,
) -> Response {
    let query = query.map_or_default(|Query(query)| query);
    match app.tasks().search(&query).await {
        Ok(tasks) => Json(FoundTasks { tasks }).into_response(),
        Err(error) => answer(error),
    }
}

/// A program on this machine hands the assistant a job the person asked it for: a task of the
/// assistant's with its brief, the person's request. Only with the server's program key as the
/// bearer, never a device's session.
#[utoipa::path(
    post,
    path = "/api/tasks",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = NewTaskRequest,
    responses(
        (status = 200, description = "The task made", body = NewTaskReply),
        (
            status = 400,
            description = "No title or no body, or a Space, Channel or parent task that isn't there",
            body = ErrorBody
        ),
        (status = 401, description = "Not the program key", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    headers: HeaderMap,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if !carries_program_key(&headers, &app) {
        return refusal(StatusCode::UNAUTHORIZED, PROGRAMS_USE_THE_KEY);
    }
    let request: NewTaskRequest = match body {
        Ok(JsonBody(value)) => {
            let text = |key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
            let id = |key: &str| {
                value.get(key).and_then(|v| {
                    v.as_i64()
                        .or_else(|| v.as_str().and_then(|t| t.trim().parse().ok()))
                })
            };
            NewTaskRequest {
                title: text("title"),
                body: text("body"),
                from: text("from"),
                space_id: id("spaceId"),
                channel_id: id("channelId").map(opensecond_api::ids::RoomId::new),
                parent_id: id("parentId").map(opensecond_api::ids::TaskId::new),
            }
        }
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app.tasks().from_program(&request).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => answer(error),
    }
}

/// A program on this machine puts its own ask on a task: the decision card the person sees
/// under Needs you, its text fixed by the program, as the assistant's `task_ask` puts one up
/// (the task waits). With `alert`, the person's phone is alerted too, in the task's room: the
/// ask's action line as the title, the question as the text. Only with the server's program
/// key as the bearer, never a device's session.
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/ask",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    request_body = ProgramAskRequest,
    responses(
        (status = 200, description = "The ask is up", body = ProgramAskReply),
        (
            status = 400,
            description = "A rule refused it: no question or no answers, a field over its \
                limit, an unknown kind, more than four answers or two the same, or a day that \
                isn't `YYYY-MM-DD`",
            body = ErrorBody
        ),
        (status = 401, description = "Not the program key", body = ErrorBody),
        (status = 404, description = "No such task", body = ErrorBody),
    )
)]
pub(super) async fn ask(
    State(app): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<ProgramAskRequest>, Invalid>,
) -> Response {
    if !carries_program_key(&headers, &app) {
        return refusal(StatusCode::UNAUTHORIZED, PROGRAMS_USE_THE_KEY);
    }
    let Some(id) = task_id(path) else {
        return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK);
    };
    let request = match body {
        Ok(Valid(request)) => request,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app.tasks().issue(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK),
        Err(error) => return answer(error),
    }
    let input = AskInput {
        question: request.question.clone(),
        options: request.options.into_iter().map(OptionIn::Plain).collect(),
        action: request.action,
        context: request.context,
        kind: request.kind.map(|kind| kind.as_str().to_owned()),
        brief: request.brief,
        same: request.same,
        decide_by: request.decide_by,
        ..AskInput::default()
    };
    // The card is the program's fixed text: it goes up as the assistant's, unguarded.
    let (asked, ask) = match app.tasks().ask_with_id(id, input, Who::Assistant).await {
        Ok(asked) => asked,
        Err(error) => return answer(error),
    };
    let alerted = if request.alert {
        let title = asked.action.as_deref().unwrap_or(&request.question);
        alert(&app, id, title, &request.question).await
    } else {
        false
    };
    Json(ProgramAskReply {
        ok: true,
        ask: AskId::new(ask.get()),
        alerted,
    })
    .into_response()
}

/// Alerts the person's phone about the task `id`, in its room (Main for a family member's
/// room, which is never the owner's alert's): whether push is set up.
async fn alert(app: &AppState, id: TaskId, title: &str, detail: &str) -> bool {
    let room = match app.tasks().alert_room(id).await {
        Ok(room) => room,
        Err(error) => {
            tracing::warn!(%error, task = id.get(), "the ask's room wasn't read: Main is alerted");
            RoomId::MAIN
        }
    };
    let room = match app.family().store().person_of(room).await {
        Ok(None) => room,
        Ok(Some(_)) => RoomId::MAIN,
        Err(error) => {
            tracing::warn!(%error, "the room's person wasn't read: Main is alerted");
            RoomId::MAIN
        }
    };
    let ready = app.talk().alert(room, title, detail).await;
    if let Err(error) = app
        .activity()
        .note(format!("Alerted the owner: {title}"))
        .await
    {
        tracing::warn!(%error, "the alert wasn't logged");
    }
    ready
}

/// The person's answers to a task's latest ask, oldest first, with where the task is now: what
/// a program that put the ask reads back. Only with the server's program key as the bearer.
#[utoipa::path(
    get,
    path = "/api/tasks/{id}/answers",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    responses(
        (status = 200, description = "The latest ask and its answers", body = TaskAnswers),
        (status = 401, description = "Not the program key", body = ErrorBody),
        (status = 404, description = "No such task", body = ErrorBody),
    )
)]
pub(super) async fn answers(
    State(app): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    if !carries_program_key(&headers, &app) {
        return refusal(StatusCode::UNAUTHORIZED, PROGRAMS_USE_THE_KEY);
    }
    let Some(id) = task_id(path) else {
        return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK);
    };
    let task = match app.tasks().issue(id).await {
        Ok(Some(task)) => task,
        Ok(None) => return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK),
        Err(error) => return answer(error),
    };
    let tasks = app.tasks();
    let ask = match tasks.last_ask(id).await {
        Ok(ask) => ask,
        Err(error) => return answer(error),
    };
    let answers = match ask {
        Some(ask) => match tasks.answers_to(id, ask).await {
            Ok(lines) => lines
                .into_iter()
                .map(|line| TaskAnswer {
                    at: timestamp_to_api(line.at),
                    text: line.text,
                })
                .collect(),
            Err(error) => return answer(error),
        },
        None => Vec::new(),
    };
    Json(TaskAnswers {
        ask: ask.map(|ask| AskId::new(ask.get())),
        status: task.status,
        answers,
    })
    .into_response()
}

/// A program takes a task's open ask down without an answer, when it settled the decision some
/// other way: the task goes back to work as an answer would carry it on, off Needs you, and
/// its history says `Ask withdrawn` with the note. Only with the server's program key.
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/ask/withdraw",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    request_body = WithdrawAskRequest,
    responses(
        (
            status = 200,
            description = "Withdrawn, or nothing to withdraw (`withdrawn: false`)",
            body = WithdrawAskReply
        ),
        (status = 400, description = "A note over 2000 characters", body = ErrorBody),
        (status = 401, description = "Not the program key", body = ErrorBody),
        (status = 404, description = "No such task", body = ErrorBody),
    )
)]
pub(super) async fn withdraw(
    State(app): State<AppState>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    body: Result<Valid<WithdrawAskRequest>, Invalid>,
) -> Response {
    if !carries_program_key(&headers, &app) {
        return refusal(StatusCode::UNAUTHORIZED, PROGRAMS_USE_THE_KEY);
    }
    let Some(id) = task_id(path) else {
        return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK);
    };
    let request = match body {
        Ok(Valid(request)) => request,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    match app.tasks().issue(id).await {
        Ok(Some(_)) => {}
        Ok(None) => return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK),
        Err(error) => return answer(error),
    }
    match app.tasks().withdraw_ask(id, request.note.as_deref()).await {
        Ok(withdrawn) => Json(WithdrawAskReply {
            ok: true,
            withdrawn,
        })
        .into_response(),
        Err(error) => answer(error),
    }
}

/// One task with everything its page shows: its history, subtasks, findings, links and runs.
#[utoipa::path(
    get,
    path = "/api/tasks/{id}",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    responses(
        (status = 200, description = "The task", body = TaskPage),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such task", body = ErrorBody),
    )
)]
pub(super) async fn detail(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<String>, PathRejection>,
) -> Response {
    let Some(id) = task_id(path) else {
        return ApiError::NotFound.into_response();
    };
    match app.tasks().detail(id).await {
        Ok(Some(detail)) => Json(detail).into_response(),
        Ok(None) => refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK),
        Err(error) => answer(error),
    }
}

/// The person renames a task (its history says `Renamed: <old> → <new>`), or moves it and
/// every task under it to another Space or Channel.
#[utoipa::path(
    patch,
    path = "/api/tasks/{id}",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    request_body = RenameTask,
    responses(
        (status = 200, description = "The task, changed", body = Issue),
        (
            status = 400,
            description = "Nothing to change, a blank title or one over 200 characters, or a \
                Space or Channel that isn't there",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: a rename acts on the task, so it needs one in \
                either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such task", body = ErrorBody),
    )
)]
pub(super) async fn rename(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    // A rename acts on the owner's task: report mode's pass without a session reads, never acts.
    if let Err(error) = device {
        return match error {
            ApiError::DeviceRequired => ApiError::SignInRequired,
            other => other,
        }
        .into_response();
    }
    let Some(id) = task_id(path) else {
        return refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK);
    };
    let Some(change) = body
        .ok()
        .and_then(|JsonBody(value)| serde_json::from_value::<RenameTask>(value).ok())
    else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "say what changes: { title }, { spaceId } or { channelId }",
        );
    };
    match app.tasks().patch_task(id, &change).await {
        Ok(Some(task)) => Json(task).into_response(),
        Ok(None) => refusal(StatusCode::NOT_FOUND, NO_SUCH_TASK),
        Err(error) => answer(error),
    }
}

/// The person's reply on a task's page: it goes to the task (its worker, or the assistant told
/// to answer on the task), not the chat, and clears the ask.
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/message",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The task's number")),
    request_body = TaskMessageRequest,
    responses(
        (status = 200, description = "Where it went", body = TaskMessageReply),
        (
            status = 400,
            description = "Nothing to send, no such task, or a reply over 20 000 characters or \
                20 files",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: a reply acts on the task, so it needs one in \
                either mode",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn message(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<String>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    // A reply acts on the owner's task: report mode's pass without a session reads, never acts.
    if let Err(error) = device {
        return match error {
            ApiError::DeviceRequired => ApiError::SignInRequired,
            other => other,
        }
        .into_response();
    }
    let Some(id) = task_id(path) else {
        return ApiError::NotFound.into_response();
    };
    let value = match body {
        Ok(JsonBody(value)) => value,
        Err(invalid) => return ApiError::from(invalid).into_response(),
    };
    let text = value
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if text.chars().count() > MESSAGE_MAX {
        return refusal(
            StatusCode::BAD_REQUEST,
            format!("A reply is at most {MESSAGE_MAX} characters."),
        );
    }
    if value
        .get("files")
        .and_then(Value::as_array)
        .is_some_and(|files| files.len() > MESSAGE_FILES_MAX)
    {
        return refusal(
            StatusCode::BAD_REQUEST,
            format!("A reply takes at most {MESSAGE_FILES_MAX} files."),
        );
    }
    let files: Vec<MessageFile> =
        value
            .get("files")
            .and_then(Value::as_array)
            .map_or_default(|files| {
                files
                    .iter()
                    .filter(|f| f.is_object())
                    .map(|f| MessageFile {
                        kind: f.get("kind").and_then(Value::as_str).map(str::to_owned),
                        path: f
                            .get("path")
                            .or_else(|| f.get("url"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    })
                    .collect()
            });
    // The reply goes into the task's own Scope (ADR 0045): its linked session or worker takes
    // it there, else the Scope's own turn pipeline answers it like any Channel. A reply with
    // files by path still goes the task's own way.
    if files.is_empty() {
        return message_in_scope(&app, id, text).await;
    }
    match app.tasks().message(id, text, &files).await {
        Ok(reply) => Json(reply).into_response(),
        Err(error) => answer(error),
    }
}

async fn serve(
    path: std::path::PathBuf,
    content_type: &'static str,
    headers: &HeaderMap,
) -> Response {
    let Ok(file) = tokio::fs::File::open(&path).await else {
        return empty(StatusCode::NOT_FOUND);
    };
    send_file(file, content_type, headers).await
}

/// `file`, whole or in the byte range `headers` ask for.
async fn send_file(
    file: tokio::fs::File,
    content_type: &'static str,
    headers: &HeaderMap,
) -> Response {
    let Ok(meta) = file.metadata().await else {
        return empty(StatusCode::NOT_FOUND);
    };
    let range = headers.get(header::RANGE).and_then(|r| r.to_str().ok());
    send(
        Served {
            file,
            size: meta.len(),
            content_type,
        },
        range,
    )
    .await
    .unwrap_or_else(IntoResponse::into_response)
}

fn artifact_id(path: Result<Path<String>, PathRejection>) -> Option<ArtifactId> {
    task_id(path).map(|id| ArtifactId::new(id.get()))
}

/// A file a task produced, by its artifact's id (never by its path), in byte ranges when asked
/// (videos stream and seek). A link, or a file that is gone, private or of a kind the app
/// doesn't open, is 404.
#[utoipa::path(
    get,
    path = "/api/artifacts/{id}",
    tag = "tasks",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "The artifact's id"),
        ("range" = Option<String>, Header, description = "One byte range: bytes=a-b, a- or -n"),
    ),
    responses(
        (status = 200, description = "The whole file", content_type = "application/octet-stream"),
        (status = 206, description = "The bytes asked for", content_type = "application/octet-stream"),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such file"),
        (status = 416, description = "The range starts past the end of the file"),
    )
)]
pub(super) async fn artifact(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
) -> Response {
    let Some(id) = artifact_id(path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    match app.tasks().artifact_file(id).await {
        Ok(Some((file, content_type))) => send_file(file, content_type, &headers).await,
        Ok(None) => empty(StatusCode::NOT_FOUND),
        Err(error) => answer(error),
    }
}

/// A small JPEG of a picture or a video a task produced, made once.
#[utoipa::path(
    get,
    path = "/api/artifacts/{id}/thumb",
    tag = "tasks",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The artifact's id")),
    responses(
        (status = 200, description = "The thumbnail", content_type = "image/jpeg"),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such picture or video, or no thumbnail could be made"),
    )
)]
pub(super) async fn thumb(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<String>, PathRejection>,
    headers: HeaderMap,
) -> Response {
    let Some(id) = artifact_id(path) else {
        return empty(StatusCode::NOT_FOUND);
    };
    match app.tasks().artifact_thumb(id).await {
        Ok(Some(file)) => serve(file, "image/jpeg", &headers).await,
        Ok(None) => empty(StatusCode::NOT_FOUND),
        Err(error) => answer(error),
    }
}

/// Everything with a next run, every room's, soonest first.
#[utoipa::path(
    get,
    path = "/api/scheduled",
    tag = "tasks",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The scheduled items", body = ScheduledPage),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn scheduled(State(app): State<AppState>, _viewer: Viewer) -> Response {
    match app.scheduled().list().await {
        Ok(items) => Json(ScheduledPage { items }).into_response(),
        Err(error) => {
            tracing::error!(%error, "the scheduled items could not be read");
            ApiError::Internal.into_response()
        }
    }
}

/// `POST /api/tasks/{id}/message` without files: into the task's Scope.
async fn message_in_scope(app: &AppState, id: TaskId, text: &str) -> Response {
    use opensecond_api::task_message::MessageTo;

    if text.trim().is_empty() {
        return refusal(StatusCode::BAD_REQUEST, "nothing to send");
    }
    let room = match app.tasks().scope_of(id).await {
        Ok(room) => room,
        Err(error) => return answer(error),
    };
    let route = match app.task_threads().route_for(room).await {
        Ok(route) => route,
        Err(error) => return answer(TaskError::Db(error)),
    };
    if let Some(crate::services::task_threads::ThreadRoute::Chat(task)) = route {
        let said = match app
            .talk()
            .talk_with_files_and_quotes(room, text.to_owned(), Vec::new(), Vec::new(), None)
            .await
        {
            Ok(said) => said,
            Err(error) => return ApiError::from(error).into_response(),
        };
        if let Err(error) = app.tasks().said_in_scope(task, text).await {
            tracing::warn!(%room, %error, "the task didn't note what was said in its Scope");
        }
        return Json(TaskMessageReply {
            ok: true,
            to: MessageTo::Assistant,
            session: None,
            queued: Some(matches!(said, crate::services::talk::Said::Queued(_))),
        })
        .into_response();
    }
    match app
        .task_threads()
        .steer(room, text.to_owned(), Vec::new(), Vec::new())
        .await
    {
        Ok(steered) => Json(TaskMessageReply {
            ok: true,
            to: steered.to,
            session: steered.session,
            queued: Some(steered.queued),
        })
        .into_response(),
        Err(error) => ApiError::from(error).into_response(),
    }
}
