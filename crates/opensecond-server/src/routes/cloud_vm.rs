//! Zero-open-ports cloud VM lifecycle routes (`/api/cloud/vms/*`).

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityRequest, CloudVmSleepRequest, CloudVmSnapshot,
    CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest, DeleteCloudVmResponse,
};
use opensecond_api::error::ErrorBody;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};

/// List all tracked zero-open-ports cloud VMs and their sleep/wake state.
#[utoipa::path(
    get,
    path = "/api/cloud/vms",
    tag = "cloud-vm",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Tracked cloud VMs", body = CloudVmsPage),
        (status = 401, description = "No signed-in device", body = ErrorBody),
    )
)]
pub(super) async fn list(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
) -> Result<Json<CloudVmsPage>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.cloud_vm().list().await?))
}

/// Validate a zero-open-ports `CloudVmProfile`, render cloud-init YAML, and register its
/// `VmSleepMachine`.
#[utoipa::path(
    post,
    path = "/api/cloud/vms",
    tag = "cloud-vm",
    security(("bearer" = [])),
    request_body = CreateCloudVmRequest,
    responses(
        (status = 201, description = "Cloud VM registered", body = CloudVmSnapshot),
        (status = 400, description = "Invalid profile or requested inbound port", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 409, description = "Cloud VM ID already exists", body = ErrorBody),
    )
)]
pub(super) async fn create(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<Valid<CreateCloudVmRequest>, Invalid>,
) -> Result<(StatusCode, Json<CloudVmSnapshot>), ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    let snapshot = app.cloud_vm().create(request).await?;
    Ok((StatusCode::CREATED, Json(snapshot)))
}

/// Read a single cloud VM snapshot.
#[utoipa::path(
    get,
    path = "/api/cloud/vms/{id}",
    tag = "cloud-vm",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Cloud VM identifier")),
    responses(
        (status = 200, description = "Cloud VM snapshot", body = CloudVmSnapshot),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Cloud VM not found", body = ErrorBody),
    )
)]
pub(super) async fn get(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<CloudVmSnapshot>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.cloud_vm().get(&id).await?))
}

/// Wake a sleeping or hibernated cloud VM (or keep an awake VM warm).
#[utoipa::path(
    post,
    path = "/api/cloud/vms/{id}/wake",
    tag = "cloud-vm",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Cloud VM identifier")),
    request_body = CloudVmWakeRequest,
    responses(
        (status = 200, description = "Cloud VM wake transition applied", body = CloudVmActionResponse),
        (status = 400, description = "Malformed request body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Cloud VM not found", body = ErrorBody),
    )
)]
pub(super) async fn wake(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<CloudVmWakeRequest>, Invalid>,
) -> Result<Json<CloudVmActionResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.cloud_vm().wake(&id, request).await?))
}

/// Trigger display sleep or VM hibernation (deferred automatically while guarded).
#[utoipa::path(
    post,
    path = "/api/cloud/vms/{id}/sleep",
    tag = "cloud-vm",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Cloud VM identifier")),
    request_body = CloudVmSleepRequest,
    responses(
        (status = 200, description = "Cloud VM sleep transition applied", body = CloudVmActionResponse),
        (status = 400, description = "Malformed request body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Cloud VM not found", body = ErrorBody),
    )
)]
pub(super) async fn sleep(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<CloudVmSleepRequest>, Invalid>,
) -> Result<Json<CloudVmActionResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.cloud_vm().sleep(&id, request).await?))
}

/// Record activity or advance idle timers on a cloud VM.
#[utoipa::path(
    post,
    path = "/api/cloud/vms/{id}/activity",
    tag = "cloud-vm",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Cloud VM identifier")),
    request_body = CloudVmActivityRequest,
    responses(
        (status = 200, description = "Cloud VM activity transition applied", body = CloudVmActionResponse),
        (status = 400, description = "Malformed request body", body = ErrorBody),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Cloud VM not found", body = ErrorBody),
        (status = 409, description = "Activity invalid in current state", body = ErrorBody),
    )
)]
pub(super) async fn activity(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
    body: Result<Valid<CloudVmActivityRequest>, Invalid>,
) -> Result<Json<CloudVmActionResponse>, ApiError> {
    let _device = super::acting(device)?;
    let Valid(request) = body.map_err(ApiError::Invalid)?;
    Ok(Json(app.cloud_vm().activity(&id, request).await?))
}

/// Shut down, destroy, and remove a cloud VM record.
#[utoipa::path(
    delete,
    path = "/api/cloud/vms/{id}",
    tag = "cloud-vm",
    security(("bearer" = [])),
    params(("id" = String, Path, description = "Cloud VM identifier")),
    responses(
        (status = 200, description = "Cloud VM destroyed and removed", body = DeleteCloudVmResponse),
        (status = 401, description = "No signed-in device", body = ErrorBody),
        (status = 404, description = "Cloud VM not found", body = ErrorBody),
    )
)]
pub(super) async fn delete(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    Path(id): Path<String>,
) -> Result<Json<DeleteCloudVmResponse>, ApiError> {
    let _device = super::acting(device)?;
    Ok(Json(app.cloud_vm().delete(&id).await?))
}
