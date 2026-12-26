// License: PolyForm-Noncommercial-1.0.0

//! HTTP route for recording repository- and commit-scoped release build provenance
//! (`POST /api/builds/provenance`).

use std::str::FromStr as _;

use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use opensecond_api::builds::{
    ProvenancePlatform, RecordBuildProvenanceRequest, RecordBuildProvenanceResponse,
    ReleaseBuildView,
};
use opensecond_api::error::ErrorBody;
use opensecond_core::work_item::ActorKind;
use opensecond_db::{
    RecordBuildProvenanceInput, ReleaseBuildPlatform, ReleaseBuildStoreError, StoredReleaseBuild,
};

use crate::app::AppState;
use crate::convert::{room_to_api, timestamp_to_api};
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid, carries_program_key};

fn map_platform(platform: ProvenancePlatform) -> ReleaseBuildPlatform {
    match platform {
        ProvenancePlatform::Ios => ReleaseBuildPlatform::Ios,
        ProvenancePlatform::Mac => ReleaseBuildPlatform::Mac,
        ProvenancePlatform::Server => ReleaseBuildPlatform::Server,
    }
}

fn map_platform_to_api(platform: ReleaseBuildPlatform) -> ProvenancePlatform {
    match platform {
        ReleaseBuildPlatform::Ios => ProvenancePlatform::Ios,
        ReleaseBuildPlatform::Mac => ProvenancePlatform::Mac,
        ReleaseBuildPlatform::Server => ProvenancePlatform::Server,
    }
}

fn map_build_view(build: &StoredReleaseBuild) -> ReleaseBuildView {
    ReleaseBuildView {
        id: build.id,
        platform: map_platform_to_api(build.platform),
        repo: build.repo.clone(),
        build_number: build.build_number.clone(),
        version: build.version.clone(),
        commit_sha: build.commit_sha.clone(),
        parent_commit_sha: build.parent_commit_sha.clone(),
        release_tag: build.release_tag.clone(),
        published_at: timestamp_to_api(build.published_at),
        source: build.source.clone(),
        commit_count: u32::try_from(build.commit_count).unwrap_or(u32::MAX),
    }
}

/// Records a repository- and commit-scoped release build and links matching merged work-item
/// commits as verified `in_build` provenance (post-Done news; never gates `Done`).
///
/// Requires either the server's program key (CI release token) or a signed-in human device
/// session; agent/MCP/runner execution tokens are always rejected with `403`.
#[utoipa::path(
    post,
    path = "/api/builds/provenance",
    tag = "tasks",
    security(("bearer" = [])),
    request_body = RecordBuildProvenanceRequest,
    responses(
        (status = 200, description = "Recorded build provenance and linked matching work items", body = RecordBuildProvenanceResponse),
        (status = 400, description = "Invalid platform, repo, SHA, timestamp, or request body", body = ErrorBody),
        (status = 401, description = "Neither a signed-in human device nor the program key", body = ErrorBody),
        (status = 403, description = "Agent/MCP execution tokens cannot record release build provenance", body = ErrorBody),
        (status = 409, description = "Build number already recorded for a different commit SHA", body = ErrorBody),
    )
)]
pub(super) async fn provenance(
    State(app): State<AppState>,
    headers: HeaderMap,
    uri: Uri,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(resp) = crate::extract::reject_execution_token(&headers, &uri, &app) {
        return resp;
    }
    let (default_source, actor_kind) = if carries_program_key(&headers, &app) {
        ("ci_release", ActorKind::System)
    } else if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    } else {
        ("owner_manual", ActorKind::Human)
    };

    let req = match body
        .and_then(|JsonBody(value)| Valid::<RecordBuildProvenanceRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    let Ok(published_at) = jiff::Timestamp::from_str(req.published_at.as_str().trim()) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(ErrorBody::new(
                "publishedAt must be a valid RFC 3339 timestamp",
            )),
        )
            .into_response();
    };
    let source = req
        .source
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_source)
        .to_owned();

    let now = app.clock().now();
    let outcome = match app
        .release_builds_store()
        .record_provenance(
            RecordBuildProvenanceInput {
                platform: map_platform(req.platform),
                repo: req.repo,
                build_number: req.build_number,
                version: req.version,
                commit_sha: req.commit_sha,
                parent_commit_sha: req.parent_commit_sha,
                commit_shas: req.commit_shas,
                release_tag: req.release_tag,
                published_at,
                source,
                actor_kind,
                allowed_spaces: None,
            },
            now,
        )
        .await
    {
        Ok(out) => out,
        Err(ReleaseBuildStoreError::InvalidInput(msg)) => {
            return (StatusCode::BAD_REQUEST, Json(ErrorBody::new(msg))).into_response();
        }
        Err(ReleaseBuildStoreError::Conflict(msg)) => {
            return (
                StatusCode::CONFLICT,
                Json(ErrorBody::with_code(msg, "build_provenance_conflict")),
            )
                .into_response();
        }
        Err(ReleaseBuildStoreError::Db(db)) => {
            tracing::error!(error = %db, "failed recording build provenance");
            return ApiError::Internal.into_response();
        }
        Err(other) => {
            tracing::error!(error = %other, "unexpected error recording build provenance");
            return ApiError::Internal.into_response();
        }
    };

    if !outcome.affected_thread_ids.is_empty() {
        app.work_items()
            .cascade_publish(&outcome.affected_thread_ids, "build")
            .await;
    }

    Json(RecordBuildProvenanceResponse {
        build: map_build_view(&outcome.build),
        created: outcome.created,
        matched_thread_ids: outcome
            .matched_thread_ids
            .into_iter()
            .map(room_to_api)
            .collect(),
        linked_evidence_count: u32::try_from(outcome.linked_evidence_count).unwrap_or(u32::MAX),
    })
    .into_response()
}
