//! The rooms, across the assistant's sessions: handing something to another room
//! (`room_send`), reading every room's messages and state (`rooms`), and creating, updating, or
//! archiving rooms (`room_create`, `room_update`, `room_archive`).

#![expect(
    clippy::option_option,
    reason = "a partial change: left out is unchanged, null clears"
)]

use jiff::{SignedDuration, Timestamp};
use opensecond_core::task::ProjectId;
use opensecond_core::{RoomId, SpaceId};
use serde::{Deserialize, Deserializer};

use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::convert::{project_to_api, room_to_api};
use crate::services::rooms::{
    ManagedRoom, NewRoom, ProjectUpdate, RoomManageError, RoomSendError, RoomTargetInput,
    RoomTargetPatch, RoomUpdate as ServiceRoomUpdate,
};

/// Characters of a handed-over text the activity log keeps.
const LOGGED: usize = 80;

/// Accepts either a string (`"Atlas"`, `"2"`) or a JSON integer (`2`) as a room selector string.
fn string_or_id<'de, D>(deserializer: D) -> Result<String, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Raw {
        Text(String),
        Int(i64),
        Uint(u64),
    }
    match Raw::deserialize(deserializer)? {
        Raw::Text(text) => Ok(text),
        Raw::Int(id) => Ok(id.to_string()),
        Raw::Uint(id) => Ok(id.to_string()),
    }
}

fn parse_project_id(raw: i64) -> Result<ProjectId, String> {
    if raw > 0 {
        Ok(ProjectId::new(raw))
    } else {
        Err(format!(
            "Invalid project_id: {raw} (must be a positive integer)."
        ))
    }
}

fn parse_space_id(raw: i64) -> Result<SpaceId, String> {
    if raw > 0 {
        Ok(SpaceId::new(raw))
    } else {
        Err(format!(
            "Invalid space_id: {raw} (must be a positive integer)."
        ))
    }
}

/// Hands something to another room.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomSend;

/// `room_send`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RoomSendArgs {
    /// Main, or the room's name (or its number).
    #[garde(length(min = 1, max = 200))]
    room: String,
    /// What that room needs to know and do, in a few lines.
    #[garde(length(min = 3, max = 20_000))]
    text: String,
}

impl Tool for RoomSend {
    type Args = RoomSendArgs;

    fn name(&self) -> &'static str {
        "room_send"
    }

    fn description(&self) -> &'static str {
        "Post something into a room/channel you are a member of (or, for Main, any owner room): \
         it lands there as a note and wakes that room's session. Rooms keep strict membership \
         and Space boundaries. To message another agent directly (without joining its private \
         DM room), use `agent_send` with its agent id instead."
    }

    async fn call(&self, ctx: &ToolContext, args: RoomSendArgs) -> Result<ToolOutput, ToolError> {
        let caller = super::agent_set::calling_agent(ctx).await?;
        if !caller.id.is_main() {
            return send_as_agent(ctx, &caller, &args).await;
        }

        match ctx.app.rooms().send(ctx.room, &args.room, &args.text).await {
            Ok(room) => {
                let to = if room.id == RoomId::MAIN {
                    "Main".to_owned()
                } else {
                    format!("the {} room", room.name)
                };
                let shown = opensecond_core::message::preview(&args.text, LOGGED);
                ctx.app
                    .activity()
                    .note(format!("Handed to {to}: {shown}"))
                    .await
                    .map_err(ToolError::failed)?;
                Ok(ToolOutput::text(format!("Sent to {to}; it wakes with it.")))
            }
            Err(error @ (RoomSendError::NoRoom(_) | RoomSendError::SameRoom)) => {
                Ok(ToolOutput::error(format!("Not sent: {error}")))
            }
            Err(error) => Err(ToolError::failed(error)),
        }
    }
}

async fn send_as_agent(
    ctx: &ToolContext,
    caller: &opensecond_core::agents::Agent,
    args: &RoomSendArgs,
) -> Result<ToolOutput, ToolError> {
    let Some(target) = ctx
        .app
        .rooms()
        .find_for_agent(caller, &args.room)
        .await
        .map_err(ToolError::failed)?
    else {
        return Ok(ToolOutput::error(format!(
            "Not sent: no room matching '{}'.",
            args.room.trim()
        )));
    };
    if let Some(blocked) = check_agent_post_policy(ctx, caller, target.id).await? {
        return Ok(blocked);
    }
    if let Err(limit_err) = ctx.app.rooms().check_and_record_agent_post(&caller.id) {
        return Ok(ToolOutput::error(limit_err));
    }
    let now = ctx.app.clock().now();
    let stored = ctx
        .app
        .messages()
        .append_attributed(
            opensecond_core::message::NewMessage {
                room: target.id,
                author: opensecond_core::message::Author::Assistant,
                text: args.text.clone(),
                reply_to: None,
            },
            Some(&caller.id),
            1,
            None,
            now,
        )
        .await
        .map_err(ToolError::failed)?;
    let shown = opensecond_core::message::preview(&args.text, LOGGED);
    ctx.app
        .activity()
        .note(format!(
            "{} posted in {}: {shown}",
            caller.name, target.name
        ))
        .await
        .map_err(ToolError::failed)?;
    let own_answers = ctx.app.talk().dispatch_agent_post(target.id, &stored).await;
    if own_answers
        && target.id != ctx.room
        && let Err(err) = ctx.app.wake().nudge(target.id).await
    {
        tracing::warn!(%err, room = %target.id, "failed waking room after agent post");
    }
    Ok(ToolOutput::text(format!(
        "Posted in {} (message {}).",
        target.name, stored.id
    )))
}

async fn check_agent_post_policy(
    ctx: &ToolContext,
    caller: &opensecond_core::agents::Agent,
    target_room_id: RoomId,
) -> Result<Option<ToolOutput>, ToolError> {
    let meta = ctx
        .app
        .agent_turns()
        .scopes()
        .store()
        .meta(target_room_id)
        .await
        .map_err(ToolError::failed)?;
    let target_space = meta.as_ref().map_or(SpaceId::PERSONAL, |m| m.space);
    let target_lifetime = meta.map_or(opensecond_core::scope::ScopeLifetime::Ongoing, |m| {
        m.lifetime
    });
    let membership = ctx
        .app
        .agent_turns()
        .scopes()
        .store()
        .roster(target_room_id)
        .await
        .map_err(ToolError::failed)?
        .into_iter()
        .find(|entry| entry.agent == caller.id)
        .map(|entry| entry.role);
    let is_family = match ctx.app.family() {
        Some(family) => family
            .store()
            .person_of(target_room_id)
            .await
            .map_err(ToolError::failed)?
            .is_some(),
        None => false,
    };
    let decision = opensecond_core::room_post::evaluate_room_post_access(
        &opensecond_core::room_post::RoomPostAccessInput {
            actor_agent_id: caller.id.clone(),
            actor_home_space: caller.home_space,
            actor_principal_kind: caller.principal_kind,
            actor_enabled: caller.enabled,
            target_room_id,
            target_room_space: target_space,
            target_room_lifetime: target_lifetime,
            target_is_family_room: is_family,
            target_is_external_bridge: false,
            send_as_owner: false,
            membership,
        },
    );
    match decision {
        opensecond_core::room_post::RoomPostDecision::Deny { code, reason } => {
            if code == "not_room_member"
                && let Some(target_agent) = ctx
                    .app
                    .agent_conversations()
                    .agent_for_dm_room(target_room_id)
                    .await
                    .map_err(ToolError::failed)?
            {
                let sender_is_guest = ctx
                    .identity
                    .as_ref()
                    .is_some_and(opensecond_core::execution::ExecutionIdentity::is_guest);
                if matches!(
                    opensecond_core::agent_message::evaluate_agent_message_access(
                        &opensecond_core::agent_message::AgentMessageAccessInput {
                            sender_id: caller.id.clone(),
                            sender_principal_kind: caller.principal_kind,
                            sender_home_space: caller.home_space,
                            sender_enabled: caller.enabled,
                            sender_is_guest,
                            target_id: target_agent.id.clone(),
                            target_principal_kind: target_agent.principal_kind,
                            target_home_space: target_agent.home_space,
                            target_enabled: target_agent.enabled,
                        },
                    ),
                    opensecond_core::agent_message::AgentMessageDecision::AllowDirect
                ) {
                    return Ok(Some(ToolOutput::error(format!(
                        "{code}: {reason} Agents are not rooms—use agent_send(agent=\"{}\", text=...) to message {} directly without joining their private DM room.",
                        target_agent.id, target_agent.name
                    ))));
                }
            }
            Ok(Some(ToolOutput::error(format!("{code}: {reason}"))))
        }
        opensecond_core::room_post::RoomPostDecision::RequireApproval { reason } => Ok(Some(
            ToolOutput::error(format!("approval_required: {reason}")),
        )),
        opensecond_core::room_post::RoomPostDecision::AllowDirect => Ok(None),
    }
}

/// What was said in every room, and how each is now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rooms;

/// `rooms`' arguments.
#[derive(Clone, Debug, Default, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RoomsArgs {
    /// An ISO time; the last 24 hours when left out.
    #[garde(length(max = 64))]
    since: Option<String>,
    /// Only this room (its name).
    #[garde(length(max = 200))]
    room: Option<String>,
}

/// One room as `rooms` shows it now.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RoomNow {
    id: opensecond_api::ids::RoomId,
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<opensecond_api::ids::ProjectId>,
    status: opensecond_api::tasks::ProjectStatus,
    unread: u32,
    needs: u32,
    ask: Option<String>,
    busy: bool,
    last_at: Option<opensecond_api::time::Timestamp>,
}

impl Tool for Rooms {
    type Args = RoomsArgs;

    fn name(&self) -> &'static str {
        "rooms"
    }

    fn description(&self) -> &'static str {
        "What was said in every room (the owner's messages and your answers, last 12 each) \
         since a time, and each room's state now (unread, waiting on the owner, working). For \
         the morning brief, the evening wrap, and questions across projects."
    }

    async fn call(&self, ctx: &ToolContext, args: RoomsArgs) -> Result<ToolOutput, ToolError> {
        let only = match args.room.as_deref().filter(|name| !name.trim().is_empty()) {
            Some(name) => match ctx
                .app
                .rooms()
                .find(name)
                .await
                .map_err(ToolError::failed)?
            {
                Some(room) => Some(room.id),
                None => return Ok(ToolOutput::text(format!("No room \"{name}\"."))),
            },
            None => None,
        };
        let now = ctx.app.clock().now();
        let since = match args.since.as_deref() {
            Some(since) => since
                .parse::<Timestamp>()
                .map_err(|_| ToolError::Invalid(format!("since: {since:?} is not an ISO time")))?,
            None => now
                .checked_sub(SignedDuration::from_hours(24))
                .unwrap_or(now),
        };
        let said = ctx
            .app
            .rooms()
            .said_since(since, only)
            .await
            .map_err(ToolError::failed)?;
        let said = if said.is_empty() {
            "Nothing said in any room since then.".to_owned()
        } else {
            said
        };
        let state = ctx
            .app
            .state()
            .state(RoomId::MAIN)
            .await
            .map_err(ToolError::failed)?;
        let rooms: Vec<RoomNow> = state
            .rooms
            .into_iter()
            .map(|row| RoomNow {
                id: row.id,
                name: row.name,
                project: row.project,
                status: row.status,
                unread: row.unread,
                needs: row.needs,
                ask: row.ask,
                busy: row.busy,
                last_at: row.last_at,
            })
            .collect();
        let now = serde_json::to_string_pretty(&rooms).map_err(ToolError::failed)?;
        Ok(ToolOutput::text(format!("{said}\n\nNow:\n{now}")))
    }
}

/// Structured reply returned by `room_create`, `room_update`, and `room_archive`.
#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct RoomToolReply {
    id: opensecond_api::ids::RoomId,
    name: String,
    space_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    project: Option<opensecond_api::ids::ProjectId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_name: Option<String>,
    archived: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    target: Option<opensecond_api::room_target::RoomTarget>,
    message: String,
}

impl RoomToolReply {
    fn from_managed(managed: ManagedRoom, message: String) -> Self {
        Self {
            id: room_to_api(managed.room.id),
            name: managed.room.name.clone(),
            space_id: managed.space_id.get(),
            project: managed.room.project.map(project_to_api),
            project_name: managed.project_name,
            archived: managed.room.is_archived(),
            target: managed.target,
            message,
        }
    }
}

fn manage_error(error: RoomManageError) -> Result<ToolOutput, ToolError> {
    match error {
        RoomManageError::Database(cause) => Err(ToolError::failed(cause)),
        other => Ok(ToolOutput::error(other.to_string())),
    }
}

/// Creates a new top-level room, optionally linked to a project and pinned to a runner hut folder.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomCreate;

/// `room_create`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RoomCreateArgs {
    /// Display name for the new room (unique across top-level rooms).
    #[garde(length(min = 1, max = 120))]
    name: String,
    /// Optional project id to link this room to.
    #[garde(skip)]
    project_id: Option<i64>,
    /// Optional project name (or numeric id) to link this room to.
    #[garde(length(max = 200))]
    project: Option<String>,
    /// Optional owning Space id for the new room (must be a positive integer).
    #[garde(skip)]
    space_id: Option<i64>,
    /// Optional runner hut name (`machines` lists available huts; if omitted with `cwd`, the
    /// sole configured runner hut is selected).
    #[garde(length(max = 120))]
    machine: Option<String>,
    /// Optional working folder on the runner hut (`~/` is the hut's home folder).
    #[garde(length(max = 500))]
    cwd: Option<String>,
    /// Whether the pinned room uses an isolated git worktree made from `cwd`.
    #[garde(skip)]
    worktree: Option<bool>,
}

impl Tool for RoomCreate {
    type Args = RoomCreateArgs;

    fn name(&self) -> &'static str {
        "room_create"
    }

    fn description(&self) -> &'static str {
        "Create a new conversation room on user request. Optionally set its Space (`space_id`), \
         link it to a project (`project_id` or `project` name), and/or pin its working folder on \
         a runner hut (`cwd`, optional `machine` and `worktree`). When `space_id` is omitted and \
         existing active rooms for the linked project share one Space, that Space is inherited. \
         Broadcasts a live room-list update so the room appears immediately in the switcher."
    }

    async fn call(&self, ctx: &ToolContext, args: RoomCreateArgs) -> Result<ToolOutput, ToolError> {
        let project_id = match args.project_id.map(parse_project_id).transpose() {
            Ok(id) => id,
            Err(msg) => return Ok(ToolOutput::error(msg)),
        };
        let space_id = match args.space_id.map(parse_space_id).transpose() {
            Ok(id) => id,
            Err(msg) => return Ok(ToolOutput::error(msg)),
        };
        let new = NewRoom {
            name: args.name,
            project_id,
            project_name: args.project,
            space_id,
            target: RoomTargetInput {
                machine: args.machine,
                cwd: args.cwd,
                worktree: args.worktree,
            },
        };
        match ctx.app.rooms().create(new).await {
            Ok(managed) => {
                ctx.app
                    .activity()
                    .note(format!(
                        "Created room \"{}\" (#{})",
                        managed.room.name, managed.room.id
                    ))
                    .await
                    .map_err(ToolError::failed)?;
                let message = format!(
                    "Created room \"{}\" (#{}).",
                    managed.room.name, managed.room.id
                );
                ToolOutput::json(&RoomToolReply::from_managed(managed, message))
            }
            Err(error) => manage_error(error),
        }
    }
}

/// Updates an existing room: renames it, links or unlinks a project, updates its hut folder, or
/// archives/restores it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomUpdate;

/// `room_update`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RoomUpdateArgs {
    /// The room to update (its name or numeric id).
    #[serde(deserialize_with = "string_or_id")]
    #[garde(length(min = 1, max = 200))]
    room: String,
    /// New display name for the room.
    #[garde(length(min = 1, max = 120))]
    name: Option<String>,
    /// Link to this project id (`null` unlinks any project).
    #[serde(default, deserialize_with = "super::tasks::patch")]
    #[garde(skip)]
    project_id: Option<Option<i64>>,
    /// Link to this project name (`null` unlinks any project).
    #[serde(default, deserialize_with = "super::tasks::patch")]
    #[garde(skip)]
    project: Option<Option<String>>,
    /// Move the room to this Space id (must be a positive integer).
    #[garde(skip)]
    space_id: Option<i64>,
    /// Pin to this runner hut (`null` clears the pinned target back to `auto`).
    #[serde(default, deserialize_with = "super::tasks::patch")]
    #[garde(skip)]
    machine: Option<Option<String>>,
    /// Working folder on the runner hut (`null` clears the pinned target back to `auto`).
    #[serde(default, deserialize_with = "super::tasks::patch")]
    #[garde(skip)]
    cwd: Option<Option<String>>,
    /// Whether a pinned room runs in an isolated git worktree (`true` or `false`).
    #[garde(skip)]
    worktree: Option<bool>,
    /// `true` to archive the room, `false` to restore an archived room.
    #[garde(skip)]
    archived: Option<bool>,
}

impl Tool for RoomUpdate {
    type Args = RoomUpdateArgs;

    fn name(&self) -> &'static str {
        "room_update"
    }

    fn description(&self) -> &'static str {
        "Update an existing room on user request: rename it (`name`), move it to another Space \
         (`space_id`), link or unlink a project (`project_id` / `project`, or `null` to unlink), \
         configure or clear its runner hut folder (`machine`, `cwd`, `worktree`, or `null` to \
         return to `auto`), or restore/archive (`archived`). `Main` and special rooms cannot be \
         modified."
    }

    async fn call(&self, ctx: &ToolContext, args: RoomUpdateArgs) -> Result<ToolOutput, ToolError> {
        let project = match parse_project_update(args.project_id, args.project) {
            Ok(update) => update,
            Err(msg) => return Ok(ToolOutput::error(msg)),
        };
        let space_id = match args.space_id.map(parse_space_id).transpose() {
            Ok(id) => id,
            Err(msg) => return Ok(ToolOutput::error(msg)),
        };
        let target = match parse_target_patch(args.machine, args.cwd, args.worktree) {
            Ok(patch) => patch,
            Err(msg) => return Ok(ToolOutput::error(msg)),
        };
        let update = ServiceRoomUpdate {
            room: args.room,
            name: args.name,
            description: crate::services::rooms::DescriptionUpdate::Keep,
            group_brief: crate::services::rooms::DescriptionUpdate::Keep,
            project,
            space_id,
            target,
            archived: args.archived,
        };
        match ctx.app.rooms().update(update).await {
            Ok(managed) => {
                ctx.app
                    .activity()
                    .note(format!(
                        "Updated room \"{}\" (#{})",
                        managed.room.name, managed.room.id
                    ))
                    .await
                    .map_err(ToolError::failed)?;
                let message = format!(
                    "Updated room \"{}\" (#{}).",
                    managed.room.name, managed.room.id
                );
                ToolOutput::json(&RoomToolReply::from_managed(managed, message))
            }
            Err(error) => manage_error(error),
        }
    }
}

fn parse_project_update(
    project_id: Option<Option<i64>>,
    project_name: Option<Option<String>>,
) -> Result<ProjectUpdate, String> {
    match (project_id, project_name) {
        (None, None) => Ok(ProjectUpdate::Keep),
        (Some(None), None | Some(None)) | (None, Some(None)) => Ok(ProjectUpdate::Clear),
        (Some(None), Some(Some(_))) | (Some(Some(_)), Some(None)) => Err(
            "Conflicting project update: cannot both clear (null) and set a project.".to_owned(),
        ),
        (id_opt, name_opt) => {
            let id = id_opt.flatten().map(parse_project_id).transpose()?;
            let name = name_opt.flatten();
            if name.as_ref().is_some_and(|n| n.chars().count() > 200) {
                return Err("Project name cannot exceed 200 characters.".to_owned());
            }
            Ok(ProjectUpdate::Set { id, name })
        }
    }
}

fn parse_target_patch(
    machine: Option<Option<String>>,
    cwd: Option<Option<String>>,
    worktree: Option<bool>,
) -> Result<RoomTargetPatch, String> {
    let clears = machine == Some(None) || cwd == Some(None);
    let sets_pin = machine.as_ref().is_some_and(Option::is_some)
        || cwd.as_ref().is_some_and(Option::is_some)
        || worktree.is_some();
    if clears && sets_pin {
        return Err(
            "Conflicting target update: cannot both clear (null) and pin machine/cwd/worktree."
                .to_owned(),
        );
    }
    if clears {
        return Ok(RoomTargetPatch::Clear);
    }
    if !sets_pin {
        return Ok(RoomTargetPatch::Keep);
    }
    let machine = machine.flatten();
    if machine.as_ref().is_some_and(|m| m.chars().count() > 120) {
        return Err("Runner machine cannot exceed 120 characters.".to_owned());
    }
    let cwd = cwd.flatten();
    if cwd.as_ref().is_some_and(|c| c.chars().count() > 500) {
        return Err("cwd cannot exceed 500 characters.".to_owned());
    }
    Ok(RoomTargetPatch::Pin {
        machine,
        cwd,
        worktree,
    })
}

/// Archives a room on user request (never `Main`).
#[derive(Clone, Copy, Debug)]
pub(crate) struct RoomArchive;

/// `room_archive`'s arguments.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct RoomArchiveArgs {
    /// The room to archive (its name or numeric id). `Main` cannot be archived.
    #[serde(deserialize_with = "string_or_id")]
    #[garde(length(min = 1, max = 200))]
    room: String,
}

impl Tool for RoomArchive {
    type Args = RoomArchiveArgs;

    fn name(&self) -> &'static str {
        "room_archive"
    }

    fn description(&self) -> &'static str {
        "Archive a room on user request so it leaves the active switcher (can be restored later \
         with `room_update` `archived: false`). Refuses to archive `Main` or special rooms."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        args: RoomArchiveArgs,
    ) -> Result<ToolOutput, ToolError> {
        match ctx.app.rooms().archive(&args.room).await {
            Ok(managed) => {
                if !managed.already_archived {
                    ctx.app
                        .activity()
                        .note(format!(
                            "Archived room \"{}\" (#{})",
                            managed.room.name, managed.room.id
                        ))
                        .await
                        .map_err(ToolError::failed)?;
                }
                let message = if managed.already_archived {
                    format!(
                        "Room \"{}\" (#{}) is already archived.",
                        managed.room.name, managed.room.id
                    )
                } else {
                    format!(
                        "Archived room \"{}\" (#{}).",
                        managed.room.name, managed.room.id
                    )
                };
                ToolOutput::json(&RoomToolReply::from_managed(managed, message))
            }
            Err(error) => manage_error(error),
        }
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::{AgentBase, Family};
    reg.register_room_eager(RoomSend, &[Family, AgentBase]);
    reg.register_room_eager(Rooms, &[]);
    reg.register_room_eager(RoomCreate, &[]);
    reg.register_room_eager(RoomUpdate, &[]);
    reg.register_room_eager(RoomArchive, &[]);
}
