//! Rooms: one conversation each. Every server has Main ([`RoomId::MAIN`]).

use jiff::Timestamp;

use crate::agents::AgentId;
use crate::delegation::{DelegationState, RollupPolicy};
use crate::ids::{MessageId, RoomId};
use crate::task::{ProjectId, TaskId, ThreadAssignee};

/// A room (a top-level conversation, or a bounded thread branched from one).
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
    /// room/thread for bounded threads.
    pub parent: Option<RoomId>,
    /// The task this room is the thread of; none for top-level rooms or pure bounded threads.
    pub task: Option<TaskId>,
    /// The message in `parent` this thread branched from.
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

/// Core execution and delegation metadata for a bounded Thread (`room_threads` 1:1 with `rooms`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomThreadMeta {
    /// The bounded Thread's room id (`rooms.id`).
    pub room_id: RoomId,
    /// Explicit DRI assignee (`human` or `agent`).
    pub assignee: ThreadAssignee,
    /// Monotonic lease fence token (`>= 1`), incremented on reassignment or member removal.
    pub fence_token: u64,
    /// When this bounded Thread was settled/marked done; `None` while open.
    pub settled_at: Option<Timestamp>,
    /// Agent that delegated this Thread, when delegated.
    pub delegated_by_agent_id: Option<AgentId>,
    /// Root bounded Thread room id for subtree accounting.
    pub root_thread_id: Option<RoomId>,
    /// Delegation nesting depth (`0..=4`).
    pub delegation_depth: u8,
    /// Optional 8-state delegation lifecycle state.
    pub delegation_state: Option<DelegationState>,
    /// Optional parallel fan-out group id.
    pub fanout_group_id: Option<String>,
    /// Rollup delivery policy.
    pub rollup_policy: RollupPolicy,
    /// Per-child rollup notification timestamp for `on_each_terminal` idempotency.
    pub child_rollup_notified_at: Option<Timestamp>,
    /// Optional allocated execution budget in USD cents.
    pub budget_allocated_cents: Option<u64>,
    /// Accumulated execution spend in USD cents.
    pub budget_spent_cents: u64,
    /// Last modification timestamp.
    pub updated_at: Timestamp,
}

impl Room {
    /// Creates a minimal top-level room with default empty optional fields.
    #[must_use]
    pub fn new(id: RoomId, name: impl Into<String>, created_at: Timestamp) -> Self {
        Self {
            id,
            name: name.into(),
            created_at,
            seen_at: None,
            seen_through: None,
            project: None,
            parent: None,
            task: None,
            anchor: None,
            archived_at: None,
            group_brief: None,
            group_brief_version: 0,
            group_brief_updated_by: None,
            lead_agent_id: None,
        }
    }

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
