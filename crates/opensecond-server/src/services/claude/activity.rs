//! Projecting Claude stream-json output onto a turn's live activity trail.

use opensecond_api as api;

use super::stream::{Said, ToolOutcomeRecord, ToolUse};
use super::types::STEP_LENGTH;
use crate::services::live_steps::plan::parse_tool_plan;
use crate::services::live_steps::{Activity, detail, subagent_meta, tool_kind, tool_label};

/// Says on a turn's `activity` what one line of the CLI's output shows: a tool call by its
/// note or its words, thinking, a call's end, compaction. A helper agent's own calls show while
/// the call that started it runs; its thinking and results don't move the line.
pub(crate) fn show(activity: &mut Activity, said: &Said) {
    match said {
        Said::Compacting => activity.compacting(),
        Said::Compacted { .. } => activity.compacted(),
        Said::Thinking => activity.thinking(None),
        Said::TextStart => activity.text_start(),
        Said::TextDelta(delta) => activity.text_delta(delta),
        Said::ThinkingStart => activity.think_start(),
        Said::ThinkingDelta(delta) => activity.think_delta(delta),
        Said::Assistant {
            text,
            tool,
            calls,
            tools,
            thinking,
            nested,
            parent_tool_use_id,
            ..
        } => show_assistant(
            activity,
            text,
            tool.as_ref(),
            calls,
            tools,
            *thinking,
            *nested,
            parent_tool_use_id.as_deref(),
        ),
        Said::ToolResults {
            outcomes, nested, ..
        } if !*nested => {
            for record in outcomes {
                let outcome = record.as_outcome();
                activity.call_ended_with(&record.id, record.failed, Some(&outcome));
                activity.subagent_ended(&record.id, record.failed);
            }
        }
        _ => {}
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "mirrors Said::Assistant fields for concise dispatch"
)]
fn show_assistant(
    activity: &mut Activity,
    text: &str,
    tool: Option<&(String, serde_json::Value)>,
    calls: &[String],
    tools: &[ToolUse],
    thinking: bool,
    nested: bool,
    parent_tool_use_id: Option<&str>,
) {
    if !tools.is_empty() {
        let note = first_sentence(text);
        if nested {
            if let Some(last) = tools.last() {
                let line = if note.is_empty() {
                    tool_label(&last.name, &last.input, None)
                } else {
                    note
                };
                if let Some(parent_id) = parent_tool_use_id {
                    activity.subagent_progress(parent_id, Some(line.clone()), None, true);
                }
                activity.note(line);
            }
        } else {
            for (index, item) in tools.iter().enumerate() {
                if let Some((source, items)) = parse_tool_plan(&item.name, &item.input) {
                    activity.set_plan(&source, items);
                    continue;
                }
                let line = if index + 1 == tools.len() && !note.is_empty() {
                    note.clone()
                } else {
                    tool_label(&item.name, &item.input, None)
                };
                start_tool_call(activity, &item.id, &item.name, &item.input, line);
            }
        }
    } else if let Some((name, input)) = tool {
        let note = first_sentence(text);
        let line = if note.is_empty() {
            tool_label(name, input, None)
        } else {
            note
        };
        if nested || calls.is_empty() {
            if let Some(parent_id) = parent_tool_use_id {
                activity.subagent_progress(parent_id, Some(line.clone()), None, nested);
            }
            activity.note(line);
        } else if let Some((source, items)) = parse_tool_plan(name, input) {
            activity.set_plan(&source, items);
        } else {
            for id in calls {
                start_tool_call(activity, id, name, input, line.clone());
            }
        }
    } else if thinking && text.is_empty() && !nested {
        activity.thinking(None);
    }
}

fn start_tool_call(
    activity: &mut Activity,
    id: &str,
    name: &str,
    input: &serde_json::Value,
    line: String,
) {
    let private = activity.private();
    let priv_hit = detail::input_touches_private(input, private);
    let step_detail = if priv_hit {
        None
    } else {
        detail::extract_call_detail(name, input, private)
    };
    if priv_hit {
        activity.mark_private(id);
    }
    let kind = tool_kind(name);
    if kind == api::live::LiveStepKind::Subagent {
        let (role, model) = subagent_meta(name, input, None);
        activity.subagent_started(id, role, model);
    }
    activity.call_started_with(id, line, kind, step_detail);
}

/// Estimated tokens of one tool result (about four characters a token, at least one).
pub(super) fn tool_output_tokens(outcome: &ToolOutcomeRecord) -> u32 {
    let chars = outcome
        .output
        .as_deref()
        .map_or(0, |text| text.chars().count());
    u32::try_from(chars.div_ceil(4).max(1)).unwrap_or(u32::MAX)
}

/// The first sentence of `text` (up to 90 characters, ending in `.`, `!`, `?` or `…`), or its
/// first 90 characters; whitespace runs as one space.
#[must_use]
pub fn first_sentence(text: &str) -> String {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let chars: Vec<char> = flat.chars().collect();
    for (at, c) in chars.iter().enumerate().take(STEP_LENGTH + 1).skip(1) {
        if matches!(c, '.' | '!' | '?' | '…') && chars.get(at + 1).is_none_or(|next| *next == ' ')
        {
            return chars[..=at].iter().collect::<String>().trim().to_owned();
        }
    }
    chars
        .iter()
        .take(STEP_LENGTH)
        .collect::<String>()
        .trim()
        .to_owned()
}
