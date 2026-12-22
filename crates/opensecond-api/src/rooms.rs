//! Rooms: Main, and one conversation per project. The state's `rooms` has a line for each, for
//! the room switcher.

use serde::{Deserialize, Serialize};

use crate::ids::{GoalId, MessageId, ProjectId, RoomId, TaskId};
use crate::open_enum::open_enum;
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
    /// Whether the room is currently archived.
    #[serde(default)]
    pub archived: bool,
    /// When the change occurred.
    pub at: Timestamp,
}

/// One room's line in the switcher: what waits there and the last thing said.
///
/// The server sends Main first, then the rooms by their last activity, then the quiet ones by
/// name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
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
}

impl RoomRow {
    /// Whether this is Main.
    #[must_use]
    pub fn is_main(&self) -> bool {
        self.id.is_main()
    }

    /// Whether this room is a task thread (`task` is set).
    #[must_use]
    pub fn is_thread(&self) -> bool {
        self.task.is_some()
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
            archived: true,
            at: Timestamp::from("2026-12-05T02:00:00.000Z".to_owned()),
        };
        let archived_json = serde_json::to_value(&archived).unwrap();
        assert!(archived_json.get("project").is_none());
        assert_eq!(
            serde_json::from_value::<RoomsEvent>(archived_json).unwrap(),
            archived
        );

        let deleted = RoomsEvent {
            room: RoomId::new(7),
            kind: RoomsChangeKind::Deleted,
            name: "Design".to_owned(),
            project: None,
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
}
