//! `GET` and `PUT /api/agent/permissions`: the persisted agent tool permission mode (`full`,
//! `web_and_tools`, `strict`) and the effective CLI flags.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::agent_permissions::{AgentPermissions, AgentPermissionsRequest};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::{ApiError, CauseChain};
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::agent_permissions::AgentPermissionsError;

/// The persisted agent permission mode and effective Claude CLI flags.
#[utoipa::path(
    get,
    path = "/api/agent/permissions",
    tag = "agent",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Current agent permission mode and effective flags", body = AgentPermissions),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn status(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<AgentPermissions>, ApiError> {
    SignedIn::acting(device)?;
    app.agent_permissions()
        .get()
        .await
        .map(Json)
        .map_err(|error| {
            tracing::error!(error = %CauseChain(&error), "agent permissions could not be read");
            ApiError::Internal
        })
}

/// Updates the persisted agent permission mode (`full`, `web_and_tools`, or `strict`) and
/// returns the resulting configuration.
#[utoipa::path(
    put,
    path = "/api/agent/permissions",
    tag = "agent",
    security(("bearer" = [])),
    request_body = AgentPermissionsRequest,
    responses(
        (status = 200, description = "Updated agent permission mode", body = AgentPermissions),
        (status = 400, description = "Unsupported permission mode or invalid body", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn save(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<AgentPermissionsRequest>, Invalid>,
) -> Result<Json<AgentPermissions>, PermissionsFailure> {
    SignedIn::acting(device).map_err(PermissionsFailure::Api)?;
    let Valid(body) = body
        .map_err(ApiError::from)
        .map_err(PermissionsFailure::Api)?;
    let updated = app.agent_permissions().set(&body).await?;
    Ok(Json(updated))
}

/// Failure updating agent permissions: 400 with `{ ok: false, error }` for an unsupported mode,
/// or a standard [`ApiError`].
#[derive(Debug)]
pub(super) enum PermissionsFailure {
    Refused(String),
    Api(ApiError),
}

impl From<AgentPermissionsError> for PermissionsFailure {
    fn from(error: AgentPermissionsError) -> Self {
        match error {
            AgentPermissionsError::InvalidMode(_) => Self::Refused(error.to_string()),
            AgentPermissionsError::Database(db) => {
                tracing::error!(error = %CauseChain(&db), "agent permissions could not be saved");
                Self::Api(ApiError::Internal)
            }
            _ => {
                tracing::error!(%error, "agent permissions could not be saved");
                Self::Api(ApiError::Internal)
            }
        }
    }
}

impl IntoResponse for PermissionsFailure {
    fn into_response(self) -> Response {
        match self {
            Self::Refused(error) => (
                StatusCode::BAD_REQUEST,
                Json(ErrorBody {
                    ok: Some(false),
                    ..ErrorBody::new(error)
                }),
            )
                .into_response(),
            Self::Api(error) => error.into_response(),
        }
    }
}
