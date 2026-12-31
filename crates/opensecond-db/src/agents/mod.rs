//! Agents and what is configured around them: their rows ([`AgentStore::create`] and the rest
//! here), their lists (`lists`), approvers, policies and trusted requesters (`approvers`), and
//! the threads they are in (`threads`). Every list is replaced whole, in one transaction, and
//! checked by `opensecond_core::agents` and `opensecond_core::approvals::fixed_core` before it is written.

mod approvers;
mod lists;
pub(crate) mod rows;
mod threads;

use jiff::Timestamp;
use opensecond_core::agents::{Agent, AgentError, AgentId, check_delete};
use opensecond_core::approvals::{ApproverError, ApproverId, ExemptionError, PolicyError};
use opensecond_core::scope::{ScopeLifetime, Visibility};
use opensecond_core::space::SpaceKind;
use opensecond_core::task::ProjectId;
use opensecond_core::{RoomId, SpaceId};
use sea_orm::ActiveValue::Set;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr, EntityTrait,
    QueryFilter, QueryOrder,
};

#[cfg(feature = "legacy-import")]
pub(crate) use approvers::{create_approver_in, replace_trusted_requesters_in};
#[cfg(feature = "legacy-import")]
pub(crate) use lists::{
    replace_accounts_in, replace_channels_in, replace_policies_in, replace_tools_in,
};
pub use threads::{AgentThread, ThreadPlace};

use crate::entity::{
    approval_request, configured_agent, message, project, room, space, thread_work,
    work_item_assignment,
};
use crate::time::millis;
use crate::{DbError, begin_write};

/// Why an agent, or something configured around it, could not be written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AgentStoreError {
    /// The agent, or one of its lists, is not what an agent may be.
    #[error(transparent)]
    Invalid(#[from] AgentError),
    /// A policy the fixed core refuses.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// An exemption the fixed core or the rules refuse.
    #[error(transparent)]
    Exemption(#[from] ExemptionError),
    /// An approver that can't be one.
    #[error(transparent)]
    Approver(#[from] ApproverError),
    /// There is no such agent.
    #[error("no agent {0}")]
    NoAgent(AgentId),
    /// An agent with this id is there already.
    #[error("there is an agent {0} already")]
    AgentExists(AgentId),
    /// There is no such room.
    #[error("no room {0}")]
    NoRoom(RoomId),
    /// There is no such Space.
    #[error("no space {0}")]
    NoSpace(SpaceId),
    /// The agent's room belongs to a different Space than `agent.home_space`.
    #[error("room {room} belongs to space {room_space}, not space {agent_space}")]
    RoomSpaceMismatch {
        /// The room.
        room: RoomId,
        /// The Space the room belongs to.
        room_space: SpaceId,
        /// The agent's owning Space.
        agent_space: SpaceId,
    },
    /// The room is another agent's.
    #[error("room {room} is agent {agent}'s")]
    RoomTaken {
        /// The room.
        room: RoomId,
        /// The agent it belongs to.
        agent: AgentId,
    },
    /// There is no such project.
    #[error("no project {0}")]
    NoProject(ProjectId),
    /// There is no such approver.
    #[error("no approver {0}")]
    NoApprover(ApproverId),
    /// An approver with this id is there already.
    #[error("there is an approver {0} already")]
    ApproverExists(ApproverId),
    /// An approver an open request (pending, or approved and unused) still names.
    #[error("approver {0} is named by open requests; withdraw them, or let them end, first")]
    ApproverHasRequests(ApproverId),
    /// An agent with approval history: it is disabled, never deleted.
    #[error("agent {0} has approval history; disable it instead")]
    HasHistory(AgentId),
    /// An agent with tasks: they are its, and would become the owner's; it is disabled instead.
    #[error("agent {0} has tasks; disable it instead")]
    HasTasks(AgentId),
    /// An agent whose room has a conversation: it would become the owner's; it is disabled
    /// instead.
    #[error("agent {0}'s room has a conversation; disable it instead")]
    HasConversation(AgentId),
    /// An agent that still manages direct reports: reassign them before deleting it.
    #[error("agent {0} still has direct reports; reassign them first")]
    HasDirectReports(AgentId),
    /// An approver a policy still names.
    #[error("approver {0} is named by a policy; change the policy first")]
    ApproverInUse(ApproverId),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<DbErr> for AgentStoreError {
    fn from(error: DbErr) -> Self {
        Self::Db(DbError::Query(error))
    }
}

/// Reads and writes agents, their lists, approvers, policies, trusted requesters and threads.
#[derive(Clone, Debug)]
pub struct AgentStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl AgentStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Every agent: the default agent first, then by name.
    ///
    /// # Errors
    ///
    /// [`DbError`], [`DbError::CorruptValue`] for a row that isn't an agent.
    pub async fn list(&self) -> Result<Vec<Agent>, DbError> {
        let mut agents = configured_agent::Entity::find()
            .order_by_asc(configured_agent::Column::Name)
            .order_by_asc(configured_agent::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(rows::agent)
            .collect::<Result<Vec<_>, _>>()?;
        agents.sort_by_key(|agent| !agent.id.is_main());
        Ok(agents)
    }

    /// Every agent whose home Space is `space`: the default agent first when present, then by
    /// name.
    ///
    /// # Errors
    ///
    /// As [`AgentStore::list`].
    pub async fn list_in_space(&self, space: SpaceId) -> Result<Vec<Agent>, DbError> {
        let mut agents = configured_agent::Entity::find()
            .filter(configured_agent::Column::HomeSpace.eq(space.get()))
            .order_by_asc(configured_agent::Column::Name)
            .order_by_asc(configured_agent::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(rows::agent)
            .collect::<Result<Vec<_>, _>>()?;
        agents.sort_by_key(|agent| !agent.id.is_main());
        Ok(agents)
    }

    /// The agent `id`, if there is one.
    ///
    /// # Errors
    ///
    /// As [`AgentStore::list`].
    pub async fn get(&self, id: &AgentId) -> Result<Option<Agent>, DbError> {
        configured_agent::Entity::find_by_id(id.as_str())
            .one(&self.read_conn)
            .await?
            .map(rows::agent)
            .transpose()
    }

    /// The agent whose 1:1 DM room `room` is, if any.
    ///
    /// # Errors
    ///
    /// As [`AgentStore::list`].
    pub async fn by_dm_room(&self, room: RoomId) -> Result<Option<Agent>, DbError> {
        configured_agent::Entity::find()
            .filter(configured_agent::Column::DmRoomId.eq(room.get()))
            .one(&self.read_conn)
            .await?
            .map(rows::agent)
            .transpose()
    }

    /// Stores a new agent.
    ///
    /// # Errors
    ///
    /// [`AgentStoreError::Invalid`] for an agent [`Agent::validate`] refuses,
    /// [`AgentStoreError::AgentExists`], [`AgentStoreError::NoRoom`],
    /// [`AgentStoreError::RoomTaken`], [`AgentStoreError::NoProject`], or the database's.
    pub async fn create(&self, agent: &Agent, now: Timestamp) -> Result<(), AgentStoreError> {
        let txn = begin_write(&self.conn).await?;
        create_in(&txn, agent, now).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Stores a new agent in a new `direct` private top-level DM room named after the agent,
    /// seeding its `scope_agents` roster row in the same transaction.
    /// `agent.dm_room_id` is ignored.
    ///
    /// # Errors
    ///
    /// As [`AgentStore::create`].
    pub async fn create_in_new_room(
        &self,
        agent: &Agent,
        now: Timestamp,
    ) -> Result<Agent, AgentStoreError> {
        let txn = begin_write(&self.conn).await?;
        if configured_agent::Entity::find_by_id(agent.id.as_str())
            .one(&txn)
            .await?
            .is_some()
        {
            return Err(AgentStoreError::AgentExists(agent.id.clone()));
        }
        check_space(&txn, agent).await?;
        let room = room::ActiveModel {
            name: Set(agent.name.clone()),
            created_at: Set(millis(now)),
            parent: Set(None),
            space_id: Set(agent.home_space.get()),
            visibility: Set(Visibility::Private.as_str().to_owned()),
            kind: Set(ScopeLifetime::Direct.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        let agent = Agent {
            dm_room_id: Some(RoomId::new(room.id)),
            ..agent.clone()
        };
        agent.validate()?;
        check_room_and_project(&txn, &agent).await?;
        rows::agent_row(&agent, millis(now), now)
            .insert(&txn)
            .await?;
        crate::entity::scope_agent::ActiveModel {
            scope_id: Set(room.id),
            agent: Set(agent.id.as_str().to_owned()),
            mode: Set(opensecond_core::scope::AgentMode::Active
                .as_str()
                .to_owned()),
            lane_policy: Set(opensecond_core::scope::LanePolicy::PerChannel
                .as_str()
                .to_owned()),
            role: Set(opensecond_core::scope::ScopeRole::Member
                .as_str()
                .to_owned()),
            added_by: Set(Some("owner".to_owned())),
            added_at: Set(millis(now)),
            share_past_messages: Set(true),
            history_cutoff_message_id: Set(None),
        }
        .insert(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                room.id.to_string(),
                Some(RoomId::new(room.id)),
                Some(agent.home_space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Agent,
                agent.id.as_str().to_owned(),
                Some(RoomId::new(room.id)),
                Some(agent.home_space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::RoomMember,
                format!("{}:{}", room.id, agent.id.as_str()),
                Some(RoomId::new(room.id)),
                Some(agent.home_space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(agent)
    }

    /// Lazily ensures `id` has a private top-level `direct` DM room, creating it and seeding
    /// its `scope_agents` entry inside one write transaction. Returns `(dm_room_id, created)`.
    ///
    /// # Errors
    ///
    /// [`AgentStoreError::NoAgent`] or [`AgentStoreError::Db`].
    pub async fn ensure_dm_room(
        &self,
        id: &AgentId,
        now: Timestamp,
    ) -> Result<(RoomId, bool), AgentStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = configured_agent::Entity::find_by_id(id.as_str())
            .one(&txn)
            .await?
        else {
            return Err(AgentStoreError::NoAgent(id.clone()));
        };
        if let Some(existing) = row.dm_room_id {
            if let Some(dm_room) = room::Entity::find_by_id(existing).one(&txn).await?
                && dm_room.space_id != row.home_space
            {
                let mut room_active: room::ActiveModel = dm_room.into();
                room_active.space_id = Set(row.home_space);
                room_active.update(&txn).await?;
                txn.commit().await?;
            }
            return Ok((RoomId::new(existing), false));
        }
        let inserted = room::ActiveModel {
            name: Set(row.name.clone()),
            created_at: Set(millis(now)),
            parent: Set(None),
            space_id: Set(row.home_space),
            visibility: Set(Visibility::Private.as_str().to_owned()),
            kind: Set(ScopeLifetime::Direct.as_str().to_owned()),
            ..Default::default()
        }
        .insert(&txn)
        .await?;
        let mut active: configured_agent::ActiveModel = row.into();
        active.dm_room_id = Set(Some(inserted.id));
        active.updated_at = Set(millis(now));
        active.update(&txn).await?;
        crate::entity::scope_agent::ActiveModel {
            scope_id: Set(inserted.id),
            agent: Set(id.as_str().to_owned()),
            mode: Set(opensecond_core::scope::AgentMode::Active
                .as_str()
                .to_owned()),
            lane_policy: Set(opensecond_core::scope::LanePolicy::PerChannel
                .as_str()
                .to_owned()),
            role: Set(opensecond_core::scope::ScopeRole::Member
                .as_str()
                .to_owned()),
            added_by: Set(Some("owner".to_owned())),
            added_at: Set(millis(now)),
            share_past_messages: Set(true),
            history_cutoff_message_id: Set(None),
        }
        .insert(&txn)
        .await?;
        let dm_room = RoomId::new(inserted.id);
        let space_id = SpaceId::new(inserted.space_id);
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Room,
                inserted.id.to_string(),
                Some(dm_room),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Agent,
                id.as_str().to_owned(),
                Some(dm_room),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::RoomMember,
                format!("{}:{}", inserted.id, id.as_str()),
                Some(dm_room),
                Some(space_id),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok((dm_room, true))
    }

    /// Changes the agent `agent.id` to `agent`.
    ///
    /// # Errors
    ///
    /// As [`AgentStore::create`], with [`AgentStoreError::NoAgent`] in place of
    /// [`AgentStoreError::AgentExists`].
    pub async fn update(&self, agent: &Agent, now: Timestamp) -> Result<(), AgentStoreError> {
        agent.validate()?;
        let txn = begin_write(&self.conn).await?;
        let Some(old) = configured_agent::Entity::find_by_id(agent.id.as_str())
            .one(&txn)
            .await?
        else {
            return Err(AgentStoreError::NoAgent(agent.id.clone()));
        };
        if old.home_space != agent.home_space.get() {
            return Err(AgentStoreError::Invalid(AgentError::HomeSpaceImmutable {
                agent: agent.id.clone(),
                current: SpaceId::new(old.home_space),
                requested: agent.home_space,
            }));
        }
        check_room_and_project(&txn, agent).await?;
        let row = rows::agent_row(agent, old.created_at, now);
        row.update(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Agent,
                agent.id.as_str().to_owned(),
                agent.dm_room_id,
                Some(agent.home_space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(())
    }

    /// Updates an agent's persisted `avatar` and `accent` appearance fields without modifying
    /// any other column, recording an `agent` upsert in `sync_changes`.
    ///
    /// # Errors
    ///
    /// [`AgentStoreError::NoAgent`] or [`AgentStoreError::Db`].
    pub async fn set_appearance(
        &self,
        id: &AgentId,
        avatar: Option<&str>,
        accent: Option<&str>,
        now: Timestamp,
    ) -> Result<Agent, AgentStoreError> {
        let txn = begin_write(&self.conn).await?;
        let Some(row) = configured_agent::Entity::find_by_id(id.as_str())
            .one(&txn)
            .await?
        else {
            return Err(AgentStoreError::NoAgent(id.clone()));
        };
        let mut active: configured_agent::ActiveModel = row.into();
        active.avatar = Set(avatar.map(str::to_owned));
        active.accent = Set(accent.map(str::to_owned));
        active.updated_at = Set(millis(now));
        let saved = active.update(&txn).await?;
        let agent = rows::agent(saved)?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Agent,
                agent.id.as_str().to_owned(),
                agent.dm_room_id,
                Some(agent.home_space),
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(agent)
    }

    /// Deletes the agent `id`, what is configured around it (its lists, threads, policies and
    /// trusted requesters) and, when the room was made with it, its room, in one transaction;
    /// `false` when there was no such agent. An agent that has done anything is kept, so
    /// nothing of it becomes the owner's: one with any approval request (its history outlives
    /// it), any task made in its room, or any message in its room is disabled instead. Its empty
    /// room goes with it when it was made with it; an existing room it was given (a project's
    /// room, say) stays, as it was before the agent.
    ///
    /// # Errors
    ///
    /// [`AgentStoreError::Invalid`] for the default agent, [`AgentStoreError::HasHistory`],
    /// [`AgentStoreError::HasTasks`], [`AgentStoreError::HasConversation`],
    /// [`AgentStoreError::HasDirectReports`], or the database's.
    pub async fn delete(&self, id: &AgentId) -> Result<bool, AgentStoreError> {
        check_delete(id)?;
        let txn = begin_write(&self.conn).await?;
        let Some(agent) = configured_agent::Entity::find_by_id(id.as_str())
            .one(&txn)
            .await?
        else {
            return Ok(false);
        };
        let report = configured_agent::Entity::find()
            .filter(configured_agent::Column::ReportsTo.eq(id.as_str()))
            .one(&txn)
            .await?;
        if report.is_some() {
            return Err(AgentStoreError::HasDirectReports(id.clone()));
        }
        let history = approval_request::Entity::find()
            .filter(approval_request::Column::AgentId.eq(id.as_str()))
            .one(&txn)
            .await?;
        if history.is_some() {
            return Err(AgentStoreError::HasHistory(id.clone()));
        }
        let assigned_tasks = thread_work::Entity::find()
            .filter(thread_work::Column::AssigneeAgentId.eq(id.as_str()))
            .one(&txn)
            .await?;
        if assigned_tasks.is_some() {
            return Err(AgentStoreError::HasTasks(id.clone()));
        }
        let assigned_work_items = work_item_assignment::Entity::find()
            .filter(work_item_assignment::Column::AgentId.eq(id.as_str()))
            .one(&txn)
            .await?;
        if assigned_work_items.is_some() {
            return Err(AgentStoreError::HasTasks(id.clone()));
        }
        let authored = message::Entity::find()
            .filter(message::Column::AuthorAgentId.eq(id.as_str()))
            .one(&txn)
            .await?;
        if authored.is_some() {
            return Err(AgentStoreError::HasConversation(id.clone()));
        }
        if let Some(dm_room_id) = agent.dm_room_id {
            let tasks = thread_work::Entity::find()
                .filter(thread_work::Column::OriginRoom.eq(dm_room_id))
                .one(&txn)
                .await?;
            if tasks.is_some() {
                return Err(AgentStoreError::HasTasks(id.clone()));
            }
            let said = message::Entity::find()
                .filter(message::Column::RoomId.eq(dm_room_id))
                .one(&txn)
                .await?;
            if said.is_some() {
                return Err(AgentStoreError::HasConversation(id.clone()));
            }
        }
        let deleted = configured_agent::Entity::delete_by_id(id.as_str())
            .exec(&txn)
            .await?;
        if deleted.rows_affected == 1 {
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Agent,
                    id.as_str().to_owned(),
                    agent.dm_room_id.map(RoomId::new),
                    Some(SpaceId::new(agent.home_space)),
                    opensecond_core::sync::SyncOp::Delete,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(deleted.rows_affected == 1)
    }
}

/// [`AgentStore::create`]'s write, on `conn`: checked, then the row. The importer runs it inside
/// its own one transaction.
pub(crate) async fn create_in(
    conn: &impl ConnectionTrait,
    agent: &Agent,
    now: Timestamp,
) -> Result<(), AgentStoreError> {
    agent.validate()?;
    if configured_agent::Entity::find_by_id(agent.id.as_str())
        .one(conn)
        .await?
        .is_some()
    {
        return Err(AgentStoreError::AgentExists(agent.id.clone()));
    }
    check_room_and_project(conn, agent).await?;
    rows::agent_row(agent, millis(now), now)
        .insert(conn)
        .await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::Agent,
            agent.id.as_str().to_owned(),
            agent.dm_room_id,
            Some(agent.home_space),
            opensecond_core::sync::SyncOp::Upsert,
            now,
        ),
    )
    .await?;
    if !agent.id.is_main()
        && let Some(dm_room_id) = agent.dm_room_id
    {
        // Reclaim historical or quarantined work threads that were parked under the
        // archived-agent tombstone when their DM room is mapped to a concrete agent.
        thread_work::Entity::update_many()
            .col_expr(
                thread_work::Column::AssigneeKind,
                sea_orm::sea_query::Expr::value("agent"),
            )
            .col_expr(
                thread_work::Column::AssigneeAgentId,
                sea_orm::sea_query::Expr::value(agent.id.as_str()),
            )
            .filter(thread_work::Column::OriginRoom.eq(dm_room_id.get()))
            .filter(
                thread_work::Column::AssigneeAgentId
                    .eq(opensecond_core::agents::LEGACY_ORPHANED_AGENT_ID),
            )
            .exec(conn)
            .await?;
    }
    Ok(())
}

/// Refuses a home Space that doesn't exist or violates principal kind rules.
async fn check_space(conn: &impl ConnectionTrait, agent: &Agent) -> Result<(), AgentStoreError> {
    let Some(space_row) = space::Entity::find_by_id(agent.home_space.get())
        .one(conn)
        .await?
    else {
        return Err(AgentStoreError::NoSpace(agent.home_space));
    };
    let kind = SpaceKind::parse(&space_row.kind)
        .ok_or_else(|| rows::corrupt("spaces.kind", &space_row.kind))?;
    agent.validate_home_space_kind(kind)?;
    Ok(())
}

/// Refuses a DM room that isn't there, is in another Space, or is another agent's, and a
/// project that isn't there.
async fn check_room_and_project(
    conn: &impl ConnectionTrait,
    agent: &Agent,
) -> Result<(), AgentStoreError> {
    check_space(conn, agent).await?;
    if let Some(dm_room_id) = agent.dm_room_id {
        let Some(room_row) = room::Entity::find_by_id(dm_room_id.get()).one(conn).await? else {
            return Err(AgentStoreError::NoRoom(dm_room_id));
        };
        if room_row.space_id != agent.home_space.get() {
            return Err(AgentStoreError::RoomSpaceMismatch {
                room: dm_room_id,
                room_space: SpaceId::new(room_row.space_id),
                agent_space: agent.home_space,
            });
        }
        let owner = configured_agent::Entity::find()
            .filter(configured_agent::Column::DmRoomId.eq(dm_room_id.get()))
            .filter(configured_agent::Column::Id.ne(agent.id.as_str()))
            .one(conn)
            .await?;
        if let Some(owner) = owner {
            return Err(AgentStoreError::RoomTaken {
                room: dm_room_id,
                agent: rows::agent_id(&owner.id)?,
            });
        }
    }
    if let Some(project) = agent.project
        && project::Entity::find_by_id(project.get())
            .one(conn)
            .await?
            .is_none()
    {
        return Err(AgentStoreError::NoProject(project));
    }
    Ok(())
}

/// Refuses an agent that isn't there.
pub(crate) async fn check_agent(
    conn: &impl ConnectionTrait,
    id: &AgentId,
) -> Result<(), AgentStoreError> {
    if configured_agent::Entity::find_by_id(id.as_str())
        .one(conn)
        .await?
        .is_none()
    {
        return Err(AgentStoreError::NoAgent(id.clone()));
    }
    Ok(())
}
