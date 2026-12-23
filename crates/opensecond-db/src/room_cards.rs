//! Distilled node cards (`room_cards`) for Main, project rooms, and task threads (ADR 0038).

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::RoomId;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter};

use crate::DbError;
use crate::entity::room_card;
use crate::time::{instant, millis};

/// A stored node card row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRoomCard {
    /// The room or task thread this card belongs to.
    pub room: RoomId,
    /// The distilled card text.
    pub body: String,
    /// When the card was last updated.
    pub updated_at: Timestamp,
    /// Who updated the card (`assistant`, `worker`, `person`, `system`).
    pub updated_by: String,
}

/// Reads and writes distilled node cards (`room_cards`).
#[derive(Clone, Debug)]
pub struct RoomCardStore {
    conn: DatabaseConnection,
}

impl RoomCardStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Returns `room`'s card, if one has been written.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn get(&self, room: RoomId) -> Result<Option<StoredRoomCard>, DbError> {
        room_card::Entity::find_by_id(room.get())
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Batch loads cards for all `rooms` that have one, keyed by [`RoomId`].
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn many(
        &self,
        rooms: &[RoomId],
    ) -> Result<BTreeMap<RoomId, StoredRoomCard>, DbError> {
        let mut out = BTreeMap::new();
        if rooms.is_empty() {
            return Ok(out);
        }
        for row in room_card::Entity::find()
            .filter(room_card::Column::RoomId.is_in(rooms.iter().map(|id| id.get())))
            .all(&self.conn)
            .await?
        {
            let card = from_row(row)?;
            out.insert(card.room, card);
        }
        Ok(out)
    }

    /// Upserts `room`'s card, returning the stored row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (including foreign-key violations when `room` does not exist) or
    /// [`DbError::InstantOutOfRange`].
    pub async fn set(
        &self,
        room: RoomId,
        body: &str,
        updated_by: &str,
        now: Timestamp,
    ) -> Result<StoredRoomCard, DbError> {
        let ts = millis(now);
        room_card::Entity::insert(room_card::ActiveModel {
            room_id: Set(room.get()),
            body: Set(body.to_owned()),
            updated_at: Set(ts),
            updated_by: Set(updated_by.to_owned()),
        })
        .on_conflict(
            OnConflict::column(room_card::Column::RoomId)
                .update_columns([
                    room_card::Column::Body,
                    room_card::Column::UpdatedAt,
                    room_card::Column::UpdatedBy,
                ])
                .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(StoredRoomCard {
            room,
            body: body.to_owned(),
            updated_at: instant(ts)?,
            updated_by: updated_by.to_owned(),
        })
    }

    /// Removes `room`'s card if one exists; returns `true` when a row was deleted.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn clear(&self, room: RoomId) -> Result<bool, DbError> {
        let deleted = room_card::Entity::delete_by_id(room.get())
            .exec(&self.conn)
            .await?;
        Ok(deleted.rows_affected > 0)
    }
}

fn from_row(row: room_card::Model) -> Result<StoredRoomCard, DbError> {
    Ok(StoredRoomCard {
        room: RoomId::new(row.room_id),
        body: row.body,
        updated_at: instant(row.updated_at)?,
        updated_by: row.updated_by,
    })
}
