//! Zero-open-ports cloud VM lifecycle routes (`/api/cloud/vms/*`).

use axum::Json;
use axum::body::Bytes;
use axum::extract::rejection::BytesRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::cloud_vm::{
    CloudVmActionResponse, CloudVmActivityRequest, CloudVmSleepRequest, CloudVmSnapshot,
    CloudVmWakeRequest, CloudVmsPage, CreateCloudVmRequest, DeleteCloudVmResponse,
};
use opensecond_api::error::ErrorBody;

use super::{cloud_vm_error, internal_error, parse_valid_body};
use crate::ProvisioningPluginState;
use crate::cloud_vm::CloudVmService;

fn service_or_500(state: &ProvisioningPluginState) -> Result<&CloudVmService, Box<Response>> {
    state.cloud_vm().ok_or_else(|| {
        tracing::error!("cloud VM plugin route called before service binding");
        Box::new(internal_error())
    })
}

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
pub(super) async fn list(State(state): State<ProvisioningPluginState>) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.list().await {
        Ok(page) => Json(page).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: CreateCloudVmRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.create(request).await {
        Ok(snapshot) => (StatusCode::CREATED, Json(snapshot)).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    Path(id): Path<String>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.get(&id).await {
        Ok(snapshot) => Json(snapshot).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: CloudVmWakeRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.wake(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: CloudVmSleepRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.sleep(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    Path(id): Path<String>,
    raw: Result<Bytes, BytesRejection>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    let request: CloudVmActivityRequest = match parse_valid_body(raw) {
        Ok(req) => req,
        Err(resp) => return *resp,
    };
    match service.activity(&id, request).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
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
    State(state): State<ProvisioningPluginState>,
    Path(id): Path<String>,
) -> Response {
    let service = match service_or_500(&state) {
        Ok(svc) => svc,
        Err(resp) => return *resp,
    };
    match service.delete(&id).await {
        Ok(response) => Json(response).into_response(),
        Err(err) => cloud_vm_error(&err),
    }
}
