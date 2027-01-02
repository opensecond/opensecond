//! `messages`: what was said in each room, oldest first by id.

use sea_orm::entity::prelude::*;

/// Who a message is from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "String(StringLen::None)")]
pub(crate) enum Author {
    /// The person using the app.
    #[sea_orm(string_value = "user")]
    User,
    /// The assistant's reply.
    #[sea_orm(string_value = "assistant")]
    Assistant,
    /// A note from the server itself (an event), not part of the conversation.
    #[sea_orm(string_value = "event")]
    Event,
}

/// Where the turn answering a message stands, while it is not settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "String(StringLen::None)")]
pub(crate) enum Turn {
    /// Stored; its turn has not ended.
    #[sea_orm(string_value = "waiting")]
    Waiting,
    /// A shutdown cut its turn off.
    #[sea_orm(string_value = "interrupted")]
    Interrupted,
    /// Sent again once, after a restart; that turn has not ended.
    #[sea_orm(string_value = "replaying")]
    Replaying,
    /// Its one replay ended.
    #[sea_orm(string_value = "replayed")]
    Replayed,
}

/// A message.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "messages")]
pub(crate) struct Model {
    /// The message's id; ids grow, so they order a room's messages.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// The room it was said in.
    pub(crate) room_id: i64,
    /// Who said it.
    pub(crate) author: Author,
    /// What was said.
    pub(crate) text: String,
    /// When it was said.
    pub(crate) created_at: i64,
    /// The message this one replies to, if any.
    pub(crate) reply_to_id: Option<i64>,
    /// Where the turn answering it stands while it is not settled; none once it is, and for
    /// a message no turn of the person's answers.
    pub(crate) turn: Option<Turn>,
    /// Optional work-event kind (`trace`, `checkpoint`, `message`, `ask`) for migrated or
    /// structured thread history lines; `None` for regular chat messages.
    pub(crate) event_kind: Option<String>,
    /// Optional work-event author role (`person`, `assistant`, `worker`); non-null marks lines
    /// surfaced by bounded thread history.
    pub(crate) event_who: Option<String>,
    /// For an answer to an ask, the `messages.id` of the ask it answered.
    pub(crate) event_answers: Option<i64>,
    /// The result round the event line published, if any.
    pub(crate) event_round: Option<i64>,
    /// Legacy `issue_events.id` for migrated rows (unique when set).
    pub(crate) legacy_event_id: Option<i64>,
    /// Agent principal that authored this message (`Some` for attributed assistant replies).
    pub(crate) author_agent_id: Option<String>,
    /// Whether the authoring agent was a guest in this room at insert time.
    pub(crate) author_is_guest: bool,
    /// Multi-agent routing hop depth (`0` for user/event lines).
    pub(crate) hop: i32,
    /// Execution run that produced this message, when known.
    pub(crate) run_id: Option<i64>,
    /// Optional client-supplied idempotency key for optimistic outbox reconciliation.
    pub(crate) client_id: Option<String>,
    /// Optional JSON-serialized `Vec<MemoryAttribution>` provenance for this message.
    pub(crate) recalled_from_json: Option<String>,
    /// The room.
    #[sea_orm(belongs_to, from = "room_id", to = "id")]
    pub(crate) room: HasOne<super::room::Entity>,
}

impl ActiveModelBehavior for ActiveModel {}
