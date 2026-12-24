//! Token-budgeted `ContextFrame` builder and markdown digest formatters for `BriefingsPlugin`.

use std::borrow::Cow;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::memory::cut;
use opensecond_plugin_sdk::{
    CalendarEventSummary, ContextFrame, MemorySnapshot, SkippedSource, TaskSummary,
    TurnContextInput, TurnMessageSummary,
};

use crate::BRIEFINGS_PLUGIN_ID;
use crate::dto::{BriefingsConfigView, BriefingsPrepView, BriefingsRunView};
use crate::meeting_prep::format_local_time;
use crate::nightly::{NightlyPlanInput, plan_nightly_review};
use crate::report::ReportDigestSnapshot;

const MIN_CONTEXT_BUDGET: u32 = 24;
const BRIEFINGS_CONTEXT_PRIORITY: u16 = 65;

/// Rough token estimate (~4 characters per token, at least 1 token for non-empty text).
#[must_use]
pub(crate) fn estimate_tokens(text: &str) -> u32 {
    if text.trim().is_empty() {
        return 0;
    }
    u32::try_from(text.chars().count().div_ceil(4))
        .unwrap_or(u32::MAX)
        .max(1)
}

/// Builds a bounded `before_turn_context` [`ContextFrame`] when active preps or pinned digest runs
/// exist. Returns `None` when nothing is active so fresh rooms stay completely clean.
#[must_use]
pub(crate) fn build_context_frame(
    input: &TurnContextInput,
    active_preps: &[BriefingsPrepView],
    context_runs: &[BriefingsRunView],
    plugin_budget: u32,
) -> Option<ContextFrame> {
    if active_preps.is_empty() && context_runs.is_empty() {
        return None;
    }
    let cap = input.remaining_token_budget.min(plugin_budget);
    if cap < MIN_CONTEXT_BUDGET {
        return None;
    }

    let mut ordered_preps: Vec<&BriefingsPrepView> = active_preps.iter().collect();
    if let Some(active_task) = input.active_task_id {
        let target_id = active_task.get();
        ordered_preps.sort_by_key(|prep| i32::from(prep.task_id != Some(target_id)));
    }

    let mut lines = Vec::new();
    for prep in ordered_preps.into_iter().take(3) {
        let mut line = format!(
            "Meeting prep: \"{}\" at {}",
            prep.meeting_title, prep.local_time
        );
        if let Some(loc) = prep.location.as_deref()
            && !loc.is_empty()
        {
            line.push_str(" (");
            line.push_str(loc);
            line.push(')');
        }
        if let Some(tid) = prep.task_id {
            line.push_str(" [task #");
            line.push_str(&tid.to_string());
            line.push(']');
        }
        lines.push(line);
    }

    for run in context_runs.iter().take(2) {
        let summary_snippet = cut(run.summary.trim(), 180);
        lines.push(format!(
            "Digest [{}]: {} — {}",
            run.kind,
            run.title,
            summary_snippet.replace('\n', " ")
        ));
    }

    if lines.is_empty() {
        return None;
    }

    let max_chars = usize::try_from(cap).unwrap_or(400).saturating_mul(4);
    let mut joined = lines.join("; ");
    if joined.chars().count() > max_chars {
        joined = cut(&joined, max_chars.max(12)).to_owned();
    }
    let mut estimated_tokens = estimate_tokens(&joined);
    while estimated_tokens > cap && joined.chars().count() > 16 {
        let next_chars = joined.chars().count().saturating_mul(3) / 4;
        joined = cut(&joined, next_chars.max(12)).to_owned();
        estimated_tokens = estimate_tokens(&joined);
    }
    if estimated_tokens == 0 || estimated_tokens > cap {
        return None;
    }

    Some(ContextFrame {
        id: "briefings-active".to_owned(),
        source_plugin: Cow::Borrowed(BRIEFINGS_PLUGIN_ID),
        priority: BRIEFINGS_CONTEXT_PRIORITY,
        estimated_tokens,
        content: joined,
        ttl_turns: 1,
    })
}

/// Inputs gathered from read-only kernel readers for digest synthesis.
pub(crate) struct DigestInputs<'a> {
    pub(crate) kind: &'a str,
    /// What it had to skip because a connection it reads through is out.
    pub(crate) skipped: &'a [SkippedSource],
    pub(crate) now: Timestamp,
    pub(crate) zone: &'a TimeZone,
    pub(crate) config: &'a BriefingsConfigView,
    pub(crate) active_preps: &'a [BriefingsPrepView],
    pub(crate) upcoming_events: &'a [CalendarEventSummary],
    pub(crate) open_tasks: &'a [TaskSummary],
    pub(crate) recent_turns: &'a [TurnMessageSummary],
    pub(crate) memory: &'a MemorySnapshot,
    pub(crate) report: &'a ReportDigestSnapshot,
}

/// Generates `(title, markdown)` for a supported digest `kind`.
pub(crate) fn render_digest(inputs: &DigestInputs<'_>) -> Result<(String, String), String> {
    match inputs.kind {
        "morning_brief" => Ok(render_morning_brief(inputs)),
        "evening_wrap" => Ok(render_evening_wrap(inputs)),
        "nightly_preview" => Ok(render_nightly_preview(inputs)),
        "meeting_prep_preview" => Ok(render_meeting_prep_preview(inputs)),
        "weekly_digest" => Ok(render_weekly_digest(inputs)),
        "report_digest" => Ok(render_report_digest(inputs)),
        other => Err(format!(
            "unsupported digest kind '{other}'; expected one of: morning_brief, evening_wrap, \
             nightly_preview, meeting_prep_preview, weekly_digest, report_digest"
        )),
    }
}

fn finish_lines(mut lines: Vec<String>) -> String {
    lines.push(String::new());
    lines.join("\n")
}

fn render_morning_brief(inputs: &DigestInputs<'_>) -> (String, String) {
    let today = inputs.zone.to_datetime(inputs.now).date().to_string();
    let title = format!("Morning Brief ({today})");
    let mut lines = vec![format!("# {title}"), String::new()];
    if !inputs.skipped.is_empty() {
        lines.push(format!("## Skipped ({})", inputs.skipped.len()));
        for skip in inputs.skipped {
            lines.push(format!("- {}.", skip.line));
        }
        lines.push(String::new());
    }
    let calendar_out = inputs
        .skipped
        .iter()
        .find(|s| s.capability == "read_calendar");
    lines.push(format!(
        "## Upcoming Meetings ({})",
        inputs.upcoming_events.len()
    ));
    if let Some(skip) = calendar_out.filter(|_| inputs.upcoming_events.is_empty()) {
        lines.push(format!(
            "- Not checked: {} needs attention in Connections.",
            skip.label
        ));
    } else if inputs.upcoming_events.is_empty() {
        lines.push("- No meetings in the immediate prep window.".to_owned());
    } else {
        for ev in inputs.upcoming_events {
            let at = format_local_time(&ev.start, inputs.zone);
            lines.push(format!("- **{at}** — {}", ev.title));
        }
    }

    lines.push(String::new());
    lines.push(format!(
        "## Active Meeting Preps ({})",
        inputs.active_preps.len()
    ));
    if inputs.active_preps.is_empty() {
        lines.push("- None active.".to_owned());
    } else {
        for prep in inputs.active_preps.iter().take(5) {
            let task_tag = prep
                .task_id
                .map_or_else(String::new, |id| format!(" (task #{id})"));
            lines.push(format!(
                "- **{}** — {}{}",
                prep.local_time, prep.meeting_title, task_tag
            ));
        }
    }

    lines.push(String::new());
    lines.push(format!("## Open Tasks ({})", inputs.open_tasks.len()));
    if inputs.open_tasks.is_empty() {
        lines.push("- No open tasks.".to_owned());
    } else {
        for task in inputs.open_tasks.iter().take(6) {
            lines.push(format!(
                "- #{} [{}] {}",
                task.id.get(),
                task.status.as_str(),
                task.title
            ));
        }
    }

    if !inputs.recent_turns.is_empty() {
        lines.push(String::new());
        lines.push(format!(
            "## Recent Room Activity ({})",
            inputs.recent_turns.len()
        ));
        for msg in inputs.recent_turns.iter().rev().take(4).rev() {
            lines.push(format!(
                "- **{}**: {}",
                msg.author,
                cut(msg.text.trim(), 140)
            ));
        }
    }

    (title, finish_lines(lines))
}

fn render_evening_wrap(inputs: &DigestInputs<'_>) -> (String, String) {
    let today = inputs.zone.to_datetime(inputs.now).date().to_string();
    let title = format!("Evening Wrap ({today})");
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!("- Open tasks remaining: {}", inputs.open_tasks.len()),
        format!("- Active meeting preps: {}", inputs.active_preps.len()),
        format!(
            "- Nightly memory queue: {} trial(s), {} candidate(s), {} pending fact(s)",
            inputs.memory.trials.len(),
            inputs.memory.untriaged_candidates.len(),
            inputs.memory.pending_facts.len()
        ),
    ];
    if !inputs.recent_turns.is_empty() {
        lines.push(String::new());
        lines.push("## Recent Turns".to_owned());
        for msg in inputs.recent_turns.iter().rev().take(5).rev() {
            lines.push(format!(
                "- **{}**: {}",
                msg.author,
                cut(msg.text.trim(), 140)
            ));
        }
    }
    (title, finish_lines(lines))
}

fn render_nightly_preview(inputs: &DigestInputs<'_>) -> (String, String) {
    let plan = plan_nightly_review(NightlyPlanInput {
        now: inputs.now,
        zone: inputs.zone.clone(),
        trials: inputs.memory.trials.clone(),
        corrections: inputs.memory.recent_corrections.clone(),
        untriaged: inputs.memory.untriaged_candidates.clone(),
        pending_facts: inputs.memory.pending_facts.clone(),
    });
    let title = "Nightly Memory Review Preview".to_owned();
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!("- Enabled: {}", inputs.config.nightly_review_enabled),
        format!("- Trials to keep automatically: {}", plan.to_keep.len()),
        format!("- Trials held for owner review: {}", plan.held.len()),
        format!("- Candidates to triage: {}", plan.triage),
        format!("- Weekly card included: {}", plan.weekly),
        String::new(),
    ];
    if let Some(prompt) = plan.prompt {
        lines.push("## Preview Brief".to_owned());
        lines.push(String::new());
        lines.push(prompt);
    } else {
        lines.push("Nothing requires assistant or owner review tonight.".to_owned());
    }
    (title, finish_lines(lines))
}

fn render_meeting_prep_preview(inputs: &DigestInputs<'_>) -> (String, String) {
    let title = "Upcoming Meeting Prep Preview".to_owned();
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!(
            "- Meeting prep enabled: {}",
            inputs.config.meeting_prep_enabled
        ),
        format!("- Active tracked preps: {}", inputs.active_preps.len()),
    ];
    if inputs.upcoming_events.is_empty() {
        lines.push("- No timed non-all-day events found in the next prep window.".to_owned());
    } else {
        for ev in inputs.upcoming_events {
            let at = format_local_time(&ev.start, inputs.zone);
            let kind = ev.kind.as_deref().unwrap_or("meeting");
            lines.push(format!("- **{at}** [{kind}] {}", ev.title));
        }
    }
    (title, finish_lines(lines))
}

fn render_weekly_digest(inputs: &DigestInputs<'_>) -> (String, String) {
    let title = "Weekly Learning & Tasks Digest".to_owned();
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!("- Open tasks: {}", inputs.open_tasks.len()),
        format!("- Active trials: {}", inputs.memory.trials.len()),
        format!("- Pending facts: {}", inputs.memory.pending_facts.len()),
        format!(
            "- Auth report hits noted: {} (suppressed: {})",
            inputs.report.total_noted, inputs.report.total_suppressed
        ),
    ];
    for trial in inputs.memory.trials.iter().take(6) {
        lines.push(format!("- Trial T{}: {}", trial.id, cut(&trial.text, 160)));
    }
    for fact in inputs.memory.pending_facts.iter().take(6) {
        lines.push(format!(
            "- Pending fact `{}`: {}",
            fact.id,
            cut(&fact.text, 160)
        ));
    }
    (title, finish_lines(lines))
}

fn render_report_digest(inputs: &DigestInputs<'_>) -> (String, String) {
    let title = "Auth Report-Mode Access Digest".to_owned();
    let mut lines = vec![
        format!("# {title}"),
        String::new(),
        format!(
            "- Report digest enabled: {}",
            inputs.config.report_digest_enabled
        ),
        format!("- Total noted hits: {}", inputs.report.total_noted),
        format!(
            "- Hourly suppressed repeats: {}",
            inputs.report.total_suppressed
        ),
        format!("- Distinct peers seen: {}", inputs.report.unique_peers),
        String::new(),
    ];
    if inputs.report.recent.is_empty() {
        lines.push("- No unauthenticated report-mode hits recorded yet.".to_owned());
    } else {
        lines.push("## Recent Hits".to_owned());
        for hit in inputs.report.recent.iter().take(15) {
            lines.push(format!(
                "- `{}` -> `{}` (at {})",
                hit.address,
                hit.path,
                hit.noted_at.as_second()
            ));
        }
    }
    (title, finish_lines(lines))
}

#[cfg(test)]
mod tests {
    use opensecond_core::{MessageId, RoomId, task::TaskId};

    use super::*;

    #[test]
    fn context_frame_returns_none_when_idle_and_respects_token_cap() {
        let input = TurnContextInput {
            room: RoomId::MAIN,
            message_id: MessageId::new(1),
            prompt_preview: "hello".to_owned(),
            active_task_id: Some(TaskId::new(42)),
            project: None,
            remaining_token_budget: 80,
            actor_agent_id: None,
            readable_scope: opensecond_core::memory::recall::ReadableScope::Space {
                space: opensecond_core::SpaceId::PERSONAL,
                room_cutoff: None,
            },
            has_guests_in_room: false,
        };
        assert!(build_context_frame(&input, &[], &[], 400).is_none());

        let preps = vec![
            BriefingsPrepView {
                dedup_key: "Other@1".to_owned(),
                meeting_title: "Other".to_owned(),
                meeting_start: "1".to_owned(),
                local_time: "09:00".to_owned(),
                location: None,
                people_count: None,
                task_id: Some(9),
                status: "active".to_owned(),
                brief_text: "b".to_owned(),
                created_at: 1,
                updated_at: 1,
            },
            BriefingsPrepView {
                dedup_key: "Board@2".to_owned(),
                meeting_title: "Board Review with Extensive Background Details and Agenda Notes"
                    .to_owned(),
                meeting_start: "2".to_owned(),
                local_time: "11:00".to_owned(),
                location: Some("Conference Room A".to_owned()),
                people_count: Some(5),
                task_id: Some(42),
                status: "active".to_owned(),
                brief_text: "b".to_owned(),
                created_at: 2,
                updated_at: 2,
            },
        ];
        let frame = build_context_frame(&input, &preps, &[], 60).unwrap();
        assert_eq!(frame.source_plugin, BRIEFINGS_PLUGIN_ID);
        assert!(frame.estimated_tokens <= 60);
        assert!(frame.content.contains("Board Review"));
    }

    #[test]
    fn render_digest_supports_all_six_kinds_and_rejects_unknown() {
        let now: Timestamp = "2026-11-22T08:30:00Z".parse().unwrap();
        let config = BriefingsConfigView {
            meeting_prep_enabled: true,
            nightly_review_enabled: true,
            report_digest_enabled: true,
            context_token_budget: 420,
            last_nightly_run_day: None,
        };
        let zone = TimeZone::UTC;
        let memory = MemorySnapshot::default();
        let report = ReportDigestSnapshot::default();
        let inputs_for = |kind| DigestInputs {
            kind,
            skipped: &[],
            now,
            zone: &zone,
            config: &config,
            active_preps: &[],
            upcoming_events: &[],
            open_tasks: &[],
            recent_turns: &[],
            memory: &memory,
            report: &report,
        };

        for kind in [
            "morning_brief",
            "evening_wrap",
            "nightly_preview",
            "meeting_prep_preview",
            "weekly_digest",
            "report_digest",
        ] {
            let (title, md) = render_digest(&inputs_for(kind)).unwrap();
            assert_ne!(title, "");
            assert!(md.starts_with('#'));
        }
        assert!(render_digest(&inputs_for("invalid_kind")).is_err());
    }

    #[test]
    fn a_morning_brief_says_what_it_skipped_while_a_connection_is_out() {
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let config = BriefingsConfigView {
            meeting_prep_enabled: true,
            nightly_review_enabled: true,
            report_digest_enabled: true,
            context_token_budget: 420,
            last_nightly_run_day: None,
        };
        let zone = TimeZone::UTC;
        let memory = MemorySnapshot::default();
        let report = ReportDigestSnapshot::default();
        let skipped = [SkippedSource {
            capability: "read_calendar".to_owned(),
            connection: "google-calendar:work".to_owned(),
            label: "Google Calendar".to_owned(),
            reason: "auth_expired".to_owned(),
            line: "Skipped calendar check because Google Calendar needs sign-in".to_owned(),
        }];
        let inputs = DigestInputs {
            kind: "morning_brief",
            skipped: &skipped,
            now,
            zone: &zone,
            config: &config,
            active_preps: &[],
            upcoming_events: &[],
            open_tasks: &[],
            recent_turns: &[],
            memory: &memory,
            report: &report,
        };
        let (_, md) = render_digest(&inputs).unwrap();
        assert!(
            md.contains(
                "## Skipped (1)\n- Skipped calendar check because Google Calendar needs sign-in."
            ),
            "{md}"
        );
        assert!(
            md.contains("- Not checked: Google Calendar needs attention in Connections."),
            "{md}"
        );
        assert!(
            !md.contains("No meetings in the immediate prep window"),
            "{md}"
        );
        let quiet = DigestInputs {
            skipped: &[],
            ..inputs
        };
        let (_, md) = render_digest(&quiet).unwrap();
        assert!(!md.contains("Skipped"), "{md}");
    }
}
