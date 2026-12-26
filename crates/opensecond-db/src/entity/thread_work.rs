//! `thread_work`: the optional 1:1 work facet attached to a bounded Thread (`rooms.id`).
//! Title, creation time, and `space_id` live solely on `rooms`.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]
#![expect(
    clippy::struct_field_names,
    reason = "`model` is the column of the task's model, not a name for the row"
)]
#![expect(
    clippy::struct_excessive_bools,
    reason = "each flag is a column of the table"
)]

use sea_orm::entity::prelude::*;

/// Work facet for one Thread room.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "thread_work")]
pub(crate) struct Model {
    /// Its Thread room (`rooms.id`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) room_id: i64,
    /// Its monotonic legacy numeric task id.
    #[sea_orm(unique)]
    pub(crate) task_id: i64,
    /// Its brief.
    pub(crate) body: Option<String>,
    /// Whose it is.
    pub(crate) owner: String,
    /// Where it is.
    pub(crate) status: String,
    /// Its own goal.
    pub(crate) goal: Option<i64>,
    /// Its project's name, as given.
    pub(crate) project: Option<String>,
    /// Its project.
    pub(crate) pid: Option<i64>,
    /// Its deadline is someone else's.
    pub(crate) hard: bool,
    /// Its rough size.
    pub(crate) size: Option<String>,
    /// 0 none, 1 urgent ... 4 low.
    pub(crate) priority: i32,
    /// Its own deadline, `YYYY-MM-DD`.
    pub(crate) due: Option<String>,
    /// Pinned to Today.
    pub(crate) today: bool,
    /// Out of sight until then.
    pub(crate) parked_until: Option<String>,
    /// An ask's day to decide by.
    pub(crate) decide_by: Option<String>,
    /// What it asks (JSON).
    pub(crate) decision: Option<String>,
    /// The `messages.id` of its latest ask (kept when the ask is answered or cleared).
    pub(crate) last_ask: Option<i64>,
    /// What the person should do.
    pub(crate) action: Option<String>,
    /// When it last changed.
    pub(crate) updated: i64,
    /// When it was done.
    pub(crate) done_at: Option<i64>,
    /// Its newest history line.
    pub(crate) last_note: Option<String>,
    /// Its parent Thread room (`rooms.id`).
    pub(crate) parent_thread_id: Option<i64>,
    /// Its count so far.
    pub(crate) progress: Option<i64>,
    /// What its count goes to.
    pub(crate) total: Option<i64>,
    /// What it counts.
    pub(crate) count_unit: Option<String>,
    /// Done elsewhere.
    pub(crate) tracked: bool,
    /// When it is expected done.
    pub(crate) eta: Option<String>,
    /// Ultra mode.
    pub(crate) ultra: bool,
    /// Ultra: sub-agents at a time.
    pub(crate) ultra_parallel: Option<i32>,
    /// Ultra: the run's token cap.
    pub(crate) ultra_budget: Option<i64>,
    /// Its model.
    pub(crate) model: Option<String>,
    /// Its area.
    pub(crate) area: Option<i64>,
    /// `finding`, or none for a regular work thread.
    pub(crate) kind: Option<String>,
    /// A finding's state.
    pub(crate) landed: Option<String>,
    /// A finding's fixing Thread room (`rooms.id`).
    pub(crate) fixed_by_thread_id: Option<i64>,
    /// What does the work when it isn't a turn.
    pub(crate) runner: Option<String>,
    /// What its worker carries on with.
    pub(crate) next: Option<String>,
    /// Its worker's unit, while one runs.
    pub(crate) unit: Option<String>,
    /// Its worker's session.
    pub(crate) session: Option<String>,
    /// The person's own request for it (JSON).
    pub(crate) requested: Option<String>,
    /// The Channel that made it, when that isn't its project's.
    pub(crate) origin_room: Option<i64>,
    /// An ultra task's run (JSON).
    pub(crate) ultra_run: Option<String>,
    /// Its worker's current stream file.
    pub(crate) turn_file: Option<String>,
    /// Who asked for it when not the owner (JSON).
    pub(crate) requested_by: Option<String>,
    /// Server-verified external inbound sender identity (JSON); never settable by an agent.
    pub(crate) verified_requester: Option<String>,
    /// When its plan last changed.
    pub(crate) plan_updated: Option<i64>,
    /// The highest step id its plan has given out.
    pub(crate) plan_last_step: Option<i32>,
    /// When the last turn of work on it ended with its plan empty.
    pub(crate) unplanned_turn: Option<i64>,
    /// The runner session it was made for automatically.
    pub(crate) made_for_session: Option<String>,
    /// Explicit assignee kind (`human` or `agent`), bijectively locked to `owner`.
    pub(crate) assignee_kind: String,
    /// Assigned Agent id (`Some` iff `assignee_kind == "agent"`).
    pub(crate) assignee_agent_id: Option<String>,
    /// Agent that delegated this Thread, when delegated.
    pub(crate) delegated_by_agent_id: Option<String>,
    /// Root bounded Thread room id for subtree accounting.
    pub(crate) root_thread_id: Option<i64>,
    /// Delegation nesting depth (`0..=4`).
    pub(crate) delegation_depth: i32,
    /// Optional 8-state delegation lifecycle state.
    pub(crate) delegation_state: Option<String>,
    /// Optional parallel fan-out group id.
    pub(crate) fanout_group_id: Option<String>,
    /// Rollup delivery policy (`on_all_siblings_terminal`, `on_each_terminal`, `manual`).
    pub(crate) rollup_policy: String,
    /// Per-child rollup notification timestamp for `on_each_terminal` idempotency.
    pub(crate) child_rollup_notified_at: Option<i64>,
    /// Optional allocated execution budget in USD cents.
    pub(crate) budget_allocated_cents: Option<i64>,
    /// Accumulated execution spend in USD cents.
    pub(crate) budget_spent_cents: i64,
    /// Monotonic lease fence token (`>= 1`).
    pub(crate) fence_token: i64,
    /// Canonical 6-state lifecycle stage (`backlog`, `todo`, `working`, `in_review`, `done`, `canceled`).
    pub(crate) work_status: Option<String>,
    /// Immutable timestamp (epoch millis) when the item first reached `done`.
    pub(crate) first_done_at: Option<i64>,
    /// Whether this child item gates its parent's completion (`1` = required, `0` = optional).
    pub(crate) child_required: bool,
    /// Classification separating board issues from internal items (`issue`, `subtask`, `personal_todo`, `finding`, `session_task`).
    pub(crate) work_kind: String,
    /// How a `done` item closed (`verified` or `manual`), or `None` when not `done`.
    pub(crate) closure_kind: Option<String>,
}

impl ActiveModelBehavior for ActiveModel {}
