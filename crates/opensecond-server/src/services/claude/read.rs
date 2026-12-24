//! Reading a turn's stream output, recording context usage, and classifying turn endings.

use std::collections::BTreeMap;

use opensecond_core::RoomId;
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::failover::{LimitHit, says_not_logged_in, says_out_of_usage};
use opensecond_db::DbError;

use super::ClaudeAssistant;
use super::activity::{show, tool_output_tokens};
use super::stream::{self, ClaudeStepUsage, Said};
use super::turn::{ended, says_no_conversation, stopped};
use super::types::{
    ClaudeError, Ending, KeptSession, Ran, Session, TurnCompactionState, TurnProgress,
    TurnSessionMode, lane_kept_key,
};
use crate::services::agent_provider::ProviderEnv;
use crate::services::live_steps::Activity;
use crate::services::talk::{LiveSink, Turn};

impl ClaudeAssistant {
    /// Writes `prompt` and reads the session until the turn's result.
    pub(super) async fn read_turn(
        &self,
        session: &mut Session,
        turn: &Turn,
        status: &LiveSink,
        prompt: &str,
        kept: &mut KeptSession,
    ) -> Result<Ending, ClaudeError> {
        if !session.pipes.send(stream::user_message(prompt)) {
            return Err(ended(session).await);
        }
        let room = turn.room;
        let mut activity =
            Activity::new(status.clone()).suppress_no_reply(turn.suppress_no_reply());
        let mut progress = TurnProgress {
            session_mode: if turn.fresh_session {
                TurnSessionMode::Fresh
            } else {
                TurnSessionMode::Resumed
            },
            ..TurnProgress::default()
        };
        loop {
            let next = tokio::select! {
                biased;
                () = stopped(turn), if !progress.interrupted => {
                    progress.interrupted = true;
                    let id = session.request_id("interrupt");
                    if !session.pipes.send(stream::interrupt(&id)) {
                        tracing::debug!(%room, "the session ended before it could be stopped");
                    }
                    continue;
                }
                out = session.pipes.output.recv() => out,
            };
            let Some(next) = next else {
                return Err(ended(session).await);
            };
            session.heard += 1;
            self.send_stops(room, session);
            let said = Said::read(&next);
            show(&mut activity, &said);
            match said {
                Said::Result {
                    subtype,
                    is_error,
                    text,
                    model_windows,
                    usage,
                    num_turns,
                } => {
                    self.apply_result_context(
                        room,
                        session,
                        progress.saw_step_usage,
                        progress.last_step_model.as_deref(),
                        &model_windows,
                        usage.as_ref(),
                        num_turns,
                    )
                    .await;
                    self.record_turn(room, session, kept, &progress, usage.as_ref(), num_turns)
                        .await;
                    let text = if text.is_empty() && subtype == "success" {
                        std::mem::take(&mut progress.last_words)
                    } else {
                        text
                    };
                    activity.finish();
                    return self.finish_turn(room, session, progress, is_error, text);
                }
                other => {
                    self.handle_turn_step(room, &turn.lane, session, kept, &mut progress, other)
                        .await?;
                }
            }
        }
    }

    async fn handle_turn_step(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        session: &mut Session,
        kept: &mut KeptSession,
        progress: &mut TurnProgress,
        said: Said,
    ) -> Result<(), ClaudeError> {
        match said {
            Said::Init { session_id, model } => {
                if !session_id.is_empty() && kept.id.as_deref() != Some(session_id.as_str()) {
                    progress.session_mode = TurnSessionMode::Fresh;
                }
                self.handle_init(room, lane, session, kept, session_id, model)
                    .await?;
            }
            Said::Compacted { post_tokens } => {
                progress.saw_step_usage = false;
                progress.compaction = TurnCompactionState::Compacted;
                self.handle_compacted(
                    room,
                    session,
                    post_tokens,
                    progress.last_step_model.as_deref(),
                )
                .await;
            }
            Said::Assistant { .. } => {
                self.handle_assistant_said(room, session, progress, said)
                    .await;
            }
            Said::RateLimit {
                rejected: true,
                kind,
                resets_at,
            } => {
                progress.limit = Some(LimitHit::rejected(kind.as_deref(), resets_at));
            }
            Said::ControlRequest { id, subtype } => {
                if !session.pipes.send(stream::unsupported(&id, &subtype)) {
                    tracing::debug!(%room, "the session ended before its request was answered");
                }
            }
            said @ (Said::TaskStarted { .. }
            | Said::BackgroundTasks { .. }
            | Said::TaskEnded { .. }) => self.background(room, said).await,
            Said::ToolResults {
                outcomes,
                nested: false,
                ..
            } => {
                progress
                    .tool_outputs
                    .extend(outcomes.iter().map(tool_output_tokens));
            }
            _ => {}
        }
        Ok(())
    }

    async fn handle_assistant_said(
        &self,
        room: RoomId,
        session: &Session,
        progress: &mut TurnProgress,
        said: Said,
    ) {
        let Said::Assistant {
            text,
            tool,
            nested,
            rate_limited,
            usage,
            ..
        } = said
        else {
            return;
        };
        if rate_limited {
            progress.limit.get_or_insert_with(LimitHit::usage);
        }
        if !text.is_empty() {
            progress.last_words = text;
        }
        progress.stepped |= tool.is_some();
        if !nested
            && let Some(step_usage) = usage
            && step_usage.occupied_tokens() > 0
        {
            progress.saw_step_usage = true;
            progress.last_context = step_usage.occupied_tokens();
            progress.last_step_model = self.record_step_usage(room, &step_usage, session).await;
        }
    }

    fn finish_turn(
        &self,
        room: RoomId,
        session: &Session,
        progress: TurnProgress,
        is_error: bool,
        text: String,
    ) -> Result<Ending, ClaudeError> {
        let ran = Ran {
            interrupted: progress.interrupted,
            stepped: progress.stepped,
            limit: progress.limit,
            elsewhere: session
                .provider
                .as_ref()
                .is_some_and(ProviderEnv::elsewhere),
        };
        self.ending(room, ran, is_error, text)
    }

    async fn handle_init(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        session: &mut Session,
        kept: &mut KeptSession,
        session_id: String,
        model: Option<String>,
    ) -> Result<(), DbError> {
        if !session_id.is_empty() && kept.id.as_deref() != Some(&session_id) {
            if kept.id.is_some() {
                session.context_window = None;
                self.clear_room_context(room).await;
            }
            kept.id = Some(session_id);
            kept.account.clone_from(&session.account);
            kept.agent.clone_from(&session.agent);
            self.settings.set(&lane_kept_key(lane), kept).await?;
        }
        if session.reported_model.is_none()
            && let Some(model) = model.filter(|m| !m.is_empty())
        {
            session.reported_model = Some(model);
        }
        Ok(())
    }

    async fn handle_compacted(
        &self,
        room: RoomId,
        session: &mut Session,
        post_tokens: Option<u64>,
        last_step_model: Option<&str>,
    ) {
        session.compacted = true;
        let model = last_step_model
            .map(str::to_owned)
            .or_else(|| session.reported_model.clone())
            .or_else(|| session.model.clone())
            .or_else(|| self.config.model.clone());
        let known_window = session.context_window.as_ref().map(|(_, w)| *w);
        self.record_compacted(room, post_tokens, model, known_window)
            .await;
        tracing::info!(%room, "the agent's conversation was compacted");
    }

    async fn record_step_usage(
        &self,
        room: RoomId,
        step_usage: &ClaudeStepUsage,
        session: &Session,
    ) -> Option<String> {
        let model = step_usage
            .model
            .clone()
            .or_else(|| session.reported_model.clone())
            .or_else(|| session.model.clone())
            .or_else(|| self.config.model.clone());
        let Some(service) = self.room_context.get() else {
            return model;
        };
        let (max_tokens, estimated) = match &session.context_window {
            Some((cached_model, win)) if *cached_model == model || model.is_none() => (*win, false),
            _ => (
                opensecond_core::room_context::fallback_context_window(model.as_deref()),
                true,
            ),
        };
        if let Err(error) = service
            .record_usage(
                room,
                crate::services::room_context::ContextInput {
                    used_tokens: step_usage.occupied_tokens(),
                    max_tokens,
                    input_tokens: Some(step_usage.input_tokens),
                    cache_read_tokens: Some(step_usage.cache_read_tokens),
                    cache_write_tokens: Some(step_usage.cache_write_tokens),
                    model: model.clone(),
                    estimated,
                },
            )
            .await
        {
            tracing::warn!(%room, %error, "failed persisting Claude step context usage");
        }
        model
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "combines per-turn step flags with result usage payload"
    )]
    async fn apply_result_context(
        &self,
        room: RoomId,
        session: &mut Session,
        saw_step_usage: bool,
        last_step_model: Option<&str>,
        model_windows: &BTreeMap<String, u64>,
        usage: Option<&ClaudeStepUsage>,
        num_turns: Option<u64>,
    ) {
        let preferred_model = last_step_model
            .or(session.reported_model.as_deref())
            .or(session.model.as_deref())
            .or(self.config.model.as_deref());
        let resolved = select_model_window(model_windows, preferred_model);
        if let Some((ref model, win)) = resolved {
            session.context_window = Some((Some(model.clone()), win));
        }
        let Some(service) = self.room_context.get() else {
            return;
        };
        if saw_step_usage {
            if let Some((model, win)) = resolved
                && let Err(error) = service.refine_window(room, win, Some(model)).await
            {
                tracing::warn!(%room, %error, "failed refining Claude context window");
            }
            return;
        }
        let Some(res_usage) = usage else {
            return;
        };
        if res_usage.occupied_tokens() == 0 || num_turns.unwrap_or(1) > 1 {
            return;
        }
        let model = res_usage
            .model
            .clone()
            .or_else(|| resolved.as_ref().map(|(m, _)| m.clone()))
            .or_else(|| preferred_model.map(str::to_owned));
        let (max_tokens, estimated) = match resolved {
            Some((_, win)) => (win, false),
            None => (
                opensecond_core::room_context::fallback_context_window(model.as_deref()),
                true,
            ),
        };
        if let Err(error) = service
            .record_usage(
                room,
                crate::services::room_context::ContextInput {
                    used_tokens: res_usage.occupied_tokens(),
                    max_tokens,
                    input_tokens: Some(res_usage.input_tokens),
                    cache_read_tokens: Some(res_usage.cache_read_tokens),
                    cache_write_tokens: Some(res_usage.cache_write_tokens),
                    model,
                    estimated,
                },
            )
            .await
        {
            tracing::warn!(%room, %error, "failed persisting Claude result fallback usage");
        }
    }

    /// Keeps what the finished turn cost: the result's usage, summed over every model call.
    async fn record_turn(
        &self,
        room: RoomId,
        session: &Session,
        kept: &KeptSession,
        progress: &TurnProgress,
        usage: Option<&ClaudeStepUsage>,
        num_turns: Option<u64>,
    ) {
        let (Some(service), Some(usage)) = (self.room_context.get(), usage) else {
            return;
        };
        let calls = num_turns.unwrap_or(1);
        let context_tokens = if progress.last_context > 0 {
            progress.last_context
        } else if calls <= 1 {
            usage.occupied_tokens()
        } else {
            0
        };
        let turn = opensecond_core::room_context::TurnUsage {
            room,
            session_id: kept.id.clone(),
            at: self.clock.now(),
            input_tokens: usage.input_tokens,
            cache_read_tokens: usage.cache_read_tokens,
            cache_write_tokens: usage.cache_write_tokens,
            cache_write_1h_tokens: usage.cache_write_1h_tokens,
            output_tokens: usage.output_tokens,
            api_calls: u32::try_from(calls).unwrap_or(u32::MAX),
            context_tokens,
            model: usage
                .model
                .clone()
                .or_else(|| progress.last_step_model.clone())
                .or_else(|| session.reported_model.clone())
                .or_else(|| session.model.clone()),
            compacted: progress.compaction == TurnCompactionState::Compacted,
            fresh_session: progress.session_mode == TurnSessionMode::Fresh,
            tool_outputs: progress.tool_outputs.clone(),
        };
        if let Err(error) = service.record_turn(turn).await {
            tracing::warn!(%room, %error, "failed keeping the turn's token counts");
        }
    }

    async fn record_compacted(
        &self,
        room: RoomId,
        post_tokens: Option<u64>,
        model: Option<String>,
        known_window: Option<u64>,
    ) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service
            .record_compacted(room, post_tokens, model, known_window)
            .await
        {
            tracing::warn!(%room, %error, "failed persisting Claude compaction context reset");
        }
    }

    pub(super) async fn clear_room_context(&self, room: RoomId) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service.clear(room).await {
            tracing::warn!(%room, %error, "failed clearing Claude room context");
        }
    }

    pub(super) async fn clear_room_context_and_emit(&self, room: RoomId) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service.clear_and_emit(room).await {
            tracing::warn!(%room, %error, "failed clearing Claude room context");
        }
    }

    /// How a turn that got its result ends: moved for a limit, stopped, failed to reach the
    /// service, or answered.
    fn ending(
        &self,
        room: RoomId,
        ran: Ran,
        is_error: bool,
        text: String,
    ) -> Result<Ending, ClaudeError> {
        let mut limit = ran.limit.filter(|_| !ran.elsewhere);
        if self.take_test_limit(room) {
            limit = Some(LimitHit::test(self.clock.now()));
        }
        if limit.is_none() && is_error && !ran.elsewhere && says_out_of_usage(&text) {
            limit = Some(LimitHit::usage());
        }
        if ran.interrupted {
            return Ok(Ending::Answer {
                text: None,
                answered: false,
            });
        }
        if says_not_logged_in(&text, is_error) {
            return Ok(Ending::SignedOut);
        }
        if is_error && !ran.stepped && says_no_conversation(&text) {
            return Ok(Ending::Gone { text });
        }
        if ran.elsewhere && is_error && limit.is_none() {
            return Err(ClaudeError::Unreachable(text));
        }
        if let Some(hit) = limit {
            return Ok(Ending::Out {
                hit,
                answer: text,
                stepped: ran.stepped,
            });
        }
        if text.trim_start().to_lowercase().starts_with("api error") {
            return Err(ClaudeError::Unreachable(text));
        }
        Ok(Ending::Answer {
            text: (!text.trim().is_empty()).then_some(text),
            answered: !is_error,
        })
    }
}

fn select_model_window(
    windows: &BTreeMap<String, u64>,
    preferred: Option<&str>,
) -> Option<(String, u64)> {
    if windows.is_empty() {
        return None;
    }
    if let Some(pref) = preferred.map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(&win) = windows.get(pref) {
            return Some((pref.to_owned(), win));
        }
        let pref_lower = pref.to_ascii_lowercase();
        if let Some((key, &win)) = windows
            .iter()
            .find(|(key, _)| key.to_ascii_lowercase() == pref_lower)
        {
            return Some((key.clone(), win));
        }
        if let Some((key, &win)) = windows.iter().find(|(key, _)| {
            let key_lower = key.to_ascii_lowercase();
            key_lower.starts_with(&pref_lower) || pref_lower.starts_with(&key_lower)
        }) {
            return Some((key.clone(), win));
        }
    }
    if windows.len() == 1 {
        return windows.iter().next().map(|(key, &win)| (key.clone(), win));
    }
    windows
        .iter()
        .find(|(key, _)| !key.to_ascii_lowercase().contains("haiku"))
        .or_else(|| windows.iter().next())
        .map(|(key, &win)| (key.clone(), win))
}
