//! `/api/providers`: every provider instance on every device with its health (`GET`), a new one
//! on a runner (`POST`), and an owner's change to one of a runner's (`PATCH` its label, accent or
//! whether it may be picked; `PUT` its whole configuration) or its removal (`DELETE`). All from
//! a signed-in device only, in either auth mode: the list names the owner's logins and plans,
//! and a change decides what runs their work. A secret in a write goes to the runner's store
//! and is never answered with.

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use garde::Validate as _;
use opensecond_api::error::ErrorBody;
use opensecond_api::providers::picker::ProviderPreferences;
use opensecond_api::providers::registry::{
    AcpRegistryPage, AcpRegistryQuery, RegistryInstallReply, RegistryInstallRequest,
    RegistryInstallStatus, RegistryUpdateRequest,
};
use opensecond_api::providers::{
    ProviderCreate, ProviderInstance, ProviderPatch, ProviderWrite, ProvidersPage,
};
use opensecond_api::usage::UsageCheckReply;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid, Viewer};
use crate::services::picker::PickerError;
use crate::services::providers::ProviderChangeError;

/// The drivers this server knows and every provider instance: the server's own agent accounts
/// first, then each runner's (runners by name, each in its own order), each with its health. A
/// runner that doesn't answer within a few seconds is named in `unreachable`.
#[utoipa::path(
    get,
    path = "/api/providers",
    tag = "providers",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "The drivers and every instance", body = ProvidersPage),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<ProvidersPage>, ApiError> {
    SignedIn::acting(device)?;
    Ok(Json(app.providers().page_cached().await))
}

/// Changes a runner's instance: each field given replaces the instance's (its id, driver and
/// login never change). The runner that holds it writes the change, and the server reads that
/// runner's accounts again. The server's own instances can't be changed here.
#[utoipa::path(
    patch,
    path = "/api/providers/{device}/{id}",
    tag = "providers",
    security(("bearer" = [])),
    params(
        ("device" = String, Path, description = "The runner the instance is on"),
        ("id" = String, Path, description = "The instance's id"),
    ),
    request_body = ProviderPatch,
    responses(
        (status = 200, description = "The instance as it is now", body = ProviderInstance),
        (
            status = 400,
            description = "Not a change an instance takes (a label 1 to 60 characters, an accent \
                #rrggbb or empty); nothing was changed",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such device, or no such instance on it", body = ErrorBody),
        (
            status = 409,
            description = "The instance is one of the server's own, set in its configuration",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer, or can't change its providers",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn change(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    target: Result<Path<(String, String)>, PathRejection>,
    body: Result<Valid<ProviderPatch>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((machine, id))) = target else {
        return refusal(StatusCode::NOT_FOUND, "No such route.");
    };
    let change = match body {
        Ok(Valid(change)) => change,
        Err(error) => return error.into_response(),
    };
    match app.providers().change(&machine, &id, &change).await {
        Ok(instance) => Json(instance).into_response(),
        Err(error) => failure(&error),
    }
}

/// Adds an instance on a runner: its driver, label, accent, config, environment and modes. Its
/// id is the one given, or one made from its label (lower case, other characters `-`, with
/// `_2`, `_3` and on when taken there). Secrets (an API key, a sensitive variable) go to the
/// runner's secret store; the answer only says whether each is set.
#[utoipa::path(
    post,
    path = "/api/providers",
    tag = "providers",
    security(("bearer" = [])),
    request_body = ProviderCreate,
    responses(
        (status = 201, description = "The new instance", body = ProviderInstance),
        (
            status = 400,
            description = "Not an instance its driver takes (a label, an accent, a field, a \
                required field missing, a variable name the rules refuse, a mode); nothing was \
                added",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such device", body = ErrorBody),
        (
            status = 409,
            description = "The device is the server itself, or the id given is taken there",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer, or can't add providers",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ProviderCreate>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let create = match body {
        Ok(Valid(create)) => create,
        Err(error) => return error.into_response(),
    };
    match app.providers().create(&create).await {
        Ok(instance) => (StatusCode::CREATED, Json(instance)).into_response(),
        Err(error) => failure(&error),
    }
}

/// Changes a runner's instance's whole configuration: each part given replaces the
/// instance's (a config key left out keeps its value; an empty text clears it, or removes a
/// secret; the environment is replaced as a whole, a sensitive variable sent without a value
/// keeps the one stored). A `PATCH` body is a write too.
#[utoipa::path(
    put,
    path = "/api/providers/{device}/{id}",
    tag = "providers",
    security(("bearer" = [])),
    params(
        ("device" = String, Path, description = "The runner the instance is on"),
        ("id" = String, Path, description = "The instance's id"),
    ),
    request_body = ProviderWrite,
    responses(
        (status = 200, description = "The instance as it is now", body = ProviderInstance),
        (
            status = 400,
            description = "Not a write the instance takes (a label, an accent, a field, a \
                required field missing, a variable name the rules refuse, a mode); nothing was \
                changed",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such device, or no such instance on it", body = ErrorBody),
        (
            status = 409,
            description = "The instance is one of the server's own, set in its configuration",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer, or can't change its providers",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn write(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    target: Result<Path<(String, String)>, PathRejection>,
    body: Result<Valid<ProviderWrite>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((machine, id))) = target else {
        return refusal(StatusCode::NOT_FOUND, "No such route.");
    };
    let write = match body {
        Ok(Valid(write)) => write,
        Err(error) => return error.into_response(),
    };
    match app.providers().write(&machine, &id, &write).await {
        Ok(instance) => Json(instance).into_response(),
        Err(error) => failure(&error),
    }
}

/// Removes a runner's instance and its secrets. Its agent folder, and any login in it, stays on
/// the device.
#[utoipa::path(
    delete,
    path = "/api/providers/{device}/{id}",
    tag = "providers",
    security(("bearer" = [])),
    params(
        ("device" = String, Path, description = "The runner the instance is on"),
        ("id" = String, Path, description = "The instance's id"),
    ),
    responses(
        (status = 204, description = "Removed"),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such device, or no such instance on it", body = ErrorBody),
        (
            status = 409,
            description = "The instance is one of the server's own, set in its configuration",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer, or can't remove providers",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn remove(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    target: Result<Path<(String, String)>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((machine, id))) = target else {
        return refusal(StatusCode::NOT_FOUND, "No such route.");
    };
    match app.providers().delete(&machine, &id).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => failure(&error),
    }
}

/// Searches compatible ACP Registry agents from the target runner or first reachable runner.
#[utoipa::path(
    get,
    path = "/api/acp-registry",
    tag = "providers",
    security(("bearer" = [])),
    params(AcpRegistryQuery),
    responses(
        (status = 200, description = "Matching host-compatible ACP Registry agents", body = AcpRegistryPage),
        (status = 400, description = "Invalid query parameters", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such device", body = ErrorBody),
        (
            status = 409,
            description = "The server device does not host ACP Registry searches",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "No connected runner answered or invalid registry response",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn acp_registry(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    query: Result<Query<AcpRegistryQuery>, QueryRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Query(query)) = query else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "Invalid ACP registry query parameters.",
        );
    };
    if let Err(report) = query.validate() {
        return Invalid::Rules(report).into_response();
    }
    match app.providers().acp_registry(&query).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => failure(&error),
    }
}

/// Proof-gated install of a pinned ACP Registry agent on a runner: without `approvalId`, returns
/// `202` with the owner-only `install_agent` request; with an approved `approvalId`, verifies and
/// consumes the approval once and returns `201` with the installed instance.
#[utoipa::path(
    post,
    path = "/api/providers/{device}/registry",
    tag = "providers",
    security(("bearer" = [])),
    params(
        ("device" = String, Path, description = "The runner to install the agent on"),
    ),
    request_body = RegistryInstallRequest,
    responses(
        (status = 201, description = "Agent verified and installed on the runner", body = RegistryInstallReply),
        (status = 202, description = "Owner Proof approval required before install", body = RegistryInstallReply),
        (
            status = 400,
            description = "Invalid install request, version mismatch, or policy opt-in missing",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (
            status = 403,
            description = "Proof approval missing, unapproved, expired, tampered, or already used",
            body = ErrorBody
        ),
        (status = 404, description = "No such device", body = ErrorBody),
        (
            status = 409,
            description = "Server device, or explicit instance id is already taken on that device",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer or failed to install the agent",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn install_registry(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    target: Result<Path<String>, PathRejection>,
    body: Result<Valid<RegistryInstallRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(machine)) = target else {
        return refusal(StatusCode::NOT_FOUND, "No such route.");
    };
    let req = match body {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .providers()
        .install_registry_provider(app.approvals(), &machine, &req)
        .await
    {
        Ok(reply) => {
            let status = match reply.status {
                RegistryInstallStatus::ApprovalRequired => StatusCode::ACCEPTED,
                _ => StatusCode::CREATED,
            };
            (status, Json(reply)).into_response()
        }
        Err(error) => failure(&error),
    }
}

/// Proof-gated explicit version update of an installed ACP Registry instance on a runner:
/// without `approvalId`, returns `202` with the owner-only `install_agent` request; with an
/// approved `approvalId`, verifies and consumes the approval once and returns `200`.
#[utoipa::path(
    post,
    path = "/api/providers/{device}/{id}/update",
    tag = "providers",
    security(("bearer" = [])),
    params(
        ("device" = String, Path, description = "The runner the instance is on"),
        ("id" = String, Path, description = "The instance's id"),
    ),
    request_body = RegistryUpdateRequest,
    responses(
        (status = 200, description = "Agent verified and updated on the runner", body = RegistryInstallReply),
        (status = 202, description = "Owner Proof approval required before update", body = RegistryInstallReply),
        (
            status = 400,
            description = "Invalid update request, non-registry instance, version mismatch, or policy opt-in missing",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (
            status = 403,
            description = "Proof approval missing, unapproved, expired, tampered, or already used",
            body = ErrorBody
        ),
        (status = 404, description = "No such device, or no such instance on it", body = ErrorBody),
        (
            status = 409,
            description = "The instance is one of the server's own, set in its configuration",
            body = ErrorBody
        ),
        (
            status = 502,
            description = "The runner didn't answer or failed to update the agent",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn update_registry(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    target: Result<Path<(String, String)>, PathRejection>,
    body: Result<Valid<RegistryUpdateRequest>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((machine, id))) = target else {
        return refusal(StatusCode::NOT_FOUND, "No such route.");
    };
    let req = match body {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    match app
        .providers()
        .update_registry_provider(app.approvals(), &machine, &id, &req)
        .await
    {
        Ok(reply) => {
            let status = match reply.status {
                RegistryInstallStatus::ApprovalRequired => StatusCode::ACCEPTED,
                _ => StatusCode::OK,
            };
            (status, Json(reply)).into_response()
        }
        Err(error) => failure(&error),
    }
}

/// A change's refusal, with its status.
fn failure(error: &ProviderChangeError) -> Response {
    let status = match error {
        ProviderChangeError::Invalid(_) => StatusCode::BAD_REQUEST,
        ProviderChangeError::Forbidden(_) => StatusCode::FORBIDDEN,
        ProviderChangeError::UnknownDevice(_) | ProviderChangeError::UnknownInstance { .. } => {
            StatusCode::NOT_FOUND
        }
        ProviderChangeError::ServerDevice | ProviderChangeError::Taken { .. } => {
            StatusCode::CONFLICT
        }
        ProviderChangeError::Runner(_) => {
            tracing::warn!(%error, "a runner didn't change a provider");
            StatusCode::BAD_GATEWAY
        }
    };
    refusal(status, &error.to_string())
}

/// Reads synced provider/model preferences shared across Desktop and Mobile.
#[utoipa::path(
    get,
    path = "/api/providers/preferences",
    tag = "providers",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Synced provider preferences", body = ProviderPreferences),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn preferences(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    match app.picker().preferences().await {
        Ok(prefs) => Json(prefs).into_response(),
        Err(PickerError::Invalid(why)) => refusal(StatusCode::BAD_REQUEST, &why),
        Err(PickerError::NoRoom) => refusal(StatusCode::NOT_FOUND, "No such room."),
        Err(PickerError::Database(err)) => {
            tracing::error!(error = %err, "provider preferences read failed");
            refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            )
        }
    }
}

/// Replaces synced provider/model preferences shared across Desktop and Mobile.
#[utoipa::path(
    put,
    path = "/api/providers/preferences",
    tag = "providers",
    security(("bearer" = [])),
    request_body = ProviderPreferences,
    responses(
        (status = 200, description = "Saved provider preferences", body = ProviderPreferences),
        (status = 400, description = "Invalid preference bounds", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
    )
)]
pub(super) async fn save_preferences(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<ProviderPreferences>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let prefs = match body {
        Ok(Valid(prefs)) => prefs,
        Err(error) => return error.into_response(),
    };
    match app.picker().save_preferences(&prefs).await {
        Ok(saved) => Json(saved).into_response(),
        Err(PickerError::Invalid(why)) => refusal(StatusCode::BAD_REQUEST, &why),
        Err(PickerError::NoRoom) => refusal(StatusCode::NOT_FOUND, "No such room."),
        Err(PickerError::Database(err)) => {
            tracing::error!(error = %err, "provider preferences save failed");
            refusal(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Something went wrong on the server.",
            )
        }
    }
}

/// Asks every runner to look at its accounts' use now, in the background (at most once in 2
/// minutes); the state's `usage` brings the numbers as they land.
#[utoipa::path(
    post,
    path = "/api/usage/check",
    tag = "runners",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "`asked`: a look was started now", body = UsageCheckReply),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
pub(super) async fn check_usage(
    State(app): State<AppState>,
    _viewer: Viewer,
) -> Json<UsageCheckReply> {
    Json(UsageCheckReply {
        ok: true,
        asked: app.accounts().check_usage(),
    })
}

/// `status` with `{ ok: false, error }`.
fn refusal(status: StatusCode, error: &str) -> Response {
    (
        status,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error)
        }),
    )
        .into_response()
}
