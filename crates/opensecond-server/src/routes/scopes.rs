//! Scopes (ADR 0045, 0047): making a `#` public or `🔒` private Channel with its Agents
//! (`POST /api/channels`), updating a room/channel (`PATCH /api/rooms/{id}`), deleting one
//! (`DELETE /api/rooms/{id}`), viewing a room as a Scope (`GET /api/rooms/{id}/scope`), its
//! roster of Agents with Space + principal isolation (`PUT /api/rooms/{id}/roster` and legacy alias
//! `PUT /api/rooms/{id}/agents`), explicit bounded-Thread Agent guests (`POST
//! /api/rooms/{id}/guests`), the person's star on it (`PUT`/`DELETE /api/rooms/{id}/star`), and
//! external people let into it (`POST /api/rooms/{id}/external`, `DELETE /api/external/{id}`).

use axum::Json;
use axum::extract::rejection::{PathRejection, QueryRejection};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::{ErrorBody, OkReply};
use opensecond_api::patch::Patch;
use opensecond_api::rooms::{GroupBriefConflictBody, RoomPatchBody, RoomUpdateResponse};
use opensecond_api::scopes::{
    AddGroupMembersRequest, ExternalConnection, GroupInfoResponse, GroupMemberMutationResponse,
    MentionCandidatesQuery, MentionCandidatesResponse, NewChannel, NewExternalConnection,
    NewThreadGuest, RosterChange, ScopeView, UpdateGroupMemberRequest,
};
use opensecond_core::task::ProjectId as CoreProjectId;
use opensecond_core::{RoomId, SpaceId};

use crate::app::AppState;
use crate::convert::{project_to_api, room_to_api};
use crate::error::ApiError;
use crate::extract::{Invalid, JsonBody, SignedIn, Valid, Viewer};
use crate::services::group_info::GroupInfoError;
use crate::services::rooms::{
    DescriptionUpdate, LeadAgentUpdate, ProjectUpdate, RoomDeleteError, RoomManageError, RoomPatch,
    RoomTargetPatch,
};
use crate::services::scopes::ScopeError;

/// Makes a Channel: its name, `#` public or `🔒` private (private when left out), and its
/// Agents with their modes (the owner's assistant, `active`, when left out).
#[utoipa::path(
    post,
    path = "/api/channels",
    tag = "rooms",
    security(("bearer" = [])),
    request_body = NewChannel,
    responses(
        (status = 200, description = "The Channel, as a Scope", body = ScopeView),
        (
            status = 400,
            description = "No name, a name another room has, an unknown visibility, Agent or \
                mode, or a malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: making a Channel needs one in either mode",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "An initial Agent belongs to another Space or is an external-principal Agent barred from this Channel",
            body = ErrorBody
        ),
    )
)]
pub(super) async fn create_channel(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(new) = parse::<NewChannel>(body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "say the Channel: { name, visibility, agents }",
        );
    };
    match app.scope_routes().create_channel(new).await {
        Ok(view) => {
            app.rooms()
                .notify_created(RoomId::new(view.room.get()))
                .await;
            Json(view).into_response()
        }
        Err(error) => failure(error),
    }
}

/// A room as a Scope: its Space, visibility, Agents and their modes, whether the person
/// starred it, and the people from outside its Space let into it.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/scope",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The room as a Scope", body = ScopeView),
        (
            status = 401,
            description = "Sign-in is enforced and there is no session",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn get(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Some(room) = room_of(path) else {
        return not_found();
    };
    answer(app.scope_routes().view(room).await)
}

/// Updates a top-level room or channel's name, description card, Space, legacy project link, or
/// archive state, sharing all validation and SSE broadcast invariants with `room_update`.
#[utoipa::path(
    patch,
    path = "/api/rooms/{id}",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room or channel's id")),
    request_body = RoomPatchBody,
    responses(
        (status = 200, description = "The updated room or channel", body = RoomUpdateResponse),
        (
            status = 400,
            description = "Empty patch, invalid/duplicate name, invalid description, unknown Space \
                or project, bounded thread, or malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: updating a channel needs one in either mode",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Main, a configured agent's room, a family room, or a Space move that \
                violates roster isolation",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
        (
            status = 409,
            description = "Stale groupBriefVersion conflict (`group_brief_conflict`)",
            body = GroupBriefConflictBody
        ),
    )
)]
#[expect(
    clippy::too_many_lines,
    reason = "parses patch fields, updates room, emits brief/lead event pills, and returns RoomUpdateResponse"
)]
pub(super) async fn update_room(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let patch_body = match body.and_then(|JsonBody(value)| Valid::<RoomPatchBody>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    let expected_group_brief_version = patch_body
        .group_brief_version
        .map(|v| i32::try_from(v).unwrap_or(i32::MAX));
    let req = patch_body.update;
    let description = match req.description {
        Patch::Keep => DescriptionUpdate::Keep,
        Patch::Clear => DescriptionUpdate::Clear,
        Patch::Set(text) => DescriptionUpdate::Set(text),
    };
    let group_brief = match req.group_brief {
        Patch::Keep => DescriptionUpdate::Keep,
        Patch::Clear => DescriptionUpdate::Clear,
        Patch::Set(text) => DescriptionUpdate::Set(text),
    };
    let lead_agent_id = match req.lead_agent_id {
        Patch::Keep => LeadAgentUpdate::Keep,
        Patch::Clear => LeadAgentUpdate::Clear,
        Patch::Set(id) => match opensecond_core::agents::AgentId::parse(id.as_str().trim()) {
            Ok(agent_id) => LeadAgentUpdate::Set(agent_id),
            Err(_) => {
                return refusal(
                    StatusCode::BAD_REQUEST,
                    format!("{:?} is not an Agent", id.as_str()),
                );
            }
        },
    };
    let project = match req.project_id {
        Patch::Keep => ProjectUpdate::Keep,
        Patch::Clear => ProjectUpdate::Clear,
        Patch::Set(pid) => ProjectUpdate::Set {
            id: Some(CoreProjectId::new(pid.get())),
            name: None,
        },
    };
    let room_patch = RoomPatch {
        name: req.name,
        description,
        group_brief,
        expected_group_brief_version,
        lead_agent_id,
        project,
        space_id: req.space_id.map(SpaceId::new),
        target: RoomTargetPatch::Keep,
        archived: req.archived,
    };
    let before_room = app.rooms().store().get(room).await.ok().flatten();
    let managed = match app.rooms().update_by_id(room, room_patch).await {
        Ok(managed) => managed,
        Err(error) => return update_failure(error),
    };
    if before_room.as_ref().and_then(|r| r.group_brief.as_deref()) != managed.group_brief.as_deref()
        && let Err(error) = app
            .group_info()
            .emit_brief_updated_event(
                room,
                managed.group_brief_version,
                managed.group_brief_updated_by.as_deref(),
                managed.group_brief.is_none(),
            )
            .await
    {
        tracing::warn!(%error, room = %managed.room.id, "failed to emit brief_updated event pill");
    }
    if before_room.as_ref().and_then(|r| r.lead_agent_id.as_ref()) != managed.lead_agent_id.as_ref()
    {
        app.agent_turns().forget_room(room).await;
        if let Err(error) = app
            .group_info()
            .emit_lead_changed_from_patch(
                room,
                before_room.as_ref().and_then(|r| r.lead_agent_id.as_ref()),
                managed.lead_agent_id.as_ref(),
            )
            .await
        {
            tracing::warn!(%error, room = %managed.room.id, "failed to emit lead_changed event pill");
        }
    }
    if let Err(error) = app
        .activity()
        .note(format!(
            "Updated room \"{}\" (#{})",
            managed.room.name, managed.room.id
        ))
        .await
    {
        tracing::warn!(%error, room = %managed.room.id, "failed to record room update activity");
    }
    Json(RoomUpdateResponse {
        id: room_to_api(managed.room.id),
        name: managed.room.name.clone(),
        space_id: managed.space_id.get(),
        visibility: managed.visibility,
        kind: managed.kind,
        description: managed.description,
        group_brief: managed.group_brief,
        group_brief_version: u32::try_from(managed.group_brief_version.max(0)).unwrap_or(0),
        group_brief_updated_by: managed.group_brief_updated_by,
        lead_agent_id: managed
            .lead_agent_id
            .as_ref()
            .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
        project_id: managed.room.project.map(project_to_api),
        project_name: managed.project_name,
        archived: managed.room.is_archived(),
    })
    .into_response()
}

/// Permanently deletes a channel, its messages, and its bounded child task threads while
/// keeping tasks created in it. Refuses `Main`, configured agent primary rooms, family rooms,
/// and bounded task threads.
#[utoipa::path(
    delete,
    path = "/api/rooms/{id}",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The channel's room id")),
    responses(
        (status = 200, description = "The channel was permanently deleted", body = OkReply),
        (
            status = 400,
            description = "The room is a bounded task thread, not a channel",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: deleting a channel needs one in either mode",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "Main, a configured agent's room, or a family room cannot be deleted",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn delete_room(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let to_stop = match app.rooms().prepare_delete(room).await {
        Ok(ids) => ids,
        Err(error) => return delete_failure(error),
    };
    for rid in to_stop {
        app.talk().stop_room(rid).await;
    }
    let deleted = match app.rooms().delete_confirmed(room).await {
        Ok(deleted) => deleted,
        Err(error) => return delete_failure(error),
    };
    let occurred_at = app.clock().now();
    for rid in &deleted.removed_room_ids {
        app.agent_turns().forget_room(*rid).await;
        app.plugins()
            .hooks()
            .on_room_deleted(opensecond_plugin_sdk::RoomDeletedEvent {
                room_id: *rid,
                space_id: None,
                occurred_at,
            });
    }
    if let Err(error) = app
        .activity()
        .note(format!(
            "Deleted channel \"{}\" (#{})",
            deleted.room.name, deleted.room.id
        ))
        .await
    {
        tracing::warn!(%error, room = %deleted.room.id, "failed to record channel deletion activity");
    }
    Json(OkReply::OK).into_response()
}

/// Replaces a Scope's roster: its Agents, each with its mode (`active`, `listen` or `mention`),
/// role (`member` or `thread_guest`) and lane policy; and, with `visibility`, makes a Channel `#`
/// public or `🔒` private. An Agent that joins starts reading from now on, not the history.
#[utoipa::path(
    put,
    path = "/api/rooms/{id}/agents",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = RosterChange,
    responses(
        (status = 200, description = "The Scope with its new roster", body = ScopeView),
        (
            status = 400,
            description = "An unknown Agent, mode, role, lane policy or visibility, a guest in a \
                Channel, a shared lane in a private Channel, or a malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: changing a roster needs one in either mode",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "An Agent belongs to another Space or is an external-principal Agent barred from this Channel",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn set_agents(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    update_roster(app, device, path, body).await
}

/// Replaces a Scope's roster with strict Space and principal isolation (`PUT /api/rooms/{id}/roster`).
#[utoipa::path(
    put,
    path = "/api/rooms/{id}/roster",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = RosterChange,
    responses(
        (status = 200, description = "The Scope with its new roster", body = ScopeView),
        (
            status = 400,
            description = "An unknown Agent, mode, role, lane policy or visibility, a guest in a \
                Channel, a shared lane in a private Channel, or a malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: changing a roster needs one in either mode",
            body = ErrorBody
        ),
        (
            status = 403,
            description = "An Agent belongs to another Space or is an external-principal Agent barred from this Channel",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn set_roster(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    update_roster(app, device, path, body).await
}

/// Explicitly invites an Agent (including cross-Space internal specialists and external-principal
/// agents) into a bounded Thread or Task as an isolated `thread_guest`.
#[utoipa::path(
    post,
    path = "/api/rooms/{id}/guests",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The bounded Thread or Task room's id")),
    request_body = NewThreadGuest,
    responses(
        (status = 200, description = "The Scope with the invited guest", body = ScopeView),
        (
            status = 400,
            description = "Ongoing Channel (`guest_in_channel`), unknown Agent, invalid mode, or malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: inviting a guest needs one in either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn invite_guest(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let Some(new) = parse::<NewThreadGuest>(body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "say who to invite: { agent, mode }",
        );
    };
    answer(app.scope_routes().invite_guest(room, new).await)
}

async fn update_roster(
    app: AppState,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let Some(change) = parse::<RosterChange>(body) else {
        return refusal(
            StatusCode::BAD_REQUEST,
            "say the roster: { agents: [{ agent, mode }] }",
        );
    };
    answer(app.scope_routes().set_roster(room, change).await)
}

/// Stars a Scope for the person: it is listed under Starred, in the order starred.
#[utoipa::path(
    put,
    path = "/api/rooms/{id}/star",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The Scope, starred", body = ScopeView),
        (
            status = 401,
            description = "No signed-in device: starring needs one in either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn star(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    starring(app, device, path, true).await
}

/// Unstars a Scope for the person.
#[utoipa::path(
    delete,
    path = "/api/rooms/{id}/star",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The Scope, not starred", body = ScopeView),
        (
            status = 401,
            description = "No signed-in device: unstarring needs one in either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn unstar(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    starring(app, device, path, false).await
}

/// Lets someone from outside the Space into a Scope: a guest in a Thread or a Task (the
/// default; they see that one conversation and nothing above it), or a member of a Channel.
#[utoipa::path(
    post,
    path = "/api/rooms/{id}/external",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = NewExternalConnection,
    responses(
        (status = 200, description = "The connection made", body = ExternalConnection),
        (
            status = 400,
            description = "No address, an unknown role, a guest in a Channel, or a malformed body",
            body = ErrorBody
        ),
        (
            status = 401,
            description = "No signed-in device: inviting needs one in either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn invite(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let Some(new) = parse::<NewExternalConnection>(body) else {
        return refusal(StatusCode::BAD_REQUEST, "say who: { address, name, role }");
    };
    answer(app.scope_routes().invite(room, new).await)
}

/// Takes an external connection back: the person no longer sees the Scope.
#[utoipa::path(
    delete,
    path = "/api/external/{id}",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The connection's id")),
    responses(
        (status = 200, description = "Taken back", body = OkReply),
        (
            status = 401,
            description = "No signed-in device: taking an invitation back needs one in either mode",
            body = ErrorBody
        ),
        (status = 404, description = "No such standing connection", body = ErrorBody),
    )
)]
pub(super) async fn revoke(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path(id)) = path else {
        return not_found();
    };
    match app.scope_routes().revoke(id).await {
        Ok(true) => Json(OkReply::OK).into_response(),
        Ok(false) => not_found(),
        Err(error) => failure(error),
    }
}

async fn starring(
    app: AppState,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    on: bool,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    answer(app.scope_routes().star(room, on).await)
}

fn room_of(path: Result<Path<i64>, PathRejection>) -> Option<RoomId> {
    let Path(id) = path.ok()?;
    (id > 0).then(|| RoomId::new(id))
}

fn parse<T: serde::de::DeserializeOwned>(body: Result<JsonBody, Invalid>) -> Option<T> {
    let JsonBody(value) = body.ok()?;
    serde_json::from_value::<T>(value).ok()
}

fn refusal(status: StatusCode, text: impl Into<String>) -> Response {
    (status, Json(ErrorBody::new(text))).into_response()
}

fn refusal_coded(status: StatusCode, text: impl Into<String>, code: &'static str) -> Response {
    (status, Json(ErrorBody::with_code(text, code))).into_response()
}

fn not_found() -> Response {
    refusal(StatusCode::NOT_FOUND, "no such room")
}

fn answer<T: serde::Serialize>(result: Result<T, ScopeError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(error) => failure(error),
    }
}

fn failure(error: ScopeError) -> Response {
    match error {
        ScopeError::NotFound => not_found(),
        ScopeError::Refused {
            message,
            code: Some(code),
        } => refusal_coded(StatusCode::BAD_REQUEST, message, code),
        ScopeError::Refused {
            message,
            code: None,
        } => refusal(StatusCode::BAD_REQUEST, message),
        ScopeError::Forbidden { message, code } => {
            refusal_coded(StatusCode::FORBIDDEN, message, code)
        }
        ScopeError::Database(error) => {
            tracing::error!(%error, "a Scope route failed");
            ApiError::Internal.into_response()
        }
    }
}

fn update_failure(error: RoomManageError) -> Response {
    match error {
        RoomManageError::NoRoom(_) => not_found(),
        RoomManageError::Protected { message, code }
        | RoomManageError::Forbidden { message, code } => {
            refusal_coded(StatusCode::FORBIDDEN, message, code)
        }
        RoomManageError::TaskThreadNotChannel => refusal_coded(
            StatusCode::BAD_REQUEST,
            error.to_string(),
            "task_thread_not_channel",
        ),
        RoomManageError::BriefVersionConflict {
            current_brief,
            current_version,
            updated_by,
        } => (
            StatusCode::CONFLICT,
            Json(GroupBriefConflictBody {
                error: "Group brief was updated elsewhere. Showing the latest version.".to_owned(),
                code: "group_brief_conflict".to_owned(),
                group_brief: current_brief,
                group_brief_version: u32::try_from(current_version.max(0)).unwrap_or(0),
                group_brief_updated_by: updated_by,
            }),
        )
            .into_response(),
        RoomManageError::InvalidName(_)
        | RoomManageError::DuplicateName { .. }
        | RoomManageError::NoProject(_)
        | RoomManageError::NoSpace(_)
        | RoomManageError::Refused(_) => refusal(StatusCode::BAD_REQUEST, error.to_string()),
        RoomManageError::Database(err) => {
            tracing::error!(error = %err, "updating a room failed");
            ApiError::Internal.into_response()
        }
    }
}

fn delete_failure(error: RoomDeleteError) -> Response {
    match error {
        RoomDeleteError::NotFound => not_found(),
        RoomDeleteError::MainProtected => refusal_coded(
            StatusCode::FORBIDDEN,
            error.to_string(),
            "main_room_protected",
        ),
        RoomDeleteError::AgentRoomProtected => refusal_coded(
            StatusCode::FORBIDDEN,
            error.to_string(),
            "agent_room_protected",
        ),
        RoomDeleteError::FamilyRoomProtected => refusal_coded(
            StatusCode::FORBIDDEN,
            error.to_string(),
            "family_room_protected",
        ),
        RoomDeleteError::TaskThreadNotChannel => refusal_coded(
            StatusCode::BAD_REQUEST,
            error.to_string(),
            "task_thread_not_channel",
        ),
        RoomDeleteError::BriefVersionConflict { .. } => refusal_coded(
            StatusCode::CONFLICT,
            error.to_string(),
            "group_brief_conflict",
        ),
        RoomDeleteError::Database(err) => {
            tracing::error!(error = %err, "deleting a channel failed");
            ApiError::Internal.into_response()
        }
    }
}

/// Complete Group Info payload for a channel: Space name, editable group brief, members with
/// participation modes and history sharing, notification state, and counts.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/info",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room or channel's id")),
    responses(
        (status = 200, description = "Group Info payload", body = GroupInfoResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn get_info(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    let Some(room) = room_of(path) else {
        return not_found();
    };
    group_answer(app.group_info().get_info(room).await)
}

/// Adds one or more agents (same-Space teammates or isolated cross-Space Guests) to a group
/// channel and emits centered system event pills.
#[utoipa::path(
    post,
    path = "/api/rooms/{id}/members",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The group channel's room id")),
    request_body = AddGroupMembersRequest,
    responses(
        (status = 200, description = "Updated Group Info and emitted event pills", body = GroupMemberMutationResponse),
        (status = 400, description = "Direct DM, empty/duplicate request, unknown/disabled/existing agent, or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device: adding members needs one in either mode", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn add_members(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let req = match body.and_then(|JsonBody(value)| Valid::<AddGroupMembersRequest>::check(value)) {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    group_answer(app.group_info().add_members(room, req).await)
}

/// Updates a group member's canonical mode, Lead flag, and/or past-history sharing setting.
#[utoipa::path(
    patch,
    path = "/api/rooms/{id}/members/{agent_id}",
    tag = "rooms",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "The group channel's room id"),
        ("agent_id" = String, Path, description = "The agent's id")
    ),
    request_body = UpdateGroupMemberRequest,
    responses(
        (status = 200, description = "Updated Group Info and emitted event pills", body = GroupMemberMutationResponse),
        (status = 400, description = "Direct DM, empty patch, invalid agent id, or malformed body", body = ErrorBody),
        (status = 401, description = "No signed-in device: updating members needs one in either mode", body = ErrorBody),
        (status = 404, description = "No such room or group member", body = ErrorBody),
    )
)]
pub(super) async fn update_member(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<(i64, String)>, PathRejection>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((raw_room, agent_id))) = path else {
        return not_found();
    };
    if raw_room <= 0 {
        return not_found();
    }
    let req = match body.and_then(|JsonBody(value)| Valid::<UpdateGroupMemberRequest>::check(value))
    {
        Ok(Valid(req)) => req,
        Err(error) => return error.into_response(),
    };
    group_answer(
        app.group_info()
            .update_member(RoomId::new(raw_room), &agent_id, req)
            .await,
    )
}

/// Removes an agent member from a group channel and emits a centered system event pill.
#[utoipa::path(
    delete,
    path = "/api/rooms/{id}/members/{agent_id}",
    tag = "rooms",
    security(("bearer" = [])),
    params(
        ("id" = i64, Path, description = "The group channel's room id"),
        ("agent_id" = String, Path, description = "The agent's id")
    ),
    responses(
        (status = 200, description = "Updated Group Info and emitted event pill", body = GroupMemberMutationResponse),
        (status = 400, description = "Direct DM or invalid agent id", body = ErrorBody),
        (status = 401, description = "No signed-in device: removing members needs one in either mode", body = ErrorBody),
        (status = 404, description = "No such room or group member", body = ErrorBody),
    )
)]
pub(super) async fn remove_member(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<(i64, String)>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Ok(Path((raw_room, agent_id))) = path else {
        return not_found();
    };
    if raw_room <= 0 {
        return not_found();
    }
    group_answer(
        app.group_info()
            .remove_member(RoomId::new(raw_room), &agent_id)
            .await,
    )
}

/// Grouped `@mention` candidates for a group channel: current members vs agents available for
/// 1-tap add (including cross-Space Guest metadata).
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/mention-candidates",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The group channel's room id"), MentionCandidatesQuery),
    responses(
        (status = 200, description = "Grouped @mention candidates", body = MentionCandidatesResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn mention_candidates(
    State(app): State<AppState>,
    _viewer: Viewer,
    path: Result<Path<i64>, PathRejection>,
    query: Result<Query<MentionCandidatesQuery>, QueryRejection>,
) -> Response {
    let Some(room) = room_of(path) else {
        return not_found();
    };
    let q = query.ok().and_then(|Query(inner)| inner.q);
    group_answer(
        app.group_info()
            .mention_candidates(room, q.as_deref())
            .await,
    )
}

fn group_answer<T: serde::Serialize>(result: Result<T, GroupInfoError>) -> Response {
    match result {
        Ok(value) => Json(value).into_response(),
        Err(GroupInfoError::NotFound(message)) => refusal(StatusCode::NOT_FOUND, message),
        Err(GroupInfoError::Refused {
            message,
            code: Some(code),
        }) => refusal_coded(StatusCode::BAD_REQUEST, message, code),
        Err(GroupInfoError::Refused {
            message,
            code: None,
        }) => refusal(StatusCode::BAD_REQUEST, message),
        Err(GroupInfoError::Forbidden { message, code }) => {
            refusal_coded(StatusCode::FORBIDDEN, message, code)
        }
        Err(GroupInfoError::Database(error)) => {
            tracing::error!(%error, "a Group Info route failed");
            ApiError::Internal.into_response()
        }
    }
}
