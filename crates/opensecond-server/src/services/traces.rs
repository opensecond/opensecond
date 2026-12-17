//! Answer traces (ADR 0038): bounding step count and turn JSON size, keeping traces beside
//! assistant answers, filling collapsed summaries on chat lines, and loading full traces on
//! demand (`GET /api/messages/{id}/trace`).

use opensecond_api::chat::ChatMessage;
use opensecond_api::live::{LiveStep, LiveStepKind, StepDetail, TouchedFile};
use opensecond_api::trace::{
    MAX_DIFF, MAX_STEPS, MAX_TURN, MessageTrace, OUTPUT_TAIL, TraceSummary,
};
use opensecond_core::trace::{mask_trace_text, truncate_head_bytes, truncate_tail_bytes};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{DbError, MessageStore, MessageTraceStore, StoredTrace};
use serde_json::Value;

use crate::convert::{message_from_api, message_to_api};
use crate::services::live::LiveHub;
use crate::services::live_steps::detail::{
    ToolOutcome, extract_call_detail, input_touches_private,
};
use crate::services::live_steps::plan::{parse_plan_entries, parse_tool_plan};
use crate::services::live_steps::{
    Activity, RecordedTrace, subagent_meta, thought_heading, tool_kind, tool_label,
};
use crate::services::private::PrivatePaths;
use crate::services::talk::LiveSink;

/// Enforces [`MAX_STEPS`], per-step [`MAX_DIFF`] / [`OUTPUT_TAIL`], and the turn-wide
/// [`MAX_TURN`] serialized JSON budget, marking `cut` if anything had to be trimmed.
#[must_use]
pub(crate) fn bound(mut steps: Vec<LiveStep>, mut cut: bool) -> (Vec<LiveStep>, bool) {
    if steps.len() > MAX_STEPS {
        steps.truncate(MAX_STEPS);
        cut = true;
    }
    for step in &mut steps {
        if let Some(detail) = step.detail.as_mut() {
            if let Some(diff) = detail.diff.take() {
                let (head, trimmed) = truncate_head_bytes(&diff, MAX_DIFF);
                detail.cut |= trimmed;
                detail.diff = (!head.is_empty()).then_some(head);
            }
            if let Some(out) = detail.output.take() {
                let (tail, trimmed) = truncate_tail_bytes(&out, OUTPUT_TAIL);
                detail.cut |= trimmed;
                detail.output = (!tail.is_empty()).then_some(tail);
            }
        }
    }
    while serde_json::to_vec(&steps).map_or(usize::MAX, |bytes| bytes.len()) > MAX_TURN {
        cut = true;
        if steps.len() > 1 {
            steps.pop();
        } else {
            if let Some(detail) = steps[0].detail.as_mut() {
                detail.diff = None;
                detail.output = None;
                detail.cut = true;
            }
            break;
        }
    }
    (steps, cut)
}

/// Applies one runner step JSON object onto `activity`, keeping masked trace details while
/// updating `last_text` and `end_outcome`.
pub(crate) fn apply_step_json(
    step: &Value,
    turn_id: &str,
    activity: &mut Activity,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
) {
    if let Some(step_turn) = step.get("turn").and_then(Value::as_str)
        && step_turn != turn_id
    {
        return;
    }
    if let Some(parent_id) = step
        .get("parent")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        match step.get("kind").and_then(Value::as_str) {
            Some("tool") => {
                let name = step.get("name").and_then(Value::as_str).unwrap_or_default();
                let input_val: Value = match step.get("input") {
                    Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
                    Some(v) => v.clone(),
                    None => Value::Null,
                };
                let label = if !name.is_empty() && !input_val.is_null() {
                    tool_label(name, &input_val, None)
                } else {
                    step.get("doing")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                        .map_or_else(|| "Using a tool".to_owned(), mask_trace_text)
                };
                activity.subagent_progress(parent_id, Some(label), None, true);
            }
            Some("thinking") => {
                let text = step.get("text").and_then(Value::as_str).unwrap_or_default();
                if let Some(heading) = thought_heading(text) {
                    activity.subagent_progress(parent_id, Some(heading), None, false);
                }
            }
            _ => {}
        }
        return;
    }
    match step.get("kind").and_then(Value::as_str) {
        Some("tool") => apply_tool_step(step, activity),
        Some("result") => {
            let id = step
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("tool");
            let failed = step.get("error").and_then(Value::as_bool).unwrap_or(false);
            let output = step
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            let outcome = ToolOutcome {
                output,
                exit: None,
                patch: None,
            };
            activity.call_ended_with(id, failed, Some(&outcome));
            activity.subagent_ended(id, failed);
        }
        Some("todos") => {
            if let Some(todos) = step.get("todos").and_then(Value::as_array) {
                activity.set_plan("todo_write", parse_plan_entries(todos));
            }
        }
        Some("thinking") => {
            let text = step.get("text").and_then(Value::as_str).unwrap_or_default();
            activity.thinking(thought_heading(text));
        }
        Some("text") => {
            let text = step.get("text").and_then(Value::as_str).unwrap_or_default();
            if !text.trim().is_empty() {
                text.clone_into(last_text);
                activity.writing(last_text.clone());
            }
        }
        Some("end") => {
            *end_outcome = Some(
                step.get("outcome")
                    .and_then(Value::as_str)
                    .unwrap_or("completed")
                    .to_owned(),
            );
        }
        _ => {}
    }
}

fn apply_tool_step(step: &Value, activity: &mut Activity) {
    let id = step
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("tool");
    let name = step.get("name").and_then(Value::as_str).unwrap_or_default();
    let input_val: Value = match step.get("input") {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
        Some(v) => v.clone(),
        None => Value::Null,
    };
    let label = if !name.is_empty() && !input_val.is_null() {
        tool_label(name, &input_val, None)
    } else {
        step.get("doing")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map_or_else(|| "Running a tool".to_owned(), mask_trace_text)
    };
    let priv_hit = input_touches_private(&input_val, activity.private());
    let mut step_detail = if priv_hit {
        None
    } else {
        extract_call_detail(name, &input_val, activity.private())
    };
    if !priv_hit
        && let Some(raw_diff) = step.get("diff").and_then(Value::as_str)
        && !raw_diff.is_empty()
        && step_detail.as_ref().is_none_or(|d| d.diff.is_none())
    {
        let masked = mask_trace_text(raw_diff);
        let (head, cut) = truncate_head_bytes(&masked, MAX_DIFF);
        let d = step_detail.get_or_insert_with(StepDetail::default);
        d.cut |= cut;
        d.diff = Some(head);
        if let Some(path) = input_val
            .get("file_path")
            .or_else(|| input_val.get("Path"))
            .or_else(|| input_val.get("path"))
            .and_then(Value::as_str)
            && d.files.is_empty()
        {
            d.files.push(TouchedFile {
                path: path.to_owned(),
                edited: true,
                added: 0,
                removed: 0,
            });
        }
    }
    if let Some((source, items)) = parse_tool_plan(name, &input_val) {
        activity.set_plan(&source, items);
        return;
    }
    if priv_hit {
        activity.mark_private(id);
    }
    let kind = tool_kind(name);
    if kind == LiveStepKind::Subagent {
        let (role, model) = subagent_meta(name, &input_val, None);
        activity.subagent_started(id, role, model);
    }
    activity.call_started_with(id, label, kind, step_detail);
}

/// Replays runner transcript step `events` for `turn_id` on `session` into a sanitized,
/// secret-masked [`RecordedTrace`] (without touching any subscribed room's live stream).
#[must_use]
pub(crate) fn from_transcript_steps(
    events: &[Value],
    turn_id: &str,
    session: &str,
    private: &PrivatePaths,
) -> Option<RecordedTrace> {
    let sink = LiveSink::new(LiveHub::default(), RoomId::MAIN).with_private(private.clone());
    let mut activity = Activity::new(sink.clone());
    activity.set_session(session);
    let mut last_text = String::new();
    let mut outcome_seen = None;
    for step in events {
        apply_step_json(
            step,
            turn_id,
            &mut activity,
            &mut last_text,
            &mut outcome_seen,
        );
    }
    activity.finish();
    sink.take_trace()
}

/// Persists `trace` for assistant message `message` if the turn executed any tool or subagent
/// step, returning its [`TraceSummary`]; thinking-only turns do not produce a collapsed trace row.
///
/// # Errors
///
/// [`DbError`] when persisting the trace fails.
pub(crate) async fn keep(
    store: &MessageTraceStore,
    message: MessageId,
    trace: RecordedTrace,
) -> Result<Option<TraceSummary>, DbError> {
    let used_tools = trace
        .steps
        .iter()
        .any(|step| matches!(step.kind, LiveStepKind::Tool | LiveStepKind::Subagent));
    if !used_tools {
        return Ok(None);
    }
    let (steps, cut) = bound(trace.steps, trace.cut);
    let summary = TraceSummary::of(&steps);
    let (Ok(summary_json), Ok(steps_json)) = (
        serde_json::to_string(&summary),
        serde_json::to_string(&steps),
    ) else {
        tracing::warn!(%message, "an answer's trace could not be serialized");
        return Ok(None);
    };
    store
        .set(StoredTrace {
            message,
            summary: summary_json,
            steps: steps_json,
            cut,
            session: trace.session,
        })
        .await?;
    Ok(Some(summary))
}

/// Populates [`ChatMessage::trace`] summaries on assistant answers in `lines`.
///
/// # Errors
///
/// [`DbError`] when querying trace summaries fails.
pub async fn fill(store: &MessageTraceStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines
        .iter()
        .filter(|line| !line.mine && !line.event)
        .map(|line| message_from_api(line.id))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let summaries = store.summaries_of(&ids).await?;
    if summaries.is_empty() {
        return Ok(());
    }
    for line in lines {
        if line.mine || line.event {
            continue;
        }
        if let Some(json) = summaries.get(&message_from_api(line.id)) {
            match serde_json::from_str::<TraceSummary>(json) {
                Ok(summary) => line.trace = Some(summary),
                Err(error) => tracing::warn!(%error, "an answer's trace summary could not be read"),
            }
        }
    }
    Ok(())
}

/// Reads the full [`MessageTrace`] for `message` together with its [`RoomId`], if both the
/// message and a stored trace exist.
///
/// # Errors
///
/// [`DbError`] when querying the database fails.
pub async fn get(
    store: &MessageTraceStore,
    messages: &MessageStore,
    message: MessageId,
) -> Result<Option<(RoomId, MessageTrace)>, DbError> {
    let Some(row) = messages.get(message).await? else {
        return Ok(None);
    };
    let Some(stored) = store.get(message).await? else {
        return Ok(None);
    };
    let Ok(summary) = serde_json::from_str::<TraceSummary>(&stored.summary) else {
        tracing::warn!(%message, "stored trace summary could not be parsed");
        return Ok(None);
    };
    let Ok(steps) = serde_json::from_str::<Vec<LiveStep>>(&stored.steps) else {
        tracing::warn!(%message, "stored trace steps could not be parsed");
        return Ok(None);
    };
    Ok(Some((
        row.room,
        MessageTrace {
            message: message_to_api(message),
            summary,
            steps,
            cut: stored.cut,
            session: stored.session,
        },
    )))
}

#[cfg(test)]
mod tests {
    use opensecond_api::live::{LiveStepStatus, StepDetail, TouchedFile};

    use super::*;

    fn tool_step(id: &str, diff_bytes: usize) -> LiveStep {
        LiveStep {
            id: id.to_owned(),
            kind: LiveStepKind::Tool,
            label: format!("Editing {id}"),
            status: LiveStepStatus::Done,
            detail: Some(StepDetail {
                files: vec![TouchedFile {
                    path: format!("{id}.rs"),
                    edited: true,
                    added: 1,
                    removed: 0,
                }],
                diff: (diff_bytes > 0).then(|| "a".repeat(diff_bytes)),
                ..StepDetail::default()
            }),
        }
    }

    #[test]
    fn bound_enforces_max_steps_and_max_turn_bytes() {
        let many: Vec<LiveStep> = (0..MAX_STEPS + 15)
            .map(|i| tool_step(&format!("s-{i}"), 0))
            .collect();
        let (steps, cut) = bound(many, false);
        assert!(cut);
        assert_eq!(steps.len(), MAX_STEPS);

        // 25 * 16 KiB > 256 KiB MAX_TURN
        let heavy: Vec<LiveStep> = (0..25)
            .map(|i| tool_step(&format!("big-{i}"), MAX_DIFF))
            .collect();
        let (trimmed, byte_cut) = bound(heavy, false);
        assert!(byte_cut);
        assert!(trimmed.len() < 25);
        assert!(serde_json::to_vec(&trimmed).unwrap().len() <= MAX_TURN);
    }

    #[tokio::test]
    async fn keeps_fills_and_gets_tool_traces_while_skipping_thinking_only_turns() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = opensecond_db::Database::connect(&url).await.unwrap();
        let messages = db.messages();
        let traces = db.message_traces();
        let now = jiff::Timestamp::from_second(1_770_000_000).unwrap();

        let think_only = messages
            .append(
                opensecond_core::message::NewMessage {
                    room: RoomId::MAIN,
                    author: opensecond_core::message::Author::Assistant,
                    text: "Hello!".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        keep(
            &traces,
            think_only.id,
            RecordedTrace {
                steps: vec![LiveStep {
                    id: "t-1".to_owned(),
                    kind: LiveStepKind::Thinking,
                    label: "Thinking…".to_owned(),
                    status: LiveStepStatus::Done,
                    detail: None,
                }],
                cut: false,
                session: None,
            },
        )
        .await
        .unwrap();
        assert!(
            get(&traces, &messages, think_only.id)
                .await
                .unwrap()
                .is_none()
        );

        let with_tool = messages
            .append(
                opensecond_core::message::NewMessage {
                    room: RoomId::MAIN,
                    author: opensecond_core::message::Author::Assistant,
                    text: "Updated".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        keep(
            &traces,
            with_tool.id,
            RecordedTrace {
                steps: vec![tool_step("e-1", 10)],
                cut: false,
                session: Some("room-sess-1".to_owned()),
            },
        )
        .await
        .unwrap();

        let (room, full) = get(&traces, &messages, with_tool.id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(room, RoomId::MAIN);
        assert_eq!(full.summary.steps, 1);
        assert_eq!(full.summary.files, 1);
        assert_eq!(full.session.as_deref(), Some("room-sess-1"));

        let mut lines = vec![ChatMessage {
            id: message_to_api(with_tool.id),
            mine: false,
            event: false,
            text: "Updated".to_owned(),
            time: "now".to_owned(),
            at: crate::convert::timestamp_to_api(now),
            files: Vec::new(),
            reply: None,
            quotes: Vec::new(),
            refs: Vec::new(),
            trace: None,
            threads: Vec::new(),
            rollup: None,
            pinned: false,
            proposals: Vec::new(),
            suggested_replies: Vec::new(),
            blocks: Vec::new(),
        }];
        fill(&traces, &mut lines).await.unwrap();
        assert_eq!(lines[0].trace, Some(full.summary));
    }
}
