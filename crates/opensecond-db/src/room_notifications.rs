//! Per-room notification preferences (`room_notification_prefs`).

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::room_notifications::{
    NotificationMode, NotificationPreview, NotificationPriority, NotificationSound,
    RoomNotificationIcon, RoomNotificationPrefs,
};
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};

use crate::DbError;
use crate::entity::room_notification_prefs;
use crate::time::{instant, millis};

/// A stored per-room notification preference row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredRoomNotificationPrefs {
    /// The room these preferences belong to.
    pub room: RoomId,
    /// The notification preferences for `room`.
    pub prefs: RoomNotificationPrefs,
    /// When these preferences were last updated.
    pub updated_at: Timestamp,
}

/// Reads and writes per-room notification preferences (`room_notification_prefs`).
#[derive(Clone, Debug)]
pub struct RoomNotificationStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl RoomNotificationStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Returns `room`'s stored notification preferences, or `None` when the room uses defaults.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn get(&self, room: RoomId) -> Result<Option<StoredRoomNotificationPrefs>, DbError> {
        room_notification_prefs::Entity::find_by_id(room.get())
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Returns `room`'s stored notification preferences, or [`RoomNotificationPrefs::default`] when
    /// none have been saved.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn get_or_default(&self, room: RoomId) -> Result<RoomNotificationPrefs, DbError> {
        Ok(self
            .get(room)
            .await?
            .map_or_else(RoomNotificationPrefs::default, |stored| stored.prefs))
    }

    /// Inserts or replaces `room`'s notification preferences, returning the stored row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] (including foreign-key failures when `room` does not exist) or
    /// [`DbError::InstantOutOfRange`].
    pub async fn upsert(
        &self,
        room: RoomId,
        prefs: &RoomNotificationPrefs,
        now: Timestamp,
    ) -> Result<StoredRoomNotificationPrefs, DbError> {
        let ts = millis(now);
        let (icon_kind, icon_glyph, icon_color, icon_path) = encode_icon(prefs.icon.as_ref());
        let txn = crate::begin_write(&self.conn).await?;
        room_notification_prefs::Entity::insert(room_notification_prefs::ActiveModel {
            room_id: Set(room.get()),
            mode: Set(prefs.mode.as_str().to_owned()),
            muted_until: Set(prefs.muted_until),
            priority: Set(prefs.priority.as_str().to_owned()),
            sound: Set(prefs.sound.as_str().to_owned()),
            preview: Set(prefs.preview.as_str().to_owned()),
            custom_title: Set(prefs.custom_title.clone()),
            icon_kind: Set(icon_kind),
            icon_glyph: Set(icon_glyph),
            icon_color: Set(icon_color),
            icon_path: Set(icon_path),
            updated_at: Set(ts),
        })
        .on_conflict(
            OnConflict::column(room_notification_prefs::Column::RoomId)
                .update_columns([
                    room_notification_prefs::Column::Mode,
                    room_notification_prefs::Column::MutedUntil,
                    room_notification_prefs::Column::Priority,
                    room_notification_prefs::Column::Sound,
                    room_notification_prefs::Column::Preview,
                    room_notification_prefs::Column::CustomTitle,
                    room_notification_prefs::Column::IconKind,
                    room_notification_prefs::Column::IconGlyph,
                    room_notification_prefs::Column::IconColor,
                    room_notification_prefs::Column::IconPath,
                    room_notification_prefs::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec_without_returning(&txn)
        .await?;
        let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::EntityCache,
                format!("room_notifications:{}", room.get()),
                Some(room),
                space_id,
                opensecond_core::sync::SyncOp::Upsert,
                now,
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(StoredRoomNotificationPrefs {
            room,
            prefs: prefs.clone(),
            updated_at: instant(ts)?,
        })
    }

    /// Lists every customized room's notification preferences, ordered by room id ascending.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn list(&self) -> Result<Vec<StoredRoomNotificationPrefs>, DbError> {
        room_notification_prefs::Entity::find()
            .order_by_asc(room_notification_prefs::Column::RoomId)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Batch loads customized notification preferences for `rooms`, keyed by [`RoomId`].
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn many(
        &self,
        rooms: &[RoomId],
    ) -> Result<BTreeMap<RoomId, RoomNotificationPrefs>, DbError> {
        many_in_txn(&self.read_conn, rooms).await
    }

    /// Removes `room`'s stored notification preferences, reverting it to defaults.
    /// Returns `true` when a row was deleted.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete(&self, room: RoomId) -> Result<bool, DbError> {
        let txn = crate::begin_write(&self.conn).await?;
        let deleted = room_notification_prefs::Entity::delete_by_id(room.get())
            .exec(&txn)
            .await?
            .rows_affected;
        if deleted > 0 {
            let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::EntityCache,
                    format!("room_notifications:{}", room.get()),
                    Some(room),
                    space_id,
                    opensecond_core::sync::SyncOp::Delete,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(deleted > 0)
    }
}

pub(crate) async fn many_in_txn<C: ConnectionTrait>(
    conn: &C,
    rooms: &[RoomId],
) -> Result<BTreeMap<RoomId, RoomNotificationPrefs>, DbError> {
    let mut out = BTreeMap::new();
    if rooms.is_empty() {
        return Ok(out);
    }
    for row in room_notification_prefs::Entity::find()
        .filter(room_notification_prefs::Column::RoomId.is_in(rooms.iter().map(|id| id.get())))
        .all(conn)
        .await?
    {
        let stored = from_row(row)?;
        out.insert(stored.room, stored.prefs);
    }
    Ok(out)
}

fn encode_icon(
    icon: Option<&RoomNotificationIcon>,
) -> (
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
) {
    match icon {
        None => (None, None, None, None),
        Some(RoomNotificationIcon::Badge { glyph, color }) => (
            Some("badge".to_owned()),
            Some(glyph.clone()),
            Some(color.clone()),
            None,
        ),
        Some(RoomNotificationIcon::Image { path }) => {
            (Some("image".to_owned()), None, None, Some(path.clone()))
        }
        Some(RoomNotificationIcon::Geometry { shape, color }) => (
            Some("geometry".to_owned()),
            Some(shape.clone()),
            color.clone(),
            None,
        ),
    }
}

fn decode_icon(
    kind: Option<String>,
    glyph: Option<String>,
    color: Option<String>,
    path: Option<String>,
) -> Result<Option<RoomNotificationIcon>, DbError> {
    match (kind, glyph, color, path) {
        (None, None, None, None) => Ok(None),
        (Some(kind), Some(glyph), Some(color), None) if kind == "badge" => {
            Ok(Some(RoomNotificationIcon::Badge { glyph, color }))
        }
        (Some(kind), None, None, Some(path)) if kind == "image" => {
            Ok(Some(RoomNotificationIcon::Image { path }))
        }
        (Some(kind), Some(shape), color, None) if kind == "geometry" => {
            Ok(Some(RoomNotificationIcon::Geometry { shape, color }))
        }
        (Some(kind), _, _, _) => Err(DbError::CorruptValue {
            column: "room_notification_prefs.icon_kind",
            value: kind,
        }),
        (None, _, _, _) => Err(DbError::CorruptValue {
            column: "room_notification_prefs.icon_kind",
            value: String::new(),
        }),
    }
}

fn from_row(row: room_notification_prefs::Model) -> Result<StoredRoomNotificationPrefs, DbError> {
    let mode = NotificationMode::parse(&row.mode).map_err(|_| DbError::CorruptValue {
        column: "room_notification_prefs.mode",
        value: row.mode,
    })?;
    let priority =
        NotificationPriority::parse(&row.priority).map_err(|_| DbError::CorruptValue {
            column: "room_notification_prefs.priority",
            value: row.priority,
        })?;
    let sound = NotificationSound::parse(&row.sound).map_err(|_| DbError::CorruptValue {
        column: "room_notification_prefs.sound",
        value: row.sound,
    })?;
    let preview = NotificationPreview::parse(&row.preview).map_err(|_| DbError::CorruptValue {
        column: "room_notification_prefs.preview",
        value: row.preview,
    })?;
    let icon = decode_icon(row.icon_kind, row.icon_glyph, row.icon_color, row.icon_path)?;
    Ok(StoredRoomNotificationPrefs {
        room: RoomId::new(row.room_id),
        prefs: RoomNotificationPrefs {
            mode,
            muted_until: row.muted_until,
            priority,
            sound,
            preview,
            custom_title: row.custom_title,
            icon,
        },
        updated_at: instant(row.updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use sea_orm::EntityTrait;

    use super::*;
    use crate::{Database, DatabaseUrl, entity::room};

    #[tokio::test]
    async fn deleting_room_cascades_to_notification_prefs() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("notifs.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let created = db.rooms().create("Ephemeral", now).await.unwrap();
        let store = db.room_notifications();
        store
            .upsert(
                created.id,
                &RoomNotificationPrefs {
                    mode: NotificationMode::Important,
                    ..RoomNotificationPrefs::default()
                },
                now,
            )
            .await
            .unwrap();
        assert!(store.get(created.id).await.unwrap().is_some());

        room::Entity::delete_by_id(created.id.get())
            .exec(&store.conn)
            .await
            .unwrap();

        assert_eq!(store.get(created.id).await.unwrap(), None);
        assert_eq!(store.list().await.unwrap(), []);
    }
}
