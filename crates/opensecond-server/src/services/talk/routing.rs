//! Multi-agent turn routing, lane turns, reply hops, and unread slice prompts (ADR 0045).

use std::collections::BTreeMap;
use std::sync::Arc;

use opensecond_api::live::TurnEndReason;
use opensecond_api::talk::BusySendMode;
use opensecond_core::message::{Author, Message, NewMessage, ReplyQuote};
use opensecond_core::upload::StoredFile;
use opensecond_core::{MessageId, RoomId};
use tokio_util::sync::CancellationToken;

use super::quotes::error_chain;
use super::types::{LiveSink, READING, Said, TalkError, Turn};
use super::{OwnRouting, Slot, Start, TalkService, TurnQueueKind};
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::uploads::Attachment;

impl TalkService {
    /// Routes `said` between the room's Agents (ADR 0045), then starts the room's own turn when
    /// its own Agent answers it, and the other Agents' turns.
    #[expect(
        clippy::too_many_arguments,
        reason = "the stored message with its quotes, files and turn ticket, as the turn needs"
    )]
    pub(super) async fn route_and_start(
        &self,
        room: RoomId,
        said: Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        files: Vec<Attachment>,
        stored_files: &[StoredFile],
        slot: Slot,
        mode: BusySendMode,
        mark_seen: bool,
    ) -> Result<Said, TalkError> {
        if let Some(issues) = self.inner.issues.get() {
            match issues.is_issues_room(room).await {
                Ok(true) => {
                    drop(slot);
                    self.mark(&[said.id], None).await;
                    self.push_chat_message(
                        room,
                        None,
                        &said,
                        resolved_quotes,
                        stored_files,
                        Vec::new(),
                        None,
                    )
                    .await;
                    if mark_seen {
                        self.mark_seen_and_publish_room(room).await;
                    }
                    if let Err(error) = Box::pin(issues.handle_channel_message(room, &said)).await {
                        tracing::warn!(%room, message = %said.id, %error, "# issues reply failed");
                    }
                    return Ok(Said::Posted(said));
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%room, %error, "could not check # issues room");
                }
            }
        }
        let mut routed = self.route(room, &said).await;
        if !routed.own_answers {
            drop(slot);
            self.post_for_others(
                room,
                &said,
                resolved_quotes,
                stored_files,
                routed,
                mark_seen,
            )
            .await;
            return Ok(Said::Posted(said));
        }
        let own_slice = routed.own_slice.take();
        let scope_snapshot = routed.scope_snapshot.take();
        self.start_user_turn(
            room,
            &said,
            resolved_quotes,
            files,
            stored_files,
            slot,
            mode,
            own_slice,
            scope_snapshot,
            mark_seen,
        )
        .await;
        self.after_routing(room, &said, routed);
        Ok(Said::Posted(said))
    }

    async fn post_for_others(
        &self,
        room: RoomId,
        said: &Message,
        resolved_quotes: &[(Message, ReplyQuote)],
        stored_files: &[StoredFile],
        routed: crate::services::agent_turns::Routed,
        mark_seen: bool,
    ) {
        self.mark(&[said.id], None).await;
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
        self.after_routing(room, said, routed);
    }

    /// Pushes an agent-posted room message to live clients and runs multi-agent turn routing.
    pub async fn dispatch_agent_post(&self, room: RoomId, said: &Message) -> bool {
        self.push_chat_message(room, None, said, &[], &[], Vec::new(), None)
            .await;
        let mut routed = self.route(room, said).await;
        let own = routed.own_answers;
        if routed.own_answers {
            let own_slice = routed.own_slice.take();
            let scope_snapshot = routed.scope_snapshot.take();
            self.wake_own(room, said, own_slice, scope_snapshot);
        }
        self.after_routing(room, said, routed);
        own
    }

    pub(super) async fn route(
        &self,
        room: RoomId,
        said: &Message,
    ) -> crate::services::agent_turns::Routed {
        let Some(turns) = self.inner.agent_turns.get() else {
            return crate::services::agent_turns::Routed::own_only();
        };
        match turns.route(room, said).await {
            Ok(routed) => routed,
            Err(error) => {
                tracing::warn!(%room, message = %said.id, %error, "the Agents' turns weren't routed");
                crate::services::agent_turns::Routed::own_only()
            }
        }
    }

    pub(super) fn after_routing(
        &self,
        room: RoomId,
        said: &Message,
        routed: crate::services::agent_turns::Routed,
    ) {
        let lines: Vec<String> = routed
            .asks
            .iter()
            .cloned()
            .chain(
                routed
                    .pause_line
                    .then(|| opensecond_agent_turn::AGENTS_PAUSED_LINE.to_owned()),
            )
            .collect();
        if lines.is_empty() && routed.starts.is_empty() && routed.listening.is_empty() {
            return;
        }
        let had_own = routed.own_answers;
        let had_starts = !routed.starts.is_empty();
        let service = self.clone();
        let said = said.clone();
        self.inner.tracker.spawn(async move {
            for line in lines {
                service.note_line(room, line).await;
            }
            for (idx, start) in routed.starts.into_iter().enumerate() {
                service.spawn_lane_turn(start, !had_own && idx == 0);
            }
            if routed.listening.is_empty() {
                return;
            }
            let Some(turns) = service.inner.agent_turns.get() else {
                return;
            };
            match turns.listen(room, &said, &routed.listening).await {
                Ok(starts) => {
                    for (idx, start) in starts.into_iter().enumerate() {
                        service.spawn_lane_turn(start, !had_own && !had_starts && idx == 0);
                    }
                }
                Err(error) => tracing::warn!(%room, %error, "the listening Agents weren't routed"),
            }
        });
    }

    async fn note_line(&self, room: RoomId, text: String) {
        match self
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
            .await
        {
            Ok(line) => {
                self.push_chat_message(room, None, &line, &[], &[], Vec::new(), None)
                    .await;
            }
            Err(error) => tracing::warn!(%room, %error, "a line for the Agents wasn't written"),
        }
    }

    fn spawn_lane_turn(
        &self,
        start: crate::services::agent_turns::LaneStart,
        run_plugin_context: bool,
    ) {
        let service = self.clone();
        self.inner
            .tracker
            .spawn(async move { service.lane_turn(start, run_plugin_context).await });
    }

    async fn build_lane_turn(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
        run_plugin_context: bool,
    ) -> (Turn, bool, Vec<opensecond_api::chat::MemoryAttribution>) {
        let room = start.room;
        let scope_snapshot = turns.scopes().snapshot().await.ok().map(Arc::new);
        let prompt = self
            .lane_prompt(turns, start, scope_snapshot.as_deref())
            .await;
        let is_guest = scope_snapshot
            .as_deref()
            .is_none_or(|snap| snap.agent_is_guest_in(room, &start.agent));
        let (prompt, attributions) = if run_plugin_context && !is_guest {
            let input = self
                .turn_context_input_with_scope(
                    room,
                    start.trigger.id,
                    start.trigger.text.clone(),
                    Some(&start.agent),
                    scope_snapshot.as_deref(),
                )
                .await;
            let space_memory = scope_snapshot
                .as_deref()
                .is_some_and(|snap| snap.agent_space_memory_allowed(room, &start.agent));
            self.with_plugin_context_input(&input, prompt, space_memory)
                .await
        } else {
            (prompt, Vec::new())
        };
        let (space_id, thread_id, fence_token) = self.execution_scope_for(room).await;
        let lane_identity = ExecutionTokenRegistry::chat_identity(
            start.agent.clone(),
            space_id,
            room,
            thread_id,
            fence_token,
            start.lane.clone(),
        )
        .with_guest(is_guest);
        let agent_token = self
            .inner
            .tokens
            .issue_or_reuse_chat(
                lane_identity,
                opensecond_core::execution::EndpointKind::Room,
                None,
                None,
            )
            .ok();
        let turn = Turn {
            room,
            said: start.trigger.clone(),
            history: Vec::new(),
            files: Vec::new(),
            stopping: self.inner.stopping.child_token(),
            prompt,
            from_owner: start.trigger.author == Author::User,
            allow_no_reply: true,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token,
            fresh_session: false,
            is_guest,
            lane: start.lane.clone(),
            scope_snapshot,
        };
        (turn, is_guest, attributions)
    }

    async fn lane_turn(
        &self,
        start: crate::services::agent_turns::LaneStart,
        run_plugin_context: bool,
    ) {
        use opensecond_agent_turn::TurnOutcome;

        let Some(turns) = self.inner.agent_turns.get().cloned() else {
            return;
        };
        let room = start.room;
        let (turn, is_guest, attributions) = self
            .build_lane_turn(&turns, &start, run_plugin_context)
            .await;
        let _cancel_guard =
            self.register_lane_cancel(room, start.agent.clone(), turn.interrupt.clone());
        let agent = self
            .live_agent(room, Some(&start.agent), turn.scope_snapshot.as_deref())
            .await;
        let lane_turn = self.inner.live.begin_lane_turn(
            room,
            &agent,
            crate::convert::timestamp_to_api(self.inner.clock.now()),
            Some(READING.to_owned()),
        );
        let sink = LiveSink::new(self.inner.live.clone(), room)
            .on_lane(agent.id.clone())
            .with_private(self.inner.private.clone());
        let assistant = Arc::clone(&self.inner.assistant);
        let answered = self
            .inner
            .tracker
            .spawn(async move { assistant.respond(turn, sink).await })
            .await;
        let (outcome, replied, reply_meta) = self
            .settle_lane_answer(&turns, &start, lane_turn, &attributions, answered)
            .await;
        let reason = match outcome {
            TurnOutcome::Replied => TurnEndReason::Replied,
            TurnOutcome::NoReply => TurnEndReason::NoReply,
            TurnOutcome::Interrupted => TurnEndReason::Stopped,
            TurnOutcome::Failed => TurnEndReason::Failed,
        };
        self.inner
            .live
            .end_lane_turn(room, &agent.id, lane_turn, reason, replied);
        if run_plugin_context && !is_guest {
            self.emit_lane_after_turn(room, start.trigger.id, reply_meta, outcome);
        }
        match turns.finish(&start.key, outcome).await {
            Ok(next) => next
                .into_iter()
                .for_each(|next| self.spawn_lane_turn(next, false)),
            Err(error) => tracing::warn!(%room, %error, "an Agent's lane wasn't freed"),
        }
    }

    async fn settle_lane_answer(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
        lane_turn: u64,
        attributions: &[opensecond_api::chat::MemoryAttribution],
        answered: Result<
            Result<Option<String>, super::types::AssistantError>,
            tokio::task::JoinError,
        >,
    ) -> (
        opensecond_agent_turn::TurnOutcome,
        Option<opensecond_api::ids::MessageId>,
        Option<(MessageId, String)>,
    ) {
        use opensecond_agent_turn::TurnOutcome;

        match answered {
            Ok(Ok(Some(text)))
                if !text.trim().is_empty()
                    && !opensecond_core::agents::turn_taking::is_no_reply(&text) =>
            {
                match self
                    .commit_lane_reply(turns, start, lane_turn, text.trim(), attributions)
                    .await
                {
                    Ok(reply) => (
                        TurnOutcome::Replied,
                        Some(crate::convert::message_to_api(reply)),
                        Some((reply, opensecond_core::message::preview(text.trim(), 240))),
                    ),
                    Err(error) => {
                        tracing::warn!(room = %start.room, agent = %start.agent, %error, "an Agent's reply wasn't kept");
                        (TurnOutcome::Failed, None, None)
                    }
                }
            }
            Ok(Ok(_)) => (TurnOutcome::NoReply, None, None),
            Ok(Err(error)) if error.is_cut_off() => (TurnOutcome::Interrupted, None, None),
            Ok(Err(error)) => {
                tracing::warn!(room = %start.room, agent = %start.agent, error = %error_chain(&error), "an Agent's turn failed");
                (TurnOutcome::Failed, None, None)
            }
            Err(_) => (TurnOutcome::Failed, None, None),
        }
    }

    fn emit_lane_after_turn(
        &self,
        room: RoomId,
        prompt_message_id: MessageId,
        reply: Option<(MessageId, String)>,
        outcome: opensecond_agent_turn::TurnOutcome,
    ) {
        let plugin_outcome = match outcome {
            opensecond_agent_turn::TurnOutcome::Replied => {
                opensecond_plugin_sdk::TurnOutcome::Replied
            }
            opensecond_agent_turn::TurnOutcome::NoReply => {
                opensecond_plugin_sdk::TurnOutcome::NoReply
            }
            opensecond_agent_turn::TurnOutcome::Interrupted => {
                opensecond_plugin_sdk::TurnOutcome::Stopped
            }
            opensecond_agent_turn::TurnOutcome::Failed => {
                opensecond_plugin_sdk::TurnOutcome::Failed
            }
        };
        let (reply_id, reply_preview) = match reply {
            Some((id, preview)) => (Some(id), (!preview.is_empty()).then_some(preview)),
            None => (None, None),
        };
        self.emit_after_turn(
            room,
            prompt_message_id,
            reply_id,
            plugin_outcome,
            reply_preview,
            0,
        );
    }

    async fn lane_prompt(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
        scope_snapshot: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> String {
        let names: BTreeMap<_, _> = self
            .inner
            .agents
            .list()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        let ids: Vec<MessageId> = start.slice.iter().map(|m| m.id).collect();
        let hops = turns.scopes().store().hops(&ids).await.unwrap_or_default();
        let name = match self.inner.rooms.get(start.room).await {
            Ok(Some(room)) => room.name,
            _ => String::from("this conversation"),
        };
        let slice = crate::services::agent_turns::slice_prompt(start, &name, &names, &hops);
        let channel_ctx = match scope_snapshot {
            Some(snap) => {
                turns.channel_context_from_snapshot(snap, start.room, &start.agent, &name)
            }
            None => turns
                .channel_context(start.room, &start.agent, &name)
                .await
                .ok()
                .flatten(),
        };
        match channel_ctx {
            Some(ctx) => format!("{ctx}\n\n{slice}"),
            None => slice,
        }
    }

    async fn commit_lane_reply(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        start: &crate::services::agent_turns::LaneStart,
        lane_turn: u64,
        text: &str,
        attributions: &[opensecond_api::chat::MemoryAttribution],
    ) -> Result<MessageId, TalkError> {
        let room = start.room;
        let masked = opensecond_core::guard::key_mask::mask(text, &[], None);
        let reply = self
            .inner
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: masked,
                    reply_to: None,
                },
                Some(&start.agent),
                start.reply_hop,
                None,
                self.inner.clock.now(),
            )
            .await?;
        if !attributions.is_empty()
            && let Ok(json) = serde_json::to_string(attributions)
            && let Err(error) = self
                .inner
                .messages
                .set_recalled_from(reply.id, Some(&json))
                .await
        {
            tracing::warn!(%room, id = %reply.id, %error, "failed to persist lane memory attributions");
        }
        turns
            .record_hop(reply.id, &start.agent, start.reply_hop)
            .await?;
        self.push_committed_reply_message(
            room,
            Some(lane_turn),
            &reply,
            &[],
            Vec::new(),
            None,
            Vec::new(),
            Vec::new(),
            attributions.to_vec(),
            false,
        )
        .await;
        let mut routed = self.route(room, &reply).await;
        if routed.own_answers {
            let own_slice = routed.own_slice.take();
            let scope_snapshot = routed.scope_snapshot.take();
            self.wake_own(room, &reply, own_slice, scope_snapshot);
        }
        self.after_routing(room, &reply, routed);
        Ok(reply.id)
    }

    pub(super) async fn live_agent(
        &self,
        room: RoomId,
        lane: Option<&opensecond_core::agents::AgentId>,
        scope_snapshot: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> crate::services::live::LiveAgent {
        let id = match lane {
            Some(agent) => agent.clone(),
            None => match scope_snapshot {
                Some(snap) => snap
                    .primary_agent(room)
                    .unwrap_or(opensecond_core::agents::AgentId::MAIN),
                None => match self.inner.agent_turns.get() {
                    Some(turns) => turns.scopes().snapshot().await.map_or(
                        opensecond_core::agents::AgentId::MAIN,
                        |snapshot| {
                            snapshot
                                .primary_agent(room)
                                .unwrap_or(opensecond_core::agents::AgentId::MAIN)
                        },
                    ),
                    None => opensecond_core::agents::AgentId::MAIN,
                },
            },
        };
        let name = match scope_snapshot.and_then(|snap| snap.agents.get(&id)) {
            Some(agent) => Some(agent.name.clone()),
            None => match self.inner.agents.get(&id).await {
                Ok(Some(agent)) => Some(agent.name),
                _ => None,
            },
        };
        crate::services::live::LiveAgent::new(id.as_str(), name)
    }

    fn wake_own(
        &self,
        room: RoomId,
        message: &Message,
        own_slice: Option<crate::services::agent_turns::OwnSlice>,
        scope_snapshot: Option<Arc<crate::services::scopes::ScopeSnapshot>>,
    ) {
        if self.is_draining() {
            return;
        }
        let Ok(slot) = self.reserve(room, TurnQueueKind::Interactive) else {
            return;
        };
        let start = Start {
            prompt: format!(
                "Another agent in this conversation mentioned you:\n{}\n\nAnswer it here if it \
                 needs you; otherwise answer NO_REPLY.",
                message.text
            ),
            from_owner: false,
            is_event: false,
            doing: READING.to_owned(),
            marks: Vec::new(),
            replay: false,
            verified_sender: None,
            own_routing: OwnRouting::Routed(own_slice),
            scope_snapshot,
        };
        let ticket = self.enqueue_system(room, TurnQueueKind::Interactive);
        let turn = self.clone();
        let message = message.clone();
        self.inner
            .tracker
            .spawn(async move { turn.run(message, Vec::new(), slot, start, ticket).await });
    }

    pub(super) async fn finish_own_lane(
        &self,
        room: RoomId,
        trigger: MessageId,
        outcome: opensecond_agent_turn::TurnOutcome,
    ) {
        let Some(turns) = self.inner.agent_turns.get() else {
            return;
        };
        if let Err(error) = turns.finish_own(room, trigger, outcome).await {
            tracing::warn!(%room, %error, "the room's own lane wasn't freed");
        }
    }

    pub(super) fn route_own_reply(&self, room: RoomId, trigger: MessageId, reply: MessageId) {
        let Some(turns) = self.inner.agent_turns.get().cloned() else {
            return;
        };
        let service = self.clone();
        self.inner.tracker.spawn(async move {
            let hop = turns.reply_hop(trigger).await.unwrap_or(1);
            if hop > 1 {
                let own = turns.scopes().snapshot().await.map_or(
                    opensecond_core::agents::AgentId::MAIN,
                    |snapshot| {
                        snapshot
                            .primary_agent(room)
                            .unwrap_or(opensecond_core::agents::AgentId::MAIN)
                    },
                );
                if let Err(error) = turns.record_hop(reply, &own, hop).await {
                    tracing::warn!(%room, %error, "a reply's hop wasn't kept");
                }
            }
            let Ok(Some(message)) = service.inner.messages.get(reply).await else {
                return;
            };
            let routed = service.route(room, &message).await;
            service.after_routing(room, &message, routed);
        });
    }

    pub(super) async fn own_prompt(
        &self,
        room: RoomId,
        said: &Message,
        actor_agent_id: &opensecond_core::agents::AgentId,
        start: &Start,
        scope_snapshot: Option<&crate::services::scopes::ScopeSnapshot>,
    ) -> (String, bool) {
        let Some(turns) = self.inner.agent_turns.get() else {
            return (start.prompt.clone(), false);
        };
        let room_name = match self.inner.rooms.get(room).await {
            Ok(Some(found)) => found.name,
            _ => String::from("this conversation"),
        };
        let channel_ctx = match scope_snapshot {
            Some(snap) => {
                turns.channel_context_from_snapshot(snap, room, actor_agent_id, &room_name)
            }
            None => turns
                .channel_context(room, actor_agent_id, &room_name)
                .await
                .ok()
                .flatten(),
        };
        let Some(channel_ctx) = channel_ctx else {
            return (start.prompt.clone(), false);
        };
        let own_slice = match &start.own_routing {
            OwnRouting::Routed(Some(slice)) => Some(slice.clone()),
            OwnRouting::Routed(None) => turns.resume_own(room, said).await.ok().flatten(),
            OwnRouting::Unrouted => None,
        };
        let mut parts = vec![channel_ctx];
        if start.from_owner {
            if let Some(slice) = own_slice.as_ref()
                && (slice.elided.is_some() || slice.slice.iter().any(|m| m.id != said.id))
            {
                let (names, hops) = self.slice_meta(turns, &slice.slice).await;
                if let Some(earlier) = crate::services::agent_turns::earlier_slice_prompt(
                    slice, said.id, &room_name, &names, &hops,
                ) {
                    parts.push(earlier);
                }
            }
            parts.push(start.prompt.clone());
        } else if matches!(start.own_routing, OwnRouting::Routed(_)) {
            if let Some(slice) = own_slice.as_ref() {
                let (names, hops) = self.slice_meta(turns, &slice.slice).await;
                parts.push(crate::services::agent_turns::own_unread_slice_prompt(
                    slice, &room_name, &names, &hops,
                ));
            } else {
                parts.push(start.prompt.clone());
            }
        } else {
            parts.push(start.prompt.clone());
        }
        (parts.join("\n\n"), true)
    }

    async fn slice_meta(
        &self,
        turns: &crate::services::agent_turns::AgentTurns,
        slice: &[Message],
    ) -> (
        BTreeMap<opensecond_core::agents::AgentId, String>,
        BTreeMap<MessageId, (opensecond_core::agents::AgentId, u32)>,
    ) {
        let names: BTreeMap<_, _> = self
            .inner
            .agents
            .list()
            .await
            .unwrap_or_default()
            .into_iter()
            .map(|agent| (agent.id, agent.name))
            .collect();
        let ids: Vec<MessageId> = slice.iter().map(|m| m.id).collect();
        let hops = turns.scopes().store().hops(&ids).await.unwrap_or_default();
        (names, hops)
    }
}
