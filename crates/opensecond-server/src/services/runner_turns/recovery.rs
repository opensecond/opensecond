//! Mid-turn drop tracking and reconnect recovery for runner hut sessions.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, Message, NewMessage};
use opensecond_core::room_target::dropped_mid_turn_line;
use serde_json::Value;

use super::{DroppedTurn, RunnerAssistant, RunnerTurnError};
use crate::services::claude::kept_key;
use crate::services::live_steps::RecordedTrace;
use crate::services::runner_api::Verb;
use crate::services::talk::NO_REPLY;
use crate::services::traces::from_transcript_steps;

impl RunnerAssistant {
    /// Checks any rooms that dropped mid-stream when `machine` disconnected and posts completed
    /// answers that were not yet delivered.
    pub async fn recover_dropped(&self, machine: &str) {
        let _guard = self.recovering.lock().await;
        let pending: Vec<(RoomId, DroppedTurn)> = {
            let mut active = self.active();
            let rooms: Vec<RoomId> = active
                .iter()
                .filter(|(_, s)| s.machine == machine && s.dropped.is_some())
                .map(|(r, _)| *r)
                .collect();
            rooms
                .into_iter()
                .filter_map(|r| {
                    let entry = active.get_mut(&r)?;
                    let drop_info = entry.dropped.take()?;
                    Some((r, drop_info))
                })
                .collect()
        };
        for (room, dropped) in pending {
            if let Err(error) = self
                .recover_one(
                    room,
                    machine,
                    &dropped.session_id,
                    &dropped.turn_id,
                    &dropped.agent,
                )
                .await
            {
                tracing::warn!(%room, %machine, session = %dropped.session_id, %error, "failed to recover dropped hut turn");
            }
        }
    }

    async fn recover_context(
        &self,
        room: RoomId,
        state: &Value,
    ) -> Option<opensecond_api::room_context::RoomContextUsage> {
        let ctx_val = state.get("context")?;
        let ctx = serde_json::from_value::<opensecond_api::room_context::RoomContextUsage>(
            ctx_val.clone(),
        )
        .ok()?;
        self.record_remote_context(room, ctx.clone()).await;
        Some(ctx)
    }

    async fn recover_one(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        agent_id: &opensecond_core::agents::AgentId,
    ) -> Result<(), RunnerTurnError> {
        let state = self
            .parts
            .api
            .call(machine, Verb::Get, &format!("/sessions/{session_id}"), None)
            .await?;
        let recovered_ctx = self.recover_context(room, &state).await;
        let Some(turn_obj) = state
            .get("turns")
            .and_then(Value::as_array)
            .and_then(|turns| {
                turns
                    .iter()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(turn_id))
            })
        else {
            return Ok(());
        };
        let outcome = turn_obj
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if outcome.is_empty() {
            // Still running on the hut; put dropped marker back so the next reconnect checks again.
            if let Some(entry) = self.active().get_mut(&room) {
                entry.dropped = Some(DroppedTurn {
                    session_id: session_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    agent: agent_id.clone(),
                });
            }
            return Ok(());
        }
        if outcome != "completed" {
            return Ok(());
        }
        let mut kept = self
            .parts
            .settings
            .get(&kept_key(room))
            .await?
            .unwrap_or_default();
        if kept.last_turn.as_deref() == Some(turn_id) {
            return Ok(());
        }
        self.record_hut_turn_usage(room, session_id, recovered_ctx.as_ref(), false, None, &[])
            .await;
        let answer = turn_obj
            .get("last")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if answer.trim().is_empty() || answer.trim() == NO_REPLY {
            kept.last_turn = Some(turn_id.to_owned());
            self.parts.settings.set(&kept_key(room), &kept).await?;
            return Ok(());
        }

        let trace = self.recover_trace(room, machine, session_id, turn_id).await;
        let (answer, attached) = if let Some(uploads) = self.uploads.get() {
            crate::services::reply_files::attach_reply_files(
                uploads,
                Some(&self.parts.transfer),
                crate::services::reply_files::FileSource::Hut {
                    machine,
                    session: Some(session_id),
                },
                answer,
                Vec::new(),
            )
            .await
        } else {
            (answer, Vec::new())
        };
        let file_ids: Vec<opensecond_core::FileId> = attached.iter().map(|f| f.file.id).collect();
        // Do not overwrite live state for recovered answers.
        self.parts.live.set(room, None);

        kept.last_turn = Some(turn_id.to_owned());
        self.parts.settings.set(&kept_key(room), &kept).await?;
        let msg = self
            .parts
            .messages
            .append_attributed_with_files(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: answer,
                    reply_to: None,
                },
                &file_ids,
                Some(agent_id),
                1,
                None,
                self.parts.clock.now(),
            )
            .await?;
        if let Some(trace) = trace {
            crate::services::traces::keep(&self.parts.traces, msg.id, trace).await?;
        }
        Ok(())
    }

    async fn recover_trace(
        &self,
        _room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Option<RecordedTrace> {
        let transcript = self
            .parts
            .api
            .call(
                machine,
                Verb::Get,
                &format!("/sessions/{session_id}/transcript?limit=400"),
                None,
            )
            .await
            .ok()?;
        let events = transcript.get("events").and_then(Value::as_array)?;
        from_transcript_steps(events, turn_id, session_id, &self.parts.private)
    }

    pub(super) async fn record_drop(
        &self,
        room: RoomId,
        machine: &str,
        hut_label: &str,
        session_id: &str,
        turn_id: &str,
        agent: opensecond_core::agents::AgentId,
    ) {
        {
            let mut active = self.active();
            if let Some(entry) = active.get_mut(&room) {
                entry.dropped = Some(DroppedTurn {
                    session_id: session_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    agent,
                });
            }
        }
        let line = dropped_mid_turn_line(hut_label);
        if let Err(error) = self
            .parts
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: line,
                    reply_to: None,
                },
                self.parts.clock.now(),
            )
            .await
        {
            tracing::warn!(%room, %machine, %error, "could not note mid-turn hut drop");
        }
    }
}

pub(super) fn speaker_line(msg: Message) -> (String, String) {
    let speaker = match msg.author {
        Author::User => "Owner",
        Author::Assistant => "Assistant",
        Author::Event => "Event",
    };
    (speaker.to_owned(), msg.text)
}
