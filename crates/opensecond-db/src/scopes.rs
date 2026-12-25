//! Scopes (ADR 0045): what a room is as a Scope (its Space, visibility and lifetime), its roster
//! of Agents (`scope_agents`), each Agent's read cursor (`agent_cursors`), which Agent wrote a
//! message and its hop (`message_hops`), each user's starred Scopes (`scope_stars`), the people
//! from outside a Space let into its Scopes (`external_connections`), and each configured
//! Agent's session scope (`configured_agents.session_scope`).

use std::collections::{BTreeMap, BTreeSet};

use jiff::Timestamp;
use opensecond_core::agents::AgentId;
use opensecond_core::room::Room;
use opensecond_core::scope::{
    AgentMode, ExternalConnection, LanePolicy, RosterEntry, ScopeLifetime, ScopeMeta, ScopeRefusal,
    ScopeRole, Visibility, check_role,
};
use opensecond_core::task::TaskId;
use opensecond_core::{MessageId, RoomId, SpaceId};
use sea_orm::sea_query::{Expr, OnConflict, Query};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection,
    EntityTrait, ExprTrait, IntoActiveModel, QueryFilter, QueryOrder,
};

use crate::entity::{
    agent_cursor, configured_agent, external_connection, message_hop, room, scope_agent,
    scope_star, space,
};
use crate::rooms::{RoomStoreError, from_row, owners_rows};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Why a Scope change was refused or failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ScopeStoreError {
    /// No room exists with this id.
    #[error("no room #{0}")]
    NotFound(RoomId),
    /// A Scope rule refused it.
    #[error(transparent)]
    Refused(#[from] ScopeRefusal),
    /// Creating the Channel was refused.
    #[error(transparent)]
    Room(#[from] RoomStoreError),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for ScopeStoreError {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(error))
    }
}

/// A Channel to make.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewChannel {
    /// Its name.
    pub name: String,
    /// Its Space.
    pub space: SpaceId,
    /// `#` or `🔒`.
    pub visibility: Visibility,
    /// The Agents to put in it, each with its mode.
    pub agents: Vec<(AgentId, AgentMode)>,
    /// Who made it.
    pub by: Option<String>,
}

/// An external person to let into a Scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewExternal {
    /// The Scope.
    pub scope: RoomId,
    /// How to reach them.
    pub address: String,
    /// Their name, when known.
    pub name: Option<String>,
    /// Member of a Channel, or guest in a Thread or a Task.
    pub role: ScopeRole,
    /// Who invited them.
    pub invited_by: Option<String>,
}

/// Reads and writes Scopes.
#[derive(Clone, Debug)]
pub struct ScopeStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl ScopeStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// What room `id` is as a Scope, if it exists.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn meta(&self, id: RoomId) -> Result<Option<ScopeMeta>, DbError> {
        room::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(|row| meta_of(&row))
            .transpose()
    }

    /// Every room as a Scope, by id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn all_meta(&self) -> Result<Vec<ScopeMeta>, DbError> {
        room::Entity::find()
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .iter()
            .map(meta_of)
            .collect()
    }

    /// Scope metadata for the requested room ids only, chunked for SQLite parameter limits.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn metas_of(&self, ids: &[RoomId]) -> Result<BTreeMap<RoomId, ScopeMeta>, DbError> {
        let mut out = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        for chunk in ids.chunks(500) {
            let rows = room::Entity::find()
                .filter(room::Column::Id.is_in(chunk.iter().map(|r| r.get())))
                .all(&self.read_conn)
                .await?;
            for row in rows {
                let meta = meta_of(&row)?;
                out.insert(meta.room, meta);
            }
        }
        Ok(out)
    }

    /// The names of the rooms in `space` that aren't archived, by id: what the suggestions
    /// read the Space's work from.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn room_names_in(&self, space: SpaceId) -> Result<Vec<String>, DbError> {
        Ok(room::Entity::find()
            .filter(room::Column::SpaceId.eq(space.get()))
            .filter(room::Column::ArchivedAt.is_null())
            .order_by_asc(room::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| row.name)
            .collect())
    }

    /// Makes a Channel: a top-level room in `new.space`, `#` or `🔒`, with its Agents.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::Room`] for a name another top-level room has, or [`DbError`].
    pub async fn create_channel(
        &self,
        new: NewChannel,
        now: Timestamp,
    ) -> Result<Room, ScopeStoreError> {
        let trimmed = new.name.trim().to_owned();
        let key = trimmed.to_lowercase();
        let txn = begin_write(&self.conn).await?;
        if space::Entity::find_by_id(new.space.get())
            .one(&txn)
            .await?
            .is_none()
        {
            return Err(RoomStoreError::InvalidSpace(new.space).into());
        }
        if let Some(existing) = owners_rows(&txn)
            .await?
            .into_iter()
            .find(|row| row.name.trim().to_lowercase() == key)
        {
            return Err(RoomStoreError::DuplicateName {
                name: existing.name,
                existing_id: RoomId::new(existing.id),
                archived: existing.archived_at.is_some(),
            }
            .into());
        }
        let inserted = room::ActiveModel {
            name: Set(trimmed),
            created_at: Set(millis(now)),
            parent: Set(Some(RoomId::MAIN.get())),
            task: Set(None),
            anchor: Set(None),
            archived_at: Set(None),
            space_id: Set(new.space.get()),
            visibility: Set(new.visibility.as_str().to_owned()),
            kind: Set(ScopeLifetime::Ongoing.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(RoomId::new(inserted.id)),
                Some(new.space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        for (agent, mode) in &new.agents {
            upsert_agent(
                &txn,
                RoomId::new(inserted.id),
                &RosterEntry {
                    agent: agent.clone(),
                    mode: *mode,
                    lane_policy: LanePolicy::PerChannel,
                    role: ScopeRole::Member,
                    added_by: new.by.clone(),
                    added_at: now,
                    share_past_messages: true,
                    history_cutoff_message_id: None,
                },
            )
            .await?;
        }
        txn.commit().await?;
        Ok(from_row(inserted)?)
    }

    /// Finds or creates an ongoing top-level channel called `name` scoped strictly to `space`
    /// (allowing distinct Spaces to each hold a canonical `# issues` channel without violating
    /// single-Space uniqueness). Restores an archived match in place.
    ///
    /// Returns `(room, created)`.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::Room`] when `space` does not exist, or [`DbError`].
    pub async fn ensure_space_channel(
        &self,
        name: &str,
        space: SpaceId,
        visibility: Visibility,
        agents: &[(AgentId, AgentMode)],
        by: &str,
        now: Timestamp,
    ) -> Result<(Room, bool), ScopeStoreError> {
        let trimmed = name.trim().to_owned();
        let key = trimmed.to_lowercase();
        let txn = begin_write(&self.conn).await?;
        if space::Entity::find_by_id(space.get())
            .one(&txn)
            .await?
            .is_none()
        {
            return Err(RoomStoreError::InvalidSpace(space).into());
        }
        if let Some(existing) = owners_rows(&txn).await?.into_iter().find(|row| {
            row.space_id == space.get()
                && row.task.is_none()
                && row.kind != ScopeLifetime::Direct.as_str()
                && row.name.trim().to_lowercase() == key
        }) {
            let room_row = if existing.archived_at.is_some() {
                let mut active: room::ActiveModel = existing.into();
                active.archived_at = Set(None);
                let updated = active.update(&txn).await?;
                crate::sync_changes::SyncChangeStore::record_in_tx(
                    &txn,
                    &crate::sync_changes::NewSyncChange::new(
                        opensecond_core::sync::SyncEntityKind::Room,
                        updated.id.to_string(),
                        Some(RoomId::new(updated.id)),
                        Some(space),
                        opensecond_core::sync::SyncOp::Upsert,
                        now,
                    ),
                )
                .await?;
                updated
            } else {
                existing
            };
            txn.commit().await?;
            return Ok((from_row(room_row)?, false));
        }
        let inserted = room::ActiveModel {
            name: Set(trimmed),
            created_at: Set(millis(now)),
            parent: Set(Some(RoomId::MAIN.get())),
            task: Set(None),
            anchor: Set(None),
            archived_at: Set(None),
            space_id: Set(space.get()),
            visibility: Set(visibility.as_str().to_owned()),
            kind: Set(ScopeLifetime::Ongoing.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(RoomId::new(inserted.id)),
                Some(space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        for (agent, mode) in agents {
            upsert_agent(
                &txn,
                RoomId::new(inserted.id),
                &RosterEntry {
                    agent: agent.clone(),
                    mode: *mode,
                    lane_policy: LanePolicy::PerChannel,
                    role: ScopeRole::Member,
                    added_by: Some(by.to_owned()),
                    added_at: now,
                    share_past_messages: true,
                    history_cutoff_message_id: None,
                },
            )
            .await?;
        }
        txn.commit().await?;
        Ok((from_row(inserted)?, true))
    }

    /// Makes a bounded Thread under `parent` (without creating a Task): inherits `parent`'s
    /// Space and visibility, with `kind = "bounded"` and `task = None`.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::NotFound`] when `parent` does not exist, [`ScopeStoreError::Room`]
    /// for a blank name, or [`DbError`].
    pub async fn create_thread(
        &self,
        parent: RoomId,
        name: &str,
        now: Timestamp,
    ) -> Result<Room, ScopeStoreError> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(ScopeStoreError::Db(DbError::CorruptValue {
                column: "rooms.name",
                value: name.to_owned(),
            }));
        }
        let txn = begin_write(&self.conn).await?;
        let Some(parent_row) = room::Entity::find_by_id(parent.get()).one(&txn).await? else {
            return Err(ScopeStoreError::NotFound(parent));
        };
        let inserted = room::ActiveModel {
            name: Set(trimmed.to_owned()),
            created_at: Set(millis(now)),
            parent: Set(Some(parent.get())),
            project_id: Set(parent_row.project_id),
            task: Set(None),
            anchor: Set(None),
            archived_at: Set(None),
            space_id: Set(parent_row.space_id),
            visibility: Set(parent_row.visibility),
            kind: Set(ScopeLifetime::Bounded.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        let room_id = RoomId::new(inserted.id);
        let space_id = SpaceId::new(inserted.space_id);
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(room_id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Thread,
                inserted.id.to_string(),
                Some(room_id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(from_row(inserted)?)
    }

    /// Makes `id` `#` public or `🔒` private.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::NotFound`] or [`DbError`].
    pub async fn set_visibility(
        &self,
        id: RoomId,
        visibility: Visibility,
    ) -> Result<(), ScopeStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Err(ScopeStoreError::NotFound(id));
        };
        let space_id = SpaceId::new(row.space_id);
        let mut active = row.into_active_model();
        active.visibility = Set(visibility.as_str().to_owned());
        active.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                id.get().to_string(),
                Some(id),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(())
    }

    /// The roster stored for `scope`, by Agent id. Empty when none was ever written (the room's
    /// own Agent answers alone then).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn roster(&self, scope: RoomId) -> Result<Vec<RosterEntry>, DbError> {
        scope_agent::Entity::find()
            .filter(scope_agent::Column::ScopeId.eq(scope.get()))
            .order_by_asc(scope_agent::Column::Agent)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(roster_entry)
            .collect()
    }

    /// Every stored roster, by Scope.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn rosters(&self) -> Result<BTreeMap<RoomId, Vec<RosterEntry>>, DbError> {
        let mut all: BTreeMap<RoomId, Vec<RosterEntry>> = BTreeMap::new();
        for row in scope_agent::Entity::find()
            .order_by_asc(scope_agent::Column::ScopeId)
            .order_by_asc(scope_agent::Column::Agent)
            .all(&self.read_conn)
            .await?
        {
            let scope = RoomId::new(row.scope_id);
            all.entry(scope).or_default().push(roster_entry(row)?);
        }
        Ok(all)
    }

    /// Stored rosters for the requested Scopes only, chunked for SQLite parameter limits.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn rosters_of(
        &self,
        ids: &[RoomId],
    ) -> Result<BTreeMap<RoomId, Vec<RosterEntry>>, DbError> {
        let mut out: BTreeMap<RoomId, Vec<RosterEntry>> = BTreeMap::new();
        if ids.is_empty() {
            return Ok(out);
        }
        for chunk in ids.chunks(500) {
            let rows = scope_agent::Entity::find()
                .filter(scope_agent::Column::ScopeId.is_in(chunk.iter().map(|r| r.get())))
                .order_by_asc(scope_agent::Column::ScopeId)
                .order_by_asc(scope_agent::Column::Agent)
                .all(&self.read_conn)
                .await?;
            for row in rows {
                let scope = RoomId::new(row.scope_id);
                out.entry(scope).or_default().push(roster_entry(row)?);
            }
        }
        Ok(out)
    }

    /// Puts `entry` in `scope`'s roster, or changes it there.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::NotFound`]; [`ScopeStoreError::Refused`] for a guest in a Channel;
    /// [`DbError`].
    pub async fn put_agent(
        &self,
        scope: RoomId,
        entry: &RosterEntry,
    ) -> Result<(), ScopeStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(scope.get()).one(&txn).await? else {
            return Err(ScopeStoreError::NotFound(scope));
        };
        let meta = meta_of(&row)?;
        check_role(meta.lifetime, entry.role)?;
        upsert_agent(&txn, scope, entry).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Takes `agent` out of `scope`'s roster; whether it was there.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn remove_agent(&self, scope: RoomId, agent: &AgentId) -> Result<bool, DbError> {
        self.remove_agent_with_seq(scope, agent)
            .await
            .map(|(removed, _)| removed)
    }

    /// Atomically removes `agent` from `scope`'s roster and appends a `room_member` delete
    /// tombstone to `sync_changes`, returning `(removed, tombstone_seq)`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn remove_agent_with_seq(
        &self,
        scope: RoomId,
        agent: &AgentId,
    ) -> Result<(bool, Option<u64>), DbError> {
        let txn = begin_write(&self.conn).await?;
        let deleted = scope_agent::Entity::delete_many()
            .filter(scope_agent::Column::ScopeId.eq(scope.get()))
            .filter(scope_agent::Column::Agent.eq(agent.as_str()))
            .exec(&txn)
            .await?;
        let seq = if deleted.rows_affected > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, scope).await?;
            Some(
                crate::sync_changes::SyncChangeStore::record_in_tx(
                    &txn,
                    &crate::sync_changes::NewSyncChange::new(
                        opensecond_core::sync::SyncEntityKind::RoomMember,
                        format!("{}:{}", scope.get(), agent.as_str()),
                        Some(scope),
                        space_id,
                        opensecond_core::sync::SyncOp::Delete,
                        Timestamp::now(),
                    ),
                )
                .await?,
            )
        } else {
            None
        };
        txn.commit().await?;
        Ok((deleted.rows_affected > 0, seq))
    }

    /// Distinct [`AgentId`]s holding an active `thread_guest` or `channel_guest` invitation in
    /// any non-archived Scope belonging to `space`, sorted ascending.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn guest_agents_in_space(&self, space: SpaceId) -> Result<Vec<AgentId>, DbError> {
        let scopes = Query::select()
            .column(room::Column::Id)
            .from(room::Entity)
            .and_where(Expr::col(room::Column::SpaceId).eq(space.get()))
            .and_where(Expr::col(room::Column::Kind).is_in([
                ScopeLifetime::Bounded.as_str(),
                ScopeLifetime::Ongoing.as_str(),
            ]))
            .and_where(Expr::col(room::Column::ArchivedAt).is_null())
            .to_owned();
        let rows = scope_agent::Entity::find()
            .filter(scope_agent::Column::Role.is_in([
                ScopeRole::ThreadGuest.as_str(),
                ScopeRole::ChannelGuest.as_str(),
            ]))
            .filter(Expr::col(scope_agent::Column::ScopeId).in_subquery(scopes))
            .order_by_asc(scope_agent::Column::Agent)
            .all(&self.read_conn)
            .await?;
        let mut seen = BTreeSet::new();
        for row in rows {
            seen.insert(agent_id(&row.agent, "scope_agents.agent")?);
        }
        Ok(seen.into_iter().collect())
    }

    /// All stored `(scope_id, RosterEntry)` memberships for `agent`, sorted by `scope_id`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn scopes_of_agent(
        &self,
        agent: &AgentId,
    ) -> Result<Vec<(RoomId, RosterEntry)>, DbError> {
        scope_agent::Entity::find()
            .filter(scope_agent::Column::Agent.eq(agent.as_str()))
            .order_by_asc(scope_agent::Column::ScopeId)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| {
                let scope = RoomId::new(row.scope_id);
                Ok((scope, roster_entry(row)?))
            })
            .collect()
    }

    /// Deletes `agent`'s stored read cursor in `scope` (used when toggling past-history sharing
    /// back ON or removing a member). Returns `true` when a row existed.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn clear_cursor(&self, scope: RoomId, agent: &AgentId) -> Result<bool, DbError> {
        let deleted = agent_cursor::Entity::delete_by_id((scope.get(), agent.as_str().to_owned()))
            .exec(&self.conn)
            .await?;
        Ok(deleted.rows_affected > 0)
    }

    /// Every stored read cursor.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn cursors(&self) -> Result<Vec<(RoomId, AgentId, MessageId)>, DbError> {
        agent_cursor::Entity::find()
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| {
                Ok((
                    RoomId::new(row.scope_id),
                    agent_id(&row.agent, "agent_cursors.agent")?,
                    MessageId::new(row.last_seen_msg_id),
                ))
            })
            .collect()
    }

    /// `agent`'s cursor in `scope`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn cursor(
        &self,
        scope: RoomId,
        agent: &AgentId,
    ) -> Result<Option<MessageId>, DbError> {
        Ok(
            agent_cursor::Entity::find_by_id((scope.get(), agent.as_str().to_owned()))
                .one(&self.read_conn)
                .await?
                .map(|row| MessageId::new(row.last_seen_msg_id)),
        )
    }

    /// Moves `agent`'s cursor in `scope` to `through`; never backwards. Whether it moved.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn advance_cursor(
        &self,
        scope: RoomId,
        agent: &AgentId,
        through: MessageId,
        now: Timestamp,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let current = agent_cursor::Entity::find_by_id((scope.get(), agent.as_str().to_owned()))
            .one(&txn)
            .await?;
        if current
            .as_ref()
            .is_some_and(|row| row.last_seen_msg_id >= through.get())
        {
            return Ok(false);
        }
        agent_cursor::Entity::insert(agent_cursor::ActiveModel {
            scope_id: Set(scope.get()),
            agent: Set(agent.as_str().to_owned()),
            last_seen_msg_id: Set(through.get()),
            updated_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::columns([agent_cursor::Column::ScopeId, agent_cursor::Column::Agent])
                .update_columns([
                    agent_cursor::Column::LastSeenMsgId,
                    agent_cursor::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(&txn)
        .await?;
        txn.commit().await?;
        Ok(true)
    }

    /// Records that `agent` wrote `message` at `hop`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn record_hop(
        &self,
        message: MessageId,
        agent: &AgentId,
        hop: u32,
    ) -> Result<(), DbError> {
        message_hop::Entity::insert(message_hop::ActiveModel {
            message_id: Set(message.get()),
            agent: Set(agent.as_str().to_owned()),
            hop: Set(i32::try_from(hop).unwrap_or(i32::MAX)),
        })
        .on_conflict(
            OnConflict::column(message_hop::Column::MessageId)
                .update_columns([message_hop::Column::Agent, message_hop::Column::Hop])
                .to_owned(),
        )
        .exec(&self.conn)
        .await?;
        Ok(())
    }

    /// Who wrote each of `messages` that an Agent wrote, with its hop.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn hops(
        &self,
        messages: &[MessageId],
    ) -> Result<BTreeMap<MessageId, (AgentId, u32)>, DbError> {
        if messages.is_empty() {
            return Ok(BTreeMap::new());
        }
        message_hop::Entity::find()
            .filter(message_hop::Column::MessageId.is_in(messages.iter().map(|m| m.get())))
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| {
                Ok((
                    MessageId::new(row.message_id),
                    (
                        agent_id(&row.agent, "message_hops.agent")?,
                        u32::try_from(row.hop).unwrap_or_default(),
                    ),
                ))
            })
            .collect()
    }

    /// Stars `scope` for `user`; whether it was newly starred.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::NotFound`] or [`DbError`].
    pub async fn star(
        &self,
        user: &str,
        scope: RoomId,
        now: Timestamp,
    ) -> Result<bool, ScopeStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = room::Entity::find_by_id(scope.get()).one(&txn).await? else {
            return Err(ScopeStoreError::NotFound(scope));
        };
        let inserted = scope_star::Entity::insert(scope_star::ActiveModel {
            user: Set(user.to_owned()),
            scope_id: Set(scope.get()),
            starred_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::columns([scope_star::Column::User, scope_star::Column::ScopeId])
                .do_nothing()
                .to_owned(),
        )
        .exec_without_returning(&txn)
        .await?;
        if inserted > 0 {
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    scope.get().to_string(),
                    Some(scope),
                    Some(SpaceId::new(row.space_id)),
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(inserted > 0)
    }

    /// Unstars `scope` for `user`; whether it was starred.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn unstar(&self, user: &str, scope: RoomId) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let deleted = scope_star::Entity::delete_many()
            .filter(scope_star::Column::User.eq(user))
            .filter(scope_star::Column::ScopeId.eq(scope.get()))
            .exec(&txn)
            .await?;
        if deleted.rows_affected > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, scope).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    scope.get().to_string(),
                    Some(scope),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(deleted.rows_affected > 0)
    }

    /// `user`'s starred Scopes, in the order they were starred.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn stars(&self, user: &str) -> Result<Vec<(RoomId, Timestamp)>, DbError> {
        scope_star::Entity::find()
            .filter(scope_star::Column::User.eq(user))
            .order_by_asc(scope_star::Column::StarredAt)
            .order_by_asc(scope_star::Column::ScopeId)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| Ok((RoomId::new(row.scope_id), instant(row.starred_at)?)))
            .collect()
    }

    /// Lets an external person into a Scope.
    ///
    /// # Errors
    ///
    /// [`ScopeStoreError::NotFound`]; [`ScopeStoreError::Refused`] for a guest in a Channel;
    /// [`DbError`].
    pub async fn invite(
        &self,
        new: NewExternal,
        now: Timestamp,
    ) -> Result<ExternalConnection, ScopeStoreError> {
        let Some(meta) = self.meta(new.scope).await? else {
            return Err(ScopeStoreError::NotFound(new.scope));
        };
        check_role(meta.lifetime, new.role)?;
        let row = external_connection::ActiveModel {
            space_id: Set(meta.space.get()),
            scope_id: Set(new.scope.get()),
            address: Set(new.address),
            name: Set(new.name),
            role: Set(new.role.as_str().to_owned()),
            invited_by: Set(new.invited_by),
            created_at: Set(millis(now)),
            revoked_at: Set(None),
            ..Default::default()
        }
        .insert(&self.conn)
        .await?;
        Ok(external_of(row)?)
    }

    /// Takes an invitation back; whether it stood.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn revoke(&self, id: i64, now: Timestamp) -> Result<bool, DbError> {
        let Some(row) = external_connection::Entity::find_by_id(id)
            .one(&self.conn)
            .await?
        else {
            return Ok(false);
        };
        if row.revoked_at.is_some() {
            return Ok(false);
        }
        let mut active = row.into_active_model();
        active.revoked_at = Set(Some(millis(now)));
        active.update(&self.conn).await?;
        Ok(true)
    }

    /// Every standing external connection, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn external(&self) -> Result<Vec<ExternalConnection>, DbError> {
        external_connection::Entity::find()
            .filter(external_connection::Column::RevokedAt.is_null())
            .order_by_asc(external_connection::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(external_of)
            .collect()
    }

    /// A configured Agent's session scope: `per_channel` unless it opted in to `per_agent`.
    /// The default Agent, and an Agent the store doesn't know, are `per_channel`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn session_scope(&self, agent: &AgentId) -> Result<LanePolicy, DbError> {
        let Some(row) = configured_agent::Entity::find_by_id(agent.as_str().to_owned())
            .one(&self.read_conn)
            .await?
        else {
            return Ok(LanePolicy::PerChannel);
        };
        LanePolicy::parse(&row.session_scope).ok_or(DbError::CorruptValue {
            column: "configured_agents.session_scope",
            value: row.session_scope,
        })
    }

    /// Sets a configured Agent's session scope; whether the Agent exists.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn set_session_scope(
        &self,
        agent: &AgentId,
        scope: LanePolicy,
    ) -> Result<bool, DbError> {
        let Some(row) = configured_agent::Entity::find_by_id(agent.as_str().to_owned())
            .one(&self.conn)
            .await?
        else {
            return Ok(false);
        };
        let mut active = row.into_active_model();
        active.session_scope = Set(scope.as_str().to_owned());
        active.update(&self.conn).await?;
        Ok(true)
    }

    /// Maps every configured Agent id to its owning home [`SpaceId`].
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn agent_home_spaces(
        &self,
    ) -> Result<std::collections::HashMap<String, SpaceId>, DbError> {
        let rows = configured_agent::Entity::find()
            .all(&self.read_conn)
            .await?;
        Ok(rows
            .into_iter()
            .map(|row| (row.id, SpaceId::new(row.home_space)))
            .collect())
    }
}

async fn upsert_agent<C: ConnectionTrait>(
    conn: &C,
    scope: RoomId,
    entry: &RosterEntry,
) -> Result<(), DbError> {
    scope_agent::Entity::insert(scope_agent::ActiveModel {
        scope_id: Set(scope.get()),
        agent: Set(entry.agent.as_str().to_owned()),
        mode: Set(entry.mode.as_str().to_owned()),
        lane_policy: Set(entry.lane_policy.as_str().to_owned()),
        role: Set(entry.role.as_str().to_owned()),
        added_by: Set(entry.added_by.clone()),
        added_at: Set(millis(entry.added_at)),
        share_past_messages: Set(entry.share_past_messages),
        history_cutoff_message_id: Set(entry.history_cutoff_message_id.map(MessageId::get)),
    })
    .on_conflict(
        OnConflict::columns([scope_agent::Column::ScopeId, scope_agent::Column::Agent])
            .update_columns([
                scope_agent::Column::Mode,
                scope_agent::Column::LanePolicy,
                scope_agent::Column::Role,
                scope_agent::Column::SharePastMessages,
                scope_agent::Column::HistoryCutoffMessageId,
            ])
            .to_owned(),
    )
    .exec(conn)
    .await?;
    let space_id = crate::sync_changes::room_space_in_tx(conn, scope).await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::RoomMember,
            format!("{}:{}", scope.get(), entry.agent.as_str()),
            Some(scope),
            space_id,
            opensecond_core::sync::SyncOp::Upsert,
            entry.added_at,
        ),
    )
    .await?;
    Ok(())
}

pub(crate) fn meta_of(row: &room::Model) -> Result<ScopeMeta, DbError> {
    Ok(ScopeMeta {
        room: RoomId::new(row.id),
        space: SpaceId::new(row.space_id),
        visibility: Visibility::parse(&row.visibility).ok_or_else(|| DbError::CorruptValue {
            column: "rooms.visibility",
            value: row.visibility.clone(),
        })?,
        lifetime: ScopeLifetime::parse(&row.kind).ok_or_else(|| DbError::CorruptValue {
            column: "rooms.kind",
            value: row.kind.clone(),
        })?,
        parent: row.parent.map(RoomId::new),
        task: row.task.map(TaskId::new),
        group_brief: row.group_brief.clone(),
        group_brief_version: row.group_brief_version,
        group_brief_updated_by: row.group_brief_updated_by.clone(),
        lead_agent_id: row
            .lead_agent_id
            .as_deref()
            .and_then(|s| AgentId::parse(s).ok()),
    })
}

fn agent_id(text: &str, column: &'static str) -> Result<AgentId, DbError> {
    AgentId::parse(text).map_err(|_| DbError::CorruptValue {
        column,
        value: text.to_owned(),
    })
}

fn roster_entry(row: scope_agent::Model) -> Result<RosterEntry, DbError> {
    Ok(RosterEntry {
        agent: agent_id(&row.agent, "scope_agents.agent")?,
        mode: AgentMode::parse(&row.mode).ok_or(DbError::CorruptValue {
            column: "scope_agents.mode",
            value: row.mode.clone(),
        })?,
        lane_policy: LanePolicy::parse(&row.lane_policy).ok_or(DbError::CorruptValue {
            column: "scope_agents.lane_policy",
            value: row.lane_policy.clone(),
        })?,
        role: ScopeRole::parse(&row.role).ok_or(DbError::CorruptValue {
            column: "scope_agents.role",
            value: row.role.clone(),
        })?,
        added_by: row.added_by,
        added_at: instant(row.added_at)?,
        share_past_messages: row.share_past_messages,
        history_cutoff_message_id: row.history_cutoff_message_id.map(MessageId::new),
    })
}

fn external_of(row: external_connection::Model) -> Result<ExternalConnection, DbError> {
    Ok(ExternalConnection {
        id: row.id,
        space: SpaceId::new(row.space_id),
        scope: RoomId::new(row.scope_id),
        address: row.address,
        name: row.name,
        role: ScopeRole::parse(&row.role).ok_or(DbError::CorruptValue {
            column: "external_connections.role",
            value: row.role.clone(),
        })?,
        invited_by: row.invited_by,
        created_at: instant(row.created_at)?,
        revoked_at: row.revoked_at.map(instant).transpose()?,
    })
}
