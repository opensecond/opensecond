//! What the server keeps of its connections (ADR 0046): the Space bindings (`space_bindings`),
//! each connection's per-group policy (`connection_policies`), the lifecycle of connections
//! whose own subsystem keeps none (`connection_states`) and the append-only `action_ledger`.
//!
//! The connectors themselves, their credentials and their health are the libraries' and their
//! subsystems'; nothing here copies them.

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::SpaceId;
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ColumnTrait as _, DatabaseConnection, EntityTrait, PaginatorTrait as _, QueryFilter as _,
    QueryOrder as _, QuerySelect as _, TransactionTrait as _,
};

use crate::DbError;
use crate::entity::{action_ledger, connection_policy, connection_state, space_binding};
use crate::time::{instant, millis};

/// One connection's rule for one action group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredPolicy {
    /// The connection.
    pub connection_id: String,
    /// The action group.
    pub action_group: String,
    /// `allow`, `ask` or `never`.
    pub policy: String,
    /// The serialized scoped rule.
    pub rule: String,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// The lifecycle of one connection whose own subsystem keeps none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StoredConnectionState {
    /// The connection.
    pub connection_id: String,
    /// The owner's name for it.
    pub label: Option<String>,
    /// When it was paused.
    pub paused_at: Option<Timestamp>,
    /// Who paused it.
    pub paused_by: Option<String>,
    /// Its Needs-you item is snoozed until then.
    pub snoozed_until: Option<Timestamp>,
    /// What it may read, as JSON.
    pub scope: Option<String>,
}

/// One gate decision, as it is written.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LedgerEntry {
    /// When.
    pub at: Timestamp,
    /// The connection.
    pub connection_id: String,
    /// `app`, `mcp`, `ai` or `device`.
    pub kind: String,
    /// The action group.
    pub action_group: String,
    /// The tool called.
    pub tool: String,
    /// The calling Scope's Space.
    pub space_id: String,
    /// The calling Scope.
    pub scope_id: Option<String>,
    /// The task it was for.
    pub task_id: Option<String>,
    /// The Agent that called.
    pub agent_id: String,
    /// The outside client, for inbound calls.
    pub inbound_client: Option<String>,
    /// What the gate decided: `allowed`, `asked`, `approved`, `declined`, `never`, `paused`,
    /// `auth_expired` or `space_denied`.
    pub decision: String,
    /// The approval it used.
    pub approval_id: Option<String>,
    /// It went through under the owner's standing OK.
    pub standing_ok: bool,
    /// It acted in the owner's name.
    pub as_owner: bool,
    /// How the call ended (`ok`, `error`).
    pub outcome: Option<String>,
    /// The error, when it ended in one.
    pub error: Option<String>,
    /// The SHA-256 of the call's canonical payload, never the payload.
    pub payload_digest: Option<Vec<u8>>,
}

/// One ledger row, as it is read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LedgerRow {
    /// Its id.
    pub id: i64,
    /// What was written.
    pub entry: LedgerEntry,
}

/// What the ledger counts since an instant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LedgerCounts {
    /// Actions that went through (`allowed` or `approved`).
    pub actions: u64,
    /// Sent in the owner's name without asking and without a standing OK.
    pub sent_without_ok: u64,
    /// Sent in the owner's name without asking, under a standing OK.
    pub sent_under_standing_ok: u64,
}

/// The decisions that count as an action taken.
const TAKEN: [&str; 2] = ["allowed", "approved"];

/// Reads and writes what the server keeps of its connections.
#[derive(Clone, Debug)]
pub struct ConnectionStore {
    conn: DatabaseConnection,
}

impl ConnectionStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    // ── Space bindings ──

    /// Every binding, as `(object, Space)`, by object.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn bindings(&self) -> Result<Vec<(String, SpaceId)>, DbError> {
        Ok(space_binding::Entity::find()
            .order_by_asc(space_binding::Column::Object)
            .order_by_asc(space_binding::Column::SpaceId)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(|row| (row.object, SpaceId::new(row.space_id)))
            .collect())
    }

    /// Binds `object` to exactly `spaces` (none: no binding of its own), at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_bindings(
        &self,
        object: &str,
        spaces: &[SpaceId],
        at: Timestamp,
    ) -> Result<(), DbError> {
        let txn = self.conn.begin().await?;
        space_binding::Entity::delete_many()
            .filter(space_binding::Column::Object.eq(object))
            .exec(&txn)
            .await?;
        for space in spaces {
            space_binding::Entity::insert(space_binding::ActiveModel {
                object: Set(object.to_owned()),
                space_id: Set(space.get()),
                created_at: Set(millis(at)),
            })
            .on_conflict(
                OnConflict::columns([
                    space_binding::Column::Object,
                    space_binding::Column::SpaceId,
                ])
                .do_nothing()
                .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    // ── Policies ──

    /// Every connection's rules.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn policies(&self) -> Result<Vec<StoredPolicy>, DbError> {
        connection_policy::Entity::find()
            .order_by_asc(connection_policy::Column::ConnectionId)
            .order_by_asc(connection_policy::Column::ActionGroup)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(|row| {
                Ok(StoredPolicy {
                    connection_id: row.connection_id,
                    action_group: row.action_group,
                    policy: row.policy,
                    rule: row.rule,
                    updated_at: instant(row.updated_at)?,
                })
            })
            .collect()
    }

    /// Sets `policy`'s rule for its connection and group.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_policy(&self, policy: &StoredPolicy) -> Result<(), DbError> {
        connection_policy::Entity::insert(connection_policy::ActiveModel {
            connection_id: Set(policy.connection_id.clone()),
            action_group: Set(policy.action_group.clone()),
            policy: Set(policy.policy.clone()),
            rule: Set(policy.rule.clone()),
            updated_at: Set(millis(policy.updated_at)),
        })
        .on_conflict(
            OnConflict::columns([
                connection_policy::Column::ConnectionId,
                connection_policy::Column::ActionGroup,
            ])
            .update_columns([
                connection_policy::Column::Policy,
                connection_policy::Column::Rule,
                connection_policy::Column::UpdatedAt,
            ])
            .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    // ── Lifecycle ──

    /// Every kept lifecycle.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn states(&self) -> Result<Vec<StoredConnectionState>, DbError> {
        connection_state::Entity::find()
            .order_by_asc(connection_state::Column::ConnectionId)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(state_from_row)
            .collect()
    }

    /// The lifecycle kept for `connection_id`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn state(
        &self,
        connection_id: &str,
    ) -> Result<Option<StoredConnectionState>, DbError> {
        connection_state::Entity::find_by_id(connection_id.to_owned())
            .one(&self.conn)
            .await?
            .map(state_from_row)
            .transpose()
    }

    /// Keeps `state` whole, at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put_state(
        &self,
        state: &StoredConnectionState,
        at: Timestamp,
    ) -> Result<(), DbError> {
        connection_state::Entity::insert(connection_state::ActiveModel {
            connection_id: Set(state.connection_id.clone()),
            label: Set(state.label.clone()),
            paused_at: Set(state.paused_at.map(millis)),
            paused_by: Set(state.paused_by.clone()),
            snoozed_until: Set(state.snoozed_until.map(millis)),
            scope: Set(state.scope.clone()),
            updated_at: Set(millis(at)),
        })
        .on_conflict(
            OnConflict::column(connection_state::Column::ConnectionId)
                .update_columns([
                    connection_state::Column::Label,
                    connection_state::Column::PausedAt,
                    connection_state::Column::PausedBy,
                    connection_state::Column::SnoozedUntil,
                    connection_state::Column::Scope,
                    connection_state::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// Forgets everything kept for `connection_id` but its ledger: its lifecycle, its rules and
    /// its Space bindings (`object` names them).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget(&self, connection_id: &str, object: &str) -> Result<(), DbError> {
        let txn = self.conn.begin().await?;
        connection_state::Entity::delete_by_id(connection_id.to_owned())
            .exec(&txn)
            .await?;
        connection_policy::Entity::delete_many()
            .filter(connection_policy::Column::ConnectionId.eq(connection_id))
            .exec(&txn)
            .await?;
        space_binding::Entity::delete_many()
            .filter(space_binding::Column::Object.eq(object))
            .exec(&txn)
            .await?;
        txn.commit().await?;
        Ok(())
    }

    // ── The ledger ──

    /// Appends `entry`; its row's id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (a decision or kind the table doesn't take, too).
    pub async fn append(&self, entry: &LedgerEntry) -> Result<i64, DbError> {
        let row = action_ledger::Entity::insert(action_ledger::ActiveModel {
            id: NotSet,
            at_ms: Set(millis(entry.at)),
            connection_id: Set(entry.connection_id.clone()),
            kind: Set(entry.kind.clone()),
            action_group: Set(entry.action_group.clone()),
            tool: Set(entry.tool.clone()),
            space_id: Set(entry.space_id.clone()),
            scope_id: Set(entry.scope_id.clone()),
            task_id: Set(entry.task_id.clone()),
            agent_id: Set(entry.agent_id.clone()),
            inbound_client: Set(entry.inbound_client.clone()),
            decision: Set(entry.decision.clone()),
            approval_id: Set(entry.approval_id.clone()),
            standing_ok: Set(entry.standing_ok),
            as_owner: Set(entry.as_owner),
            outcome: Set(entry.outcome.clone()),
            error: Set(entry.error.clone()),
            payload_digest: Set(entry.payload_digest.clone()),
        })
        .exec(&self.conn)
        .await?;
        Ok(row.last_insert_id)
    }

    /// `connection_id`'s rows before the row `before` (none: the newest), newest first, at
    /// most `limit`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn ledger(
        &self,
        connection_id: &str,
        before: Option<i64>,
        limit: u64,
    ) -> Result<Vec<LedgerRow>, DbError> {
        let mut query = action_ledger::Entity::find()
            .filter(action_ledger::Column::ConnectionId.eq(connection_id));
        if let Some(before) = before {
            query = query.filter(action_ledger::Column::Id.lt(before));
        }
        query
            .order_by_desc(action_ledger::Column::Id)
            .limit(limit)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(ledger_from_row)
            .collect()
    }

    /// What the ledger counts since `since`, over every connection.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn counts_since(&self, since: Timestamp) -> Result<LedgerCounts, DbError> {
        let recent =
            || action_ledger::Entity::find().filter(action_ledger::Column::AtMs.gte(millis(since)));
        let actions = recent()
            .filter(action_ledger::Column::Decision.is_in(TAKEN))
            .count(&self.conn)
            .await?;
        let sent = |standing: bool| {
            recent()
                .filter(action_ledger::Column::AsOwner.eq(true))
                .filter(action_ledger::Column::Decision.eq("allowed"))
                .filter(action_ledger::Column::StandingOk.eq(standing))
        };
        Ok(LedgerCounts {
            actions,
            sent_without_ok: sent(false).count(&self.conn).await?,
            sent_under_standing_ok: sent(true).count(&self.conn).await?,
        })
    }

    /// Every decision made in the Space `space_id` since `since`, as `(connection, decision)`,
    /// oldest first: what the suggestions rank the catalog by.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn decisions_in_space(
        &self,
        space_id: &str,
        since: Timestamp,
    ) -> Result<Vec<(String, String)>, DbError> {
        Ok(action_ledger::Entity::find()
            .select_only()
            .column(action_ledger::Column::ConnectionId)
            .column(action_ledger::Column::Decision)
            .filter(action_ledger::Column::SpaceId.eq(space_id))
            .filter(action_ledger::Column::AtMs.gte(millis(since)))
            .order_by_asc(action_ledger::Column::Id)
            .into_tuple()
            .all(&self.conn)
            .await?)
    }

    /// Actions taken (`allowed` or `approved`) since `since`, by connection.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn actions_by_connection(
        &self,
        since: Timestamp,
    ) -> Result<BTreeMap<String, u64>, DbError> {
        let ids: Vec<String> = action_ledger::Entity::find()
            .select_only()
            .column(action_ledger::Column::ConnectionId)
            .filter(action_ledger::Column::AtMs.gte(millis(since)))
            .filter(action_ledger::Column::Decision.is_in(TAKEN))
            .into_tuple()
            .all(&self.conn)
            .await?;
        let mut counts = BTreeMap::new();
        for id in ids {
            *counts.entry(id).or_insert(0) += 1;
        }
        Ok(counts)
    }
}

fn state_from_row(row: connection_state::Model) -> Result<StoredConnectionState, DbError> {
    Ok(StoredConnectionState {
        connection_id: row.connection_id,
        label: row.label,
        paused_at: row.paused_at.map(instant).transpose()?,
        paused_by: row.paused_by,
        snoozed_until: row.snoozed_until.map(instant).transpose()?,
        scope: row.scope,
    })
}

fn ledger_from_row(row: action_ledger::Model) -> Result<LedgerRow, DbError> {
    Ok(LedgerRow {
        id: row.id,
        entry: LedgerEntry {
            at: instant(row.at_ms)?,
            connection_id: row.connection_id,
            kind: row.kind,
            action_group: row.action_group,
            tool: row.tool,
            space_id: row.space_id,
            scope_id: row.scope_id,
            task_id: row.task_id,
            agent_id: row.agent_id,
            inbound_client: row.inbound_client,
            decision: row.decision,
            approval_id: row.approval_id,
            standing_ok: row.standing_ok,
            as_owner: row.as_owner,
            outcome: row.outcome,
            error: row.error,
            payload_digest: row.payload_digest,
        },
    })
}
