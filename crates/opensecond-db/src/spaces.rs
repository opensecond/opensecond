//! Spaces (`spaces`, ADR 0045): the Personal Space, with Main as its home Channel, and any
//! others.

use opensecond_core::space::{Space, SpaceKind};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::{DatabaseConnection, EntityTrait, QueryOrder};

use crate::DbError;
use crate::entity::space;
use crate::time::instant;

/// Reads Spaces.
#[derive(Clone, Debug)]
pub struct SpaceStore {
    conn: DatabaseConnection,
}

impl SpaceStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Every Space, oldest first (the Personal Space is first).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`] or [`DbError::InstantOutOfRange`].
    pub async fn list(&self) -> Result<Vec<Space>, DbError> {
        space::Entity::find()
            .order_by_asc(space::Column::Id)
            .all(&self.conn)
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
            .one(&self.conn)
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
    })
}
