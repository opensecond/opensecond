//! Spaces (`spaces`, ADR 0045 and 0046): the Personal Space, with Main as its home Channel, and
//! any others the owner makes.

use jiff::Timestamp;
use opensecond_core::space::{Space, SpaceKind};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::{
    ColumnTrait as _, DatabaseConnection, EntityTrait, PaginatorTrait as _, QueryFilter as _,
    QueryOrder, TransactionTrait as _,
};

use crate::DbError;
use crate::entity::{configured_agent, room, space, space_binding};
use crate::time::{instant, millis};

/// A Space to make.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NewSpace {
    /// Its name.
    pub name: String,
    /// Its short name in links and filters.
    pub slug: Option<String>,
    /// What it is for.
    pub description: Option<String>,
    /// Its colour, `#rrggbb`.
    pub accent: Option<String>,
    /// The model its rooms start on.
    pub default_model: Option<String>,
}

/// A change to a Space: each field given replaces the Space's (`Some(None)` clears an optional
/// one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpaceChange {
    /// Its name.
    pub name: Option<String>,
    /// Its short name.
    pub slug: Option<Option<String>>,
    /// What it is for.
    pub description: Option<Option<String>>,
    /// Its colour.
    pub accent: Option<Option<String>>,
    /// The model its rooms start on.
    pub default_model: Option<Option<String>>,
}

/// Why a Space could not be removed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SpaceRemoval {
    /// The Personal Space always exists.
    #[error("the Personal Space cannot be deleted")]
    Personal,
    /// Rooms still belong to it.
    #[error("{0} room(s) still belong to this Space")]
    HasRooms(u64),
    /// Configured agents still belong to it.
    #[error("{0} agent(s) still belong to this Space")]
    HasAgents(u64),
    /// The database's.
    #[error(transparent)]
    Db(#[from] DbError),
}

impl From<sea_orm::DbErr> for SpaceRemoval {
    fn from(error: sea_orm::DbErr) -> Self {
        Self::Db(DbError::Query(error))
    }
}

/// Reads and writes Spaces.
#[derive(Clone, Debug)]
pub struct SpaceStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl SpaceStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Every Space, oldest first (the Personal Space is first).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`].
    pub async fn list(&self) -> Result<Vec<Space>, DbError> {
        space::Entity::find()
            .order_by_asc(space::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// The Space `id`, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`].
    pub async fn get(&self, id: SpaceId) -> Result<Option<Space>, DbError> {
        space::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// The Personal Space, which every database has from its migration on.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`];
    /// [`DbError::CorruptValue`] also when the row is missing.
    pub async fn personal(&self) -> Result<Space, DbError> {
        self.get(SpaceId::PERSONAL)
            .await?
            .ok_or_else(|| DbError::CorruptValue {
                column: "spaces.id",
                value: format!("{} is missing", SpaceId::PERSONAL),
            })
    }

    /// Makes a shared Space (with no home Channel yet) at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn create(&self, new: &NewSpace, at: Timestamp) -> Result<Space, DbError> {
        let txn = self.conn.begin().await?;
        let model = space::Entity::insert(space::ActiveModel {
            id: NotSet,
            name: Set(new.name.clone()),
            kind: Set(SpaceKind::Shared.as_str().to_owned()),
            home_room_id: Set(None),
            created_at: Set(millis(at)),
            slug: Set(new.slug.clone()),
            description: Set(new.description.clone()),
            accent: Set(new.accent.clone()),
            start_on: Set(new.default_model.clone()),
        })
        .exec_with_returning(&txn)
        .await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Space,
                model.id.to_string(),
                None,
                Some(SpaceId::new(model.id)),
                opensecond_core::sync::SyncOp::Upsert,
                at,
            ),
        )
        .await?;
        txn.commit().await?;
        from_row(model)
    }

    /// Changes the Space `id` as `change` says; the Space as it is now, or none when there is
    /// no such Space.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn update(
        &self,
        id: SpaceId,
        change: &SpaceChange,
    ) -> Result<Option<Space>, DbError> {
        let txn = self.conn.begin().await?;
        let Some(row) = space::Entity::find_by_id(id.get()).one(&txn).await? else {
            return Ok(None);
        };
        let mut active: space::ActiveModel = row.into();
        if let Some(name) = &change.name {
            active.name = Set(name.clone());
        }
        if let Some(slug) = &change.slug {
            active.slug = Set(slug.clone());
        }
        if let Some(description) = &change.description {
            active.description = Set(description.clone());
        }
        if let Some(accent) = &change.accent {
            active.accent = Set(accent.clone());
        }
        if let Some(model) = &change.default_model {
            active.start_on = Set(model.clone());
        }
        let model = space::Entity::update(active).exec(&txn).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Space,
                model.id.to_string(),
                None,
                Some(id),
                opensecond_core::sync::SyncOp::Upsert,
                instant(model.created_at)?,
            ),
        )
        .await?;
        txn.commit().await?;
        from_row(model).map(Some)
    }

    /// Deletes the Space `id` and every binding to it (its tasks move to the Personal Space and the
    /// goals linked to it lose that link); whether there was one. The Personal
    /// Space, and a Space rooms still belong to, are never deleted.
    ///
    /// # Errors
    ///
    /// [`SpaceRemoval`].
    pub async fn delete(&self, id: SpaceId) -> Result<bool, SpaceRemoval> {
        if id == SpaceId::PERSONAL {
            return Err(SpaceRemoval::Personal);
        }
        let agents = configured_agent::Entity::find()
            .filter(configured_agent::Column::HomeSpace.eq(id.get()))
            .count(&self.conn)
            .await?;
        if agents > 0 {
            return Err(SpaceRemoval::HasAgents(agents));
        }
        let rooms = room::Entity::find()
            .filter(room::Column::SpaceId.eq(id.get()))
            .filter(room::Column::Kind.is_in([
                opensecond_core::scope::ScopeLifetime::Ongoing.as_str(),
                opensecond_core::scope::ScopeLifetime::Direct.as_str(),
            ]))
            .filter(room::Column::Task.is_null())
            .count(&self.conn)
            .await?;
        if rooms > 0 {
            return Err(SpaceRemoval::HasRooms(rooms));
        }
        let txn = self.conn.begin().await?;
        let now = Timestamp::now();
        let reparented_rooms = room::Entity::find()
            .filter(room::Column::SpaceId.eq(id.get()))
            .all(&txn)
            .await?;
        // Its task/bounded thread rooms go to the Personal Space; the goals linked to it lose
        // that link.
        room::Entity::update_many()
            .col_expr(
                room::Column::SpaceId,
                sea_orm::sea_query::Expr::value(SpaceId::PERSONAL.get()),
            )
            .filter(room::Column::SpaceId.eq(id.get()))
            .exec(&txn)
            .await?;
        for moved in reparented_rooms {
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Room,
                    moved.id.to_string(),
                    Some(RoomId::new(moved.id)),
                    Some(SpaceId::PERSONAL),
                    opensecond_core::sync::SyncOp::Upsert,
                    now,
                ),
            )
            .await
            .map_err(SpaceRemoval::Db)?;
        }
        crate::goal_links::drop_target(
            &txn,
            opensecond_core::task::compass::LinkKind::Space,
            id.get(),
        )
        .await
        .map_err(SpaceRemoval::Db)?;
        space_binding::Entity::delete_many()
            .filter(space_binding::Column::SpaceId.eq(id.get()))
            .exec(&txn)
            .await?;
        let deleted = space::Entity::delete_by_id(id.get()).exec(&txn).await?;
        if deleted.rows_affected > 0 {
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Space,
                    id.get().to_string(),
                    None,
                    Some(id),
                    opensecond_core::sync::SyncOp::Delete,
                    now,
                ),
            )
            .await
            .map_err(SpaceRemoval::Db)?;
        }
        txn.commit().await?;
        Ok(deleted.rows_affected > 0)
    }
}

fn from_row(row: space::Model) -> Result<Space, DbError> {
    let kind = SpaceKind::parse(&row.kind).ok_or(DbError::CorruptValue {
        column: "spaces.kind",
        value: row.kind.clone(),
    })?;
    Ok(Space {
        id: SpaceId::new(row.id),
        name: row.name,
        kind,
        home: row.home_room_id.map(RoomId::new),
        created_at: instant(row.created_at)?,
        slug: row.slug,
        description: row.description,
        accent: row.accent,
        default_model: row.start_on,
    })
}
