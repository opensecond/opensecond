//! Rooms: one conversation each. Every server has Main ([`RoomId::MAIN`]).

use jiff::Timestamp;

use crate::agents::AgentId;
use crate::ids::{MessageId, RoomId};
use crate::task::{ProjectId, TaskId};

/// A room (a top-level conversation, or a task thread branched from one).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Room {
    /// Its id.
    pub id: RoomId,
    /// Its name, as the room switcher shows it.
    pub name: String,
    /// When it was made.
    pub created_at: Timestamp,
    /// When the user last looked at it.
    pub seen_at: Option<Timestamp>,
    /// The newest message there when the user last looked; replies after it are unread.
    pub seen_through: Option<MessageId>,
    /// The project whose room it is; none for Main and every other room.
    pub project: Option<ProjectId>,
    /// The room it branched from; none for Main, Main for top-level rooms, or the parent
    /// room/thread for task threads.
    pub parent: Option<RoomId>,
    /// The task this room is the thread of; none for top-level rooms.
    pub task: Option<TaskId>,
    /// The message in `parent` this task thread branched from.
    pub anchor: Option<MessageId>,
    /// When the room was archived directly; none while active.
    pub archived_at: Option<Timestamp>,
    /// Editable group brief injected into every participating agent's context.
    pub group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief update.
    pub group_brief_version: i32,
    /// Author id of the last group brief update.
    pub group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id (separate from per-member mode).
    pub lead_agent_id: Option<AgentId>,
}

impl Room {
    /// Whether this is Main ([`RoomId::MAIN`]).
    #[must_use]
    pub const fn is_main(&self) -> bool {
        self.id.get() == RoomId::MAIN.get()
    }

    /// Whether this room is a task thread (`task` is set).
    #[must_use]
    pub const fn is_thread(&self) -> bool {
        self.task.is_some()
    }

    /// Whether this room has been archived directly.
    #[must_use]
    pub const fn is_archived(&self) -> bool {
        self.archived_at.is_some()
    }

    /// Its parent in the conversation tree: `None` for Main, else `parent` defaulting to Main.
    #[must_use]
    pub fn effective_parent(&self) -> Option<RoomId> {
        if self.is_main() {
            None
        } else {
            Some(self.parent.unwrap_or(RoomId::MAIN))
        }
    }
}
