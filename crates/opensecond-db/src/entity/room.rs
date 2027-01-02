//! `rooms`: conversations. Main is made by the first migration.

use sea_orm::entity::prelude::*;

/// A room.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "rooms")]
pub(crate) struct Model {
    /// The room's id.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Its name, as the room switcher shows it.
    pub(crate) name: String,
    /// When the room was made.
    pub(crate) created_at: i64,
    /// When the user last looked at it.
    pub(crate) seen_at: Option<i64>,
    /// The newest message there when the user last looked: replies after it are unread.
    pub(crate) seen_through: Option<i64>,
    /// The project whose room it is; none for Main and every other room.
    pub(crate) project_id: Option<i64>,
    /// The parent room or thread in the conversation tree; none for Main.
    pub(crate) parent: Option<i64>,
    /// The task this room is the thread of; none for top-level rooms.
    pub(crate) task: Option<i64>,
    /// The message in `parent` this thread branched from.
    pub(crate) anchor: Option<i64>,
    /// When the room was archived directly, in milliseconds; none while active.
    pub(crate) archived_at: Option<i64>,
    /// Its Space (ADR 0045); every room made before Spaces is in the Personal Space (1).
    pub(crate) space_id: i64,
    /// `public` (a `#` Channel) or `private` (a `🔒` one).
    pub(crate) visibility: String,
    /// `ongoing` (a Channel), `direct` (a private top-level 1:1 Agent DM), or `bounded` (a Thread).
    pub(crate) kind: String,
    /// Editable group brief injected into every participating agent's context.
    pub(crate) group_brief: Option<String>,
    /// Monotonic version counter incremented on each group brief update.
    pub(crate) group_brief_version: i32,
    /// Author id of the last group brief update.
    pub(crate) group_brief_updated_by: Option<String>,
    /// Optional designated group Lead agent id (separate from per-member mode).
    pub(crate) lead_agent_id: Option<String>,
    /// Sticky active speaker agent id for follow-up turns in this room.
    pub(crate) active_speaker_agent_id: Option<String>,
    /// Whether a durable device handover is pending for the next turn in this room.
    pub(crate) handover_pending: bool,
    /// Optional note carried across a durable device handover.
    pub(crate) handover_note: Option<String>,
    /// What was said in it.
    #[sea_orm(has_many)]
    pub(crate) messages: HasMany<super::message::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
