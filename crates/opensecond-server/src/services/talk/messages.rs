//! Persisting and pushing chat replies, events, channel posts, and failure notes.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_api::chat::{ChatMessage, MessageBlock, MessageRef, SuggestedReply};
use opensecond_api::live::TurnEndReason;
use opensecond_api::trace::TraceSummary;
use opensecond_core::agents::VerifiedIdentity;
use opensecond_core::message::{Author, Message, NewMessage, ReplyQuote};
use opensecond_core::upload::StoredFile;
use opensecond_core::{FileId, MessageId, RoomId};

use super::quotes::{count_trace_tools, error_chain, sent_files};
use super::types::{AssistantError, ExecutedTarget, FAILED, Framing, LiveSink, TalkError};
use super::{Ended, Outgoing, OwnRouting, Pushing, Start, TalkService, TurnQueueKind};

struct ReplyArtifacts<'a> {
    text: &'a str,
    proposed: &'a [crate::services::proposals::ProposalDraft],
    replies: &'a [SuggestedReply],
    blocks: &'a [MessageBlock],
}

impl TalkService {
    /// The server tells `room`'s assistant something.
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`], [`TalkError::Busy`], [`TalkError::ShuttingDown`], and
    /// [`TalkError::Database`].
    pub async fn post(&self, room: RoomId, text: String) -> Result<Message, TalkError> {
        self.post_as(room, text, Framing::Event, None).await
    }

    /// A message from one of a configured agent's channels, framed already.
    ///
    /// # Errors
    ///
    /// As [`Self::post`].
    pub async fn channel_message(&self, room: RoomId, text: String) -> Result<Message, TalkError> {
        self.channel_message_from(room, text, None).await
    }

    /// [`Self::channel_message`] carrying an optional verified external sender identity.
    ///
    /// # Errors
    ///
    /// As [`Self::post`].
    pub async fn channel_message_from(
        &self,
        room: RoomId,
        text: String,
        verified_sender: Option<VerifiedIdentity>,
    ) -> Result<Message, TalkError> {
        self.post_as(room, text, Framing::Channel, verified_sender)
            .await
    }

    async fn post_as(
        &self,
        room: RoomId,
        text: String,
        framing: Framing,
        verified_sender: Option<VerifiedIdentity>,
    ) -> Result<Message, TalkError> {
        if text.trim().is_empty() {
            return Err(TalkError::Blank);
        }
        if self.is_draining() {
            return Err(TalkError::ShuttingDown);
        }
        let queue_kind = match framing {
            Framing::Event => TurnQueueKind::BackgroundEvent,
            Framing::Channel => TurnQueueKind::Interactive,
        };
        let slot = self.reserve(room, queue_kind)?;
        let said = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text,
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &said, &[], &[], Vec::new(), None)
            .await;
        let about = opensecond_core::wake::about(&said.text);
        if (!matches!(framing, Framing::Event) || !self.is_interactive_active(room))
            && self.inner.live.now(room).is_none()
        {
            self.sink(room).doing(about.clone());
        }
        let prompt = match framing {
            Framing::Event => format!("Event: {}", said.text),
            Framing::Channel => said.text.clone(),
        };
        let start = Start {
            prompt,
            from_owner: false,
            is_event: matches!(framing, Framing::Event),
            doing: about,
            marks: Vec::new(),
            replay: false,
            verified_sender,
            own_routing: OwnRouting::Unrouted,
            scope_snapshot: None,
        };
        let ticket = self.enqueue_system(room, queue_kind);
        let turn = self.clone();
        let message = said.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(message, Vec::new(), slot, start, ticket).await });
        Ok(said)
    }

    async fn persist_reply_artifacts(
        &self,
        answer_id: MessageId,
        artifacts: ReplyArtifacts<'_>,
        sink: &LiveSink,
    ) -> Result<(Vec<MessageRef>, u32, Option<TraceSummary>), TalkError> {
        let refs = crate::services::refs::refs_of(artifacts.text);
        let trace = sink.take_trace();
        let tool_count = count_trace_tools(trace.as_ref());
        let ((), _, (), (), trace_summary) = tokio::try_join!(
            async {
                crate::services::refs::keep(&self.inner.refs, answer_id, artifacts.text)
                    .await
                    .map_err(TalkError::from)
            },
            async {
                crate::services::proposals::keep(
                    &self.inner.proposals,
                    answer_id,
                    artifacts.proposed,
                )
                .await
                .map_err(TalkError::from)
            },
            async {
                crate::services::suggested_replies::keep(
                    &self.inner.suggested_replies,
                    answer_id,
                    artifacts.replies,
                )
                .await
                .map_err(TalkError::from)
            },
            async {
                crate::services::message_blocks::keep(
                    &self.inner.blocks,
                    answer_id,
                    artifacts.blocks,
                    self.inner.clock.now(),
                )
                .await
                .map_err(TalkError::from)
            },
            async {
                match trace {
                    Some(trace) => {
                        crate::services::traces::keep(&self.inner.traces, answer_id, trace)
                            .await
                            .map_err(TalkError::from)
                    }
                    None => Ok(None),
                }
            },
        )?;
        Ok((refs, tool_count, trace_summary))
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "packages reply context, resolved hut fallback, text, outbox attachments, and attribution persistence"
    )]
    pub(super) async fn commit_reply(
        &self,
        room: RoomId,
        turn_id: Option<u64>,
        prompt_message_id: MessageId,
        reply_agent_id: opensecond_core::agents::AgentId,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        text: String,
        outgoing: Outgoing,
        attributions: Vec<opensecond_api::chat::MemoryAttribution>,
    ) -> Result<(MessageId, u32), TalkError> {
        let Outgoing {
            sent,
            proposed,
            replies,
            blocks,
        } = outgoing;
        let replies = if text.trim().is_empty() {
            Vec::new()
        } else {
            replies
        };
        let (hut_machine, hut_session) = match sink.take_executed_target() {
            Some(ExecutedTarget::Local) => (None, None),
            Some(ExecutedTarget::Hut { machine, session }) => (Some(machine), session),
            None => (pre_turn_hut, None),
        };
        let source = match hut_machine.as_deref() {
            Some(machine) => crate::services::reply_files::FileSource::Hut {
                machine,
                session: hut_session.as_deref(),
            },
            None => crate::services::reply_files::FileSource::Local,
        };
        let ((text, sent), reply_hop) = tokio::join!(
            crate::services::reply_files::attach_reply_files(
                &self.inner.uploads,
                self.inner.transfer.get(),
                source,
                text,
                sent,
            ),
            async {
                match self.inner.agent_turns.get() {
                    Some(turns) => turns.reply_hop(prompt_message_id).await.unwrap_or(1),
                    None => 1,
                }
            },
        );
        let ids: Vec<FileId> = sent.iter().map(|file| file.file.id).collect();
        let answer = self
            .inner
            .messages
            .append_attributed_with_files(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: text.clone(),
                    reply_to: None,
                },
                &ids,
                Some(&reply_agent_id),
                reply_hop,
                None,
                self.inner.clock.now(),
            )
            .await?;
        if !attributions.is_empty()
            && let Ok(json) = serde_json::to_string(&attributions)
            && let Err(error) = self
                .inner
                .messages
                .set_recalled_from(answer.id, Some(&json))
                .await
        {
            tracing::warn!(%room, id = %answer.id, %error, "failed to persist memory attributions");
        }
        let (refs, tool_count, trace_summary) = Box::pin(self.persist_reply_artifacts(
            answer.id,
            ReplyArtifacts {
                text: &text,
                proposed: &proposed,
                replies: &replies,
                blocks: &blocks,
            },
            sink,
        ))
        .await?;
        let sent_files_stored: Vec<StoredFile> = sent.iter().map(|f| f.file.clone()).collect();
        self.push_committed_reply_message(
            room,
            turn_id,
            &answer,
            &sent_files_stored,
            refs,
            trace_summary,
            replies,
            blocks,
            attributions,
            !proposed.is_empty(),
        )
        .await;
        if let Some(turn_id) = turn_id {
            self.inner.live.end_turn(
                room,
                Some(turn_id),
                TurnEndReason::Replied,
                Some(crate::convert::message_to_api(answer.id)),
            );
        }
        if start.from_owner || !self.inner.quiet.is_quiet().await? {
            let body = if text.is_empty() {
                sent_files(&sent)
            } else {
                text
            };
            self.notify_reply(room, body);
        }
        Ok((answer.id, tool_count))
    }

    fn notify_reply(&self, room: RoomId, body: String) {
        let push = self.inner.push.clone();
        let pushing = Pushing::start(&self.inner.pushing);
        self.inner.tracker.spawn(async move {
            push.reply(room, &body).await;
            drop(pushing);
        });
    }

    pub(super) async fn reply_of(
        &self,
        room: RoomId,
        turn_id: Option<u64>,
        interrupted: bool,
        answered: Result<Result<Option<String>, AssistantError>, tokio::task::JoinError>,
    ) -> Result<Result<String, Ended>, TalkError> {
        match answered {
            Ok(Ok(None)) if self.inner.stopping.is_cancelled() => {
                tracing::info!(%room, "a turn was cut off by the shutdown");
                if let Some(turn_id) = turn_id {
                    self.inner
                        .live
                        .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                }
                Ok(Err(Ended::CutOff))
            }
            Ok(Ok(reply)) => Ok(Ok(reply.unwrap_or_default())),
            Ok(Err(error)) if self.shut_down_by(&error).await => {
                tracing::info!(%room, error = %error_chain(&error), "a turn was cut off by the shutdown");
                if let Some(turn_id) = turn_id {
                    self.inner
                        .live
                        .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                }
                Ok(Err(Ended::CutOff))
            }
            Ok(Err(error)) if interrupted => {
                tracing::info!(%room, error = %error_chain(&error), "a turn was interrupted cleanly");
                if let Some(turn_id) = turn_id {
                    self.inner
                        .live
                        .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
                }
                Ok(Err(Ended::Settled))
            }
            Ok(Err(error)) => {
                tracing::error!(%room, error = %error_chain(&error), "the assistant failed");
                if let Some(turn_id) = turn_id {
                    self.inner.live.end_turn(
                        room,
                        Some(turn_id),
                        if interrupted {
                            TurnEndReason::Stopped
                        } else {
                            TurnEndReason::Failed
                        },
                        None,
                    );
                }
                self.note_failure(room).await?;
                Ok(Err(Ended::Settled))
            }
            Err(join) => {
                tracing::error!(%room, error = %join, "the assistant panicked");
                if let Some(turn_id) = turn_id {
                    self.inner
                        .live
                        .end_turn(room, Some(turn_id), TurnEndReason::Failed, None);
                }
                self.note_failure(room).await?;
                Ok(Err(Ended::Settled))
            }
        }
    }

    pub(super) async fn note_failure(&self, room: RoomId) -> Result<(), TalkError> {
        let note = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: FAILED.to_owned(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await?;
        self.push_chat_message(room, None, &note, &[], &[], Vec::new(), None)
            .await;
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "builds a wire ChatMessage for live push with its committed attachments, quotes, refs, decorators, and trace"
    )]
    pub(super) async fn push_chat_message(
        &self,
        room: RoomId,
        turn: Option<u64>,
        message: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: &[StoredFile],
        refs: Vec<MessageRef>,
        trace: Option<TraceSummary>,
    ) {
        let mut files_map: BTreeMap<MessageId, Vec<StoredFile>> = BTreeMap::new();
        if !files.is_empty() {
            files_map.insert(message.id, files.to_vec());
        }
        let mut quoted_slice: Vec<Message> = Vec::new();
        let mut message_quotes: BTreeMap<MessageId, Vec<ReplyQuote>> = BTreeMap::new();
        if !resolved_quotes.is_empty() {
            let unique_ids: Vec<MessageId> = resolved_quotes
                .iter()
                .map(|(q, _)| q.id)
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            if let Ok(q_files) = self.inner.files.of_messages(&unique_ids).await {
                files_map.extend(q_files);
            }
            let mut entries = Vec::with_capacity(resolved_quotes.len());
            for (q, quote) in resolved_quotes {
                quoted_slice.push(q.clone());
                entries.push(quote.clone());
            }
            message_quotes.insert(message.id, entries);
        }
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(message),
            &quoted_slice,
            &message_quotes,
            &BTreeMap::new(),
            &files_map,
            &BTreeSet::new(),
            self.inner.clock.now(),
        );
        if message.author == Author::Assistant
            && let Err(error) =
                crate::services::suggested_replies::fill(&self.inner.suggested_replies, &mut lines)
                    .await
        {
            tracing::warn!(%error, "an answer's suggested replies could not be read");
        }
        if let Err(error) =
            crate::services::message_blocks::fill(&self.inner.blocks, &mut lines).await
        {
            tracing::warn!(%error, "a message's blocks could not be read");
        }
        if let Some(decorators) = self.inner.decorators.get()
            && decorators.has_message_decorators()
        {
            decorators.decorate_messages(&mut lines).await;
        } else if message.author == Author::Assistant
            && let Err(error) =
                crate::services::proposals::fill(&self.inner.proposals, &mut lines).await
        {
            tracing::warn!(%error, "an answer's proposals could not be read");
        }
        if let Some(mut chat_msg) = lines.pop() {
            chat_msg.refs = refs;
            chat_msg.trace = trace;
            if message.author == Author::Assistant {
                match self.inner.messages.recalled_from(message.id).await {
                    Ok(raw) => {
                        chat_msg.recalled_from =
                            crate::services::chat::parse_recalled_from(raw.as_deref());
                    }
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            id = %message.id,
                            "a message's memory attributions could not be read"
                        );
                    }
                }
            }
            let seq = if let Some(sync) = self.inner.sync.get() {
                Some(
                    sync.publish_message(
                        room,
                        turn,
                        message,
                        &chat_msg,
                        message
                            .author_agent_id
                            .as_ref()
                            .map(|a| a.as_str().to_owned()),
                        None,
                    )
                    .await,
                )
            } else {
                None
            };
            self.inner.live.push_message_with_sync(
                room,
                turn,
                chat_msg,
                seq,
                message.client_id.clone(),
                message.author_is_guest,
            );
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "pushes a newly committed assistant reply reusing in-memory replies/blocks and skipping empty proposal reads"
    )]
    pub(super) async fn push_committed_reply_message(
        &self,
        room: RoomId,
        turn: Option<u64>,
        message: &Message,
        files: &[StoredFile],
        refs: Vec<MessageRef>,
        trace: Option<TraceSummary>,
        suggested_replies: Vec<SuggestedReply>,
        blocks: Vec<MessageBlock>,
        recalled_from: Vec<opensecond_api::chat::MemoryAttribution>,
        has_proposals: bool,
    ) {
        let mut files_map: BTreeMap<MessageId, Vec<StoredFile>> = BTreeMap::new();
        if !files.is_empty() {
            files_map.insert(message.id, files.to_vec());
        }
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(message),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &files_map,
            &BTreeSet::new(),
            self.inner.clock.now(),
        );
        if has_proposals
            && let Err(error) =
                crate::services::proposals::fill(&self.inner.proposals, &mut lines).await
        {
            tracing::warn!(%error, "an answer's proposals could not be read");
        }
        if let Some(mut chat_msg) = lines.pop() {
            chat_msg.refs = refs;
            chat_msg.trace = trace;
            chat_msg.suggested_replies = suggested_replies;
            chat_msg.blocks = blocks;
            chat_msg.recalled_from = recalled_from;
            let seq = if let Some(sync) = self.inner.sync.get() {
                Some(
                    sync.publish_message(
                        room,
                        turn,
                        message,
                        &chat_msg,
                        message
                            .author_agent_id
                            .as_ref()
                            .map(|a| a.as_str().to_owned()),
                        None,
                    )
                    .await,
                )
            } else {
                None
            };
            self.inner.live.push_message_with_sync(
                room,
                turn,
                chat_msg,
                seq,
                message.client_id.clone(),
                message.author_is_guest,
            );
        }
    }

    /// Appends a user chat message directly to `room` without starting an assistant turn.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub(crate) async fn emit_assistant_message_with_blocks(
        &self,
        room: RoomId,
        author_agent_id: &opensecond_core::agents::AgentId,
        text: String,
        blocks: Vec<MessageBlock>,
    ) -> Result<Message, TalkError> {
        let now = self.inner.clock.now();
        let stored = self
            .inner
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text,
                    reply_to: None,
                },
                Some(author_agent_id),
                0,
                None,
                now,
            )
            .await?;
        if let Err(error) =
            crate::services::message_blocks::keep(&self.inner.blocks, stored.id, &blocks, now).await
        {
            tracing::warn!(%error, id = %stored.id, "issue message blocks could not be stored");
        }
        self.push_committed_reply_message(
            room,
            None,
            &stored,
            &[],
            Vec::new(),
            None,
            Vec::new(),
            blocks,
            Vec::new(),
            false,
        )
        .await;
        Ok(stored)
    }

    /// Appends a user chat message directly to `room` without starting an assistant turn.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn post_user_message(
        &self,
        room: RoomId,
        text: String,
    ) -> Result<ChatMessage, TalkError> {
        let now = self.inner.clock.now();
        let stored = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text,
                    reply_to: None,
                },
                now,
            )
            .await?;
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(&stored),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            now,
        );
        let msg = lines.pop().unwrap_or_else(|| ChatMessage {
            id: crate::convert::message_to_api(stored.id),
            mine: true,
            event: false,
            text: stored.text.clone(),
            time: opensecond_core::message::age_label(stored.created_at, now),
            at: crate::convert::timestamp_to_api(stored.created_at),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            author_agent_id: None,
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
            recalled_from: Vec::new(),
            queued: false,
        });
        let seq = if let Some(sync) = self.inner.sync.get() {
            Some(
                sync.publish_message(room, None, &stored, &msg, None, None)
                    .await,
            )
        } else {
            None
        };
        self.inner.live.push_message_with_sync(
            room,
            None,
            msg.clone(),
            seq,
            stored.client_id,
            stored.author_is_guest,
        );
        Ok(msg)
    }

    async fn resolve_room_agent(&self, room: RoomId) -> opensecond_core::agents::AgentId {
        if let Some(turns) = self.inner.agent_turns.get()
            && let Ok(snapshot) = turns.scopes().snapshot().await
            && let Some(agent) = snapshot.primary_agent(room)
        {
            return agent;
        }
        if let Ok(Some(assignee)) = self.inner.rooms.assignee_of_room(room).await
            && let Some(agent) = assignee.agent_id()
        {
            return agent.clone();
        }
        if let Ok(Some(assignee)) = self.inner.tasks.assignee_of_room(room).await
            && let Some(agent) = assignee.agent_id()
        {
            return agent.clone();
        }
        opensecond_core::agents::AgentId::MAIN
    }

    /// Appends an assistant chat message carrying structured blocks and suggested replies.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn post_assistant_message(
        &self,
        room: RoomId,
        text: String,
        blocks: &[MessageBlock],
        suggested_replies: &[SuggestedReply],
    ) -> Result<ChatMessage, TalkError> {
        let now = self.inner.clock.now();
        let reply_agent_id = self.resolve_room_agent(room).await;
        let stored = self
            .inner
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text,
                    reply_to: None,
                },
                Some(&reply_agent_id),
                0,
                None,
                now,
            )
            .await?;
        crate::services::message_blocks::keep(&self.inner.blocks, stored.id, blocks, now).await?;
        crate::services::suggested_replies::keep(
            &self.inner.suggested_replies,
            stored.id,
            suggested_replies,
        )
        .await?;
        let mut lines = crate::services::chat::chat_lines(
            std::slice::from_ref(&stored),
            &[],
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeMap::new(),
            &BTreeSet::new(),
            now,
        );
        let mut msg = lines.pop().unwrap_or_else(|| ChatMessage {
            id: crate::convert::message_to_api(stored.id),
            mine: false,
            event: false,
            text: stored.text.clone(),
            time: opensecond_core::message::age_label(stored.created_at, now),
            at: crate::convert::timestamp_to_api(stored.created_at),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            author_agent_id: Some(opensecond_api::ids::ConfiguredAgentId::new(
                reply_agent_id.as_str(),
            )),
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
            recalled_from: Vec::new(),
            queued: false,
        });
        msg.blocks = blocks.to_vec();
        msg.suggested_replies = suggested_replies.to_vec();
        let seq = if let Some(sync) = self.inner.sync.get() {
            Some(
                sync.publish_message(
                    room,
                    None,
                    &stored,
                    &msg,
                    Some(reply_agent_id.as_str().to_owned()),
                    None,
                )
                .await,
            )
        } else {
            None
        };
        self.inner.live.push_message_with_sync(
            room,
            None,
            msg.clone(),
            seq,
            stored.client_id,
            stored.author_is_guest,
        );
        Ok(msg)
    }

    /// Appends an owner-authored message with structured `blocks` (for example an Ops incident
    /// card), pushes it live once with its blocks hydrated, and wakes the room (queueing cleanly
    /// if another turn is active).
    ///
    /// # Errors
    ///
    /// [`TalkError::Blank`] or [`TalkError::Database`].
    pub async fn post_owner_message_with_blocks(
        &self,
        room: RoomId,
        text: String,
        blocks: &[MessageBlock],
    ) -> Result<Message, TalkError> {
        if text.trim().is_empty() && blocks.is_empty() {
            return Err(TalkError::Blank);
        }
        let now = self.inner.clock.now();
        let said = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text,
                    reply_to: None,
                },
                now,
            )
            .await?;
        crate::services::message_blocks::keep(&self.inner.blocks, said.id, blocks, now).await?;
        if self.is_draining() {
            self.mark(&[said.id], Some(opensecond_db::TurnMark::Interrupted))
                .await;
            self.push_chat_message(room, None, &said, &[], &[], Vec::new(), None)
                .await;
            return Ok(said);
        }
        let slot = match self.reserve(room, TurnQueueKind::Interactive) {
            Ok(slot) => slot,
            Err(error) => {
                tracing::warn!(%room, message = %said.id, %error, "room queue full; posted message with blocks without waking");
                self.push_chat_message(room, None, &said, &[], &[], Vec::new(), None)
                    .await;
                return Ok(said);
            }
        };
        self.mark(&[said.id], Some(opensecond_db::TurnMark::Waiting))
            .await;
        match self
            .route_and_start(
                room,
                said.clone(),
                &[],
                Vec::new(),
                &[],
                slot,
                opensecond_api::talk::BusySendMode::Queue,
                false,
            )
            .await?
        {
            super::types::Said::Posted(msg) => Ok(msg),
            _ => Ok(said),
        }
    }

    /// Upserts `block` (matching `kind`) on `message_id` and publishes the refreshed message.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn upsert_block_and_publish(
        &self,
        room: RoomId,
        message_id: MessageId,
        block: MessageBlock,
    ) -> Result<(), TalkError> {
        let Ok(payload_json) = block.payload_json() else {
            tracing::warn!(
                kind = block.kind(),
                "message block payload could not be serialized"
            );
            return Ok(());
        };
        self.inner
            .blocks
            .upsert_by_kind(
                message_id,
                block.kind(),
                &payload_json,
                self.inner.clock.now(),
            )
            .await?;
        self.publish_message_update(room, message_id).await
    }

    /// Re-hydrates an existing persisted message (including blocks, refs, quotes, files, trace)
    /// and publishes it to sync + live SSE subscribers so clients merge updates in place.
    ///
    /// # Errors
    ///
    /// [`TalkError::Database`].
    pub async fn publish_message_update(
        &self,
        room: RoomId,
        message_id: MessageId,
    ) -> Result<(), TalkError> {
        let Some(stored) = self.inner.messages.get(message_id).await? else {
            return Ok(());
        };
        let files = self
            .inner
            .files
            .of_messages(&[message_id])
            .await
            .ok()
            .and_then(|mut map| map.remove(&message_id))
            .unwrap_or_default();
        let refs = self
            .inner
            .refs
            .of_messages(&[message_id])
            .await
            .ok()
            .and_then(|mut map| map.remove(&message_id))
            .and_then(|raw| serde_json::from_str::<Vec<MessageRef>>(&raw).ok())
            .unwrap_or_default();
        let trace = if stored.author == Author::Assistant {
            self.inner
                .traces
                .summaries_of(&[message_id])
                .await
                .ok()
                .and_then(|mut map| map.remove(&message_id))
                .and_then(|raw| serde_json::from_str::<TraceSummary>(&raw).ok())
        } else {
            None
        };
        let resolved_quotes = if let Ok(quotes_map) =
            self.inner.messages.quotes(&[message_id]).await
            && let Some(entries) = quotes_map.get(&message_id)
            && !entries.is_empty()
        {
            super::quotes::resolve_quotes(&self.inner.messages, entries.clone())
                .await
                .unwrap_or_default()
        } else if let Some(reply_to) = stored.reply_to
            && let Ok(Some(parent)) = self.inner.messages.get(reply_to).await
        {
            let excerpt = self
                .inner
                .messages
                .reply_quote(message_id)
                .await
                .ok()
                .flatten();
            vec![(
                parent,
                ReplyQuote {
                    target: reply_to,
                    excerpt,
                    comment: None,
                },
            )]
        } else {
            Vec::new()
        };
        self.push_chat_message(room, None, &stored, &resolved_quotes, &files, refs, trace)
            .await;
        Ok(())
    }
}
