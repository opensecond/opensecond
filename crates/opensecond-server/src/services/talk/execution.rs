//! Executing room turns, plugin context/compact hooks, notes/events injection, and settlement.

use std::sync::Arc;

use opensecond_api::live::TurnEndReason;
use opensecond_core::event::Event;
use opensecond_core::message::{Author, HistoryQuery, Message, NewMessage};
use opensecond_core::{EventId, MessageId, RoomId};

/// Maximum waiting events folded into one turn.
const PER_WAKE: u64 = 20;

fn event_line(kind: &str, text: &str) -> String {
    format!("- [{kind}] {text}")
}
use opensecond_db::{DbError, TurnMark};
use tokio_util::sync::CancellationToken;

use super::quotes::{count_trace_tools, error_chain};
use super::types::{
    AssistantError, CUT_OFF_WAIT, LiveSink, QUIET_TURN_LINE, TalkError, Turn, TurnStart,
};
use super::{
    ActiveTurn, EndOfTurn, Ended, Outgoing, Slot, Start, Taken, TalkService, TurnQueueKind,
    TurnTicket,
};
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::turn_timing::TurnTiming;
use crate::services::uploads::Attachment;

struct BuiltTurn {
    turn: Turn,
    taken: Vec<EventId>,
    actor_agent_id: opensecond_core::agents::AgentId,
    attributions: Vec<opensecond_api::chat::MemoryAttribution>,
    handover_consumed: bool,
}

impl TalkService {
    pub(super) async fn with_notes(&self, room: RoomId, mut prompt: String) -> String {
        if room == RoomId::MAIN
            && let Some(notes) = self
                .inner
                .notes
                .as_ref()
                .and_then(opensecond_plugin_notes::NotesPlugin::service)
        {
            match notes.take_new().await {
                Ok(news) => prompt.push_str(&news),
                Err(error) => tracing::warn!(%error, "the new quick notes weren't read"),
            }
        }
        prompt
    }

    pub(super) async fn with_events(&self, room: RoomId, prompt: String) -> (String, Vec<EventId>) {
        let taken: Vec<Event> = match self.inner.events.take_waiting(room, PER_WAKE).await {
            Ok(taken) => taken,
            Err(error) => {
                tracing::warn!(%room, %error, "the room's waiting events weren't read");
                return (prompt, Vec::new());
            }
        };
        if taken.is_empty() {
            return (prompt, Vec::new());
        }
        let lines = taken
            .iter()
            .map(|event| event_line(&event.kind, &event.text))
            .collect::<Vec<_>>()
            .join("\n");
        let shown = self
            .inner
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: lines.clone(),
                    reply_to: None,
                },
                self.inner.clock.now(),
            )
            .await;
        match shown {
            Ok(shown) => {
                self.push_chat_message(room, None, &shown, &[], &[], Vec::new(), None)
                    .await;
            }
            Err(error) => {
                tracing::warn!(%room, %error, "the events read with a turn weren't shown");
            }
        }
        tracing::info!(%room, events = taken.len(), "the owner's turn reads the room's waiting events");
        (
            format!("{prompt}\n\nEvent: {lines}"),
            taken.iter().map(|event| event.id).collect(),
        )
    }

    pub(super) async fn put_back(&self, room: RoomId, taken: &[EventId]) {
        if taken.is_empty() {
            return;
        }
        if let Err(error) = self.inner.events.unhandle(room, taken).await {
            tracing::warn!(%room, %error, "events a failed turn took weren't put back");
        }
    }

    pub(super) async fn notice(&self, room: RoomId, said: &str) {
        let last = match self.inner.messages.last_said(room).await {
            Ok(last) => last
                .filter(|m| m.author == Author::Assistant)
                .map(|m| m.text),
            Err(error) => {
                tracing::warn!(%room, %error, "the last answer wasn't read");
                None
            }
        };
        if let Err(error) = self.inner.learning.notice(said, last.as_deref()).await {
            tracing::warn!(%room, %error, "a correction wasn't logged");
        }
    }

    pub(super) async fn run(
        self,
        said: Message,
        files: Vec<Attachment>,
        slot: Slot,
        start: Start,
        ticket: TurnTicket,
    ) {
        let room = said.room;
        let kind = slot.kind;
        let timing = Arc::new(TurnTiming::new(room, start.is_event));
        let active_turn = match self.take_turn(room, kind, ticket).await {
            Taken::Turn(turn) if !self.is_draining() => turn,
            Taken::Cancelled => {
                tracing::info!(%room, message = %said.id, "cancelled a queued turn before it started");
                self.mark(&start.marks, None).await;
                return;
            }
            Taken::Turn(_) | Taken::Draining => {
                if start.marks.is_empty() {
                    tracing::warn!(%room, message = %said.id, "shutting down: dropped a turn that had not started");
                } else {
                    tracing::info!(%room, message = %said.id, "shutting down: a turn that had not started is answered after the restart");
                }
                self.settle(&start, Ended::CutOff).await;
                return;
            }
        };
        timing.mark_dequeued();
        let _slot = slot;
        self.answer_turn(said, files, start, active_turn, timing)
            .await;
    }

    pub(super) async fn answer_turn(
        &self,
        said: Message,
        files: Vec<Attachment>,
        start: Start,
        active_turn: ActiveTurn,
        timing: Arc<TurnTiming>,
    ) {
        let room = said.room;
        let kind = active_turn.kind;
        let interrupt = active_turn.interrupt.clone();
        let agent = self
            .live_agent(room, None, start.scope_snapshot.as_deref())
            .await;
        // Background Event: turns must never clobber an active interactive turn's live state.
        let turn_id = if start.is_event && self.is_interactive_active(room) {
            None
        } else {
            Some(self.inner.live.begin_turn_as(
                room,
                crate::convert::timestamp_to_api(self.inner.clock.now()),
                Some(start.doing.clone()),
                Some(&agent),
            ))
        };
        let _active = active_turn;
        let _end = EndOfTurn {
            service: self.clone(),
            room,
            kind,
            turn_id,
        };
        let said_id = said.id;
        let ended = match self
            .answer(
                said,
                files,
                &start,
                kind,
                turn_id,
                interrupt,
                Arc::clone(&timing),
            )
            .await
        {
            Ok((ended, outcome)) => {
                timing.emit(outcome);
                ended
            }
            Err(error) => {
                timing.emit("failed");
                tracing::error!(%room, error = %error_chain(&error), "a turn failed");
                if !start.is_event {
                    self.finish_own_lane(room, said_id, opensecond_agent_turn::TurnOutcome::Failed)
                        .await;
                }
                if let Some(turn_id) = turn_id {
                    self.inner
                        .live
                        .end_turn(room, Some(turn_id), TurnEndReason::Failed, None);
                }
                Ended::Settled
            }
        };
        self.settle(&start, ended).await;
    }

    async fn settle(&self, start: &Start, ended: Ended) {
        let mark = match (ended, start.replay) {
            (Ended::Settled, false) => None,
            (Ended::Settled, true) => Some(TurnMark::Replayed),
            (Ended::CutOff, false) => Some(TurnMark::Interrupted),
            (Ended::CutOff, true) => return,
        };
        self.mark(&start.marks, mark).await;
    }

    pub(super) async fn mark(&self, ids: &[MessageId], mark: Option<TurnMark>) {
        if let Err(error) = self.inner.messages.mark_turns(ids, mark).await {
            tracing::warn!(%error, ?mark, "a turn's mark wasn't kept");
        }
    }

    pub(super) async fn shut_down_by(&self, error: &AssistantError) -> bool {
        if self.is_draining() {
            return true;
        }
        if !error.is_cut_off() {
            return false;
        }
        tokio::time::timeout(CUT_OFF_WAIT, self.inner.draining.cancelled())
            .await
            .is_ok()
    }

    #[expect(
        clippy::too_many_lines,
        reason = "builds room turn identity, scope snapshot, lane, prompt, and plugin context together"
    )]
    async fn build_room_turn(
        &self,
        said: Message,
        history: Vec<Message>,
        files: Vec<Attachment>,
        start: &Start,
        interrupt: CancellationToken,
        timing: &TurnTiming,
    ) -> BuiltTurn {
        let room = said.room;
        let prompt_message_id = said.id;
        let prompt_preview = opensecond_core::message::preview(&start.prompt, 240);
        let (space_id, thread_id, fence_token) = self.execution_scope_for(room).await;
        let scope_snapshot: Option<Arc<crate::services::scopes::ScopeSnapshot>> =
            match &start.scope_snapshot {
                Some(snap) => Some(Arc::clone(snap)),
                None => match self.inner.agent_turns.get() {
                    Some(turns) => turns.scopes().snapshot().await.ok().map(Arc::new),
                    None => None,
                },
            };
        let actor_agent_id = scope_snapshot
            .as_deref()
            .and_then(|snap| snap.primary_agent(room))
            .unwrap_or(opensecond_core::agents::AgentId::MAIN);
        let lane = if thread_id.is_some() {
            opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: room,
                agent_id: actor_agent_id.clone(),
            }
        } else if start.is_event {
            opensecond_core::execution::ExecutionLaneKey::BackgroundEvents {
                room_id: room,
                agent_id: actor_agent_id.clone(),
            }
        } else {
            crate::services::agent_turns::direct_dm_lane(room, actor_agent_id.clone())
        };
        let (base_prompt, is_multi_agent) = self
            .own_prompt(
                room,
                &said,
                &actor_agent_id,
                start,
                scope_snapshot.as_deref(),
            )
            .await;
        let is_guest = if self.inner.agent_turns.get().is_some() {
            scope_snapshot
                .as_deref()
                .is_none_or(|snap| snap.agent_is_guest_in(room, &actor_agent_id))
        } else {
            false
        };
        let identity = ExecutionTokenRegistry::chat_identity(
            actor_agent_id.clone(),
            space_id,
            room,
            thread_id,
            fence_token,
            lane.clone(),
        )
        .with_guest(is_guest);
        let agent_token = match self.inner.tokens.issue_or_reuse_chat(
            identity,
            opensecond_core::execution::EndpointKind::Room,
            None,
            None,
        ) {
            Ok(token) => Some(token),
            Err(error) => {
                tracing::error!(%room, %error, "no agent token for the turn");
                None
            }
        };
        let prompt = self.with_notes(room, base_prompt).await;
        let (prompt, handover_consumed) = self.with_pending_handover(room, prompt).await;
        let (prompt, taken) = if start.from_owner {
            self.with_events(room, prompt).await
        } else {
            (prompt, Vec::new())
        };
        let need_context_input = self.inner.hooks.get().is_some_and(|hooks| {
            hooks.has_before_turn_compact_hooks() || hooks.has_before_turn_context_hooks()
        });
        let (prompt, attributions, fresh_session, hook_timeouts) = if need_context_input {
            let input = self
                .turn_context_input_with_scope(
                    room,
                    prompt_message_id,
                    prompt_preview,
                    Some(&actor_agent_id),
                    scope_snapshot.as_deref(),
                )
                .await;
            let space_memory = if self.inner.agent_turns.get().is_some() {
                scope_snapshot
                    .as_deref()
                    .is_some_and(|snap| snap.agent_space_memory_allowed(room, &actor_agent_id))
            } else {
                true
            };
            let (prompt, fresh) = self.with_compact_gate_input(&input, prompt).await;
            let (prompt, attributions, hook_timeouts) = self
                .with_plugin_context_input_with_stats(&input, prompt, space_memory)
                .await;
            (prompt, attributions, fresh, hook_timeouts)
        } else {
            (prompt, Vec::new(), false, 0)
        };
        timing.mark_hooks_done(hook_timeouts);
        let turn = Turn {
            room,
            said,
            history,
            files,
            stopping: self.inner.stopping.child_token(),
            prompt,
            from_owner: start.from_owner,
            allow_no_reply: !start.from_owner || is_multi_agent,
            is_event: start.is_event,
            interrupt,
            agent_token,
            fresh_session,
            is_guest,
            lane,
            scope_snapshot,
        };
        BuiltTurn {
            turn,
            taken,
            actor_agent_id,
            attributions,
            handover_consumed,
        }
    }

    async fn with_pending_handover(&self, room: RoomId, prompt: String) -> (String, bool) {
        let Ok((pending, note)) = self.inner.rooms.handover(room).await else {
            return (prompt, false);
        };
        if !pending {
            return (prompt, false);
        }
        let handover_line = match note.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(note) => {
                format!("[Handover] This thread was just moved to a new device. {note}")
            }
            None => "[Handover] This thread was just moved to a new device. Continue seamlessly from the conversation history.".to_owned(),
        };
        (format!("{handover_line}\n\n{prompt}"), true)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "runs a single room turn with its queue kind, live turn id, interrupt token, and passive timing tracker"
    )]
    async fn answer(
        &self,
        said: Message,
        files: Vec<Attachment>,
        start: &Start,
        kind: TurnQueueKind,
        turn_id: Option<u64>,
        interrupt: CancellationToken,
        timing: Arc<TurnTiming>,
    ) -> Result<(Ended, &'static str), TalkError> {
        let room = said.room;
        let history = self
            .inner
            .messages
            .page(
                room,
                HistoryQuery {
                    before: Some(MessageId::new(said.id.get() + 1)),
                    after: None,
                },
            )
            .await?;
        {
            let mut turns = self.turns();
            let turn = turns.entry((room, kind)).or_default();
            turn.started = Some(TurnStart {
                by_owner: start.from_owner,
                message: said.id,
            });
            turn.verified_sender.clone_from(&start.verified_sender);
        }
        let prompt_message_id = said.id;
        if interrupt.is_cancelled() {
            if let Some(turn_id) = turn_id {
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::Stopped, None);
            }
            self.emit_after_turn(
                room,
                prompt_message_id,
                None,
                opensecond_plugin_sdk::TurnOutcome::Stopped,
                None,
                0,
            );
            return Ok((Ended::Settled, "stopped"));
        }
        let built = self
            .build_room_turn(said, history, files, start, interrupt, &timing)
            .await;
        let interrupt_token = built.turn.interrupt.clone();
        let assistant = Arc::clone(&self.inner.assistant);
        let sink = if turn_id.is_some() {
            self.sink(room)
        } else {
            self.detached_sink(room)
        }
        .with_timing(timing);
        let turn_sink = sink.clone();
        let pre_turn_hut = self.turn_hut_target(room).await;
        let turn = built.turn;
        let actor_agent_id = built.actor_agent_id;
        let answered = self
            .inner
            .tracker
            .spawn(async move { assistant.respond(turn, turn_sink).await })
            .await;
        if !matches!(answered, Ok(Ok(_))) {
            self.put_back(room, &built.taken).await;
        } else if built.handover_consumed
            && let Err(error) = self.inner.rooms.set_handover(room, false, None).await
        {
            tracing::warn!(%room, %error, "failed to clear room handover flag");
        }
        self.finish_answer(
            room,
            kind,
            turn_id,
            start,
            &sink,
            pre_turn_hut,
            prompt_message_id,
            actor_agent_id,
            built.attributions,
            interrupt_token.is_cancelled(),
            answered,
        )
        .await
    }

    pub(super) async fn execution_scope_for(
        &self,
        room: RoomId,
    ) -> (opensecond_core::SpaceId, Option<RoomId>, u64) {
        let space_id = self
            .inner
            .rooms
            .space_of(room)
            .await
            .ok()
            .flatten()
            .unwrap_or(opensecond_core::SpaceId::PERSONAL);
        let fence_opt = self.inner.rooms.fence_token_of(room).await.ok().flatten();
        let thread_id = fence_opt.map(|_| room);
        let fence_token = fence_opt.unwrap_or(1);
        (space_id, thread_id, fence_token)
    }

    pub(super) async fn turn_context_input_with_scope(
        &self,
        room: RoomId,
        message_id: MessageId,
        prompt_preview: String,
        actor: Option<&opensecond_core::agents::AgentId>,
        scope_snapshot: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> opensecond_plugin_sdk::TurnContextInput {
        let room_row = self.inner.rooms.get(room).await.ok().flatten();
        let (readable_scope, has_guests_in_room) = if self.inner.agent_turns.get().is_some() {
            let principal = actor.unwrap_or(&opensecond_core::agents::AgentId::MAIN);
            match scope_snapshot {
                Some(snap) => (
                    snap.readable_scope(room, principal),
                    snap.room_has_guests(room),
                ),
                None => (opensecond_core::memory::recall::ReadableScope::Denied, true),
            }
        } else {
            (
                opensecond_core::memory::recall::ReadableScope::Space {
                    space: opensecond_core::SpaceId::PERSONAL,
                    room_cutoff: None,
                },
                false,
            )
        };
        opensecond_plugin_sdk::TurnContextInput {
            room,
            message_id,
            prompt_preview,
            active_task_id: room_row.as_ref().and_then(|room_row| room_row.task),
            project: room_row.and_then(|room_row| room_row.project),
            remaining_token_budget: 2_000,
            actor_agent_id: actor.cloned(),
            readable_scope,
            has_guests_in_room,
        }
    }

    async fn with_compact_gate_input(
        &self,
        input: &opensecond_plugin_sdk::TurnContextInput,
        prompt: String,
    ) -> (String, bool) {
        let Some(hooks) = self.inner.hooks.get() else {
            return (prompt, false);
        };
        if !hooks.has_before_turn_compact_hooks() {
            return (prompt, false);
        }
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return (prompt, false);
        }
        match hooks.before_turn_compact(input).await {
            opensecond_plugin_sdk::SessionCompactAction::FreshSession { checkpoint }
                if !checkpoint.trim().is_empty() =>
            {
                let seeded = format!(
                    "(Fresh session started from a compiled context checkpoint:)\n{checkpoint}\n\n{prompt}"
                );
                (seeded, true)
            }
            opensecond_plugin_sdk::SessionCompactAction::Keep
            | opensecond_plugin_sdk::SessionCompactAction::FreshSession { .. } => (prompt, false),
        }
    }

    pub(super) async fn with_plugin_context_input(
        &self,
        input: &opensecond_plugin_sdk::TurnContextInput,
        prompt: String,
        space_memory_allowed: bool,
    ) -> (String, Vec<opensecond_api::chat::MemoryAttribution>) {
        let (prompt, attributions, _) = self
            .with_plugin_context_input_with_stats(input, prompt, space_memory_allowed)
            .await;
        (prompt, attributions)
    }

    async fn with_plugin_context_input_with_stats(
        &self,
        input: &opensecond_plugin_sdk::TurnContextInput,
        prompt: String,
        space_memory_allowed: bool,
    ) -> (String, Vec<opensecond_api::chat::MemoryAttribution>, u32) {
        let Some(hooks) = self.inner.hooks.get() else {
            return (prompt, Vec::new(), 0);
        };
        if !hooks.has_before_turn_context_hooks() {
            return (prompt, Vec::new(), 0);
        }
        if input.has_guests_in_room
            || input.readable_scope.is_denied()
            || input.readable_scope.is_guest()
        {
            return (prompt, Vec::new(), 0);
        }
        let (mut frames, attributions, timed_out) = hooks
            .before_turn_context_with_attributions_and_stats(input, space_memory_allowed)
            .await;
        if !space_memory_allowed {
            frames
                .retain(|frame| frame.source_plugin != opensecond_plugin_memory::MEMORY_PLUGIN_ID);
        }
        let plugin_context = crate::plugins::format_context_frames(&frames);
        let prompt = if plugin_context.is_empty() {
            prompt
        } else if prompt.starts_with("Event:") {
            format!("{prompt}\n\n{plugin_context}")
        } else {
            format!("{plugin_context}\n\n{prompt}")
        };
        (prompt, attributions, timed_out)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "settles reply, trace, live turn end state, and post-turn plugin hook across all outcomes"
    )]
    async fn finish_answer(
        &self,
        room: RoomId,
        kind: TurnQueueKind,
        turn_id: Option<u64>,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        prompt_message_id: MessageId,
        reply_agent_id: opensecond_core::agents::AgentId,
        attributions: Vec<opensecond_api::chat::MemoryAttribution>,
        interrupted: bool,
        answered: Result<Result<Option<String>, AssistantError>, tokio::task::JoinError>,
    ) -> Result<(Ended, &'static str), TalkError> {
        let reply = match self.reply_of(room, turn_id, interrupted, answered).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(ended)) => {
                let (outcome, turn_outcome, timing_outcome) = if matches!(ended, Ended::CutOff) {
                    (
                        opensecond_plugin_sdk::TurnOutcome::Stopped,
                        opensecond_agent_turn::TurnOutcome::Interrupted,
                        "cut_off",
                    )
                } else if interrupted {
                    (
                        opensecond_plugin_sdk::TurnOutcome::Stopped,
                        opensecond_agent_turn::TurnOutcome::Interrupted,
                        "stopped",
                    )
                } else {
                    (
                        opensecond_plugin_sdk::TurnOutcome::Failed,
                        opensecond_agent_turn::TurnOutcome::Failed,
                        "failed",
                    )
                };
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    outcome,
                    None,
                    count_trace_tools(sink.take_trace().as_ref()),
                );
                if !start.is_event {
                    self.finish_own_lane(room, prompt_message_id, turn_outcome)
                        .await;
                }
                return Ok((ended, timing_outcome));
            }
            Err(error) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    opensecond_plugin_sdk::TurnOutcome::Failed,
                    None,
                    count_trace_tools(sink.take_trace().as_ref()),
                );
                if !start.is_event {
                    self.finish_own_lane(
                        room,
                        prompt_message_id,
                        opensecond_agent_turn::TurnOutcome::Failed,
                    )
                    .await;
                }
                return Err(error);
            }
        };
        let (sent, mut replies, blocks) = {
            let mut turns = self.turns();
            let entry = turns.entry((room, kind)).or_default();
            (
                std::mem::take(&mut entry.outbox),
                std::mem::take(&mut entry.replies),
                std::mem::take(&mut entry.blocks),
            )
        };
        let quiet = opensecond_core::agents::turn_taking::is_no_reply(&reply);
        if quiet {
            replies.clear();
        }
        self.settle_reply_or_silence(
            room,
            turn_id,
            start,
            sink,
            pre_turn_hut,
            prompt_message_id,
            reply_agent_id,
            attributions,
            interrupted,
            if quiet { String::new() } else { reply },
            quiet,
            Outgoing {
                sent,
                replies,
                blocks,
            },
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "commits reply or records empty/stopped turn completion and notifies after_turn"
    )]
    async fn settle_reply_or_silence(
        &self,
        room: RoomId,
        turn_id: Option<u64>,
        start: &Start,
        sink: &LiveSink,
        pre_turn_hut: Option<String>,
        prompt_message_id: MessageId,
        reply_agent_id: opensecond_core::agents::AgentId,
        attributions: Vec<opensecond_api::chat::MemoryAttribution>,
        interrupted: bool,
        text: String,
        quiet: bool,
        outgoing: Outgoing,
    ) -> Result<(Ended, &'static str), TalkError> {
        if quiet && outgoing.is_empty() {
            if let Some(turn_id) = turn_id {
                self.inner
                    .live
                    .end_turn(room, Some(turn_id), TurnEndReason::NoReply, None);
            }
            let tools = count_trace_tools(sink.take_trace().as_ref());
            self.emit_after_turn(
                room,
                prompt_message_id,
                None,
                opensecond_plugin_sdk::TurnOutcome::NoReply,
                None,
                tools,
            );
            self.inner.activity.note(QUIET_TURN_LINE).await?;
            if !start.is_event {
                self.finish_own_lane(
                    room,
                    prompt_message_id,
                    opensecond_agent_turn::TurnOutcome::NoReply,
                )
                .await;
            }
            return Ok((Ended::Settled, "no_reply"));
        }
        if text.is_empty() && outgoing.is_empty() {
            let (reason, outcome, turn_outcome, timing_outcome) = if interrupted {
                (
                    TurnEndReason::Stopped,
                    opensecond_plugin_sdk::TurnOutcome::Stopped,
                    opensecond_agent_turn::TurnOutcome::Interrupted,
                    "stopped",
                )
            } else {
                (
                    TurnEndReason::NoReply,
                    opensecond_plugin_sdk::TurnOutcome::NoReply,
                    opensecond_agent_turn::TurnOutcome::NoReply,
                    "no_reply",
                )
            };
            if let Some(turn_id) = turn_id {
                self.inner.live.end_turn(room, Some(turn_id), reason, None);
            }
            let tools = count_trace_tools(sink.take_trace().as_ref());
            self.emit_after_turn(room, prompt_message_id, None, outcome, None, tools);
            self.inner
                .activity
                .note("Turn ended without a reply")
                .await?;
            if !start.is_event {
                self.finish_own_lane(room, prompt_message_id, turn_outcome)
                    .await;
            }
            return Ok((Ended::Settled, timing_outcome));
        }
        let reply_preview =
            (!text.is_empty()).then(|| opensecond_core::message::preview(&text, 240));
        match self
            .commit_reply(
                room,
                turn_id,
                prompt_message_id,
                reply_agent_id,
                start,
                sink,
                pre_turn_hut,
                text,
                outgoing,
                attributions,
            )
            .await
        {
            Ok((reply_message_id, tool_count)) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    Some(reply_message_id),
                    opensecond_plugin_sdk::TurnOutcome::Replied,
                    reply_preview,
                    tool_count,
                );
                if !start.is_event {
                    self.finish_own_lane(
                        room,
                        prompt_message_id,
                        opensecond_agent_turn::TurnOutcome::Replied,
                    )
                    .await;
                }
                self.route_own_reply(room, prompt_message_id, reply_message_id);
                Ok((Ended::Settled, "replied"))
            }
            Err(error) => {
                self.emit_after_turn(
                    room,
                    prompt_message_id,
                    None,
                    opensecond_plugin_sdk::TurnOutcome::Failed,
                    None,
                    0,
                );
                if !start.is_event {
                    self.finish_own_lane(
                        room,
                        prompt_message_id,
                        opensecond_agent_turn::TurnOutcome::Failed,
                    )
                    .await;
                }
                Err(error)
            }
        }
    }

    pub(super) fn emit_after_turn(
        &self,
        room: RoomId,
        prompt_message_id: MessageId,
        reply_message_id: Option<MessageId>,
        outcome: opensecond_plugin_sdk::TurnOutcome,
        reply_preview: Option<String>,
        tool_count: u32,
    ) {
        if let Some(browser) = self.inner.browser.get() {
            browser.release_room(room);
        }
        let usage = self
            .inner
            .turn_usage
            .get()
            .and_then(|context| context.take_turn(room));
        let Some(hooks) = self.inner.hooks.get() else {
            return;
        };
        hooks.after_turn(opensecond_plugin_sdk::TurnCompletedEvent {
            room,
            prompt_message_id,
            reply_message_id,
            outcome,
            reply_preview,
            tool_count,
            completed_at: self.inner.clock.now(),
            usage,
            author_is_guest: false,
        });
    }

    async fn turn_hut_target(&self, room: RoomId) -> Option<String> {
        let targets = self.inner.targets.get()?;
        if targets.is_server_once(room) {
            return None;
        }
        match targets.resolve_for(room).await {
            Ok(opensecond_core::room_target::ResolvedTarget::Hut { pinned, .. }) => {
                Some(pinned.machine)
            }
            Ok(opensecond_core::room_target::ResolvedTarget::Server) => None,
            Err(error) => {
                tracing::warn!(%room, %error, "could not resolve room target for reply files");
                None
            }
        }
    }

    pub(super) async fn offline_hut(&self, room: RoomId) -> Result<bool, DbError> {
        let Some(targets) = self.inner.targets.get() else {
            return Ok(false);
        };
        if targets.is_server_once(room) {
            return Ok(false);
        }
        Ok(targets.resolve_for(room).await?.is_offline_hut())
    }
}
