//! Everything the app's state reads, read in one transaction, so its parts agree (a message
//! stored while the state is built is either in all of them or in none).

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::message::{HistoryQuery, Message, PinnedMessage, ReplyQuote};
use opensecond_core::room::Room;
use opensecond_core::room_notifications::RoomNotificationPrefs;
use opensecond_core::upload::StoredFile;
use opensecond_core::{MessageId, RoomId};
use sea_orm::{DatabaseConnection, EntityTrait, TransactionTrait};

use crate::entity::room;
use crate::{DbError, files, messages, pinned_messages, room_notifications, rooms};

/// A room's line in the switcher, as stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoomLine {
    /// The room.
    pub room: Room,
    /// The last thing said there (events left out).
    pub last: Option<Message>,
    /// The assistant's messages there since the room was last seen.
    pub unread: u64,
}

/// What the state of one room reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    /// Every top-level room's line, oldest room first.
    pub rooms: Vec<RoomLine>,
    /// The viewed room itself (including when it is a task thread excluded from `rooms`).
    pub current_room: Option<Room>,
    /// Unread assistant messages in the viewed room (`room`).
    pub current_unread: u64,
    /// The room's newest page of messages, oldest first.
    pub chat: Vec<Message>,
    /// Whether older messages than the page exist.
    pub earlier: bool,
    /// The messages the page's replies quote, that still exist.
    pub quoted: Vec<Message>,
    /// Ordered quotes attached to replies in `chat`, by reply message id.
    pub quotes: BTreeMap<MessageId, Vec<ReplyQuote>>,
    /// Selected excerpts quoted by replies in `chat`, by reply message id.
    pub reply_quotes: BTreeMap<MessageId, String>,
    /// The files of the page's messages, of the quoted ones and of each room's last message, by
    /// message (a message without files has no entry).
    pub files: BTreeMap<MessageId, Vec<StoredFile>>,
    /// The room's pinned messages, newest-pinned first.
    pub pinned: Vec<PinnedMessage>,
    /// The ids of pinned messages in the room.
    pub pinned_ids: BTreeSet<MessageId>,
    /// Customized notification preferences for top-level rooms and the viewed room.
    pub notifications: BTreeMap<RoomId, RoomNotificationPrefs>,
}

/// A page of a room's history, with what its messages show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryPage {
    /// The messages, oldest first.
    pub chat: Vec<Message>,
    /// The messages the page's replies quote, that still exist.
    pub quoted: Vec<Message>,
    /// Ordered quotes attached to replies in `chat`, by reply message id.
    pub quotes: BTreeMap<MessageId, Vec<ReplyQuote>>,
    /// Selected excerpts quoted by replies in `chat`, by reply message id.
    pub reply_quotes: BTreeMap<MessageId, String>,
    /// The files of the page's messages and of the quoted ones, by message.
    pub files: BTreeMap<MessageId, Vec<StoredFile>>,
    /// The ids of messages in `chat` that are pinned.
    pub pinned_ids: BTreeSet<MessageId>,
}

/// Reads snapshots.
#[derive(Clone, Debug)]
pub struct SnapshotStore {
    conn: DatabaseConnection,
}

impl SnapshotStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// The snapshot of `room` (and of every top-level room's line), read in one transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn read(&self, room: RoomId) -> Result<Snapshot, DbError> {
        // A read transaction: in WAL mode it reads one version of the file throughout, and it
        // takes no write lock.
        let txn = self.conn.begin().await?;
        let all = rooms::owners_rows(&txn).await?;
        let top_rooms: Vec<Room> = all
            .into_iter()
            .map(rooms::from_row)
            .collect::<Result<_, _>>()?;
        let room_ids: Vec<RoomId> = top_rooms.iter().map(|r| r.id).collect();
        let current_room = if let Some(found) = top_rooms.iter().find(|r| r.id == room) {
            Some(found.clone())
        } else {
            room::Entity::find_by_id(room.get())
                .one(&txn)
                .await?
                .map(rooms::from_row)
                .transpose()?
        };
        let mut unread_ids = room_ids.clone();
        if current_room.is_some() && !unread_ids.contains(&room) {
            unread_ids.push(room);
        }
        let mut last_by_room = messages::last_said_many(&txn, &room_ids).await?;
        let unread_by_room = messages::count_unread_many(&txn, &unread_ids).await?;
        let mut lines = Vec::with_capacity(top_rooms.len());
        for each in top_rooms {
            let last = last_by_room.remove(&each.id);
            let unread = unread_by_room.get(&each.id).copied().unwrap_or(0);
            lines.push(RoomLine {
                room: each,
                last,
                unread,
            });
        }
        let current_unread = unread_by_room.get(&room).copied().unwrap_or(0);
        let chat = messages::page(&txn, room, HistoryQuery::default()).await?;
        let earlier = match chat.first() {
            Some(first) => messages::has_before(&txn, room, first.id).await?,
            None => false,
        };
        let chat_ids: Vec<MessageId> = chat.iter().map(|m| m.id).collect();
        let message_quotes = messages::quotes_of(&txn, &chat_ids).await?;
        let target_ids: BTreeSet<MessageId> = chat
            .iter()
            .filter_map(|m| m.reply_to)
            .chain(message_quotes.values().flatten().map(|q| q.target))
            .collect();
        let target_ids: Vec<MessageId> = target_ids.into_iter().collect();
        let quoted = messages::get_many(&txn, &target_ids).await?;
        let reply_ids: Vec<MessageId> = chat
            .iter()
            .filter(|m| m.reply_to.is_some())
            .map(|m| m.id)
            .collect();
        let reply_quotes = messages::reply_quotes_of(&txn, &reply_ids).await?;
        let pinned = pinned_messages::list_in_txn(&txn, room).await?;
        let pinned_ids: BTreeSet<MessageId> = pinned.iter().map(|entry| entry.message.id).collect();
        let shown: Vec<MessageId> = chat
            .iter()
            .chain(&quoted)
            .chain(pinned.iter().map(|entry| &entry.message))
            .chain(lines.iter().filter_map(|line| line.last.as_ref()))
            .map(|message| message.id)
            .collect();
        let files = files::of_messages(&txn, &shown).await?;
        let mut notification_room_ids: Vec<RoomId> =
            lines.iter().map(|line| line.room.id).collect();
        if !notification_room_ids.contains(&room) {
            notification_room_ids.push(room);
        }
        let notifications = room_notifications::many_in_txn(&txn, &notification_room_ids).await?;
        txn.commit().await?;
        Ok(Snapshot {
            rooms: lines,
            current_room,
            current_unread,
            chat,
            earlier,
            quoted,
            quotes: message_quotes,
            reply_quotes,
            files,
            pinned,
            pinned_ids,
            notifications,
        })
    }

    /// A page of `room`'s history (see [`HistoryQuery`]), with the messages its replies quote
    /// and every file they show, read in one transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn history(&self, room: RoomId, query: HistoryQuery) -> Result<HistoryPage, DbError> {
        let txn = self.conn.begin().await?;
        let chat = messages::page(&txn, room, query).await?;
        let chat_ids: Vec<MessageId> = chat.iter().map(|m| m.id).collect();
        let message_quotes = messages::quotes_of(&txn, &chat_ids).await?;
        let target_ids: BTreeSet<MessageId> = chat
            .iter()
            .filter_map(|m| m.reply_to)
            .chain(message_quotes.values().flatten().map(|q| q.target))
            .collect();
        let target_ids: Vec<MessageId> = target_ids.into_iter().collect();
        let quoted = messages::get_many(&txn, &target_ids).await?;
        let reply_ids: Vec<MessageId> = chat
            .iter()
            .filter(|m| m.reply_to.is_some())
            .map(|m| m.id)
            .collect();
        let reply_quotes = messages::reply_quotes_of(&txn, &reply_ids).await?;
        let pinned_ids = pinned_messages::pinned_ids_in_txn(&txn, &chat_ids).await?;
        let shown: Vec<MessageId> = chat.iter().chain(&quoted).map(|m| m.id).collect();
        let files = files::of_messages(&txn, &shown).await?;
        txn.commit().await?;
        Ok(HistoryPage {
            chat,
            quoted,
            quotes: message_quotes,
            reply_quotes,
            files,
            pinned_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::agents::AgentId;
    use opensecond_core::message::{Author, NewMessage};
    use opensecond_core::task::ThreadAssignee;
    use sea_orm::EntityTrait;

    use crate::{Database, DatabaseUrl, NewBoundedThread};

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "covers empty, event-only, seen/unread/trace, and bounded-thread snapshot semantics together"
    )]
    async fn snapshot_batched_last_and_unread_match_per_room_semantics() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("snap.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = jiff::Timestamp::from_second(1_800_000_000).unwrap();

        let room_empty = db.rooms().create("Empty", now).await.unwrap();
        let room_event_only = db.rooms().create("Events", now).await.unwrap();
        let room_seen = db.rooms().create("Seen", now).await.unwrap();

        db.messages()
            .append(
                NewMessage {
                    room: room_event_only.id,
                    author: Author::Event,
                    text: "system note".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();

        let first = db
            .messages()
            .append_attributed_with_files(
                NewMessage {
                    room: room_seen.id,
                    author: Author::Assistant,
                    text: "seen answer".to_owned(),
                    reply_to: None,
                },
                &[],
                Some(&AgentId::MAIN),
                1,
                None,
                now,
            )
            .await
            .unwrap();
        db.rooms().mark_seen(room_seen.id, now).await.unwrap();
        db.messages()
            .append_attributed_with_files(
                NewMessage {
                    room: room_seen.id,
                    author: Author::Assistant,
                    text: "unread answer".to_owned(),
                    reply_to: None,
                },
                &[],
                Some(&AgentId::MAIN),
                1,
                None,
                now,
            )
            .await
            .unwrap();
        // Trace event must not increment unread count.
        let mut trace_row = crate::entity::message::ActiveModel {
            room_id: sea_orm::ActiveValue::Set(room_seen.id.get()),
            author: sea_orm::ActiveValue::Set(crate::entity::message::Author::Assistant),
            text: sea_orm::ActiveValue::Set("trace".to_owned()),
            created_at: sea_orm::ActiveValue::Set(crate::time::millis(now)),
            event_kind: sea_orm::ActiveValue::Set(Some("trace".to_owned())),
            ..Default::default()
        };
        trace_row.author_agent_id = sea_orm::ActiveValue::Set(Some("main".to_owned()));
        EntityTrait::insert(trace_row).exec(&db.conn).await.unwrap();
        let _ = first;

        // Bounded thread (not in top-level `rooms`).
        let thread_room = db
            .rooms()
            .create_bounded_thread(
                NewBoundedThread {
                    parent: opensecond_core::RoomId::MAIN,
                    anchor: None,
                    name: "Thread".to_owned(),
                    assignee: ThreadAssignee::Agent(AgentId::MAIN),
                    root_thread_id: None,
                },
                now,
            )
            .await
            .unwrap();
        db.messages()
            .append_attributed_with_files(
                NewMessage {
                    room: thread_room.id,
                    author: Author::Assistant,
                    text: "thread reply".to_owned(),
                    reply_to: None,
                },
                &[],
                Some(&AgentId::MAIN),
                1,
                None,
                now,
            )
            .await
            .unwrap();

        let snap = db.snapshots().read(thread_room.id).await.unwrap();
        assert_eq!(snap.current_unread, 1);
        let line_empty = snap
            .rooms
            .iter()
            .find(|l| l.room.id == room_empty.id)
            .unwrap();
        assert!(line_empty.last.is_none());
        assert_eq!(line_empty.unread, 0);
        let line_event = snap
            .rooms
            .iter()
            .find(|l| l.room.id == room_event_only.id)
            .unwrap();
        assert!(line_event.last.is_none());
        assert_eq!(line_event.unread, 0);
        let line_seen = snap
            .rooms
            .iter()
            .find(|l| l.room.id == room_seen.id)
            .unwrap();
        assert_eq!(line_seen.unread, 1);
        assert_eq!(
            line_seen.last.as_ref().map(|m| m.text.as_str()),
            Some("trace")
        );

        db.close().await.unwrap();
    }
}
