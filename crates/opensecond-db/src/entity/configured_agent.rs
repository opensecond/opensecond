//! `configured_agents`: configured assistants; the default agent (`main`) is made by the migration.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// A configured assistant.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "configured_agents")]
pub(crate) struct Model {
    /// Its id, a slug.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: String,
    /// Its name, as the apps show it.
    pub(crate) name: String,
    /// Optional concise role subtitle (e.g. `"Architect"`).
    pub(crate) role: Option<String>,
    /// Optional custom avatar slug or emoji shown in the unified list circle.
    pub(crate) avatar: Option<String>,
    /// Optional accent color token or hex string used for `@mention` tinting.
    pub(crate) accent: Option<String>,
    /// Its system prompt; none for the default agent.
    pub(crate) persona: Option<String>,
    /// Who it works for, a display name.
    pub(crate) principal: String,
    /// Its optional 1:1 private DM room (`rooms.kind = 'direct'`).
    #[sea_orm(unique)]
    pub(crate) dm_room_id: Option<i64>,
    /// The project it is scoped to.
    pub(crate) project_id: Option<i64>,
    /// Its monthly spending cap, in cents; none: no spending.
    pub(crate) spend_cap_cents: Option<i64>,
    /// The cap's currency code.
    pub(crate) spend_currency: Option<String>,
    /// A disabled agent takes no turns and its approvals are not routed.
    pub(crate) enabled: bool,
    /// Its tasks' workers may run shell commands.
    pub(crate) worker_shell: bool,
    /// When it was made.
    pub(crate) created_at: i64,
    /// When it last changed.
    pub(crate) updated_at: i64,
    pub(crate) session_scope: String,
    /// Its owning Space (`1` for the Personal Space).
    pub(crate) home_space: i64,
    /// Principal classification (`internal_specialist` or `external_principal`).
    pub(crate) principal_kind: String,
    /// Optional supervisor agent id; `None` means it reports directly to the owner.
    pub(crate) reports_to: Option<String>,
    /// Optional execution budget limit in USD cents; `None` means uncapped.
    pub(crate) budget_limit_cents: Option<i64>,
    /// Accumulated own spend in USD cents.
    pub(crate) budget_spent_cents: i64,
    /// Calm UI placement mode (`auto`, `home_direct`, or `team_drawer`).
    pub(crate) visibility_mode: String,
    /// Escalation routing policy (`one_hop`, `direct_owner`, or `manager_only`).
    pub(crate) escalation_policy: String,
    /// Optional concise escalation note while awaiting owner intervention.
    pub(crate) escalation_note: Option<String>,
    /// Maximum bounded Threads simultaneously `running` for this Agent (`1..=32`).
    pub(crate) max_concurrent_threads: i32,
    /// Default notification preference (`all`, `important`, or `muted`).
    pub(crate) notification_mode: String,
}

impl ActiveModelBehavior for ActiveModel {}
