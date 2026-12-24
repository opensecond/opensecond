//! `execution_token_leases`: durable SHA-256 token leases for restart-surviving runtimes.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One durable bearer token lease stored strictly as its SHA-256 hash.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "execution_token_leases")]
pub(crate) struct Model {
    /// SHA-256 digest of the bearer secret (32 bytes).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) token_hash: Vec<u8>,
    /// Bound Agent principal (`configured_agents.id`).
    pub(crate) actor_agent_id: String,
    /// Bound Space id (`spaces.id`).
    pub(crate) space_id: i64,
    /// Bound Scope room id (`rooms.id`).
    pub(crate) scope_id: i64,
    /// Optional bound bounded Thread room id (`rooms.id`).
    pub(crate) thread_id: Option<i64>,
    /// Optional bound run id (`runs.id`).
    pub(crate) run_id: Option<i64>,
    /// Optional bound runner session id (`r-...`).
    pub(crate) session_id: Option<String>,
    /// `coding_runner` or `cloud_vm`.
    pub(crate) runtime_kind: String,
    /// `guarded` or `coding`.
    pub(crate) policy: String,
    /// `runner`, `hut`, or `vm`.
    pub(crate) allowed_endpoint: String,
    /// Monotonic fence token bound at issuance.
    pub(crate) fence_token: i64,
    /// Issuance timestamp (epoch ms).
    pub(crate) issued_at_ms: i64,
    /// Optional expiry timestamp (epoch ms).
    pub(crate) expires_at_ms: Option<i64>,
    /// Whether the leased token executes under cross-Space or bounded-thread guest confinement.
    pub(crate) is_guest: i32,
    /// Revocation timestamp (epoch ms), or `None` while active.
    pub(crate) revoked_at_ms: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
