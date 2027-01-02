//! Rooms: Main, and one conversation per project. The state's `rooms` has a line for each, for
//! the room switcher.

use serde::{Deserialize, Serialize};

use crate::ids::{GoalId, MessageId, ProjectId, RoomId, TaskId};
use crate::open_enum::open_enum;
use crate::patch::Patch;
use crate::tasks::ProjectStatus;
use crate::time::{Day, Timestamp};

/// The live stream's SSE event name when a room is created, updated, archived, restored, or deleted.
pub const ROOMS_EVENT: &str = "rooms";

open_enum! {
    /// What changed on a room in [`RoomsEvent`].
    pub enum RoomsChangeKind {
        /// A new room was created.
        Created = "created",
        /// A room's name, linked project, or configuration changed.
        Updated = "updated",
        /// A room was archived.
        Archived = "archived",
        /// An archived room was restored to active.
        Restored = "restored",
        /// A room was permanently deleted.
        Deleted = "deleted",
    }
}

/// Live SSE payload emitted on `event: rooms` (`GET /api/live`) when a room is created,
/// updated, archived, restored, or deleted so clients update their room list immediately.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RoomsEvent {
    /// The affected room.
    pub room: RoomId,
    /// What changed (`created`, `updated`, `archived`, `restored`, `deleted`).
    pub kind: RoomsChangeKind,
    /// The room's current name.
    pub name: String,
    /// The linked project, when linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectId>,
    /// The room's current Space id, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// Whether the room is currently archived.
    #[serde(default)]
    pub archived: bool,
    /// When the change occurred.
    pub at: Timestamp,
}

/// Request body for `PATCH /api/rooms/{id}`: renames a top-level room or channel, updates its
/// description (distilled room card), moves it between Spaces, links or clears a legacy project,
/// or archives/restores it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct RoomUpdateRequest {
    /// New display name (1 to 120 characters, unique case-insensitively across top-level rooms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(length(chars, min = 1, max = 120)))]
    pub name: Option<String>,
    /// Keep (omitted), clear (`null`), or replace the room's description card.
    #[serde(default, skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub description: Patch<String>,
    /// Keep (omitted), clear (`null`), or replace the editable group brief injected into every
    /// participating agent's context.
    #[serde(default, alias = "group_brief", skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub group_brief: Patch<String>,
    /// Keep (omitted), clear (`null`), or set the designated group Lead agent id (separate from
    /// per-member turn-taking mode).
    #[serde(
        default,
        alias = "lead_agent_id",
        skip_serializing_if = "Patch::is_keep"
    )]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<crate::ids::ConfiguredAgentId>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub lead_agent_id: Patch<crate::ids::ConfiguredAgentId>,
    /// Keep (omitted), clear (`null`), or link a legacy project id.
    #[serde(default, alias = "project_id", skip_serializing_if = "Patch::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<ProjectId>))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub project_id: Patch<ProjectId>,
    /// Move the room (and its bounded child threads) to this owning Space id.
    #[serde(default, alias = "space_id", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(range(min = 1)))]
    pub space_id: Option<i64>,
    /// `true` to archive the room, `false` to restore an archived room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub archived: Option<bool>,
}

/// Response body for `PATCH /api/rooms/{id}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RoomUpdateResponse {
    /// The updated room's id.
    pub id: RoomId,
    /// Its current display name.
    pub name: String,
    /// Its owning Space id (`1`: the Personal Space).
    pub space_id: i64,
    /// `public` (`#`) or `private` (`🔒`).
    pub visibility: String,
    /// `ongoing` (a Channel), `direct` (a private 1:1 Agent DM), or `bounded` (a Thread or a Task).
    pub kind: String,
    /// Its description card text, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Editable group brief injected into every participating agent's context, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief change.
    #[serde(default)]
    pub group_brief_version: u32,
    /// Author id of the last group brief change, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Legacy linked project id, when linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<ProjectId>,
    /// Legacy linked project name, when linked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Whether the room is currently archived.
    pub archived: bool,
}

/// Request body accepted by `PATCH /api/rooms/{id}`, extending [`RoomUpdateRequest`] with
/// optional optimistic concurrency checking on `group_brief_version`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct RoomPatchBody {
    /// Core room update fields flattened onto the JSON object.
    #[serde(flatten)]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub update: RoomUpdateRequest,
    /// Optional optimistic concurrency token checked before updating `group_brief`.
    #[serde(
        default,
        alias = "group_brief_version",
        alias = "expectedGroupBriefVersion",
        alias = "expected_group_brief_version",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub group_brief_version: Option<u32>,
}

/// `409 Conflict` payload returned when a `group_brief` write fails optimistic concurrency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GroupBriefConflictBody {
    /// Human-readable conflict description.
    pub error: String,
    /// Machine-readable error code (`"group_brief_conflict"`).
    pub code: String,
    /// Authoritative current server group brief, if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief: Option<String>,
    /// Authoritative current server group brief version counter.
    pub group_brief_version: u32,
    /// Author of the authoritative current server group brief change, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief_updated_by: Option<String>,
}

/// One room's line in the switcher: what waits there and the last thing said.
///
/// The server sends Main first, then the rooms by their last activity, then the quiet ones by
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "wire row mirrors independent boolean flags on the state payload"
)]
pub struct RoomRow {
    /// The room.
    pub id: RoomId,
    /// Its name (Main's, or its project's).
    pub name: String,
    /// Its project; none for Main.
    pub project: Option<ProjectId>,
    /// Its project's goal.
    pub goal: Option<GoalId>,
    /// Whether its project is active (Main always is).
    pub active: bool,
    /// Its project's status; `active` for Main.
    #[serde(default = "ProjectStatus::active")]
    pub status: ProjectStatus,
    /// A paused room's day to come back by itself.
    #[serde(default)]
    pub paused_until: Option<Day>,
    /// The assistant's messages there not seen yet (0 while paused or archived).
    pub unread: u32,
    /// The tasks waiting on the person there.
    pub needs: u32,
    /// The first of those, as one line: what to do.
    pub ask: Option<String>,
    /// The task behind `ask`.
    #[serde(default)]
    pub ask_id: Option<TaskId>,
    /// The assistant is working there now.
    pub busy: bool,
    /// What it is doing, one line, while busy.
    pub doing: Option<String>,
    /// The Agents taking a turn there now, by id (`main` for the owner's assistant): the room's
    /// own, when its turn names it, and any other Agent working on its own lane beside it. Left
    /// out when none is named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working: Vec<String>,
    /// The last thing said there, on one line (`Sent a file` for a file alone).
    pub last: Option<String>,
    /// When.
    pub last_at: Option<Timestamp>,
    /// The person said it (a sidebar shows "You: ").
    #[serde(default)]
    pub last_mine: bool,
    /// The id of the last message said there (events left out); absent when nothing has been
    /// said or on older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_id: Option<MessageId>,
    /// Parent room or parent task thread in the conversation tree; absent on older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<RoomId>,
    /// Task id when this room is a task thread; absent for top-level rooms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<TaskId>,
    /// Anchor message id in `parent` when this room is an anchored task thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<MessageId>,
    /// Per-room notification preferences, when customised; absent when defaults apply or on older servers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<crate::room_notifications::RoomNotificationPrefs>,
    /// Its Space (ADR 0045; `1`: the Personal Space).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<i64>,
    /// `public` (a `#` Channel) or `private` (a `🔒` one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visibility: Option<String>,
    /// `ongoing` (a Channel) or `bounded` (a Thread or a Task).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Whether the person starred it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub starred: Option<bool>,
    /// Its Agents and their modes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agents: Option<Vec<crate::scopes::ScopeAgent>>,
    /// The people from outside its Space let into it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_connections: Option<Vec<crate::scopes::ExternalConnection>>,
    /// Editable group brief, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief change (omitted while `0`).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub group_brief_version: u32,
    /// Author id of the last group brief change, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lead_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// Whether the owner can report messages in this room to the configured `#ops` channel.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_false")]
    pub can_report: bool,
    /// Optional bot/agent currently owning or assigned to this thread (`None` for direct model threads).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assigned_agent_id: Option<crate::ids::ConfiguredAgentId>,
    /// AI model provider family slug (`claude`, `openai`, `gemini`, `openrouter`, `ollama`) for direct threads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_driver: Option<String>,
    /// Short project/repo folder label shown on unified list rows (e.g. `acme-billing`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_name: Option<String>,
    /// Execution device/machine label shown on unified list rows (e.g. `MacBook`, `Office PC`, `Cloud`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_name: Option<String>,
    /// Whether the execution device is currently online, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_online: Option<bool>,
    /// Last seen timestamp of the execution device when offline, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_last_seen: Option<Timestamp>,
    /// Whether the thread executes on the always-on server/Cloud host rather than a personal device.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_false")]
    pub device_is_cloud: bool,
    /// Active git branch name when running in a repository workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Whether the thread uses an isolated git worktree ("Own copy").
    #[serde(default, skip_serializing_if = "crate::serde_util::is_false")]
    pub worktree: bool,
    /// Cumulative lines added in the active workspace diff, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_added: Option<u32>,
    /// Cumulative lines removed in the active workspace diff, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_removed: Option<u32>,
    /// Number of modified files in the active workspace diff, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff_files: Option<u32>,
    /// Linked pull request number (e.g. `412`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_number: Option<u64>,
    /// Linked pull request state (`open`, `merged`, `closed`), when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pr_state: Option<String>,
    /// Whether this thread is settled/finished and belongs in the `Finished (N)` fold.
    #[serde(default, skip_serializing_if = "crate::serde_util::is_false")]
    pub settled: bool,
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires &T"
)]
const fn is_zero(value: &u32) -> bool {
    *value == 0
}

impl RoomRow {
    /// Whether this is Main.
    #[must_use]
    pub fn is_main(&self) -> bool {
        self.id.is_main()
    }

    /// Whether this room is a bounded thread (`kind == "bounded"` or legacy `task` is set).
    #[must_use]
    pub fn is_thread(&self) -> bool {
        self.kind.as_deref() == Some("bounded") || self.task.is_some()
    }

    /// Whether its project is paused: folded away, no badges, back on `paused_until`.
    #[must_use]
    pub fn is_paused(&self) -> bool {
        self.status == ProjectStatus::Paused
    }

    /// Whether its project is archived: out of the switcher.
    #[must_use]
    pub fn is_archived(&self) -> bool {
        self.status == ProjectStatus::Archived
    }
}

/// The rooms as a switcher groups them, each group in the server's order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Switcher<'a> {
    /// Main and the active rooms: the ones to switch between.
    pub open: Vec<&'a RoomRow>,
    /// Paused (and done) projects' rooms: folded at the bottom.
    pub folded: Vec<&'a RoomRow>,
    /// Archived rooms: not in the switcher; listed apart.
    pub archived: Vec<&'a RoomRow>,
}

impl<'a> Switcher<'a> {
    /// Groups the state's rooms, skipping any task threads (`room.is_thread()`).
    ///
    /// ```
    /// use opensecond_api::rooms::{RoomRow, Switcher};
    /// let rooms: Vec<RoomRow> = vec![]; // the state's `rooms`
    /// let switcher = Switcher::new(&rooms);
    /// assert!(switcher.open.is_empty());
    /// ```
    #[must_use]
    pub fn new(rooms: &'a [RoomRow]) -> Self {
        let mut switcher = Self::default();
        for room in rooms {
            if room.is_thread() {
                continue;
            }
            if room.active || room.is_main() {
                switcher.open.push(room);
            } else if room.is_archived() {
                switcher.archived.push(room);
            } else {
                switcher.folded.push(room);
            }
        }
        switcher
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn room(id: i64, active: bool, status: &str) -> RoomRow {
        RoomRow {
            id: RoomId::new(id),
            name: format!("Room {id}"),
            project: (id != 1).then(|| ProjectId::new(id)),
            goal: None,
            active,
            status: ProjectStatus::from(status),
            paused_until: None,
            unread: 0,
            needs: 0,
            ask: None,
            ask_id: None,
            busy: false,
            doing: None,
            working: Vec::new(),
            last: None,
            last_at: None,
            last_mine: false,
            last_id: None,
            parent: (id != 1).then_some(RoomId::MAIN),
            task: None,
            anchor: None,
            notifications: None,
            space: None,
            visibility: None,
            kind: None,
            starred: None,
            agents: None,
            external_connections: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
            can_report: false,
            assigned_agent_id: None,
            provider_driver: None,
            project_name: None,
            device_name: None,
            device_online: None,
            device_last_seen: None,
            device_is_cloud: false,
            branch: None,
            worktree: false,
            diff_added: None,
            diff_removed: None,
            diff_files: None,
            pr_number: None,
            pr_state: None,
            settled: false,
        }
    }

    #[test]
    fn switcher_omits_task_threads() {
        let mut thread = room(9, true, "active");
        thread.task = Some(TaskId::new(42));
        let rooms = [room(1, true, "active"), room(2, true, "active"), thread];
        let switcher = Switcher::new(&rooms);
        let ids: Vec<i64> = switcher.open.iter().map(|r| r.id.get()).collect();
        assert_eq!(ids, [1, 2]);
    }

    #[test]
    fn groups_rooms_like_the_switcher() {
        let rooms = [
            room(1, true, "active"),
            room(2, true, "active"),
            room(3, false, "paused"),
            room(4, false, "archived"),
            room(5, false, "done"),
        ];
        let switcher = Switcher::new(&rooms);
        let ids = |rooms: &[&RoomRow]| rooms.iter().map(|r| r.id.get()).collect::<Vec<_>>();
        assert_eq!(ids(&switcher.open), [1, 2]);
        assert_eq!(ids(&switcher.folded), [3, 5]);
        assert_eq!(ids(&switcher.archived), [4]);
    }

    #[test]
    fn main_stays_open_whatever_it_says() {
        let rooms = [room(1, false, "paused")];
        assert_eq!(Switcher::new(&rooms).open.len(), 1);
    }

    #[test]
    fn legacy_room_row_defaults_and_omits_new_fields() {
        let legacy: RoomRow = serde_json::from_value(serde_json::json!({
            "id": 2,
            "name": "Legacy Room",
            "project": 2,
            "goal": null,
            "active": true,
            "unread": 0,
            "needs": 0,
            "ask": null,
            "busy": false,
            "doing": null,
            "last": null,
            "lastAt": null
        }))
        .unwrap();

        assert_eq!(legacy.assigned_agent_id, None);
        assert_eq!(legacy.provider_driver, None);
        assert_eq!(legacy.project_name, None);
        assert_eq!(legacy.device_name, None);
        assert_eq!(legacy.device_online, None);
        assert_eq!(legacy.device_last_seen, None);
        assert!(!legacy.device_is_cloud);
        assert_eq!(legacy.branch, None);
        assert!(!legacy.worktree);
        assert_eq!(legacy.diff_added, None);
        assert_eq!(legacy.diff_removed, None);
        assert_eq!(legacy.diff_files, None);
        assert_eq!(legacy.pr_number, None);
        assert_eq!(legacy.pr_state, None);
        assert!(!legacy.settled);

        let encoded = serde_json::to_value(&legacy).unwrap();
        for key in [
            "assignedAgentId",
            "providerDriver",
            "projectName",
            "deviceName",
            "deviceOnline",
            "deviceLastSeen",
            "deviceIsCloud",
            "branch",
            "worktree",
            "diffAdded",
            "diffRemoved",
            "diffFiles",
            "prNumber",
            "prState",
            "settled",
        ] {
            assert!(
                encoded.get(key).is_none(),
                "expected default/empty field {key} to be omitted"
            );
        }
    }

    #[test]
    fn unified_list_room_row_round_trips_with_camel_case_keys() {
        let mut row = room(12, true, "active");
        row.assigned_agent_id = Some(crate::ids::ConfiguredAgentId::new("billing-bot"));
        row.provider_driver = Some("claude".to_owned());
        row.project_name = Some("acme-billing".to_owned());
        row.device_name = Some("MacBook".to_owned());
        row.device_online = Some(true);
        row.device_last_seen = Some(Timestamp::new("2026-12-31T10:00:00.000Z"));
        row.device_is_cloud = true;
        row.branch = Some("feat/unified-list".to_owned());
        row.worktree = true;
        row.diff_added = Some(142);
        row.diff_removed = Some(37);
        row.diff_files = Some(5);
        row.pr_number = Some(412);
        row.pr_state = Some("open".to_owned());
        row.settled = true;

        let encoded = serde_json::to_value(&row).unwrap();
        assert_eq!(encoded["assignedAgentId"], "billing-bot");
        assert_eq!(encoded["providerDriver"], "claude");
        assert_eq!(encoded["projectName"], "acme-billing");
        assert_eq!(encoded["deviceName"], "MacBook");
        assert_eq!(encoded["deviceOnline"], true);
        assert_eq!(encoded["deviceLastSeen"], "2026-12-31T10:00:00.000Z");
        assert_eq!(encoded["deviceIsCloud"], true);
        assert_eq!(encoded["branch"], "feat/unified-list");
        assert_eq!(encoded["worktree"], true);
        assert_eq!(encoded["diffAdded"], 142);
        assert_eq!(encoded["diffRemoved"], 37);
        assert_eq!(encoded["diffFiles"], 5);
        assert_eq!(encoded["prNumber"], 412);
        assert_eq!(encoded["prState"], "open");
        assert_eq!(encoded["settled"], true);
        assert_eq!(serde_json::from_value::<RoomRow>(encoded).unwrap(), row);
    }

    #[test]
    fn status_helpers() {
        assert!(room(1, true, "active").is_main());
        assert!(room(3, false, "paused").is_paused());
        assert!(room(4, false, "archived").is_archived());
        assert!(!room(2, true, "active").is_paused());
    }

    #[test]
    fn rooms_event_round_trips_with_camel_case_wire_names() {
        assert_eq!(ROOMS_EVENT, "rooms");
        let created = RoomsEvent {
            room: RoomId::new(7),
            kind: RoomsChangeKind::Created,
            name: "Design".to_owned(),
            project: Some(ProjectId::new(3)),
            space_id: Some(2),
            archived: false,
            at: Timestamp::from("2026-12-05T01:00:00.000Z".to_owned()),
        };
        let encoded = serde_json::to_value(&created).unwrap();
        assert_eq!(
            encoded,
            serde_json::json!({
                "room": 7,
                "kind": "created",
                "name": "Design",
                "project": 3,
                "spaceId": 2,
                "archived": false,
                "at": "2026-12-05T01:00:00.000Z",
            })
        );
        assert_eq!(
            serde_json::from_value::<RoomsEvent>(encoded).unwrap(),
            created
        );

        let archived = RoomsEvent {
            room: RoomId::new(7),
            kind: RoomsChangeKind::Archived,
            name: "Design".to_owned(),
            project: None,
            space_id: None,
            archived: true,
            at: Timestamp::from("2026-12-05T02:00:00.000Z".to_owned()),
        };
        let archived_json = serde_json::to_value(&archived).unwrap();
        assert!(archived_json.get("project").is_none());
        assert!(archived_json.get("spaceId").is_none());
        assert_eq!(
            serde_json::from_value::<RoomsEvent>(archived_json).unwrap(),
            archived
        );

        let deleted = RoomsEvent {
            room: RoomId::new(7),
            kind: RoomsChangeKind::Deleted,
            name: "Design".to_owned(),
            project: None,
            space_id: None,
            archived: false,
            at: Timestamp::from("2026-12-05T03:00:00.000Z".to_owned()),
        };
        let deleted_json = serde_json::to_value(&deleted).unwrap();
        assert_eq!(deleted_json["kind"], "deleted");
        assert_eq!(
            serde_json::from_value::<RoomsEvent>(deleted_json).unwrap(),
            deleted
        );
    }

    #[test]
    fn room_update_request_and_response_round_trip() {
        let keep: RoomUpdateRequest = serde_json::from_str("{}").unwrap();
        assert_eq!(keep.description, Patch::Keep);
        assert_eq!(keep.project_id, Patch::Keep);
        assert_eq!(serde_json::to_string(&keep).unwrap(), "{}");

        let camel: RoomUpdateRequest = serde_json::from_value(serde_json::json!({
            "name": "Engineering",
            "description": null,
            "projectId": 4,
            "spaceId": 2,
            "archived": false
        }))
        .unwrap();
        assert_eq!(camel.name.as_deref(), Some("Engineering"));
        assert_eq!(camel.description, Patch::Clear);
        assert_eq!(camel.project_id, Patch::Set(ProjectId::new(4)));
        assert_eq!(camel.space_id, Some(2));
        assert_eq!(camel.archived, Some(false));
        assert_eq!(
            serde_json::from_value::<RoomUpdateRequest>(serde_json::to_value(&camel).unwrap())
                .unwrap(),
            camel
        );

        // Snake-case aliases are tolerated on input.
        let snake: RoomUpdateRequest = serde_json::from_value(serde_json::json!({
            "project_id": null,
            "space_id": 3
        }))
        .unwrap();
        assert_eq!(snake.project_id, Patch::Clear);
        assert_eq!(snake.space_id, Some(3));

        let reply = RoomUpdateResponse {
            id: RoomId::new(9),
            name: "Engineering".to_owned(),
            space_id: 2,
            visibility: "public".to_owned(),
            kind: "ongoing".to_owned(),
            description: Some("Core platform channel".to_owned()),
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
            project_id: None,
            project_name: None,
            archived: false,
        };
        let reply_json = serde_json::to_value(&reply).unwrap();
        assert_eq!(
            reply_json,
            serde_json::json!({
                "id": 9,
                "name": "Engineering",
                "spaceId": 2,
                "visibility": "public",
                "kind": "ongoing",
                "description": "Core platform channel",
                "groupBriefVersion": 0,
                "archived": false,
            })
        );
        assert_eq!(
            serde_json::from_value::<RoomUpdateResponse>(reply_json).unwrap(),
            reply
        );
    }

    #[cfg(feature = "validate")]
    #[test]
    fn room_update_request_validates_name_and_space_id() {
        use garde::Validate as _;

        let empty_name = RoomUpdateRequest {
            name: Some(String::new()),
            ..RoomUpdateRequest::default()
        };
        assert!(empty_name.validate().is_err());

        let too_long = RoomUpdateRequest {
            name: Some("a".repeat(121)),
            ..RoomUpdateRequest::default()
        };
        assert!(too_long.validate().is_err());

        let bad_space = RoomUpdateRequest {
            space_id: Some(0),
            ..RoomUpdateRequest::default()
        };
        assert!(bad_space.validate().is_err());

        let valid = RoomUpdateRequest {
            name: Some("Valid".to_owned()),
            space_id: Some(2),
            ..RoomUpdateRequest::default()
        };
        assert!(valid.validate().is_ok());
    }
}
