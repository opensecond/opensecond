//! Live SSE streaming and final turn reconciliation for runner hut turns.

use futures_util::StreamExt as _;
use opensecond_core::RoomId;
use serde_json::Value;

use super::{RunnerAssistant, RunnerTurnError};
use crate::services::live_steps::Activity;
use crate::services::runner_api::Verb;
use crate::services::talk::{LiveSink, Turn};
use crate::services::traces::apply_step_json;

impl RunnerAssistant {
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "follows one hut turn's live SSE stream with session, compaction, and fresh state"
    )]
    pub(super) async fn follow_live(
        &self,
        turn: &Turn,
        live: &LiveSink,
        machine: &str,
        hut_label: &str,
        session_id: &str,
        turn_id: &str,
        started_fresh: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
    ) -> Result<Option<String>, RunnerTurnError> {
        let mut stream = match self
            .parts
            .api
            .stream(machine, &format!("/sessions/{session_id}/live?after=0"))
            .await
        {
            Ok(s) => s,
            Err(err) => {
                let agent = turn.lane.agent().clone();
                self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                    .await;
                tracing::warn!(%machine, session = %session_id, %err, "hut live stream failed to open mid-turn");
                return Ok(None);
            }
        };

        let mut activity = Activity::new(live.clone()).suppress_no_reply(turn.suppress_no_reply());
        activity.set_session(session_id);
        let mut buf: Vec<u8> = Vec::new();
        let mut delta_text = String::new();
        let mut last_text = String::new();
        let mut end_outcome: Option<String> = None;
        let mut end_has_final_metadata = false;
        let mut interrupted = false;
        let mut last_context: Option<opensecond_api::room_context::RoomContextUsage> = None;
        let mut tool_outputs: Vec<u32> = Vec::new();

        loop {
            let chunk = tokio::select! {
                biased;
                () = turn.interrupt.cancelled(), if !interrupted => {
                    interrupted = true;
                    self.interrupt_remote(machine, session_id).await;
                    continue;
                }
                () = turn.stopping.cancelled(), if !interrupted => {
                    interrupted = true;
                    self.interrupt_remote(machine, session_id).await;
                    continue;
                }
                next = stream.next() => next,
            };

            let Some(item) = chunk else {
                break;
            };
            let Ok(bytes) = item else {
                let agent = turn.lane.agent().clone();
                self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                    .await;
                return Ok(None);
            };
            buf.extend_from_slice(&bytes);
            let mut context_updates = Vec::new();
            drain_sse_buf_with_metadata(
                &mut buf,
                turn_id,
                &mut activity,
                &mut delta_text,
                &mut last_text,
                &mut end_outcome,
                &mut end_has_final_metadata,
                &mut context_updates,
                &mut tool_outputs,
            );
            for ctx in context_updates {
                last_context = Some(ctx.clone());
                self.record_remote_context(turn.room, ctx).await;
            }
            if end_outcome.is_some() {
                break;
            }
        }

        if interrupted {
            return Ok(None);
        }

        let Some(outcome) = end_outcome else {
            let agent = turn.lane.agent().clone();
            self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                .await;
            return Ok(None);
        };

        if outcome == "interrupted" || outcome == "cancelled" {
            return Ok(None);
        }

        let answer = self
            .finish_live_answer_with_metadata(
                turn.room,
                machine,
                session_id,
                turn_id,
                last_text,
                delta_text,
                &outcome,
                end_has_final_metadata,
                last_context,
                started_fresh,
                prev_compacted_at,
                &tool_outputs,
            )
            .await?;
        activity.finish();
        Ok(Some(answer))
    }

    #[cfg(test)]
    #[expect(
        clippy::too_many_arguments,
        reason = "compat wrapper for tests exercising the GET /sessions/{id} reconciliation fallback"
    )]
    pub(super) async fn finish_live_answer_with_usage(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        answer: String,
        delta_text: String,
        outcome: &str,
        last_context: Option<opensecond_api::room_context::RoomContextUsage>,
        started_fresh: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
        tool_outputs: &[u32],
    ) -> Result<String, RunnerTurnError> {
        self.finish_live_answer_with_metadata(
            room,
            machine,
            session_id,
            turn_id,
            answer,
            delta_text,
            outcome,
            false,
            last_context,
            started_fresh,
            prev_compacted_at,
            tool_outputs,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "reconciles live SSE tail with GET /sessions/{id} only when final metadata was absent"
    )]
    pub(super) async fn finish_live_answer_with_metadata(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        mut answer: String,
        delta_text: String,
        outcome: &str,
        has_final_metadata: bool,
        mut last_context: Option<opensecond_api::room_context::RoomContextUsage>,
        started_fresh: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
        tool_outputs: &[u32],
    ) -> Result<String, RunnerTurnError> {
        let can_skip_get = has_final_metadata
            && last_context.is_some()
            && (!answer.trim().is_empty() || !delta_text.trim().is_empty());
        if !can_skip_get
            && let Ok(state) = self
                .parts
                .api
                .call(machine, Verb::Get, &format!("/sessions/{session_id}"), None)
                .await
        {
            if let Some(ctx_val) = state.get("context")
                && let Ok(ctx) = serde_json::from_value::<
                    opensecond_api::room_context::RoomContextUsage,
                >(ctx_val.clone())
            {
                last_context = Some(ctx.clone());
                self.record_remote_context(room, ctx).await;
            }
            if let Some(last) = state
                .get("turns")
                .and_then(Value::as_array)
                .and_then(|turns| {
                    turns
                        .iter()
                        .find(|t| t.get("id").and_then(Value::as_str) == Some(turn_id))
                })
                .and_then(|t| t.get("last"))
                .and_then(Value::as_str)
                && !last.is_empty()
            {
                answer = last.to_owned();
            }
        }
        if answer.trim().is_empty() && !delta_text.trim().is_empty() {
            answer = delta_text;
        }
        if outcome == "failed" && answer.trim().is_empty() {
            return Err(RunnerTurnError::Msg(
                "the hut session turn failed".to_owned(),
            ));
        }
        self.record_hut_turn_usage(
            room,
            session_id,
            last_context.as_ref(),
            started_fresh,
            prev_compacted_at,
            tool_outputs,
        )
        .await;
        Ok(answer)
    }
}

#[cfg(test)]
pub(super) fn drain_sse_buf(
    buf: &mut Vec<u8>,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
) {
    let mut ignored = Vec::new();
    drain_sse_buf_with_tools(
        buf,
        turn_id,
        activity,
        delta_text,
        last_text,
        end_outcome,
        context_updates,
        &mut ignored,
    );
}

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "drains SSE frames into activity, reply buffers, context updates, and tool sizes"
)]
pub(super) fn drain_sse_buf_with_tools(
    buf: &mut Vec<u8>,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
    tool_outputs: &mut Vec<u32>,
) {
    let mut ignored = false;
    drain_sse_buf_with_metadata(
        buf,
        turn_id,
        activity,
        delta_text,
        last_text,
        end_outcome,
        &mut ignored,
        context_updates,
        tool_outputs,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "drains SSE frames into activity, reply buffers, end metadata flag, context updates, and tool sizes"
)]
pub(super) fn drain_sse_buf_with_metadata(
    buf: &mut Vec<u8>,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    end_has_final_metadata: &mut bool,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
    tool_outputs: &mut Vec<u32>,
) {
    while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
        let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
        let sse_line = String::from_utf8_lossy(&line_bytes);
        let Some(data) = sse_line.trim().strip_prefix("data:") else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        apply_live_event(
            event_ref(&event),
            turn_id,
            activity,
            delta_text,
            last_text,
            end_outcome,
            end_has_final_metadata,
            context_updates,
            tool_outputs,
        );
        if end_outcome.is_some() {
            break;
        }
    }
}

const fn event_ref(v: &Value) -> &Value {
    v
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies one SSE event onto activity, end metadata flag, context updates, and tool output token sizes"
)]
fn apply_live_event(
    event: &Value,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    end_has_final_metadata: &mut bool,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
    tool_outputs: &mut Vec<u32>,
) {
    match event.get("type").and_then(Value::as_str) {
        Some("step") => {
            if let Some(step) = event.get("step") {
                let matches_turn = step
                    .get("turn")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == turn_id);
                if matches_turn
                    && step
                        .get("parent")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    && step.get("kind").and_then(Value::as_str) == Some("result")
                {
                    let chars = step
                        .get("text")
                        .and_then(Value::as_str)
                        .map_or(0, |t| t.chars().count());
                    tool_outputs.push(u32::try_from(chars.div_ceil(4).max(1)).unwrap_or(u32::MAX));
                }
                if matches_turn && step.get("kind").and_then(Value::as_str) == Some("end") {
                    if let Some(ctx_val) = step.get("context")
                        && let Ok(ctx) = serde_json::from_value::<
                            opensecond_api::room_context::RoomContextUsage,
                        >(ctx_val.clone())
                    {
                        context_updates.push(ctx);
                        *end_has_final_metadata = true;
                    }
                    if step
                        .get("last")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                    {
                        *end_has_final_metadata = true;
                    }
                }
                apply_step_json(step, turn_id, activity, last_text, end_outcome);
            }
        }
        Some("context") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if let Some(ctx_val) = event.get("context")
                && let Ok(ctx) = serde_json::from_value::<
                    opensecond_api::room_context::RoomContextUsage,
                >(ctx_val.clone())
            {
                context_updates.push(ctx);
            }
        }
        Some("delta") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if event.get("start").and_then(Value::as_bool) == Some(true) {
                delta_text.clear();
                activity.text_start();
            }
            if let Some(t) = event.get("text").and_then(Value::as_str)
                && !t.is_empty()
            {
                delta_text.push_str(t);
                activity.text_delta(t);
            }
        }
        Some("think") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if event.get("start").and_then(Value::as_bool) == Some(true) {
                activity.think_start();
            }
            let text = event
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !text.is_empty() {
                activity.think_delta(text);
            }
        }
        _ => {}
    }
}
