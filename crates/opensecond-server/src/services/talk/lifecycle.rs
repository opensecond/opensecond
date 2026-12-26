//! Turn interrupts, redelivery, restart replay, drain/shutdown, and room teardown.

use std::collections::BTreeMap;
use std::sync::{Arc, PoisonError};
use std::time::Duration;

use opensecond_core::message::{Author, HistoryQuery, Message, NewMessage};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{SettingKey, TurnMark};

use super::quotes::{load_resolved_quotes, replying_to_quotes};
use super::types::{READING, REDELIVER_AFTER, REPLAY_WITHIN, STOPPED, TalkError};
use super::{OwnRouting, Start, TalkService, TurnQueueKind};
use crate::services::uploads::{Attachment, describe};

fn stopped_through(room: RoomId) -> SettingKey<i64> {
    if room == RoomId::MAIN {
        SettingKey::new("stoppedThrough")
    } else {
        SettingKey::named(format!("stoppedThrough:{room}"))
    }
}

impl TalkService {
    /// The owner's stop button in `room`.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn interrupt(&self, room: RoomId) -> Result<(), TalkError> {
        let running: Vec<_> = {
            let turns = self.turns();
            [TurnQueueKind::Interactive, TurnQueueKind::BackgroundEvent]
                .into_iter()
                .filter_map(|kind| {
                    turns
                        .get(&(room, kind))
                        .and_then(|entry| entry.running.clone())
                })
                .collect()
        };
        for token in running {
            token.cancel();
        }
        if let Some(last) = self
            .inner
            .messages
            .page(room, HistoryQuery::default())
            .await?
            .last()
        {
            self.inner
                .settings
                .set(&stopped_through(room), &last.id.get())
                .await?;
        }
        let stopped_msg = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: STOPPED.to_owned(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &stopped_msg, &[], &[], Vec::new(), None)
            .await;
        self.inner.activity.note("Stopped by the owner").await?;
        Ok(())
    }

    /// Sends `room`'s assistant again the owner's messages that never got an answer.
    ///
    /// # Errors
    ///
    /// [`TalkError::Busy`], [`TalkError::ShuttingDown`], and [`TalkError::Database`].
    pub async fn redeliver(&self, room: RoomId) -> Result<bool, TalkError> {
        if self.busy(room) || self.is_draining() || self.offline_hut(room).await? {
            return Ok(false);
        }
        let page = self
            .inner
            .messages
            .page(room, HistoryQuery::default())
            .await?;
        let stopped = self
            .inner
            .settings
            .get(&stopped_through(room))
            .await?
            .unwrap_or(0);
        let answered = page
            .iter()
            .rposition(|message| message.author == Author::Assistant)
            .map_or(0, |at| at + 1);
        let now = self.inner.clock.now();
        let unanswered: Vec<&Message> = page[answered..]
            .iter()
            .filter(|message| message.author == Author::User)
            .filter(|message| message.id.get() > stopped)
            .filter(|message| now.duration_since(message.created_at) > REDELIVER_AFTER)
            .collect();
        let ids: Vec<MessageId> = unanswered.iter().map(|message| message.id).collect();
        let marked = self.inner.messages.turn_marks(&ids).await?;
        let lost: Vec<Message> = {
            let mut redelivered = self
                .inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            unanswered
                .into_iter()
                .filter(|message| !marked.contains_key(&message.id))
                .filter(|message| redelivered.insert(message.id))
                .cloned()
                .collect()
        };
        let Some(said) = lost.last().cloned() else {
            return Ok(false);
        };
        let quotes_by_message = load_resolved_quotes(&self.inner.messages, &lost).await?;
        let mut parts = Vec::with_capacity(lost.len());
        for message in &lost {
            let resolved = quotes_by_message
                .get(&message.id)
                .map_or(&[][..], Vec::as_slice);
            parts.push(format!("{}{}", replying_to_quotes(resolved), message.text));
        }
        let slot = self.reserve(room, TurnQueueKind::Interactive)?;
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: parts.join("\n\n"),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: Vec::new(),
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Unrouted,
            scope_snapshot: None,
        };
        let ticket = self.enqueue_system(room, TurnQueueKind::Interactive);
        let turn = self.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(said, Vec::new(), slot, start, ticket).await });
        Ok(true)
    }

    /// At start: answers again every message of the person's cut off by shutdown or crash.
    ///
    /// # Errors
    ///
    /// [`TalkError::Busy`] and [`TalkError::Database`].
    pub async fn replay(&self) -> Result<usize, TalkError> {
        let marked = self
            .inner
            .messages
            .marked_turns(&[
                TurnMark::Waiting,
                TurnMark::Interrupted,
                TurnMark::Replaying,
            ])
            .await?;
        let now = self.inner.clock.now();
        let mut rooms: BTreeMap<RoomId, (Vec<Message>, Vec<MessageId>)> = BTreeMap::new();
        let mut too_old = Vec::new();
        for (message, mark) in marked {
            if mark != TurnMark::Replaying && now.duration_since(message.created_at) > REPLAY_WITHIN
            {
                too_old.push(message.id);
                continue;
            }
            let (again, failed) = rooms.entry(message.room).or_default();
            if mark == TurnMark::Replaying {
                failed.push(message.id);
            } else {
                again.push(message);
            }
        }
        if !too_old.is_empty() {
            tracing::info!(
                messages = too_old.len(),
                "old turn marks settled without a replay"
            );
            self.inner
                .messages
                .mark_turns(&too_old, Some(TurnMark::Replayed))
                .await?;
        }
        let mut started = 0;
        for (room, (again, failed)) in rooms {
            if !failed.is_empty() {
                tracing::warn!(%room, messages = failed.len(), "a replayed turn was cut off again");
                self.note_failure(room).await?;
                self.inner
                    .messages
                    .mark_turns(&failed, Some(TurnMark::Replayed))
                    .await?;
            }
            if !again.is_empty() && !self.offline_hut(room).await? {
                self.replay_room(room, again).await?;
                started += 1;
            }
        }
        Ok(started)
    }

    async fn replay_room(&self, room: RoomId, lost: Vec<Message>) -> Result<(), TalkError> {
        self.enqueue_batch(room, lost, true).await
    }

    pub(super) async fn enqueue_batch(
        &self,
        room: RoomId,
        lost: Vec<Message>,
        replay: bool,
    ) -> Result<(), TalkError> {
        let messages = &self.inner.messages;
        let ids: Vec<MessageId> = lost.iter().map(|message| message.id).collect();
        let mut stored = self.inner.files.of_messages(&ids).await?;
        let quotes_by_message = load_resolved_quotes(messages, &lost).await?;
        let mut parts = Vec::with_capacity(lost.len());
        let mut files = Vec::new();
        for message in &lost {
            let resolved = quotes_by_message
                .get(&message.id)
                .map_or(&[][..], Vec::as_slice);
            let theirs: Vec<Attachment> = stored
                .remove(&message.id)
                .unwrap_or_default()
                .into_iter()
                .map(|file| Attachment {
                    path: self.inner.uploads.path_of(&file),
                    file,
                })
                .collect();
            parts.push(format!(
                "{}{}{}",
                replying_to_quotes(resolved),
                message.text,
                describe(&theirs)
            ));
            files.extend(theirs);
        }
        let Some(said) = lost.last().cloned() else {
            return Ok(());
        };
        let slot = self.reserve(room, TurnQueueKind::Interactive)?;
        if replay {
            messages.mark_turns(&ids, Some(TurnMark::Replaying)).await?;
            tracing::info!(%room, messages = ids.len(), "answering what a restart cut off");
        }
        self.inner
            .redelivered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(ids.iter().copied());
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: parts.join("\n\n"),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: ids,
            replay,
            verified_sender: None,
            own_routing: OwnRouting::Unrouted,
            scope_snapshot: None,
        };
        let ticket = self.enqueue_system(room, TurnQueueKind::Interactive);
        let turn = self.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(said, files, slot, start, ticket).await });
        Ok(())
    }

    /// Starts draining, as the server begins to stop.
    pub fn drain(&self) {
        self.inner.draining.cancel();
    }

    /// Whether the service drains, or has stopped: no new turn starts.
    #[must_use]
    pub fn is_draining(&self) -> bool {
        self.inner.draining.is_cancelled()
    }

    /// Resolves when no turn runs any more, or after `cap`.
    pub async fn drained(&self, cap: Duration) -> bool {
        let done = tokio::time::timeout(cap, self.idle()).await.is_ok();
        if !done {
            tracing::warn!(
                ?cap,
                "turns still running at the drain's cap: they are answered again after the restart"
            );
        }
        done
    }

    /// Pausing: the turn running in every room stops now.
    pub fn stop_all(&self) {
        for turns in self.turns().values() {
            if let Some(running) = &turns.running {
                running.cancel();
            }
        }
    }

    /// Stops any active or queued turn on `room` and clears its state before channel deletion.
    pub async fn stop_room(&self, room: RoomId) {
        let (drained_queue, active_notifies) = {
            let mut all = self.turns();
            let mut drained = false;
            let mut notifies = Vec::new();
            for kind in [TurnQueueKind::Interactive, TurnQueueKind::BackgroundEvent] {
                if let Some(entry) = all.get_mut(&(room, kind)) {
                    if let Some(running) = &entry.running {
                        running.cancel();
                    }
                    if kind == TurnQueueKind::Interactive && !entry.queue.is_empty() {
                        drained = true;
                    }
                    for queued in entry.queue.drain(..) {
                        queued.cancel.cancel();
                    }
                    entry.outbox.clear();
                    entry.proposals.clear();
                    entry.replies.clear();
                    entry.blocks.clear();
                    entry.notify.notify_waiters();
                    if entry.active {
                        notifies.push((kind, Arc::clone(&entry.notify)));
                    }
                }
            }
            (drained, notifies)
        };
        if drained_queue {
            self.inner.live.notify_room_changed(room);
        }
        let deadline = tokio::time::Instant::now() + Duration::from_millis(500);
        for (kind, notify) in active_notifies {
            loop {
                let notified = notify.notified();
                let still_active = { self.turns().get(&(room, kind)).is_some_and(|e| e.active) };
                if !still_active {
                    break;
                }
                if tokio::time::timeout_at(deadline, notified).await.is_err() {
                    break;
                }
            }
        }
        {
            let mut all = self.turns();
            all.remove(&(room, TurnQueueKind::Interactive));
            all.remove(&(room, TurnQueueKind::BackgroundEvent));
        }
        self.inner.live.forget_room(room);
        self.inner.assistant.reset_room_session(room);
        if let Some(agent_turns) = self.inner.agent_turns.get() {
            agent_turns.forget_room(room).await;
        }
        if let Some(browser) = self.inner.browser.get() {
            browser.release_room(room);
        }
    }

    /// Marks `room`'s messages up to now seen and publishes the updated room over Home SSE.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn seen(&self, room: RoomId) -> Result<(), TalkError> {
        let updated = self
            .inner
            .rooms
            .mark_seen(room, self.inner.clock.now())
            .await?;
        if updated && let Some(sync) = self.inner.sync.get() {
            sync.publish_room(room, None, false).await;
        }
        Ok(())
    }

    pub(super) async fn mark_seen_and_publish_room(&self, room: RoomId) {
        match self
            .inner
            .rooms
            .mark_seen(room, self.inner.clock.now())
            .await
        {
            Ok(true) => {
                if let Some(sync) = self.inner.sync.get() {
                    sync.publish_room(room, None, false).await;
                }
            }
            Ok(false) => {}
            Err(error) => {
                tracing::warn!(%room, %error, "failed to advance seen_through after owner message");
            }
        }
    }

    /// Resolves once no turn is running or queued, in any room.
    pub async fn idle(&self) {
        let mut in_flight = self.inner.in_flight.subscribe();
        if let Err(closed) = in_flight.wait_for(|count| *count == 0).await {
            tracing::debug!(%closed, "the turn counter is gone: nothing runs");
        }
    }

    /// Resolves once every reply's push to the phones has gone out (or failed).
    #[doc(hidden)]
    pub async fn pushed(&self) {
        let mut pushing = self.inner.pushing.subscribe();
        if let Err(closed) = pushing.wait_for(|count| *count == 0).await {
            tracing::debug!(%closed, "the push counter is gone: nothing is pushed");
        }
    }

    /// Lets the running turns finish, for up to `grace`, once shutdown has begun.
    pub async fn finish(&self, grace: Duration) -> bool {
        self.inner.tracker.close();
        let done = tokio::time::timeout(grace, self.inner.tracker.wait())
            .await
            .is_ok();
        if !done {
            tracing::warn!(
                ?grace,
                "turns still running after the grace period; stopping anyway"
            );
        }
        done
    }
}
