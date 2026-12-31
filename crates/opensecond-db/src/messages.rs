//! Messages.

use opensecond_core::message::{Author, HistoryQuery, Message, NewMessage, PAGE_SIZE, ReplyQuote};
use opensecond_core::{FileId, MessageId, RoomId};
use std::collections::{BTreeMap, HashMap};

use jiff::Timestamp;
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveEnum, ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait,
    DatabaseConnection, DbBackend, EntityTrait, PaginatorTrait, QueryFilter, QueryOrder,
    QuerySelect, Statement,
};

use crate::entity::{message, message_quote, message_reply_quote};
use crate::time::{instant, millis};
use crate::{DbError, begin_write, files};

/// Where the turn answering one of the person's messages stands, while it is not settled
/// (kept with the message, so it outlives a restart). A settled turn has no mark.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TurnMark {
    /// The message is stored and its turn has not ended (it waits, or runs). Left so by a
    /// crash, it is answered at the next start.
    Waiting,
    /// A shutdown cut its turn off, or it came while the server was stopping: it is answered
    /// at the next start.
    Interrupted,
    /// It is being answered again, once, after a restart.
    Replaying,
    /// Its one replay ended: it is never sent again by itself.
    Replayed,
}

impl From<TurnMark> for message::Turn {
    fn from(mark: TurnMark) -> Self {
        match mark {
            TurnMark::Waiting => Self::Waiting,
            TurnMark::Interrupted => Self::Interrupted,
            TurnMark::Replaying => Self::Replaying,
            TurnMark::Replayed => Self::Replayed,
        }
    }
}

impl From<message::Turn> for TurnMark {
    fn from(turn: message::Turn) -> Self {
        match turn {
            message::Turn::Waiting => Self::Waiting,
            message::Turn::Interrupted => Self::Interrupted,
            message::Turn::Replaying => Self::Replaying,
            message::Turn::Replayed => Self::Replayed,
        }
    }
}

/// A slice of a room's messages around an anchor (or at the newest end), oldest first.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AroundPage {
    /// Messages in chronological order (oldest first).
    pub messages: Vec<Message>,
    /// Whether messages older than `messages.first()` exist in the room.
    pub has_earlier: bool,
    /// Whether messages newer than `messages.last()` exist in the room.
    pub has_later: bool,
}

/// Explicit Agent attribution metadata for a newly inserted message.
#[derive(Clone, Copy, Debug, Default)]
struct MessageAttribution<'a> {
    author_agent_id: Option<&'a opensecond_core::agents::AgentId>,
    hop: u32,
    run_id: Option<i64>,
}

/// Reads and writes messages.
#[derive(Clone, Debug)]
pub struct MessageStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl MessageStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    /// Stores `new`, said at `now`.
    ///
    /// [`Author::Assistant`] requires explicit attribution via [`Self::append_attributed`] or
    /// [`Self::append_attributed_with_files`].
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`];
    /// [`DbError::Query`] also when its room or the message it replies to does not exist.
    pub async fn append(&self, new: NewMessage, now: Timestamp) -> Result<Message, DbError> {
        self.append_inner(new, &[], &[], MessageAttribution::default(), now)
            .await
    }

    /// Stores `new`, said at `now`, with `files` (stored already) attached in this order, in one
    /// transaction.
    ///
    /// [`Author::Assistant`] requires explicit attribution via
    /// [`Self::append_attributed_with_files`].
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`];
    /// [`DbError::Query`] also when its room, the message it replies to or one of the files
    /// does not exist; then nothing is stored.
    pub async fn append_with_files(
        &self,
        new: NewMessage,
        files: &[FileId],
        now: Timestamp,
    ) -> Result<Message, DbError> {
        self.append_with_files_and_quote(new, files, None, now)
            .await
    }

    /// Stores `new`, said at `now`, with `files` attached in this order and an optional
    /// selected `reply_quote` excerpt (stored when `new.reply_to` is set and `reply_quote` is
    /// non-blank), in one transaction.
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`];
    /// [`DbError::Query`] also when its room, the message it replies to or one of the files
    /// does not exist; then nothing is stored.
    pub async fn append_with_files_and_quote(
        &self,
        new: NewMessage,
        files: &[FileId],
        reply_quote: Option<&str>,
        now: Timestamp,
    ) -> Result<Message, DbError> {
        let quotes = match new.reply_to {
            Some(target) => vec![ReplyQuote {
                target,
                excerpt: reply_quote
                    .map(str::trim)
                    .filter(|q| !q.is_empty())
                    .map(str::to_owned),
                comment: None,
            }],
            None => Vec::new(),
        };
        self.append_with_files_and_quotes(new, files, &quotes, now)
            .await
    }

    /// Stores `new` with explicit Agent attribution (`author_agent_id`, `hop`, `run_id`).
    ///
    /// [`Author::Assistant`] requires `author_agent_id` to be `Some(_)`; [`Author::User`] and
    /// [`Author::Event`] always store `None`.
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`] and
    /// `author_agent_id` is `None`; [`DbError::Query`] on database or foreign-key errors.
    pub async fn append_attributed(
        &self,
        new: NewMessage,
        author_agent_id: Option<&opensecond_core::agents::AgentId>,
        hop: u32,
        run_id: Option<i64>,
        now: Timestamp,
    ) -> Result<Message, DbError> {
        self.append_attributed_with_files(new, &[], author_agent_id, hop, run_id, now)
            .await
    }

    /// Stores `new`, said at `now`, with `files` (stored already) attached in this order and
    /// explicit Agent attribution (`author_agent_id`, `hop`, `run_id`), all in one transaction.
    ///
    /// [`Author::Assistant`] requires `author_agent_id` to be `Some(_)` (otherwise returns
    /// [`DbError::MissingAssistantAttribution`]); [`Author::User`] and [`Author::Event`] always
    /// store `None`.
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author == Author::Assistant` and
    /// `author_agent_id` is `None`; [`DbError::Query`] when its room, the message it replies to,
    /// one of the files, or the referenced agent/run does not exist; then nothing is stored.
    pub async fn append_attributed_with_files(
        &self,
        new: NewMessage,
        files: &[FileId],
        author_agent_id: Option<&opensecond_core::agents::AgentId>,
        hop: u32,
        run_id: Option<i64>,
        now: Timestamp,
    ) -> Result<Message, DbError> {
        self.append_inner(
            new,
            files,
            &[],
            MessageAttribution {
                author_agent_id,
                hop,
                run_id,
            },
            now,
        )
        .await
    }

    /// Sets `author_agent_id`, `hop`, and optional `run_id` on an existing message row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_attribution(
        &self,
        id: MessageId,
        author_agent_id: &opensecond_core::agents::AgentId,
        hop: u32,
        run_id: Option<i64>,
    ) -> Result<(), DbError> {
        let room_id = message::Entity::find_by_id(id.get())
            .select_only()
            .column(message::Column::RoomId)
            .into_tuple::<i64>()
            .one(&self.conn)
            .await?;
        let author_is_guest = match room_id {
            Some(rid) => {
                resolve_author_is_guest(&self.conn, RoomId::new(rid), author_agent_id.as_str())
                    .await?
            }
            None => false,
        };
        message::Entity::update_many()
            .col_expr(
                message::Column::AuthorAgentId,
                Expr::value(author_agent_id.as_str().to_owned()),
            )
            .col_expr(message::Column::AuthorIsGuest, Expr::value(author_is_guest))
            .col_expr(
                message::Column::Hop,
                Expr::value(i32::try_from(hop).unwrap_or(i32::MAX)),
            )
            .col_expr(message::Column::RunId, Expr::value(run_id))
            .filter(message::Column::Id.eq(id.get()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Loads the persisted `recalled_from_json` payload for a single message, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn recalled_from(&self, id: MessageId) -> Result<Option<String>, DbError> {
        let row = message::Entity::find_by_id(id.get())
            .select_only()
            .column(message::Column::RecalledFromJson)
            .into_tuple::<Option<String>>()
            .one(&self.read_conn)
            .await?;
        Ok(row.flatten())
    }

    /// Loads persisted `recalled_from_json` payloads for `ids` in a single query, returning only
    /// messages where `recalled_from_json IS NOT NULL`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn recalled_from_for_messages(
        &self,
        ids: &[MessageId],
    ) -> Result<HashMap<MessageId, String>, DbError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let raw_ids: Vec<i64> = ids.iter().map(|id| id.get()).collect();
        let rows = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .column(message::Column::RecalledFromJson)
            .filter(message::Column::Id.is_in(raw_ids))
            .filter(message::Column::RecalledFromJson.is_not_null())
            .into_tuple::<(i64, Option<String>)>()
            .all(&self.read_conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, raw)| raw.map(|json| (MessageId::new(id), json)))
            .collect())
    }

    /// Persists or clears the JSON-serialized `MemoryAttribution` list on an existing message row.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_recalled_from(
        &self,
        id: MessageId,
        recalled_from_json: Option<&str>,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        let room_id = message::Entity::find_by_id(id.get())
            .select_only()
            .column(message::Column::RoomId)
            .into_tuple::<i64>()
            .one(&txn)
            .await?;
        let updated = message::Entity::update_many()
            .col_expr(
                message::Column::RecalledFromJson,
                Expr::value(recalled_from_json.map(str::to_owned)),
            )
            .filter(message::Column::Id.eq(id.get()))
            .exec(&txn)
            .await?;
        if updated.rows_affected > 0
            && let Some(rid) = room_id
        {
            let room = RoomId::new(rid);
            let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
            crate::sync_changes::SyncChangeStore::record_in_tx(
                &txn,
                &crate::sync_changes::NewSyncChange::new(
                    opensecond_core::sync::SyncEntityKind::Message,
                    id.get().to_string(),
                    Some(room),
                    space_id,
                    opensecond_core::sync::SyncOp::Upsert,
                    Timestamp::now(),
                ),
            )
            .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Stores `new`, said at `now`, with `files` attached in order and ordered `quotes` (falling
    /// back to a 1-item quote from `new.reply_to` when `quotes` is empty), in one transaction.
    ///
    /// Populates `messages.reply_to_id` from the first quote and mirrors its trimmed non-blank
    /// excerpt into `message_reply_quotes` for backwards compatibility.
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`];
    /// [`DbError::Query`] also when its room, any quoted message, or one of the files does not
    /// exist; then nothing is stored.
    pub async fn append_with_files_and_quotes(
        &self,
        new: NewMessage,
        files: &[FileId],
        quotes: &[ReplyQuote],
        now: Timestamp,
    ) -> Result<Message, DbError> {
        self.append_inner(new, files, quotes, MessageAttribution::default(), now)
            .await
    }

    /// Stores `new` idempotently under an optional `client_id` inside one `BEGIN IMMEDIATE`
    /// transaction. Returns `(message, created)`. When `(room_id, client_id)` already exists,
    /// returns the existing row with `created = false` and appends no duplicate `sync_changes`
    /// row.
    ///
    /// # Errors
    ///
    /// [`DbError::MissingAssistantAttribution`] when `new.author` is [`Author::Assistant`];
    /// [`DbError::Query`] on database or foreign-key errors.
    pub async fn append_with_files_quotes_and_client_id(
        &self,
        new: NewMessage,
        files: &[FileId],
        quotes: &[ReplyQuote],
        client_id: Option<&str>,
        now: Timestamp,
    ) -> Result<(Message, bool), DbError> {
        let fallback;
        let effective_quotes = if quotes.is_empty() {
            if let Some(target) = new.reply_to {
                fallback = [ReplyQuote {
                    target,
                    excerpt: None,
                    comment: None,
                }];
                &fallback[..]
            } else {
                &[]
            }
        } else {
            quotes
        };
        let txn = begin_write(&self.conn).await?;
        let (row, created) = insert_with_attribution_and_client_id(
            &txn,
            new,
            files,
            effective_quotes,
            MessageAttribution::default(),
            client_id,
            now,
        )
        .await?;
        txn.commit().await?;
        Ok((from_row(row)?, created))
    }

    /// Finds a previously stored message in `room` by its client-supplied `client_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn find_by_client_id(
        &self,
        room: RoomId,
        client_id: &str,
    ) -> Result<Option<Message>, DbError> {
        let trimmed = client_id.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(message::Column::ClientId.eq(trimmed))
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Returns up to `per_room_limit` newest non-trace messages per room (oldest first within
    /// each room), read from the read-only pool.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn latest_per_rooms(
        &self,
        rooms: &[RoomId],
        per_room_limit: u64,
    ) -> Result<BTreeMap<RoomId, Vec<Message>>, DbError> {
        let mut out = BTreeMap::new();
        for &room in rooms {
            let page = self.latest_page(room, per_room_limit).await?;
            if !page.messages.is_empty() {
                out.insert(room, page.messages);
            }
        }
        Ok(out)
    }

    async fn append_inner(
        &self,
        new: NewMessage,
        files: &[FileId],
        quotes: &[ReplyQuote],
        attribution: MessageAttribution<'_>,
        now: Timestamp,
    ) -> Result<Message, DbError> {
        let fallback;
        let effective_quotes = if quotes.is_empty() {
            if let Some(target) = new.reply_to {
                fallback = [ReplyQuote {
                    target,
                    excerpt: None,
                    comment: None,
                }];
                &fallback[..]
            } else {
                &[]
            }
        } else {
            quotes
        };
        let txn = begin_write(&self.conn).await?;
        let row =
            insert_with_attribution(&txn, new, files, effective_quotes, attribution, now).await?;
        txn.commit().await?;
        from_row(row)
    }

    /// Ordered quotes attached to each reply message in `ids`, keyed by reply message id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn quotes(
        &self,
        ids: &[MessageId],
    ) -> Result<BTreeMap<MessageId, Vec<ReplyQuote>>, DbError> {
        quotes_of(&self.read_conn, ids).await
    }

    /// The selected excerpt quoted by `id`, if one was stored.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn reply_quote(&self, id: MessageId) -> Result<Option<String>, DbError> {
        Ok(message_reply_quote::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(|row| row.quote_text))
    }

    /// The selected excerpts quoted by the reply messages `ids`, keyed by reply message id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn reply_quotes(
        &self,
        ids: &[MessageId],
    ) -> Result<BTreeMap<MessageId, String>, DbError> {
        reply_quotes_of(&self.read_conn, ids).await
    }

    /// Marks the turns answering the messages `ids` as `mark`; `None` settles them.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn mark_turns(
        &self,
        ids: &[MessageId],
        mark: Option<TurnMark>,
    ) -> Result<(), DbError> {
        if ids.is_empty() {
            return Ok(());
        }
        message::Entity::update_many()
            .col_expr(
                message::Column::Turn,
                Expr::value(mark.map(|mark| ActiveEnum::to_value(&message::Turn::from(mark)))),
            )
            .filter(message::Column::Id.is_in(ids.iter().map(|id| id.get())))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// The messages whose turn is marked one of `marks`, in every room, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn marked_turns(
        &self,
        marks: &[TurnMark],
    ) -> Result<Vec<(Message, TurnMark)>, DbError> {
        if marks.is_empty() {
            return Ok(Vec::new());
        }
        message::Entity::find()
            .filter(
                message::Column::Turn.is_in(marks.iter().map(|mark| message::Turn::from(*mark))),
            )
            .order_by_asc(message::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(|row| {
                let mark = row.turn.map_or(TurnMark::Waiting, TurnMark::from);
                Ok((from_row(row)?, mark))
            })
            .collect()
    }

    /// The marks of the turns answering the messages `ids`, for those that have one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn turn_marks(
        &self,
        ids: &[MessageId],
    ) -> Result<BTreeMap<MessageId, TurnMark>, DbError> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let rows: Vec<(i64, Option<message::Turn>)> = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .column(message::Column::Turn)
            .filter(message::Column::Id.is_in(ids.iter().map(|id| id.get())))
            .filter(message::Column::Turn.is_not_null())
            .into_tuple()
            .all(&self.read_conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, turn)| Some((MessageId::new(id), turn?.into())))
            .collect())
    }

    /// `room`'s messages whose turn is marked `mark`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn marked_in_room(
        &self,
        room: RoomId,
        mark: TurnMark,
    ) -> Result<Vec<Message>, DbError> {
        message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(message::Column::Turn.eq(message::Turn::from(mark)))
            .order_by_asc(message::Column::Id)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect()
    }

    /// Whether `room` has any message whose turn is marked `mark`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn has_marked_in_room(&self, room: RoomId, mark: TurnMark) -> Result<bool, DbError> {
        let found = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(message::Column::Turn.eq(message::Turn::from(mark)))
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(found.is_some())
    }

    /// A page of `room`'s history, oldest first (see [`HistoryQuery`]).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn page(&self, room: RoomId, query: HistoryQuery) -> Result<Vec<Message>, DbError> {
        page(&self.read_conn, room, query).await
    }

    /// The message with this id, if there is one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn get(&self, id: MessageId) -> Result<Option<Message>, DbError> {
        message::Entity::find_by_id(id.get())
            .one(&self.read_conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// The messages with these ids that exist, in id order.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn get_many(&self, ids: &[MessageId]) -> Result<Vec<Message>, DbError> {
        get_many(&self.read_conn, ids).await
    }

    /// The last thing said in `room`, by the person or the assistant (the server's own event
    /// lines are left out).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn last_said(&self, room: RoomId) -> Result<Option<Message>, DbError> {
        last_said(&self.read_conn, room).await
    }

    /// How many of the assistant's messages in `room` came after `seen_through` (all of them
    /// when the room was never seen).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count_unread(
        &self,
        room: RoomId,
        seen_through: Option<MessageId>,
    ) -> Result<u64, DbError> {
        count_unread(&self.read_conn, room, seen_through).await
    }

    /// Batched [`Self::count_unread`] for every room in `rooms`, joined against
    /// `rooms.seen_through`. Rooms absent from the returned map have `0` unread messages.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count_unread_many(
        &self,
        rooms: &[RoomId],
    ) -> Result<BTreeMap<RoomId, u64>, DbError> {
        count_unread_many(&self.read_conn, rooms).await
    }

    /// Total number of messages stored in `room`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn count_in_room(&self, room: RoomId) -> Result<u64, DbError> {
        use sea_orm::Condition;
        Ok(message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(
                Condition::any()
                    .add(message::Column::EventKind.is_null())
                    .add(message::Column::EventKind.ne("trace")),
            )
            .count(&self.read_conn)
            .await?)
    }

    /// Whether `room` has messages older than `message`, for a "show earlier" control.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn has_before(&self, room: RoomId, message: MessageId) -> Result<bool, DbError> {
        has_before(&self.read_conn, room, message).await
    }

    /// What the person and the assistant said in `room` after `since` (text only: event lines
    /// and messages that are files alone are left out), the newest `limit`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn said_since(
        &self,
        room: RoomId,
        since: Timestamp,
        limit: u64,
    ) -> Result<Vec<Message>, DbError> {
        let mut said = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(message::Column::Author.ne(message::Author::Event))
            .filter(message::Column::Text.ne(""))
            .filter(message::Column::CreatedAt.gt(millis(since)))
            .order_by_desc(message::Column::Id)
            .limit(limit)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        said.reverse();
        Ok(said)
    }

    /// Everything said in `room` after `since`, the server's events included: the newest
    /// `limit` messages with text, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn conversation_since(
        &self,
        room: RoomId,
        since: Timestamp,
        limit: u64,
    ) -> Result<Vec<Message>, DbError> {
        let mut said = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(
                sea_orm::Condition::any()
                    .add(message::Column::EventKind.is_null())
                    .add(message::Column::EventKind.ne("trace")),
            )
            .filter(message::Column::Text.ne(""))
            .filter(message::Column::CreatedAt.gt(millis(since)))
            .order_by_desc(message::Column::Id)
            .limit(limit)
            .all(&self.read_conn)
            .await?
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        said.reverse();
        Ok(said)
    }

    /// Returns up to `limit` messages of `room` centered around `anchor`, oldest first, together
    /// with whether older or newer messages exist outside the returned window.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn around(
        &self,
        room: RoomId,
        anchor: MessageId,
        limit: u64,
    ) -> Result<AroundPage, DbError> {
        use sea_orm::Condition;
        let visible = || {
            Condition::any()
                .add(message::Column::EventKind.is_null())
                .add(message::Column::EventKind.ne("trace"))
        };
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let mut before_rows = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(visible())
            .filter(message::Column::Id.lte(anchor.get()))
            .order_by_desc(message::Column::Id)
            .limit(limit.saturating_add(1))
            .all(&self.read_conn)
            .await?;
        let mut after_rows = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(visible())
            .filter(message::Column::Id.gt(anchor.get()))
            .order_by_asc(message::Column::Id)
            .limit(limit.saturating_add(1))
            .all(&self.read_conn)
            .await?;

        let target_before = cap.saturating_add(1) / 2;
        let target_after = cap / 2;
        let mut take_before = before_rows.len().min(target_before);
        let mut take_after = after_rows.len().min(target_after);

        let mut slack = cap.saturating_sub(take_before + take_after);
        let extra_after = slack.min(after_rows.len().saturating_sub(take_after));
        take_after += extra_after;
        slack -= extra_after;
        let extra_before = slack.min(before_rows.len().saturating_sub(take_before));
        take_before += extra_before;

        let has_earlier = before_rows.len() > take_before;
        let has_later = after_rows.len() > take_after;
        before_rows.truncate(take_before);
        before_rows.reverse();
        after_rows.truncate(take_after);

        let messages = before_rows
            .into_iter()
            .chain(after_rows)
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AroundPage {
            messages,
            has_earlier,
            has_later,
        })
    }

    /// Returns the newest message id in `room`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn latest_id_in(&self, room: RoomId) -> Result<Option<MessageId>, DbError> {
        let id = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .filter(message::Column::RoomId.eq(room.get()))
            .order_by_desc(message::Column::Id)
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(id.map(MessageId::new))
    }

    /// Returns up to `limit` newest messages of `room`, oldest first.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn latest_page(&self, room: RoomId, limit: u64) -> Result<AroundPage, DbError> {
        use sea_orm::Condition;
        let mut rows = message::Entity::find()
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(
                Condition::any()
                    .add(message::Column::EventKind.is_null())
                    .add(message::Column::EventKind.ne("trace")),
            )
            .order_by_desc(message::Column::Id)
            .limit(limit.saturating_add(1))
            .all(&self.read_conn)
            .await?;
        let cap = usize::try_from(limit).unwrap_or(usize::MAX);
        let has_earlier = rows.len() > cap;
        rows.truncate(cap);
        rows.reverse();
        let messages = rows
            .into_iter()
            .map(from_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(AroundPage {
            messages,
            has_earlier,
            has_later: false,
        })
    }

    /// Returns `true` if `room` contains any non-user, non-event, non-trace message (an
    /// assistant/bot reply) with `id > after_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn has_non_user_reply_after(
        &self,
        room: RoomId,
        after_id: MessageId,
    ) -> Result<bool, DbError> {
        let found = message::Entity::find()
            .select_only()
            .column(message::Column::Id)
            .filter(message::Column::RoomId.eq(room.get()))
            .filter(message::Column::Id.gt(after_id.get()))
            .filter(message::Column::Author.eq(message::Author::Assistant))
            .filter(
                sea_orm::Condition::any()
                    .add(message::Column::EventKind.is_null())
                    .add(message::Column::EventKind.ne("trace")),
            )
            .into_tuple::<i64>()
            .one(&self.read_conn)
            .await?;
        Ok(found.is_some())
    }

    /// Deletes the message `id` inside a write transaction and records a `sync_changes` delete
    /// event. Returns `Ok(true)` if the row existed and was deleted, or `Ok(false)` if not found.
    ///
    /// Child rows in `message_files`, `message_blocks`, `message_quotes`, `message_reply_quotes`,
    /// `pinned_messages`, `message_traces`, `message_proposals`, `message_suggested_replies`,
    /// `message_hops`, and `message_refs` cascade-delete, while `messages.reply_to_id` and
    /// `thread_delegation_groups.rollup_message_id` are set to `NULL` by SQLite foreign keys.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_message(&self, id: MessageId) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let Some(room_id) = message::Entity::find_by_id(id.get())
            .select_only()
            .column(message::Column::RoomId)
            .into_tuple::<i64>()
            .one(&txn)
            .await?
        else {
            txn.commit().await?;
            return Ok(false);
        };
        let deleted = message::Entity::delete_by_id(id.get()).exec(&txn).await?;
        if deleted.rows_affected == 0 {
            txn.commit().await?;
            return Ok(false);
        }
        let room = RoomId::new(room_id);
        let space_id = crate::sync_changes::room_space_in_tx(&txn, room).await?;
        crate::sync_changes::SyncChangeStore::record_in_tx(
            &txn,
            &crate::sync_changes::NewSyncChange::new(
                opensecond_core::sync::SyncEntityKind::Message,
                id.get().to_string(),
                Some(room),
                space_id,
                opensecond_core::sync::SyncOp::Delete,
                Timestamp::now(),
            ),
        )
        .await?;
        txn.commit().await?;
        Ok(true)
    }
}

/// [`MessageStore::page`] on `conn`.
pub(crate) async fn page(
    conn: &impl ConnectionTrait,
    room: RoomId,
    query: HistoryQuery,
) -> Result<Vec<Message>, DbError> {
    use sea_orm::Condition;
    let mut select = message::Entity::find()
        .filter(message::Column::RoomId.eq(room.get()))
        .filter(
            Condition::any()
                .add(message::Column::EventKind.is_null())
                .add(message::Column::EventKind.ne("trace")),
        );
    if let Some(before) = query.before {
        select = select.filter(message::Column::Id.lt(before.get()));
    }
    if let Some(after) = query.after {
        select = select.filter(message::Column::Id.gt(after.get()));
    }
    let mut page = select
        .order_by_desc(message::Column::Id)
        .limit(PAGE_SIZE)
        .all(conn)
        .await?
        .into_iter()
        .map(from_row)
        .collect::<Result<Vec<_>, _>>()?;
    page.reverse();
    Ok(page)
}

/// [`MessageStore::get_many`] on `conn`.
pub(crate) async fn get_many(
    conn: &impl ConnectionTrait,
    ids: &[MessageId],
) -> Result<Vec<Message>, DbError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    message::Entity::find()
        .filter(message::Column::Id.is_in(ids.iter().map(|id| id.get())))
        .order_by_asc(message::Column::Id)
        .all(conn)
        .await?
        .into_iter()
        .map(from_row)
        .collect()
}

/// [`MessageStore::last_said`] on `conn`.
pub(crate) async fn last_said(
    conn: &impl ConnectionTrait,
    room: RoomId,
) -> Result<Option<Message>, DbError> {
    message::Entity::find()
        .filter(message::Column::RoomId.eq(room.get()))
        .filter(message::Column::Author.ne(message::Author::Event))
        .order_by_desc(message::Column::Id)
        .one(conn)
        .await?
        .map(from_row)
        .transpose()
}

/// Batched [`last_said`] for every room in `rooms`, in two queries instead of `N`.
pub(crate) async fn last_said_many(
    conn: &impl ConnectionTrait,
    rooms: &[RoomId],
) -> Result<BTreeMap<RoomId, Message>, DbError> {
    if rooms.is_empty() {
        return Ok(BTreeMap::new());
    }
    let event = message::Author::Event.to_value();
    let mut max_ids: Vec<i64> = Vec::with_capacity(rooms.len());
    for chunk in rooms.chunks(500) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT MAX(id) FROM messages \
             WHERE room_id IN ({placeholders}) AND author != ? \
             GROUP BY room_id"
        );
        let mut values: Vec<sea_orm::Value> = chunk.iter().map(|id| id.get().into()).collect();
        values.push(event.clone().into());
        let rows = conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                values,
            ))
            .await?;
        for row in rows {
            if let Some(id) = row.try_get_by_index::<Option<i64>>(0)? {
                max_ids.push(id);
            }
        }
    }
    if max_ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut out = BTreeMap::new();
    for chunk in max_ids.chunks(500) {
        let rows = message::Entity::find()
            .filter(message::Column::Id.is_in(chunk.iter().copied()))
            .all(conn)
            .await?;
        for row in rows {
            let msg = from_row(row)?;
            out.insert(msg.room, msg);
        }
    }
    Ok(out)
}

/// [`MessageStore::count_unread`] on `conn`.
pub(crate) async fn count_unread(
    conn: &impl ConnectionTrait,
    room: RoomId,
    seen_through: Option<MessageId>,
) -> Result<u64, DbError> {
    let mut unread = message::Entity::find()
        .filter(message::Column::RoomId.eq(room.get()))
        .filter(message::Column::Author.eq(message::Author::Assistant))
        .filter(
            sea_orm::Condition::any()
                .add(message::Column::EventKind.is_null())
                .add(message::Column::EventKind.ne("trace")),
        );
    if let Some(seen) = seen_through {
        unread = unread.filter(message::Column::Id.gt(seen.get()));
    }
    Ok(unread.count(conn).await?)
}

/// Batched [`count_unread`] for every room in `rooms`, joined against `rooms.seen_through`.
/// Rooms absent from the returned map have `0` unread messages.
pub(crate) async fn count_unread_many(
    conn: &impl ConnectionTrait,
    rooms: &[RoomId],
) -> Result<BTreeMap<RoomId, u64>, DbError> {
    if rooms.is_empty() {
        return Ok(BTreeMap::new());
    }
    let assistant = message::Author::Assistant.to_value();
    let mut out = BTreeMap::new();
    for chunk in rooms.chunks(500) {
        let placeholders = std::iter::repeat_n("?", chunk.len())
            .collect::<Vec<_>>()
            .join(", ");
        let sql = format!(
            "SELECT m.room_id, COUNT(*) AS unread \
             FROM messages m \
             INNER JOIN rooms r ON r.id = m.room_id \
             WHERE m.room_id IN ({placeholders}) \
               AND m.author = ? \
               AND (m.event_kind IS NULL OR m.event_kind != 'trace') \
               AND (r.seen_through IS NULL OR m.id > r.seen_through) \
             GROUP BY m.room_id"
        );
        let mut values: Vec<sea_orm::Value> = chunk.iter().map(|id| id.get().into()).collect();
        values.push(assistant.clone().into());
        let rows = conn
            .query_all_raw(Statement::from_sql_and_values(
                DbBackend::Sqlite,
                sql,
                values,
            ))
            .await?;
        for row in rows {
            let room_id = row.try_get_by_index::<i64>(0)?;
            let count = row.try_get_by_index::<i64>(1)?;
            out.insert(RoomId::new(room_id), u64::try_from(count).unwrap_or(0));
        }
    }
    Ok(out)
}

/// [`MessageStore::has_before`] on `conn`.
pub(crate) async fn has_before(
    conn: &impl ConnectionTrait,
    room: RoomId,
    message: MessageId,
) -> Result<bool, DbError> {
    let older = message::Entity::find()
        .select_only()
        .column(message::Column::Id)
        .filter(message::Column::RoomId.eq(room.get()))
        .filter(
            sea_orm::Condition::any()
                .add(message::Column::EventKind.is_null())
                .add(message::Column::EventKind.ne("trace")),
        )
        .filter(message::Column::Id.lt(message.get()))
        .into_tuple::<i64>()
        .one(conn)
        .await?;
    Ok(older.is_some())
}

/// [`MessageStore::reply_quotes`] on `conn`.
pub(crate) async fn reply_quotes_of(
    conn: &impl ConnectionTrait,
    ids: &[MessageId],
) -> Result<BTreeMap<MessageId, String>, DbError> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows: Vec<(i64, String)> = message_reply_quote::Entity::find()
        .select_only()
        .column(message_reply_quote::Column::MessageId)
        .column(message_reply_quote::Column::QuoteText)
        .filter(message_reply_quote::Column::MessageId.is_in(ids.iter().map(|id| id.get())))
        .into_tuple()
        .all(conn)
        .await?;
    Ok(rows
        .into_iter()
        .map(|(id, quote)| (MessageId::new(id), quote))
        .collect())
}

/// [`MessageStore::quotes`] on `conn`.
pub(crate) async fn quotes_of(
    conn: &impl ConnectionTrait,
    ids: &[MessageId],
) -> Result<BTreeMap<MessageId, Vec<ReplyQuote>>, DbError> {
    if ids.is_empty() {
        return Ok(BTreeMap::new());
    }
    let rows = message_quote::Entity::find()
        .filter(message_quote::Column::MessageId.is_in(ids.iter().map(|id| id.get())))
        .order_by_asc(message_quote::Column::MessageId)
        .order_by_asc(message_quote::Column::Seq)
        .all(conn)
        .await?;
    let mut grouped: BTreeMap<MessageId, Vec<ReplyQuote>> = BTreeMap::new();
    for row in rows {
        grouped
            .entry(MessageId::new(row.message_id))
            .or_default()
            .push(ReplyQuote {
                target: MessageId::new(row.target_message_id),
                excerpt: row.excerpt,
                comment: row.comment,
            });
    }
    Ok(grouped)
}

/// Writes `new`, said at `now`, with `files` attached in order and `quotes` (in order; the first
/// mirrored into `messages.reply_to_id` and its excerpt into `message_reply_quotes`) on `conn`.
pub(crate) async fn insert(
    conn: &impl ConnectionTrait,
    new: NewMessage,
    files: &[FileId],
    effective_quotes: &[ReplyQuote],
    now: Timestamp,
) -> Result<message::Model, DbError> {
    insert_with_attribution(
        conn,
        new,
        files,
        effective_quotes,
        MessageAttribution::default(),
        now,
    )
    .await
}

/// Whether `agent_id` is executing as a guest inside `room` at insert time (explicit
/// `thread_guest`/`channel_guest` roster role, or non-`main` agent whose home Space differs from
/// `room.space_id`).
pub(crate) async fn resolve_author_is_guest(
    conn: &impl ConnectionTrait,
    room: RoomId,
    agent_id: &str,
) -> Result<bool, DbError> {
    if let Some(sa) =
        crate::entity::scope_agent::Entity::find_by_id((room.get(), agent_id.to_owned()))
            .one(conn)
            .await?
        && matches!(sa.role.as_str(), "thread_guest" | "channel_guest")
    {
        return Ok(true);
    }
    if agent_id != "main"
        && let (Some(room_row), Some(agent_row)) = (
            crate::entity::room::Entity::find_by_id(room.get())
                .one(conn)
                .await?,
            crate::entity::configured_agent::Entity::find_by_id(agent_id.to_owned())
                .one(conn)
                .await?,
        )
        && agent_row.home_space != room_row.space_id
    {
        return Ok(true);
    }
    Ok(false)
}

/// Writes `new`, said at `now`, with `files`, `effective_quotes`, and explicit `attribution`
/// on `conn`, enforcing that [`Author::Assistant`] carries `author_agent_id` while
/// [`Author::User`] and [`Author::Event`] always store `None`.
async fn insert_with_attribution(
    conn: &impl ConnectionTrait,
    new: NewMessage,
    files: &[FileId],
    effective_quotes: &[ReplyQuote],
    attribution: MessageAttribution<'_>,
    now: Timestamp,
) -> Result<message::Model, DbError> {
    insert_with_attribution_and_client_id(
        conn,
        new,
        files,
        effective_quotes,
        attribution,
        None,
        now,
    )
    .await
    .map(|(row, _)| row)
}

async fn insert_with_attribution_and_client_id(
    conn: &impl ConnectionTrait,
    new: NewMessage,
    files: &[FileId],
    effective_quotes: &[ReplyQuote],
    attribution: MessageAttribution<'_>,
    client_id: Option<&str>,
    now: Timestamp,
) -> Result<(message::Model, bool), DbError> {
    let normalized_client_id = client_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if let Some(ref cid) = normalized_client_id
        && let Some(existing) = message::Entity::find()
            .filter(message::Column::RoomId.eq(new.room.get()))
            .filter(message::Column::ClientId.eq(cid.as_str()))
            .one(conn)
            .await?
    {
        return Ok((existing, false));
    }
    let (author_agent_id, author_is_guest, hop, run_id) = match new.author {
        Author::Assistant => {
            let id = attribution
                .author_agent_id
                .ok_or(DbError::MissingAssistantAttribution)?;
            let is_guest = resolve_author_is_guest(conn, new.room, id.as_str()).await?;
            (
                Some(id.as_str().to_owned()),
                is_guest,
                i32::try_from(attribution.hop).unwrap_or(i32::MAX),
                attribution.run_id,
            )
        }
        Author::User | Author::Event => (None, false, 0, None),
    };
    let reply_to_id = effective_quotes.first().map(|q| q.target.get());
    let row = message::ActiveModel {
        room_id: Set(new.room.get()),
        author: Set(new.author.into()),
        text: Set(new.text),
        created_at: Set(millis(now)),
        reply_to_id: Set(reply_to_id),
        author_agent_id: Set(author_agent_id),
        author_is_guest: Set(author_is_guest),
        hop: Set(hop),
        run_id: Set(run_id),
        client_id: Set(normalized_client_id),
        ..Default::default()
    }
    .insert(conn)
    .await?;
    files::attach(conn, MessageId::new(row.id), files).await?;
    for (seq, quote) in effective_quotes.iter().enumerate() {
        let excerpt = quote
            .excerpt
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let comment = quote
            .comment
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let seq_i32 = i32::try_from(seq).unwrap_or(i32::MAX);
        message_quote::ActiveModel {
            message_id: Set(row.id),
            seq: Set(seq_i32),
            target_message_id: Set(quote.target.get()),
            excerpt: Set(excerpt.clone()),
            comment: Set(comment),
        }
        .insert(conn)
        .await?;
        if seq == 0
            && let Some(quote_text) = excerpt
        {
            message_reply_quote::ActiveModel {
                message_id: Set(row.id),
                quote_text: Set(quote_text),
            }
            .insert(conn)
            .await?;
        }
    }
    let space_id = crate::sync_changes::room_space_in_tx(conn, new.room).await?;
    crate::sync_changes::SyncChangeStore::record_in_tx(
        conn,
        &crate::sync_changes::NewSyncChange::new(
            opensecond_core::sync::SyncEntityKind::Message,
            row.id.to_string(),
            Some(new.room),
            space_id,
            opensecond_core::sync::SyncOp::Upsert,
            now,
        ),
    )
    .await?;
    Ok((row, true))
}

pub(crate) fn from_row(row: message::Model) -> Result<Message, DbError> {
    Ok(Message {
        id: MessageId::new(row.id),
        room: RoomId::new(row.room_id),
        author: row.author.into(),
        text: row.text,
        created_at: instant(row.created_at)?,
        reply_to: row.reply_to_id.map(MessageId::new),
        author_agent_id: row
            .author_agent_id
            .as_deref()
            .and_then(|raw| opensecond_core::agents::AgentId::parse(raw).ok()),
        author_is_guest: row.author_is_guest,
        client_id: row.client_id,
        hop: u32::try_from(row.hop).unwrap_or(0),
        run_id: row.run_id,
    })
}

impl From<Author> for message::Author {
    fn from(author: Author) -> Self {
        match author {
            Author::User => Self::User,
            Author::Assistant => Self::Assistant,
            Author::Event => Self::Event,
        }
    }
}

impl From<message::Author> for Author {
    fn from(author: message::Author) -> Self {
        match author {
            message::Author::User => Self::User,
            message::Author::Assistant => Self::Assistant,
            message::Author::Event => Self::Event,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entity::{file, message_block};
    use crate::{Database, DatabaseUrl};

    async fn count_rows(conn: &impl ConnectionTrait, sql: &str, id: i64) -> i64 {
        conn.query_one_raw(Statement::from_sql_and_values(
            DbBackend::Sqlite,
            sql,
            [id.into()],
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap()
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "single integration test covering non-user reply filtering across message kinds and rooms"
    )]
    async fn has_non_user_reply_after_ignores_user_event_trace_and_other_rooms() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("replies.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        db.conn
            .execute_unprepared(
                "INSERT INTO rooms (id, name, created_at, space_id, visibility, kind) \
                 VALUES (2, 'Other', 1, 1, 'private', 'ongoing')",
            )
            .await
            .unwrap();
        let store = db.messages();
        let now = Timestamp::from_millisecond(1_800_000_000_000).unwrap();
        let main = opensecond_core::agents::AgentId::parse("main").unwrap();

        let u1 = store
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "hello".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        assert!(
            !store
                .has_non_user_reply_after(RoomId::MAIN, u1.id)
                .await
                .unwrap()
        );

        // Subsequent user message, event line, and trace line do not count.
        store
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "follow up".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        store
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::Event,
                    text: "note".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        message::ActiveModel {
            room_id: Set(RoomId::MAIN.get()),
            author: Set(message::Author::Assistant),
            text: Set("trace".to_owned()),
            created_at: Set(millis(now)),
            event_kind: Set(Some("trace".to_owned())),
            author_agent_id: Set(Some("main".to_owned())),
            author_is_guest: Set(false),
            hop: Set(0),
            ..Default::default()
        }
        .insert(&db.conn)
        .await
        .unwrap();
        assert!(
            !store
                .has_non_user_reply_after(RoomId::MAIN, u1.id)
                .await
                .unwrap()
        );

        // Assistant reply in another room does not count.
        store
            .append_attributed(
                NewMessage {
                    room: RoomId::new(2),
                    author: Author::Assistant,
                    text: "elsewhere".to_owned(),
                    reply_to: None,
                },
                Some(&main),
                0,
                None,
                now,
            )
            .await
            .unwrap();
        assert!(
            !store
                .has_non_user_reply_after(RoomId::MAIN, u1.id)
                .await
                .unwrap()
        );

        // Real assistant reply in the same room flips it to true.
        let reply = store
            .append_attributed(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::Assistant,
                    text: "hi there".to_owned(),
                    reply_to: Some(u1.id),
                },
                Some(&main),
                0,
                None,
                now,
            )
            .await
            .unwrap();
        assert!(
            store
                .has_non_user_reply_after(RoomId::MAIN, u1.id)
                .await
                .unwrap()
        );
        assert!(
            !store
                .has_non_user_reply_after(RoomId::MAIN, reply.id)
                .await
                .unwrap()
        );

        db.close().await.unwrap();
    }

    #[tokio::test]
    async fn delete_message_cascades_children_and_clears_reply_to() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("delete.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let store = db.messages();
        let now = Timestamp::from_millisecond(1_800_000_000_000).unwrap();
        let main = opensecond_core::agents::AgentId::parse("main").unwrap();

        assert!(!store.delete_message(MessageId::new(999)).await.unwrap());

        let stored_file = file::ActiveModel {
            stored_name: Set("1-doc.txt".to_owned()),
            name: Set("doc.txt".to_owned()),
            kind: Set(file::Kind::File),
            size: Set(12),
            created_at: Set(millis(now)),
            ..Default::default()
        }
        .insert(&db.conn)
        .await
        .unwrap();

        let target = store
            .append(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "original".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let sent = store
            .append_with_files_and_quotes(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::User,
                    text: "pull me back".to_owned(),
                    reply_to: Some(target.id),
                },
                &[FileId::new(stored_file.id)],
                &[ReplyQuote {
                    target: target.id,
                    excerpt: Some("orig".to_owned()),
                    comment: None,
                }],
                now,
            )
            .await
            .unwrap();
        message_block::ActiveModel {
            message_id: Set(sent.id.get()),
            position: Set(0),
            kind: Set("action_prompt".to_owned()),
            payload_json: Set("{}".to_owned()),
            created_at: Set(millis(now)),
            ..Default::default()
        }
        .insert(&db.conn)
        .await
        .unwrap();
        let child_reply = store
            .append_attributed(
                NewMessage {
                    room: RoomId::MAIN,
                    author: Author::Assistant,
                    text: "replying to sent".to_owned(),
                    reply_to: Some(sent.id),
                },
                Some(&main),
                0,
                None,
                now,
            )
            .await
            .unwrap();

        assert!(store.delete_message(sent.id).await.unwrap());
        assert!(!store.delete_message(sent.id).await.unwrap());
        assert_eq!(store.get(sent.id).await.unwrap(), None);
        assert_eq!(
            store.get(child_reply.id).await.unwrap().unwrap().reply_to,
            None
        );

        for sql in [
            "SELECT COUNT(*) FROM message_files WHERE message_id = ?",
            "SELECT COUNT(*) FROM message_blocks WHERE message_id = ?",
            "SELECT COUNT(*) FROM message_quotes WHERE message_id = ?",
            "SELECT COUNT(*) FROM message_reply_quotes WHERE message_id = ?",
        ] {
            assert_eq!(count_rows(&db.conn, sql, sent.id.get()).await, 0, "{sql}");
        }

        let fk_rows = db
            .conn
            .query_all_raw(Statement::from_string(
                DbBackend::Sqlite,
                "PRAGMA foreign_key_check;",
            ))
            .await
            .unwrap();
        assert!(fk_rows.is_empty());

        db.close().await.unwrap();
    }
}
