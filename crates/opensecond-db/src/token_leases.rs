//! Persistent SHA-256 execution token leases (`execution_token_leases`).
//!
//! Stores ONLY SHA-256 hashes alongside execution metadata so restart-surviving runtimes
//! (`CodingRunner` and future `CloudVm` leases) re-hydrate across server restarts without storing
//! plaintext bearer secrets on disk or in SQLite.

use opensecond_core::agents::AgentId;
use opensecond_core::execution::{EndpointKind, ExecutionPolicy, RuntimeKind};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::ActiveValue::Set;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter,
    QuerySelect,
};

use crate::DbError;
use crate::entity::execution_token_lease;

/// Default retention window (7 days) for revoked or expired token leases.
pub const LEASE_RETENTION_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Default maximum number of stale lease rows deleted per prune batch.
pub const DEFAULT_PRUNE_BATCH_SIZE: u64 = 500;

/// One persisted SHA-256 execution token lease record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TokenLeaseRecord {
    /// SHA-256 digest of the bearer secret.
    pub token_hash: [u8; 32],
    /// Bound Agent principal.
    pub actor_agent_id: AgentId,
    /// Bound Space id.
    pub space_id: SpaceId,
    /// Bound Scope room id.
    pub scope_id: RoomId,
    /// Optional bound Thread room id.
    pub thread_id: Option<RoomId>,
    /// Optional bound run id.
    pub run_id: Option<i64>,
    /// Optional bound runner session id (`r-...`).
    pub session_id: Option<String>,
    /// Runtime kind (`coding_runner` or `cloud_vm`).
    pub runtime_kind: RuntimeKind,
    /// Execution policy (`guarded` or `coding`).
    pub policy: ExecutionPolicy,
    /// Allowed endpoint (`runner`, `hut`, or `vm`).
    pub allowed_endpoint: EndpointKind,
    /// Monotonic fence token bound at issuance.
    pub fence_token: u64,
    /// Issuance timestamp (epoch ms).
    pub issued_at_ms: i64,
    /// Optional expiry timestamp (epoch ms).
    pub expires_at_ms: Option<i64>,
    /// Whether this lease executes under cross-Space or bounded-thread guest confinement.
    pub is_guest: bool,
}

/// Reads and writes durable `execution_token_leases` rows.
#[derive(Clone, Debug)]
pub struct ExecutionTokenLeaseStore {
    conn: DatabaseConnection,
}

impl ExecutionTokenLeaseStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Inserts a new active token lease record (never storing the plaintext secret).
    ///
    /// # Errors
    ///
    /// [`DbError`] on constraint or query failure.
    pub async fn insert(&self, lease: &TokenLeaseRecord) -> Result<(), DbError> {
        execution_token_lease::ActiveModel {
            token_hash: Set(lease.token_hash.to_vec()),
            actor_agent_id: Set(lease.actor_agent_id.as_str().to_owned()),
            space_id: Set(lease.space_id.get()),
            scope_id: Set(lease.scope_id.get()),
            thread_id: Set(lease.thread_id.map(RoomId::get)),
            run_id: Set(lease.run_id),
            session_id: Set(lease.session_id.clone()),
            runtime_kind: Set(lease.runtime_kind.as_str().to_owned()),
            policy: Set(lease.policy.as_str().to_owned()),
            allowed_endpoint: Set(lease.allowed_endpoint.as_str().to_owned()),
            fence_token: Set(i64::try_from(lease.fence_token).unwrap_or(i64::MAX)),
            issued_at_ms: Set(lease.issued_at_ms),
            expires_at_ms: Set(lease.expires_at_ms),
            is_guest: Set(i32::from(lease.is_guest)),
            revoked_at_ms: Set(None),
        }
        .insert(&self.conn)
        .await?;
        Ok(())
    }

    /// Binds a concrete runner `session_id` onto an existing active token lease.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn bind_session(
        &self,
        token_hash: [u8; 32],
        session_id: &str,
    ) -> Result<(), DbError> {
        execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::SessionId,
                Expr::value(session_id.to_owned()),
            )
            .filter(execution_token_lease::Column::TokenHash.eq(token_hash.to_vec()))
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Lists all active (unrevoked, unexpired at `now_ms`) token leases for server restart hydration.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query or corrupt enum value.
    pub async fn list_active(&self, now_ms: i64) -> Result<Vec<TokenLeaseRecord>, DbError> {
        let rows = execution_token_lease::Entity::find()
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .all(&self.conn)
            .await?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            if row.expires_at_ms.is_some_and(|exp| exp <= now_ms) {
                continue;
            }
            out.push(from_row(row)?);
        }
        Ok(out)
    }

    /// Looks up one active lease by its SHA-256 hash.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query or corrupt row value.
    pub async fn lookup_active(
        &self,
        token_hash: [u8; 32],
        now_ms: i64,
    ) -> Result<Option<TokenLeaseRecord>, DbError> {
        let Some(row) = execution_token_lease::Entity::find_by_id(token_hash.to_vec())
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .one(&self.conn)
            .await?
        else {
            return Ok(None);
        };
        if row.expires_at_ms.is_some_and(|exp| exp <= now_ms) {
            return Ok(None);
        }
        Ok(Some(from_row(row)?))
    }

    /// Revokes one lease by its SHA-256 hash.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn revoke_by_hash(&self, token_hash: [u8; 32], now_ms: i64) -> Result<u64, DbError> {
        let res = execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::RevokedAtMs,
                Expr::value(now_ms),
            )
            .filter(execution_token_lease::Column::TokenHash.eq(token_hash.to_vec()))
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Revokes every active lease belonging to `agent_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn revoke_by_agent(&self, agent_id: &AgentId, now_ms: i64) -> Result<u64, DbError> {
        let res = execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::RevokedAtMs,
                Expr::value(now_ms),
            )
            .filter(execution_token_lease::Column::ActorAgentId.eq(agent_id.as_str()))
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Revokes every active lease bound to `agent_id` inside `scope_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn revoke_for_agent_in_scope(
        &self,
        scope_id: RoomId,
        agent_id: &AgentId,
        now_ms: i64,
    ) -> Result<u64, DbError> {
        let res = execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::RevokedAtMs,
                Expr::value(now_ms),
            )
            .filter(execution_token_lease::Column::ScopeId.eq(scope_id.get()))
            .filter(execution_token_lease::Column::ActorAgentId.eq(agent_id.as_str()))
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Revokes every active lease for `thread_id` with `fence_token <= max_fence`.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn revoke_by_thread_fence(
        &self,
        thread_id: RoomId,
        max_fence: u64,
        now_ms: i64,
    ) -> Result<u64, DbError> {
        let res = execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::RevokedAtMs,
                Expr::value(now_ms),
            )
            .filter(execution_token_lease::Column::ThreadId.eq(thread_id.get()))
            .filter(
                execution_token_lease::Column::FenceToken
                    .lte(i64::try_from(max_fence).unwrap_or(i64::MAX)),
            )
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Revokes every active lease bound to `thread_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn revoke_by_thread(&self, thread_id: RoomId, now_ms: i64) -> Result<u64, DbError> {
        let res = execution_token_lease::Entity::update_many()
            .col_expr(
                execution_token_lease::Column::RevokedAtMs,
                Expr::value(now_ms),
            )
            .filter(execution_token_lease::Column::ThreadId.eq(thread_id.get()))
            .filter(execution_token_lease::Column::RevokedAtMs.is_null())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Deletes at most `limit` revoked or expired lease rows older than `cutoff_ms`.
    ///
    /// Active (unrevoked and either non-expiring or expiring at `>= cutoff_ms`) rows and rows
    /// revoked/expired at `>= cutoff_ms` are always preserved.
    ///
    /// # Errors
    ///
    /// [`DbError`] on query failure.
    pub async fn prune_stale(&self, cutoff_ms: i64, limit: u64) -> Result<u64, DbError> {
        if limit == 0 {
            return Ok(0);
        }
        let hashes: Vec<Vec<u8>> = execution_token_lease::Entity::find()
            .select_only()
            .column(execution_token_lease::Column::TokenHash)
            .filter(
                Condition::any()
                    .add(execution_token_lease::Column::RevokedAtMs.lt(cutoff_ms))
                    .add(execution_token_lease::Column::ExpiresAtMs.lt(cutoff_ms)),
            )
            .limit(limit)
            .into_tuple::<Vec<u8>>()
            .all(&self.conn)
            .await?;
        if hashes.is_empty() {
            return Ok(0);
        }
        let res = execution_token_lease::Entity::delete_many()
            .filter(execution_token_lease::Column::TokenHash.is_in(hashes))
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }
}

fn from_row(row: execution_token_lease::Model) -> Result<TokenLeaseRecord, DbError> {
    let token_hash: [u8; 32] = row
        .token_hash
        .try_into()
        .map_err(|_| DbError::CorruptValue {
            column: "execution_token_leases.token_hash",
            value: "expected 32 bytes".to_owned(),
        })?;
    let actor_agent_id =
        AgentId::parse(&row.actor_agent_id).map_err(|_| DbError::CorruptValue {
            column: "execution_token_leases.actor_agent_id",
            value: row.actor_agent_id.clone(),
        })?;
    let runtime_kind =
        RuntimeKind::parse(&row.runtime_kind).ok_or_else(|| DbError::CorruptValue {
            column: "execution_token_leases.runtime_kind",
            value: row.runtime_kind.clone(),
        })?;
    let policy = ExecutionPolicy::parse(&row.policy).ok_or_else(|| DbError::CorruptValue {
        column: "execution_token_leases.policy",
        value: row.policy.clone(),
    })?;
    let allowed_endpoint =
        EndpointKind::parse(&row.allowed_endpoint).ok_or_else(|| DbError::CorruptValue {
            column: "execution_token_leases.allowed_endpoint",
            value: row.allowed_endpoint.clone(),
        })?;
    let fence_token = u64::try_from(row.fence_token).map_err(|_| DbError::CorruptValue {
        column: "execution_token_leases.fence_token",
        value: row.fence_token.to_string(),
    })?;
    Ok(TokenLeaseRecord {
        token_hash,
        actor_agent_id,
        space_id: SpaceId::new(row.space_id),
        scope_id: RoomId::new(row.scope_id),
        thread_id: row.thread_id.map(RoomId::new),
        run_id: row.run_id,
        session_id: row.session_id,
        runtime_kind,
        policy,
        allowed_endpoint,
        fence_token,
        issued_at_ms: row.issued_at_ms,
        expires_at_ms: row.expires_at_ms,
        is_guest: row.is_guest != 0,
    })
}
