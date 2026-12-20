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
use crate::entity::{
    action_ledger, connection_policy, connection_state, connector_routing_rule, space_binding,
};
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

/// One connector's persisted multi-account routing rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredConnectorRouting {
    /// Connector slug (`gmail`, `outlook`, `slack`, ...).
    pub connector: String,
    /// Ordered connection IDs (index 0 is default).
    pub priority_order: Vec<String>,
    /// Reply from the account that received the message.
    pub reply_uses_original: bool,
    /// Project/channel/space key -> connection ID.
    pub project_defaults: BTreeMap<String, String>,
    /// Fallback when unsure: `ask` or `default`.
    pub when_unsure: String,
    /// When it last changed.
    pub updated_at: Option<Timestamp>,
}

impl Default for StoredConnectorRouting {
    fn default() -> Self {
        Self {
            connector: String::new(),
            priority_order: Vec::new(),
            reply_uses_original: true,
            project_defaults: BTreeMap::new(),
            when_unsure: "ask".to_owned(),
            updated_at: None,
        }
    }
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

    // ── Multi-account routing rules ──

    /// Persisted routing rules for `connector`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn connector_routing(
        &self,
        connector: &str,
    ) -> Result<Option<StoredConnectorRouting>, DbError> {
        connector_routing_rule::Entity::find_by_id(connector.to_owned())
            .one(&self.conn)
            .await?
            .map(routing_from_row)
            .transpose()
    }

    /// All persisted connector routing rules, ordered by connector slug.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn list_connector_routing(&self) -> Result<Vec<StoredConnectorRouting>, DbError> {
        connector_routing_rule::Entity::find()
            .order_by_asc(connector_routing_rule::Column::Connector)
            .all(&self.conn)
            .await?
            .into_iter()
            .map(routing_from_row)
            .collect()
    }

    /// Upserts `rule` at `now`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put_connector_routing(
        &self,
        rule: &StoredConnectorRouting,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let priority_order =
            serde_json::to_string(&rule.priority_order).unwrap_or_else(|_| "[]".to_owned());
        let project_defaults =
            serde_json::to_string(&rule.project_defaults).unwrap_or_else(|_| "{}".to_owned());
        let when_unsure = if rule.when_unsure == "default" {
            "default"
        } else {
            "ask"
        };
        connector_routing_rule::Entity::insert(connector_routing_rule::ActiveModel {
            connector: Set(rule.connector.clone()),
            priority_order: Set(priority_order),
            reply_uses_original: Set(rule.reply_uses_original),
            project_defaults: Set(project_defaults),
            when_unsure: Set(when_unsure.to_owned()),
            updated_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::column(connector_routing_rule::Column::Connector)
                .update_columns([
                    connector_routing_rule::Column::PriorityOrder,
                    connector_routing_rule::Column::ReplyUsesOriginal,
                    connector_routing_rule::Column::ProjectDefaults,
                    connector_routing_rule::Column::WhenUnsure,
                    connector_routing_rule::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// Deletes persisted routing rules for `connector`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_connector_routing(&self, connector: &str) -> Result<(), DbError> {
        connector_routing_rule::Entity::delete_by_id(connector.to_owned())
            .exec(&self.conn)
            .await?;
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

fn routing_from_row(row: connector_routing_rule::Model) -> Result<StoredConnectorRouting, DbError> {
    let priority_order = serde_json::from_str(&row.priority_order).unwrap_or_default();
    let project_defaults = serde_json::from_str(&row.project_defaults).unwrap_or_default();
    Ok(StoredConnectorRouting {
        connector: row.connector,
        priority_order,
        reply_uses_original: row.reply_uses_original,
        project_defaults,
        when_unsure: if row.when_unsure == "default" {
            "default".to_owned()
        } else {
            "ask".to_owned()
        },
        updated_at: Some(instant(row.updated_at)?),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Database, DatabaseUrl};

    #[tokio::test]
    async fn connector_routing_round_trips_upsert_list_and_delete() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("routing.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let store = db.connections();
        let t1: Timestamp = "2026-12-20T12:00:00Z".parse().unwrap();
        let t2: Timestamp = "2026-12-20T12:05:00Z".parse().unwrap();

        assert_eq!(store.connector_routing("gmail").await.unwrap(), None);
        assert_eq!(store.list_connector_routing().await.unwrap(), Vec::new());

        let mut projects = BTreeMap::new();
        projects.insert("kitchen".to_owned(), "gmail:work".to_owned());
        projects.insert("lisbon".to_owned(), "gmail:personal".to_owned());
        let first = StoredConnectorRouting {
            connector: "gmail".to_owned(),
            priority_order: vec!["gmail:personal".to_owned(), "gmail:work".to_owned()],
            reply_uses_original: true,
            project_defaults: projects.clone(),
            when_unsure: "ask".to_owned(),
            updated_at: None,
        };
        store.put_connector_routing(&first, t1).await.unwrap();

        let got = store.connector_routing("gmail").await.unwrap().unwrap();
        assert_eq!(got.connector, "gmail");
        assert_eq!(got.priority_order, vec!["gmail:personal", "gmail:work"]);
        assert!(got.reply_uses_original);
        assert_eq!(got.project_defaults, projects);
        assert_eq!(got.when_unsure, "ask");
        assert_eq!(got.updated_at, Some(t1));

        let mut updated = got.clone();
        updated.priority_order.reverse();
        updated.reply_uses_original = false;
        updated.when_unsure = "default".to_owned();
        updated
            .project_defaults
            .insert("q1-plan".to_owned(), "gmail:work".to_owned());
        store.put_connector_routing(&updated, t2).await.unwrap();

        let list = store.list_connector_routing().await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].priority_order, vec!["gmail:work", "gmail:personal"]);
        assert!(!list[0].reply_uses_original);
        assert_eq!(list[0].when_unsure, "default");
        assert_eq!(list[0].project_defaults.len(), 3);
        assert_eq!(list[0].updated_at, Some(t2));

        store.delete_connector_routing("gmail").await.unwrap();
        assert_eq!(store.connector_routing("gmail").await.unwrap(), None);
    }
}
