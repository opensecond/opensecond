//! Sending messages into rooms, queue management, held message persistence, and turn tickets.

use std::sync::{Arc, PoisonError};

use opensecond_api::talk::{BusySendMode, QueuedMessage};
use opensecond_core::message::{Author, Message, NewMessage, ReplyQuote};
use opensecond_core::upload::StoredFile;
use opensecond_core::{FileId, MessageId, QueuedId, RoomId};
use opensecond_db::{DbError, HeldMessage, TurnMark};
use tokio_util::sync::CancellationToken;

use super::quotes::{
    any_comment, load_resolved_quotes, normalize_quotes, queued_preview, replying_to_quotes,
    resolve_quotes,
};
use super::types::{BUSY_SEND_MODE, MAX_WAITING, READING, REPLAY_WITHIN, Said, TalkError};
use super::{
    ActiveTurn, OwnRouting, QueueGuard, QueuedEntry, QueuedUserMeta, Slot, Start, Taken,
    TalkService, TurnQueueKind, TurnTicket,
};
use crate::services::turn_timing::TurnTiming;
use crate::services::uploads::{Attachment, describe};

impl TalkService {
    /// Stores what the person said in `room` and starts the assistant's turn on it.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`], [`TalkError::Busy`], and [`TalkError::Database`].
    pub async fn talk(
        &self,
        room: RoomId,
        text: String,
        reply_to: Option<MessageId>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files(room, text, Vec::new(), reply_to).await
    }

    /// Configured behavior when sending a message while a room is already busy.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn busy_send_mode(&self) -> Result<BusySendMode, TalkError> {
        Ok(self
            .inner
            .settings
            .get(&BUSY_SEND_MODE)
            .await?
            .unwrap_or_default())
    }

    /// Persists the busy-send behavior (`"queue"` or `"interrupt"`).
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn set_busy_send_mode(&self, mode: BusySendMode) -> Result<(), TalkError> {
        self.inner.settings.set(&BUSY_SEND_MODE, &mode).await?;
        Ok(())
    }

    /// User messages currently waiting in `room`'s queue behind an active turn.
    #[must_use]
    pub fn queued(&self, room: RoomId) -> Vec<QueuedMessage> {
        self.turns()
            .get(&(room, TurnQueueKind::Interactive))
            .map_or_default(|turns| {
                turns
                    .queue
                    .iter()
                    .filter_map(|item| {
                        item.user.as_ref().map(|meta| QueuedMessage {
                            id: crate::convert::queued_to_api(meta.id),
                            text: meta.preview.clone(),
                            full_text: meta.text.clone(),
                            at: meta.at.clone(),
                        })
                    })
                    .collect()
            })
    }

    fn broadcast_queue(&self, room: RoomId) {
        self.inner.live.push_queue(room, self.queued(room));
    }

    /// Drops a waiting message from `room`'s queue before its turn starts.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn cancel_queued(&self, room: RoomId, message: QueuedId) -> Result<bool, TalkError> {
        {
            let mut turns = self.turns();
            let Some(entry) = turns.get_mut(&(room, TurnQueueKind::Interactive)) else {
                return Ok(false);
            };
            let Some(pos) = entry
                .queue
                .iter()
                .position(|item| item.user.as_ref().is_some_and(|meta| meta.id == message))
            else {
                return Ok(false);
            };
            if let Some(item) = entry.queue.remove(pos) {
                item.cancel.cancel();
            }
            entry.notify.notify_waiters();
        }
        self.broadcast_queue(room);
        self.inner.held.remove(message).await?;
        Ok(true)
    }

    /// Promotes a queued message to run next in `room` and interrupts any running turn.
    #[must_use]
    pub fn run_queued_now(&self, room: RoomId, message: QueuedId) -> bool {
        let (running, started) = {
            let mut turns = self.turns();
            let Some(entry) = turns.get_mut(&(room, TurnQueueKind::Interactive)) else {
                return false;
            };
            let Some(pos) = entry
                .queue
                .iter()
                .position(|item| item.user.as_ref().is_some_and(|meta| meta.id == message))
            else {
                return false;
            };
            if pos > 0
                && let Some(item) = entry.queue.remove(pos)
            {
                entry.queue.push_front(item);
            }
            let running = entry.running.clone();
            let started = entry.started;
            entry.notify.notify_waiters();
            (running, started)
        };
        self.broadcast_queue(room);
        if let Some(started) = started
            && started.by_owner
        {
            self.inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(started.message);
        }
        if let Some(running) = running {
            running.cancel();
        }
        true
    }

    /// Puts `text` in place of what a waiting message in `room` says.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`] or [`TalkError::Database`].
    pub async fn edit_queued(
        &self,
        room: RoomId,
        message: QueuedId,
        text: String,
    ) -> Result<bool, TalkError> {
        let files = {
            let turns = self.turns();
            let Some(meta) = turns
                .get(&(room, TurnQueueKind::Interactive))
                .and_then(|entry| {
                    entry
                        .queue
                        .iter()
                        .find_map(|item| item.user.as_ref().filter(|meta| meta.id == message))
                })
            else {
                return Ok(false);
            };
            meta.files.clone()
        };
        let Some(held) = self.inner.held.get(message).await? else {
            return Ok(false);
        };
        if text.trim().is_empty() && held.files.is_empty() && !any_comment(&held.quotes) {
            return Err(TalkError::Blank);
        }
        let Some(held) = self.inner.held.edit(message, text).await? else {
            return Ok(false);
        };
        let quotes = resolve_quotes(&self.inner.messages, held.quotes).await?;
        let preview = queued_preview(&held.text, &quotes, &files);
        let edited = {
            let mut turns = self.turns();
            turns
                .get_mut(&(room, TurnQueueKind::Interactive))
                .and_then(|entry| {
                    entry
                        .queue
                        .iter_mut()
                        .find_map(|item| item.user.as_mut().filter(|meta| meta.id == message))
                })
                .map(|meta| {
                    meta.preview = preview;
                    meta.text = held.text;
                })
                .is_some()
        };
        if edited {
            self.broadcast_queue(room);
        }
        Ok(edited)
    }

    /// [`Self::talk`], with `files` attached in order.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files_and_mode(room, text, files, reply_to, None, None)
            .await
    }

    /// [`Self::talk_with_files`], also attaching an optional selected `reply_quote` excerpt.
    ///
    /// # Errors
    ///
    /// As [`Self::talk_with_files`].
    pub async fn talk_with_files_and_quote(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
        reply_quote: Option<String>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files_and_mode(room, text, files, reply_to, reply_quote, None)
            .await
    }

    /// [`Self::talk_with_files`] with an optional `reply_quote` and per-message `mode`.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files_and_mode(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        reply_to: Option<MessageId>,
        reply_quote: Option<String>,
        mode: Option<BusySendMode>,
    ) -> Result<Said, TalkError> {
        let quotes = normalize_quotes(reply_to, reply_quote, Vec::new());
        self.talk_with_files_and_quotes(room, text, files, quotes, mode)
            .await
    }

    /// [`Self::talk_with_files`] with an ordered list of normalized quotes and `mode`.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    pub async fn talk_with_files_and_quotes(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
        mode: Option<BusySendMode>,
    ) -> Result<Said, TalkError> {
        self.talk_with_files_quotes_and_client_id(room, text, files, quotes, mode, None)
            .await
    }

    /// [`Self::talk_with_files_and_quotes`] with optional idempotent `client_id` deduplication.
    ///
    /// When `client_id` matches a message already committed in `room`, returns
    /// [`Said::Duplicate`] with the existing row without duplicating storage or starting a turn.
    ///
    /// # Errors
    ///
    /// As [`Self::talk`]; blank is a blank text with no files.
    #[expect(
        clippy::too_many_lines,
        reason = "deduplicates client_id, validates attachments/quotes, commits message, and starts or queues turn"
    )]
    pub async fn talk_with_files_quotes_and_client_id(
        &self,
        room: RoomId,
        text: String,
        files: Vec<Attachment>,
        quotes: Vec<ReplyQuote>,
        mode: Option<BusySendMode>,
        client_id: Option<&str>,
    ) -> Result<Said, TalkError> {
        let normalized_client_id = client_id.map(str::trim).filter(|s| !s.is_empty());
        if let Some(cid) = normalized_client_id
            && let Some(existing) = self.inner.messages.find_by_client_id(room, cid).await?
        {
            return Ok(Said::Duplicate(existing));
        }
        if text.trim().is_empty() && files.is_empty() && !any_comment(&quotes) {
            return Err(TalkError::Blank);
        }
        let slot = if self.is_draining() {
            None
        } else {
            Some(self.reserve(room, TurnQueueKind::Interactive)?)
        };
        let messages = &self.inner.messages;
        self.notice(room, &text).await;
        let resolved_quotes = resolve_quotes(messages, quotes).await?;
        let persisted_quotes: Vec<ReplyQuote> = resolved_quotes
            .iter()
            .map(|(_, quote)| quote.clone())
            .collect();
        let mode = match mode {
            Some(mode) => mode,
            None => self.busy_send_mode().await?,
        };
        let offline = self.offline_hut(room).await?;
        let ids: Vec<FileId> = files.iter().map(|file| file.file.id).collect();
        let slot = match slot {
            Some(slot) if !offline && self.waits(room) => {
                let held = self
                    .inner
                    .held
                    .hold(room, text, &persisted_quotes, &ids, self.inner.clock.now())
                    .await?;
                crate::services::suggested_replies::clear(&self.inner.suggested_replies, room)
                    .await;
                self.mark_seen_and_publish_room(room).await;
                self.hold_turn(room, &held, &resolved_quotes, files, slot, mode);
                return Ok(Said::Queued(held.id));
            }
            slot => slot,
        };
        let (said, created) = messages
            .append_with_files_quotes_and_client_id(
                NewMessage {
                    room,
                    author: Author::User,
                    text,
                    reply_to: persisted_quotes.first().map(|q| q.target),
                },
                &ids,
                &persisted_quotes,
                normalized_client_id,
                self.inner.clock.now(),
            )
            .await?;
        if !created {
            return Ok(Said::Duplicate(said));
        }
        crate::services::suggested_replies::clear(&self.inner.suggested_replies, room).await;
        if let Some(heard) = self.inner.heard.get() {
            heard.heard(room).await;
        }
        let stored_files: Vec<StoredFile> = files.iter().map(|file| file.file.clone()).collect();
        let Some(slot) = slot else {
            tracing::info!(
                %room,
                message = %said.id,
                "the server is stopping: the message is answered after the restart"
            );
            self.mark(&[said.id], Some(TurnMark::Interrupted)).await;
            self.push_chat_message(
                room,
                None,
                &said,
                &resolved_quotes,
                &stored_files,
                Vec::new(),
                None,
            )
            .await;
            self.mark_seen_and_publish_room(room).await;
            return Ok(Said::Posted(said));
        };
        self.mark(&[said.id], Some(TurnMark::Waiting)).await;
        if offline {
            self.push_chat_message(
                room,
                None,
                &said,
                &resolved_quotes,
                &stored_files,
                Vec::new(),
                None,
            )
            .await;
            self.mark_seen_and_publish_room(room).await;
            return Ok(Said::Posted(said));
        }
        self.route_and_start(
            room,
            said,
            &resolved_quotes,
            files,
            &stored_files,
            slot,
            mode,
            true,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "packages the persisted user message, resolved reply quotes, attachments, and turn ticket together"
    )]
    pub(super) async fn start_user_turn(
        &self,
        room: RoomId,
        said: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        stored_files: &[StoredFile],
        slot: Slot,
        mode: BusySendMode,
        own_slice: Option<crate::services::agent_turns::OwnSlice>,
        scope_snapshot: Option<Arc<crate::services::scopes::ScopeSnapshot>>,
        mark_seen: bool,
    ) {
        let ticket = self.enqueue_turn(room, TurnQueueKind::Interactive, None, mode);
        self.push_chat_message(
            room,
            None,
            said,
            resolved_quotes,
            stored_files,
            Vec::new(),
            None,
        )
        .await;
        if mark_seen {
            self.mark_seen_and_publish_room(room).await;
        }
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let prompt = format!(
            "{}{}{}",
            replying_to_quotes(resolved_quotes),
            said.text,
            describe(&files)
        );
        let turn = self.clone();
        let message = said.clone();
        let start = Start {
            prompt,
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: vec![said.id],
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Routed(own_slice),
            scope_snapshot,
        };
        self.inner
            .tracker
            .spawn(async move { turn.run(message, files, slot, start, ticket).await });
    }

    fn waits(&self, room: RoomId) -> bool {
        self.turns()
            .get(&(room, TurnQueueKind::Interactive))
            .is_some_and(|entry| entry.active || !entry.queue.is_empty())
    }

    fn hold_turn(
        &self,
        room: RoomId,
        held: &HeldMessage,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        slot: Slot,
        mode: BusySendMode,
    ) {
        let meta = QueuedUserMeta {
            id: held.id,
            preview: queued_preview(&held.text, resolved_quotes, &files),
            text: held.text.clone(),
            at: crate::convert::timestamp_to_api(held.created_at),
            files,
        };
        let ticket = self.enqueue_turn(room, TurnQueueKind::Interactive, Some(meta), mode);
        self.broadcast_queue(room);
        let turn = self.clone();
        let id = held.id;
        self.inner
            .tracker
            .spawn(async move { turn.run_held(room, id, slot, ticket).await });
    }

    async fn run_held(self, room: RoomId, id: QueuedId, _slot: Slot, ticket: TurnTicket) {
        let timing = Arc::new(TurnTiming::new(room, false));
        let active = match self
            .take_turn(room, TurnQueueKind::Interactive, ticket)
            .await
        {
            Taken::Turn(active) if !self.is_draining() => active,
            Taken::Turn(_) | Taken::Draining => {
                tracing::info!(
                    %room,
                    queued = %id,
                    "shutting down: a held message is answered after the restart"
                );
                return;
            }
            Taken::Cancelled => {
                tracing::info!(%room, queued = %id, "cancelled a held message before its turn");
                return;
            }
        };
        timing.mark_dequeued();
        let said = match self
            .inner
            .held
            .promote(id, self.inner.clock.now(), Some(TurnMark::Waiting))
            .await
        {
            Ok(Some(said)) => said,
            Ok(None) => {
                tracing::info!(%room, queued = %id, "a held message was gone when its turn came");
                return;
            }
            Err(error) => {
                tracing::warn!(%room, queued = %id, %error, "a held message wasn't written to the chat");
                return;
            }
        };
        self.broadcast_queue(room);
        crate::services::suggested_replies::clear(&self.inner.suggested_replies, room).await;
        let (resolved_quotes, files) = match self.loaded(&said).await {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::warn!(%room, message = %said.id, %error, "a held message's quotes or files weren't read");
                (Vec::new(), Vec::new())
            }
        };
        let stored_files: Vec<StoredFile> = files.iter().map(|file| file.file.clone()).collect();
        self.push_chat_message(
            room,
            None,
            &said,
            &resolved_quotes,
            &stored_files,
            Vec::new(),
            None,
        )
        .await;
        let (own_routing, scope_snapshot) = if self.inner.agent_turns.get().is_some() {
            let mut routed = self.route(room, &said).await;
            if !routed.own_answers {
                drop(active);
                self.mark(&[said.id], None).await;
                self.after_routing(room, &said, routed);
                return;
            }
            let own_slice = routed.own_slice.take();
            let scope_snapshot = routed.scope_snapshot.take();
            self.after_routing(room, &said, routed);
            (OwnRouting::Routed(own_slice), scope_snapshot)
        } else {
            (OwnRouting::Unrouted, None)
        };
        if self.inner.live.now(room).is_none() {
            self.sink(room).doing(READING);
        }
        let start = Start {
            prompt: format!(
                "{}{}{}",
                replying_to_quotes(&resolved_quotes),
                said.text,
                describe(&files)
            ),
            from_owner: true,
            is_event: false,
            doing: READING.to_owned(),
            marks: vec![said.id],
            replay: false,
            verified_sender: None,
            own_routing,
            scope_snapshot,
        };
        self.answer_turn(said, files, start, active, timing).await;
    }

    async fn loaded(
        &self,
        said: &Message,
    ) -> Result<(Vec<(Message, ReplyQuote)>, Vec<Attachment>), DbError> {
        let quotes = load_resolved_quotes(&self.inner.messages, std::slice::from_ref(said))
            .await?
            .remove(&said.id)
            .unwrap_or_default();
        let files = self
            .inner
            .files
            .of_messages(&[said.id])
            .await?
            .remove(&said.id)
            .unwrap_or_default()
            .into_iter()
            .map(|file| Attachment {
                path: self.inner.uploads.path_of(&file),
                file,
            })
            .collect();
        Ok((quotes, files))
    }

    /// Puts every held message back in its room's queue at start.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`] or [`TalkError::Busy`].
    pub async fn resume_held(&self) -> Result<usize, TalkError> {
        let now = self.inner.clock.now();
        let mut resumed = 0;
        for held in self.inner.held.all().await? {
            let room = held.room;
            if now.duration_since(held.created_at) > REPLAY_WITHIN {
                tracing::info!(%room, queued = %held.id, "an old held message goes to the chat unanswered");
                self.post_held(&held, None).await?;
                continue;
            }
            if self.offline_hut(room).await? {
                self.post_held(&held, Some(TurnMark::Waiting)).await?;
                continue;
            }
            let quotes = resolve_quotes(&self.inner.messages, held.quotes.clone()).await?;
            let files = self
                .inner
                .files
                .by_ids(&held.files)
                .await?
                .into_iter()
                .map(|file| Attachment {
                    path: self.inner.uploads.path_of(&file),
                    file,
                })
                .collect();
            let slot = self.reserve(room, TurnQueueKind::Interactive)?;
            self.hold_turn(room, &held, &quotes, files, slot, BusySendMode::Queue);
            resumed += 1;
        }
        Ok(resumed)
    }

    async fn post_held(&self, held: &HeldMessage, mark: Option<TurnMark>) -> Result<(), TalkError> {
        let Some(said) = self
            .inner
            .held
            .promote(held.id, self.inner.clock.now(), mark)
            .await?
        else {
            return Ok(());
        };
        let (quotes, files) = self.loaded(&said).await?;
        let stored: Vec<StoredFile> = files.into_iter().map(|file| file.file).collect();
        self.push_chat_message(held.room, None, &said, &quotes, &stored, Vec::new(), None)
            .await;
        Ok(())
    }

    /// Re-enqueues messages waiting on an offline hut once online.
    pub async fn drain_waiting(&self, room: RoomId) {
        if self.busy(room) || self.is_draining() {
            return;
        }
        if self.offline_hut(room).await.unwrap_or(false) {
            return;
        }
        let Ok(waiting) = self
            .inner
            .messages
            .marked_in_room(room, TurnMark::Waiting)
            .await
        else {
            return;
        };
        if waiting.is_empty() {
            return;
        }
        if let Err(error) = self.enqueue_batch(room, waiting, false).await {
            tracing::warn!(%room, %error, "could not drain waiting hut messages");
        }
    }

    pub(super) fn reserve(&self, room: RoomId, kind: TurnQueueKind) -> Result<Slot, TalkError> {
        let mut turns = self.turns();
        let entry = turns.entry((room, kind)).or_default();
        if entry.count >= MAX_WAITING {
            return Err(TalkError::Busy);
        }
        entry.count += 1;
        self.inner.in_flight.send_modify(|count| *count += 1);
        Ok(Slot {
            service: self.clone(),
            room,
            kind,
        })
    }

    pub(super) fn enqueue_system(&self, room: RoomId, kind: TurnQueueKind) -> TurnTicket {
        self.enqueue_turn(room, kind, None, BusySendMode::Queue)
    }

    fn enqueue_turn(
        &self,
        room: RoomId,
        kind: TurnQueueKind,
        user: Option<QueuedUserMeta>,
        mode: BusySendMode,
    ) -> TurnTicket {
        let (ticket, interrupt_active, interrupted_started) = {
            let mut turns = self.turns();
            let entry = turns.entry((room, kind)).or_default();
            if !entry.active && entry.queue.is_empty() {
                let interrupt = CancellationToken::new();
                entry.active = true;
                entry.running = Some(interrupt.clone());
                (
                    TurnTicket::Active(ActiveTurn {
                        service: self.clone(),
                        room,
                        kind,
                        interrupt,
                    }),
                    None,
                    None,
                )
            } else {
                let seq = entry.next_seq;
                entry.next_seq = entry.next_seq.wrapping_add(1);
                let cancel = CancellationToken::new();
                let queued = QueuedEntry {
                    seq,
                    user,
                    cancel: cancel.clone(),
                };
                let (interrupt_active, interrupted_started) = if mode == BusySendMode::Interrupt {
                    entry.queue.push_front(queued);
                    entry.notify.notify_waiters();
                    (entry.running.clone(), entry.started)
                } else {
                    entry.queue.push_back(queued);
                    (None, None)
                };
                (
                    TurnTicket::Queued { seq, cancel },
                    interrupt_active,
                    interrupted_started,
                )
            }
        };
        if let Some(started) = interrupted_started
            && started.by_owner
        {
            self.inner
                .redelivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(started.message);
        }
        if let Some(running) = interrupt_active {
            running.cancel();
        }
        ticket
    }

    async fn wait_for_turn(
        &self,
        room: RoomId,
        kind: TurnQueueKind,
        seq: u64,
        cancel: CancellationToken,
    ) -> Option<ActiveTurn> {
        let mut guard = QueueGuard {
            service: self.clone(),
            room,
            kind,
            seq,
            armed: true,
        };
        loop {
            let notified = {
                let mut turns = self.turns();
                let entry = turns.entry((room, kind)).or_default();
                if self.is_draining() || cancel.is_cancelled() {
                    if let Some(pos) = entry.queue.iter().position(|item| item.seq == seq) {
                        entry.queue.remove(pos);
                        entry.notify.notify_waiters();
                    }
                    guard.disarm();
                    return None;
                }
                if !entry.active && entry.queue.front().is_some_and(|head| head.seq == seq) {
                    entry.queue.pop_front();
                    let interrupt = CancellationToken::new();
                    entry.active = true;
                    entry.running = Some(interrupt.clone());
                    entry.notify.notify_waiters();
                    guard.disarm();
                    return Some(ActiveTurn {
                        service: self.clone(),
                        room,
                        kind,
                        interrupt,
                    });
                }
                let mut notified = Box::pin(Arc::clone(&entry.notify).notified_owned());
                notified.as_mut().enable();
                notified
            };
            tokio::select! {
                biased;
                () = self.inner.draining.cancelled() => {}
                () = cancel.cancelled() => {}
                () = notified => {}
            }
        }
    }

    pub(super) async fn take_turn(
        &self,
        room: RoomId,
        kind: TurnQueueKind,
        ticket: TurnTicket,
    ) -> Taken {
        match ticket {
            TurnTicket::Active(turn) => {
                if self.is_draining() {
                    Taken::Draining
                } else {
                    Taken::Turn(turn)
                }
            }
            TurnTicket::Queued { seq, cancel } => {
                match self.wait_for_turn(room, kind, seq, cancel.clone()).await {
                    Some(turn) => Taken::Turn(turn),
                    None if !self.is_draining() && cancel.is_cancelled() => Taken::Cancelled,
                    None => Taken::Draining,
                }
            }
        }
    }
}
