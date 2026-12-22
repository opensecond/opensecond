//! `GET /api/notes` and `POST /api/notes`: the owner's quick notes and daily diary.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::extract::rejection::BytesRejection;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::notes::{NoteSave, NoteSaved, NotesPage};
use serde_json::{Map, Value};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::NotesPluginState;
use crate::service::{NoteError, note_to_api};

fn internal_error() -> Response {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new("Something went wrong on the server.")),
    )
        .into_response()
}

fn bad_request(error: impl Into<String>) -> Response {
    (
        StatusCode::BAD_REQUEST,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error.into())
        }),
    )
        .into_response()
}

fn parse_json_body(raw: Result<Bytes, BytesRejection>) -> Result<Value, Box<Response>> {
    let bytes = raw.map_err(|rejection| {
        if rejection.status() == StatusCode::PAYLOAD_TOO_LARGE {
            Box::new(
                (
                    StatusCode::PAYLOAD_TOO_LARGE,
                    Json(ErrorBody::new("The request is too large.")),
                )
                    .into_response(),
            )
        } else {
            Box::new(bad_request("The request body could not be read."))
        }
    })?;
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Object(Map::new()));
    }
    serde_json::from_slice(&bytes).map_err(|err| {
        Box::new(bad_request(format!(
            "Not a request this route takes: {err}"
        )))
    })
}

/// Every quick note and diary entry, newest first.
#[utoipa::path(
    get,
    path = "/api/notes",
    tag = "memory",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The notes", body = NotesPage),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
    )
)]
async fn notes(State(state): State<NotesPluginState>) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("notes plugin route called before service binding");
        return internal_error();
    };
    match service.list(None, None).await {
        Ok(list) => Json(NotesPage {
            notes: list.into_iter().map(note_to_api).collect(),
        })
        .into_response(),
        Err(error) => {
            tracing::error!(%error, "notes could not be listed");
            internal_error()
        }
    }
}

/// Saves a quick note (new, or an edit by its `uid`); an empty `text` deletes it.
#[utoipa::path(
    post,
    path = "/api/notes",
    tag = "memory",
    security(("bearer" = [])),
    request_body = NoteSave,
    responses(
        (status = 200, description = "Saved (`note`), or deleted (`note: null`)", body = NoteSaved),
        (
            status = 400,
            description = "A note the diary doesn't take, or a body that isn't JSON \
                (`{ ok: false, error }`)",
            body = ErrorBody
        ),
        (status = 413, description = "The body is over the server's limit", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
async fn save_note(
    State(state): State<NotesPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let Some(service) = state.service() else {
        tracing::error!("notes plugin route called before service binding");
        return internal_error();
    };
    let body = match parse_json_body(raw) {
        Ok(body) => body,
        Err(resp) => return *resp,
    };
    // Read leniently: a field of the wrong kind is as if left out.
    let text = |key: &str| body.get(key).and_then(Value::as_str);
    match service
        .save(
            text("uid").unwrap_or_default(),
            text("text").unwrap_or_default(),
            text("at"),
        )
        .await
    {
        Ok(note) => Json(NoteSaved {
            ok: true,
            note: note.map(note_to_api),
        })
        .into_response(),
        Err(NoteError::Refused(refusal)) => bad_request(refusal.to_string()),
        Err(NoteError::Storage(error)) => {
            tracing::error!(%error, "note could not be saved");
            internal_error()
        }
    }
}

pub(crate) fn router(state: NotesPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(notes, save_note))
        .with_state(state)
}
