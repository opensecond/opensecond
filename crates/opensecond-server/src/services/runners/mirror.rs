//! Mirroring runner session turns, prompts, questions, and traces into linked task thread rooms.

use std::sync::PoisonError;

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::chat::{ChatMessage, DecisionCardBlock, DecisionCardState, MessageBlock};
use opensecond_api::live::TurnEndReason;
use opensecond_api::tasks::AskKind;
use opensecond_core::RoomId;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, HistoryQuery, NewMessage, age_label};
use opensecond_core::runner::asked;
use opensecond_core::task::TaskId;
use opensecond_core::thread::{CodingThread, ThreadStatus};
use opensecond_db::SettingKey;
use serde_json::{Value, json};

use super::RunnerService;
use super::parse::text;
use super::types::RunnerThreads;
use crate::convert::{message_to_api, room_to_api, task_to_api, timestamp_to_api};
use crate::services::live_steps::RecordedTrace;
use crate::services::runner_api::{Verb, by};
use crate::services::tasks::SessionTurn;

fn mirrored_turn_key(room: RoomId) -> SettingKey<String> {
    SettingKey::named(format!("threadMirroredTurn:{room}"))
}

pub(crate) fn chat_message_from_stored(
    msg: &opensecond_core::message::Message,
    now: Timestamp,
    blocks: Vec<MessageBlock>,
) -> ChatMessage {
    ChatMessage {
        id: message_to_api(msg.id),
        mine: msg.author == Author::User,
        event: msg.author == Author::Event,
        text: msg.text.clone(),
        time: age_label(msg.created_at, now),
        at: timestamp_to_api(msg.created_at),
        files: Vec::new(),
        reply: None,
        quotes: Vec::new(),
        refs: Vec::new(),
        trace: None,
        threads: Vec::new(),
        rollup: None,
        pinned: false,
        proposals: Vec::new(),
        author_agent_id: msg
            .author_agent_id
            .as_ref()
            .map(|id| opensecond_api::ids::ConfiguredAgentId::new(id.as_str())),
        suggested_replies: Vec::new(),
        blocks,
        recalled_from: Vec::new(),
        queued: false,
    }
}

fn parse_runner_question_options(
    q: &Value,
    options: &mut Vec<String>,
    notes: &mut Vec<String>,
    has_notes: &mut bool,
) {
    let Some(opts) = q.get("options").and_then(Value::as_array) else {
        return;
    };
    for opt in opts {
        let Some(label) = opt
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        options.push(mask_secrets(label, &[], None));
        let desc = opt
            .get("description")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| mask_secrets(s, &[], None));
        if desc.is_some() {
            *has_notes = true;
        }
        notes.push(desc.unwrap_or_default());
    }
}

fn build_runner_question_block(
    task: TaskId,
    room: RoomId,
    session_id: &str,
    payload: &Value,
) -> Option<(String, DecisionCardBlock)> {
    let mut action: Option<String> = None;
    let mut question_parts: Vec<String> = Vec::new();
    let mut options: Vec<String> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    let mut has_notes = false;
    let mut multi_select = false;
    if let Some(questions) = payload.get("questions").and_then(Value::as_array) {
        for q in questions {
            if action.is_none() {
                action = q
                    .get("header")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| mask_secrets(s, &[], None));
            }
            if let Some(qt) = q
                .get("question")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                question_parts.push(mask_secrets(qt, &[], None));
            }
            if q.get("multiSelect").and_then(Value::as_bool) == Some(true) {
                multi_select = true;
            }
            parse_runner_question_options(q, &mut options, &mut notes, &mut has_notes);
        }
    }
    if question_parts.is_empty()
        && let Some(fallback) = payload
            .get("text")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    {
        question_parts.push(mask_secrets(fallback, &[], None));
    }
    let question = question_parts.join("\n\n");
    if question.trim().is_empty() {
        return None;
    }
    let mut markdown = String::new();
    if let Some(headline) = action.as_deref() {
        markdown.push_str("**");
        markdown.push_str(headline);
        markdown.push_str("**\n\n");
    }
    markdown.push_str(&question);
    let kind = if options.is_empty() {
        AskKind::Do
    } else if options.len() <= 2 {
        AskKind::Approve
    } else {
        AskKind::Choose
    };
    let block = DecisionCardBlock {
        ask_id: None,
        task_id: Some(task_to_api(task)),
        thread_id: Some(room_to_api(room)),
        session_id: Some(session_id.to_owned()),
        action,
        question,
        options,
        choices: None,
        notes: has_notes.then_some(notes),
        context: None,
        brief: None,
        recommend: None,
        draft: None,
        chat: None,
        kind: Some(kind),
        multi_select,
        urgency: None,
        asked: None,
        checked: None,
        state: Some(DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    };
    Some((markdown, block))
}

struct QuestionMirror<'a> {
    rt: &'a RunnerThreads,
    machine: &'a str,
    id: &'a str,
    room: RoomId,
    task: TaskId,
    thread: &'a CodingThread,
    event: &'a Value,
    turn_id: Option<&'a str>,
    at: Timestamp,
}

struct FinishMirror<'a> {
    rt: &'a RunnerThreads,
    machine: &'a str,
    id: &'a str,
    room: RoomId,
    task: TaskId,
    thread: &'a CodingThread,
    turn_id: Option<&'a str>,
    turn: Option<&'a Value>,
    at: Timestamp,
}

impl RunnerService {
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors runner turn lifecycle events, live relays, questions, and traces into the linked Thread"
    )]
    pub(super) async fn mirror_session_turn(
        &self,
        machine: &str,
        id: &str,
        thread: &CodingThread,
        task: TaskId,
        kind: &str,
        event: &Value,
        turn: Option<&Value>,
        at: Timestamp,
    ) {
        let Some(rt) = self.threads.get() else {
            return;
        };
        let Ok(Some(room)) = rt.rooms.of_task(task).await else {
            return;
        };
        let turn_id = turn.and_then(|v| text(v, "id")).filter(|s| !s.is_empty());
        match kind {
            "turn_queued" | "turn_started" => {
                if let Some(turn_val) = turn
                    && let Some(prompt) = text(turn_val, "prompt").filter(|p| !p.trim().is_empty())
                    && !matches!(text(turn_val, "by").as_deref(), Some(by::SELF | by::RUNNER))
                {
                    let from = text(turn_val, "by");
                    self.mirror_session_prompt(
                        rt,
                        room.id,
                        id,
                        task,
                        turn_id.as_deref(),
                        from.as_deref(),
                        thread.direct,
                        &prompt,
                        at,
                    )
                    .await;
                }
                if kind == "turn_started" {
                    self.clear_queued_on_turn_started(rt, room.id, turn_id.as_deref(), turn)
                        .await;
                    self.start_live_relay(
                        rt,
                        machine,
                        id,
                        room.id,
                        task,
                        turn_id.as_deref().unwrap_or_default(),
                        at,
                    );
                }
            }
            "activity" => {
                self.start_live_relay(
                    rt,
                    machine,
                    id,
                    room.id,
                    task,
                    turn_id.as_deref().unwrap_or_default(),
                    at,
                );
                if let Some(doing) = thread.doing.clone() {
                    rt.live.update(room.id, |l| l.doing = Some(doing));
                }
            }
            "question" => {
                self.mirror_question_event(QuestionMirror {
                    rt,
                    machine,
                    id,
                    room: room.id,
                    task,
                    thread,
                    event,
                    turn_id: turn_id.as_deref(),
                    at,
                })
                .await;
            }
            "turn_finished" => {
                self.mirror_turn_finished(FinishMirror {
                    rt,
                    machine,
                    id,
                    room: room.id,
                    task,
                    thread,
                    turn_id: turn_id.as_deref(),
                    turn,
                    at,
                })
                .await;
            }
            _ => {}
        }
    }

    async fn clear_queued_on_turn_started(
        &self,
        rt: &RunnerThreads,
        room: RoomId,
        turn_id: Option<&str>,
        turn: Option<&Value>,
    ) {
        let prompt = turn.and_then(|v| text(v, "prompt"));
        let cleared = crate::services::task_threads::clear_queued_setting_on_turn_started(
            &rt.settings,
            room,
            turn_id,
            prompt.as_deref(),
        )
        .await;
        if !cleared.is_empty() {
            crate::services::task_threads::notify_queued_cleared(
                &rt.db,
                &rt.live,
                self.sync.get(),
                self.parts.clock.as_ref(),
                room,
                &cleared,
            )
            .await;
        }
    }

    async fn mirror_question_event(&self, ctx: QuestionMirror<'_>) {
        let live_turn = self.stop_live_relay(ctx.room, ctx.id);
        let payload = if ctx.event.get("questions").is_some_and(Value::is_array) {
            ctx.event.clone()
        } else {
            self.resolve_question_payload(ctx.machine, ctx.id, ctx.event, ctx.thread)
                .await
        };
        let msg_id = self
            .mirror_session_question(
                ctx.rt,
                ctx.room,
                ctx.task,
                ctx.id,
                ctx.turn_id,
                &payload,
                live_turn,
                ctx.at,
            )
            .await;
        if let Some(turn) = live_turn {
            ctx.rt
                .live
                .end_turn(ctx.room, Some(turn), TurnEndReason::Replied, msg_id);
        } else {
            ctx.rt.live.set(ctx.room, None);
        }
    }

    async fn mirror_turn_finished(&self, ctx: FinishMirror<'_>) {
        let FinishMirror {
            rt,
            machine,
            id,
            room,
            task,
            thread,
            turn_id,
            turn,
            at,
        } = ctx;
        let live_turn = self.stop_live_relay(room, id);
        let outcome = turn.and_then(|v| text(v, "outcome"));
        if matches!(outcome.as_deref(), Some("cancelled" | "interrupted")) {
            let reason = cancelled_turn_reason(rt, room, outcome.as_deref()).await;
            end_relay_turn(rt, room, live_turn, reason, None);
            return;
        }
        let answer = turn
            .and_then(|v| text(v, "last"))
            .or_else(|| thread.last.clone())
            .unwrap_or_default();
        let turn_key = turn_id.map_or_else(
            || format!("anon:{}:{}", at.as_millisecond(), answer.len()),
            str::to_owned,
        );
        if !self.claim_mirrored_turn(rt, room, &turn_key).await {
            end_relay_turn(rt, room, live_turn, TurnEndReason::Idle, None);
            return;
        }
        let relayed_trace = turn_id.and_then(|tid| {
            self.relay_traces
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&(room, tid.to_owned()))
        });
        let trace = match relayed_trace {
            Some(trace) => Some(trace),
            None => match turn_id {
                Some(tid) => self.fetch_turn_trace(rt, machine, id, tid).await,
                None => None,
            },
        };
        let masked = mask_secrets(&answer, &[], None);
        let text = masked.trim();
        if text.is_empty() {
            end_relay_turn(rt, room, live_turn, TurnEndReason::NoReply, None);
            return;
        }
        let agent_id = self.resolve_session_agent(id, task).await;
        match rt
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: text.to_owned(),
                    reply_to: None,
                },
                Some(&agent_id),
                0,
                None,
                at,
            )
            .await
        {
            Ok(msg) => {
                let summary = match trace {
                    Some(trace) => crate::services::traces::keep(&rt.traces, msg.id, trace)
                        .await
                        .unwrap_or_else(|error| {
                            tracing::warn!(%error, session = %id, "session trace wasn't kept");
                            None
                        }),
                    None => None,
                };
                let mut chat_msg =
                    chat_message_from_stored(&msg, self.parts.clock.now(), Vec::new());
                chat_msg.trace = summary;
                rt.live.push_message(room, live_turn, chat_msg);
                end_relay_turn(
                    rt,
                    room,
                    live_turn,
                    TurnEndReason::Replied,
                    Some(message_to_api(msg.id)),
                );
            }
            Err(error) => {
                tracing::warn!(%error, session = %id, "session reply wasn't mirrored");
                end_relay_turn(rt, room, live_turn, TurnEndReason::Failed, None);
            }
        }
    }

    async fn resolve_question_payload(
        &self,
        machine: &str,
        session_id: &str,
        event: &Value,
        thread: &CodingThread,
    ) -> Value {
        if let Ok(transcript) = self
            .parts
            .api
            .call(
                machine,
                Verb::Get,
                &format!("/sessions/{session_id}/transcript?limit=20"),
                None,
            )
            .await
            && let Some(found) =
                transcript
                    .get("events")
                    .and_then(Value::as_array)
                    .and_then(|events| {
                        events.iter().rev().find(|step| {
                            step.get("kind").and_then(Value::as_str) == Some("question")
                        })
                    })
        {
            return found.clone();
        }
        let fallback = text(event, "text")
            .or_else(|| thread.question.clone())
            .unwrap_or_default();
        json!({ "text": fallback })
    }

    async fn resolve_session_agent(
        &self,
        session_id: &str,
        task: TaskId,
    ) -> opensecond_core::agents::AgentId {
        if let Ok(Some(agent)) = self.parts.store.agent_id_of(session_id).await {
            return agent;
        }
        if let Some(agent) = self.parts.tasks.assignee_agent_id(task).await {
            return agent;
        }
        opensecond_core::agents::AgentId::MAIN
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors one runner question event into the linked thread room as a DecisionCardBlock"
    )]
    pub(super) async fn mirror_session_question(
        &self,
        rt: &RunnerThreads,
        room: RoomId,
        task: TaskId,
        session_id: &str,
        turn_id: Option<&str>,
        payload: &Value,
        live_turn: Option<u64>,
        at: Timestamp,
    ) -> Option<api::ids::MessageId> {
        let (markdown, mut block) = build_runner_question_block(task, room, session_id, payload)?;
        let dedup_key = payload
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || format!("q:{}:{}", turn_id.unwrap_or_default(), block.question),
                |id| format!("qid:{id}"),
            );
        {
            let mut seen = self
                .mirrored_questions
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !seen.insert((room, dedup_key)) {
                return None;
            }
        }
        let already = rt
            .messages
            .page(room, HistoryQuery::default())
            .await
            .ok()
            .and_then(|page| {
                page.into_iter()
                    .rfind(|m| m.author == Author::Assistant)
                    .map(|m| m.text.trim() == markdown.trim())
            })
            .unwrap_or(false);
        if already {
            return None;
        }
        let agent_id = self.resolve_session_agent(session_id, task).await;
        let msg = match rt
            .messages
            .append_attributed(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: markdown,
                    reply_to: None,
                },
                Some(&agent_id),
                0,
                None,
                at,
            )
            .await
        {
            Ok(msg) => msg,
            Err(error) => {
                tracing::warn!(%error, %room, session = %session_id, "runner question wasn't mirrored");
                return None;
            }
        };
        block.ask_id = Some(message_to_api(msg.id));
        block.asked = Some(timestamp_to_api(at));
        let msg_block = MessageBlock::Decision(Box::new(block));
        if let Err(error) = crate::services::message_blocks::keep(
            &rt.blocks,
            msg.id,
            std::slice::from_ref(&msg_block),
            at,
        )
        .await
        {
            tracing::warn!(%error, %room, session = %session_id, "runner question block wasn't saved");
        }
        let chat_msg = chat_message_from_stored(&msg, self.parts.clock.now(), vec![msg_block]);
        rt.live.push_message(room, live_turn, chat_msg);
        Some(message_to_api(msg.id))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "attributes mirrored prompt to its real sender (owner vs assistant)"
    )]
    async fn mirror_session_prompt(
        &self,
        rt: &RunnerThreads,
        room: RoomId,
        session_id: &str,
        task: TaskId,
        turn_id: Option<&str>,
        from: Option<&str>,
        direct: bool,
        prompt: &str,
        at: Timestamp,
    ) {
        let author = match from {
            Some(by::PERSON) => Author::User,
            None if direct => Author::User,
            _ => Author::Assistant,
        };
        if author == Author::Assistant && is_internal_worker_brief(prompt) {
            return;
        }
        let cleaned = if author == Author::Assistant {
            let trimmed = asked(prompt);
            if trimmed.trim().is_empty() {
                prompt.to_owned()
            } else {
                trimmed
            }
        } else {
            prompt.to_owned()
        };
        let masked = mask_secrets(&cleaned, &[], None);
        let text = masked.trim();
        if text.is_empty() {
            return;
        }
        let key = turn_id.map_or_else(|| format!("text:{text}"), str::to_owned);
        {
            let mut seen = self
                .mirrored_prompts
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !seen.insert((room, key)) {
                return;
            }
        }
        let already = rt
            .messages
            .page(room, HistoryQuery::default())
            .await
            .is_ok_and(|page| {
                page.into_iter()
                    .rev()
                    .filter(|m| m.author != Author::Event)
                    .take(12)
                    .any(|m| m.author == author && m.text.trim() == text)
            });
        if already {
            return;
        }
        let new_msg = NewMessage {
            room,
            author,
            text: text.to_owned(),
            reply_to: None,
        };
        let saved = if author == Author::Assistant {
            let agent_id = self.resolve_session_agent(session_id, task).await;
            rt.messages
                .append_attributed(new_msg, Some(&agent_id), 0, None, at)
                .await
        } else {
            rt.messages.append(new_msg, at).await
        };
        match saved {
            Ok(msg) => {
                let chat_msg = chat_message_from_stored(&msg, self.parts.clock.now(), Vec::new());
                rt.live.push_message(room, None, chat_msg);
            }
            Err(error) => {
                tracing::warn!(%error, %room, "session prompt wasn't mirrored");
            }
        }
    }

    async fn claim_mirrored_turn(&self, rt: &RunnerThreads, room: RoomId, turn_key: &str) -> bool {
        {
            let seen = self
                .mirrored_turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if seen.contains(&(room, turn_key.to_owned())) {
                return false;
            }
        }
        let stored_same = rt
            .settings
            .get(&mirrored_turn_key(room))
            .await
            .ok()
            .flatten()
            .as_deref()
            == Some(turn_key);
        let inserted = {
            let mut seen = self
                .mirrored_turns
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let fresh = seen.insert((room, turn_key.to_owned()));
            fresh && !stored_same
        };
        if !inserted {
            return false;
        }
        if let Err(error) = rt
            .settings
            .set(&mirrored_turn_key(room), &turn_key.to_owned())
            .await
        {
            tracing::debug!(%error, %room, "failed to store mirrored turn key");
        }
        true
    }

    async fn fetch_turn_trace(
        &self,
        rt: &RunnerThreads,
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
        crate::services::traces::from_transcript_steps(events, turn_id, session_id, &rt.private)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "what one event says of its session"
    )]
    pub(super) async fn keep_turn(
        &self,
        machine: &str,
        id: &str,
        thread: &CodingThread,
        task: TaskId,
        first_seen: bool,
        kind: &str,
        turn: Option<&Value>,
    ) {
        let outcome = turn
            .and_then(|turn| text(turn, "outcome"))
            .unwrap_or_else(|| "completed".to_owned());
        let turn = match (kind, &thread.status) {
            ("turn_finished", _) => SessionTurn::Finished {
                outcome: &outcome,
                last: thread.last.as_deref(),
            },
            (_, ThreadStatus::Running) => SessionTurn::Running {
                asked: thread.last_ask.as_deref(),
            },
            (_, ThreadStatus::Queued) => SessionTurn::Queued {
                asked: thread.last_ask.as_deref(),
            },
            (_, ThreadStatus::Other(_)) => SessionTurn::Unknown,
            (_, status) => SessionTurn::Stopped {
                status: status.as_str(),
                last: thread.last.as_deref(),
            },
        };
        let link = first_seen || matches!(kind, "turn_queued" | "turn_started");
        if let Err(error) = self
            .parts
            .tasks
            .session_turn(task, machine, id, turn, link)
            .await
        {
            tracing::warn!(
                task = %task.key(),
                %machine,
                session = %id,
                %error,
                "a runner session's turn could not be kept on its task"
            );
        }
    }
}

fn is_internal_worker_brief(prompt: &str) -> bool {
    if prompt.contains("Update this task's state and plan only through the MCP task/plan tools") {
        return true;
    }
    let trimmed = prompt.trim_start();
    trimmed.starts_with("# T-") && trimmed.contains("Do not post directly to chat rooms.")
}

async fn cancelled_turn_reason(
    rt: &RunnerThreads,
    room: RoomId,
    outcome: Option<&str>,
) -> TurnEndReason {
    let has_queued = rt
        .settings
        .get(&crate::services::task_threads::queued_key(room))
        .await
        .ok()
        .flatten()
        .is_some_and(|v| !v.is_empty());
    if has_queued || outcome == Some("interrupted") {
        TurnEndReason::Idle
    } else {
        TurnEndReason::Stopped
    }
}

fn end_relay_turn(
    rt: &RunnerThreads,
    room: RoomId,
    live_turn: Option<u64>,
    reason: TurnEndReason,
    msg_id: Option<api::ids::MessageId>,
) {
    if let Some(turn) = live_turn {
        rt.live.end_turn(room, Some(turn), reason, msg_id);
    } else {
        rt.live.set(room, None);
    }
}
