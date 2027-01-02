//! Future-dated chat messages persisted in SQLite and delivered when due via
//! [`PeriodicTickSource`].

use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::chat::ChatFile;
use opensecond_api::talk::{QuoteInput, ScheduledMessageRow};
use opensecond_core::{Clock, MessageId, RoomId};
use opensecond_db::{DbError, NewScheduledMessage, ScheduledMessageStore, StoredScheduledMessage};

use crate::convert::{room_to_api, timestamp_to_api};
use crate::services::quiet::{PeriodicTickError, PeriodicTickSource};
use crate::services::talk::TalkService;
use crate::services::uploads::UploadService;

/// Maximum number of due scheduled messages claimed per periodic tick.
const DELIVERY_BATCH_LIMIT: u64 = 32;

/// Persists future-dated chat messages, lists/cancels pending ones, and delivers due messages.
#[derive(Clone, Debug)]
pub struct ScheduledMessagesService {
    inner: Option<Arc<Inner>>,
}

#[derive(Debug)]
struct Inner {
    store: ScheduledMessageStore,
    talk: TalkService,
    uploads: UploadService,
    clock: Arc<dyn Clock>,
}

impl ScheduledMessagesService {
    /// Creates a scheduled-messages service backed by `store`, delivering via `talk`.
    #[must_use]
    pub fn new(
        store: ScheduledMessageStore,
        talk: TalkService,
        uploads: UploadService,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            inner: Some(Arc::new(Inner {
                store,
                talk,
                uploads,
                clock,
            })),
        }
    }

    /// Creates an inert fallback handle used only if an `AppState` is reconstructed outside
    /// `AppState::new`.
    #[must_use]
    pub(crate) fn empty() -> Self {
        Self { inner: None }
    }

    /// Persists a message scheduled for delivery in `room_id` at `deliver_at`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when persisting the scheduled message fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors the scheduled_messages columns directly without an extra wrapper struct"
    )]
    pub async fn schedule(
        &self,
        room_id: RoomId,
        text: String,
        files: &[ChatFile],
        reply_to: Option<MessageId>,
        reply_quote: Option<String>,
        quotes: &[QuoteInput],
        deliver_at: Timestamp,
    ) -> Result<StoredScheduledMessage, DbError> {
        let Some(inner) = self.inner.as_ref() else {
            return Err(DbError::CorruptValue {
                column: "scheduled_messages",
                value: "service not initialized".to_owned(),
            });
        };
        let files_json = serde_json::to_string(files).unwrap_or_else(|error| {
            tracing::warn!(%room_id, %error, "failed serializing scheduled files; storing empty list");
            "[]".to_owned()
        });
        let quotes_json = serde_json::to_string(quotes).unwrap_or_else(|error| {
            tracing::warn!(%room_id, %error, "failed serializing scheduled quotes; storing empty list");
            "[]".to_owned()
        });
        inner
            .store
            .create(
                NewScheduledMessage {
                    room_id,
                    text,
                    files_json,
                    reply_to,
                    reply_quote,
                    quotes_json,
                    deliver_at,
                },
                inner.clock.now(),
            )
            .await
    }

    /// Lists pending scheduled messages for `room_id` as API rows, omitting server disk paths.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying the store fails.
    pub async fn list_pending(&self, room_id: RoomId) -> Result<Vec<ScheduledMessageRow>, DbError> {
        let Some(inner) = self.inner.as_ref() else {
            return Ok(Vec::new());
        };
        let rows = inner.store.list_pending_for_room(room_id).await?;
        Ok(rows.into_iter().map(row_to_api).collect())
    }

    /// Cancels a pending scheduled message and returns its room id if it was cancelled.
    ///
    /// # Errors
    ///
    /// [`DbError`] when loading or cancelling the row fails.
    pub async fn cancel(&self, id: i64) -> Result<Option<RoomId>, DbError> {
        let Some(inner) = self.inner.as_ref() else {
            return Ok(None);
        };
        let Some(row) = inner.store.get(id).await? else {
            return Ok(None);
        };
        let cancelled = inner.store.cancel(id, inner.clock.now()).await?;
        Ok(cancelled.then_some(row.room_id))
    }

    /// Claims and delivers all pending scheduled messages due at or before now.
    ///
    /// Individual delivery errors are logged and the row is returned to pending so other due
    /// messages in the batch still proceed.
    ///
    /// # Errors
    ///
    /// [`DbError`] when querying due rows or claiming them fails.
    pub async fn deliver_due(&self) -> Result<usize, DbError> {
        let Some(inner) = self.inner.as_ref() else {
            return Ok(0);
        };
        let now = inner.clock.now();
        let due = inner.store.due_before(now, DELIVERY_BATCH_LIMIT).await?;
        let mut delivered = 0usize;
        for item in due {
            if !inner.store.claim_due(item.id, now).await? {
                continue;
            }
            let files: Vec<ChatFile> =
                serde_json::from_str(&item.files_json).unwrap_or_else(|error| {
                    tracing::warn!(
                        id = item.id,
                        room = %item.room_id,
                        %error,
                        "ignoring malformed scheduled files_json"
                    );
                    Vec::new()
                });
            let attachments = match inner.uploads.attachments(&files).await {
                Ok(found) => found,
                Err(error) => {
                    tracing::warn!(
                        id = item.id,
                        room = %item.room_id,
                        %error,
                        "failed resolving scheduled attachments; delivering without files"
                    );
                    Vec::new()
                }
            };
            let quotes: Vec<QuoteInput> =
                serde_json::from_str(&item.quotes_json).unwrap_or_else(|error| {
                    tracing::warn!(
                        id = item.id,
                        room = %item.room_id,
                        %error,
                        "ignoring malformed scheduled quotes_json"
                    );
                    Vec::new()
                });
            let normalized_quotes =
                crate::services::talk::normalize_quotes(item.reply_to, item.reply_quote, quotes);
            match inner
                .talk
                .talk_with_files_quotes_and_client_id(
                    item.room_id,
                    item.text,
                    attachments,
                    normalized_quotes,
                    None,
                    None,
                )
                .await
            {
                Ok(_) => {
                    if let Err(error) = inner.store.mark_delivered(item.id, now).await {
                        tracing::warn!(
                            id = item.id,
                            room = %item.room_id,
                            %error,
                            "failed marking scheduled message delivered"
                        );
                    }
                    delivered += 1;
                }
                Err(error) => {
                    tracing::warn!(
                        id = item.id,
                        room = %item.room_id,
                        %error,
                        "scheduled message delivery failed; returning row to pending"
                    );
                    if let Err(revert_err) = inner.store.mark_pending(item.id, now).await {
                        tracing::warn!(
                            id = item.id,
                            room = %item.room_id,
                            error = %revert_err,
                            "failed reverting scheduled message to pending"
                        );
                    }
                }
            }
        }
        Ok(delivered)
    }

    /// Periodically delivers user-initiated future-dated chat messages until `stop` is cancelled.
    pub async fn keep_delivering(
        self,
        every: std::time::Duration,
        stop: tokio_util::sync::CancellationToken,
    ) {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = tick.tick() => {
                    if let Err(error) = self.deliver_due().await {
                        tracing::warn!(%error, "scheduled message delivery tick failed");
                    }
                }
            }
        }
    }
}

impl PeriodicTickSource for ScheduledMessagesService {
    fn tick(&self) -> BoxFuture<'_, Result<usize, PeriodicTickError>> {
        Box::pin(async move {
            self.deliver_due()
                .await
                .map_err(|err| PeriodicTickError(err.to_string()))
        })
    }
}

/// Runs multiple [`PeriodicTickSource`] implementations sequentially on each wake tick.
#[derive(Clone, Debug, Default)]
pub struct CompositePeriodicTick {
    sources: Vec<Arc<dyn PeriodicTickSource>>,
}

impl CompositePeriodicTick {
    /// Creates a composite periodic tick running `sources` in order.
    #[must_use]
    pub fn new(sources: Vec<Arc<dyn PeriodicTickSource>>) -> Self {
        Self { sources }
    }
}

impl PeriodicTickSource for CompositePeriodicTick {
    fn tick(&self) -> BoxFuture<'_, Result<usize, PeriodicTickError>> {
        Box::pin(async move {
            let mut total = 0usize;
            let mut first_err: Option<PeriodicTickError> = None;
            for source in &self.sources {
                match source.tick().await {
                    Ok(count) => total = total.saturating_add(count),
                    Err(err) => {
                        tracing::warn!(%err, "periodic tick source failed");
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
            }
            if let Some(err) = first_err {
                Err(err)
            } else {
                Ok(total)
            }
        })
    }
}

fn row_to_api(row: StoredScheduledMessage) -> ScheduledMessageRow {
    let mut files: Vec<ChatFile> = serde_json::from_str(&row.files_json).unwrap_or_else(|error| {
        tracing::warn!(
            id = row.id,
            room = %row.room_id,
            %error,
            "ignoring malformed scheduled files_json"
        );
        Vec::new()
    });
    for file in &mut files {
        file.path = None;
    }
    ScheduledMessageRow {
        id: row.id,
        room_id: room_to_api(row.room_id),
        text: row.text,
        files,
        deliver_at: timestamp_to_api(row.deliver_at),
        status: row.status,
        created_at: timestamp_to_api(row.created_at),
    }
}
