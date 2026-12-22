//! Pure domain orchestration for pre-meeting preparation tasks.
//!
//! Computes the lookahead window (`FROM..TO`), filters out focus blocks, deduplicates by
//! `<title>@<start>` keeping the newest [`MEETING_PREP_KEPT`] records, and formats the exact
//! assistant task brief.

use std::time::Duration;

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_plugin_sdk::CalendarEventSummary;
use serde_json::{Map, Value};

/// Maximum number of deduplicated meeting prep keys remembered in the rolling window.
pub const MEETING_PREP_KEPT: usize = 100;

/// How often the server polls the calendar for upcoming meetings.
pub const MEETING_PREP_TICK: Duration = Duration::from_mins(10);

/// An event is prepared once it starts sooner than [`MEETING_PREP_TO`]...
pub const MEETING_PREP_TO: SignedDuration = SignedDuration::from_mins(80);

/// ...and not earlier than [`MEETING_PREP_FROM`], so each event falls inside a single tick window.
pub const MEETING_PREP_FROM: SignedDuration = SignedDuration::from_mins(35);

/// Normalized calendar event fields required for meeting prep planning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeetingEventInput {
    /// Event title.
    pub title: String,
    /// Raw start string (typically RFC 3339 or local timestamp).
    pub start: String,
    /// Optional calendar kind (`"focus"`, `"meeting"`, ...).
    pub kind: Option<String>,
    /// Optional truthy location text.
    pub location: Option<String>,
    /// Optional formatted attendee count text for the brief sentence.
    pub people_text: Option<String>,
    /// Optional numeric attendee count for persistence/UI display.
    pub people_count: Option<u32>,
    /// Optional truthy notes text.
    pub notes: Option<String>,
}

impl MeetingEventInput {
    /// Parses raw calendar JSON event fields using the same truthiness rules as `CalendarService`.
    #[must_use]
    pub fn from_json_map(event: &Map<String, Value>) -> Self {
        let title = json_text_of(event.get("title"));
        let start = json_text_of(event.get("start"));
        let kind = event.get("kind").and_then(Value::as_str).map(str::to_owned);
        let location =
            json_truthy(event.get("location")).then(|| json_text_of(event.get("location")));
        let people_text =
            json_truthy(event.get("people")).then(|| json_text_of(event.get("people")));
        let people_count = event
            .get("people")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok());
        let notes = json_truthy(event.get("notes")).then(|| json_text_of(event.get("notes")));
        Self {
            title,
            start,
            kind,
            location,
            people_text,
            people_count,
            notes,
        }
    }

    /// Adapts a [`CalendarEventSummary`] returned by `CalendarReader` into [`MeetingEventInput`].
    #[must_use]
    pub fn from_calendar_summary(summary: &CalendarEventSummary) -> Self {
        let people_count = summary.people.filter(|&count| count > 0);
        Self {
            title: summary.title.clone(),
            start: summary.start.clone(),
            kind: summary.kind.clone(),
            location: summary.location.clone().filter(|s| !s.is_empty()),
            people_text: people_count.map(|count| count.to_string()),
            people_count,
            notes: summary.notes.clone().filter(|s| !s.is_empty()),
        }
    }
}

/// Planned meeting prep task computed by [`plan_meeting_preps`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedMeetingPrep {
    /// Canonical deduplication key (`<title>@<start>`).
    pub dedup_key: String,
    /// Meeting title.
    pub title: String,
    /// Raw meeting start timestamp string.
    pub start: String,
    /// Local wall-clock time (`HH:MM`) in the server's time zone.
    pub local_time: String,
    /// Optional location label.
    pub location: Option<String>,
    /// Optional attendee count.
    pub people_count: Option<u32>,
    /// Generated assistant task title (`Prep: <title> at <HH:MM>`).
    pub task_title: String,
    /// Generated assistant task body brief.
    pub task_body: String,
}

/// Computes the `(from, to)` lookahead window relative to `now` for upcoming meetings.
#[must_use]
pub fn prep_window(now: Timestamp) -> (Timestamp, Timestamp) {
    (
        now.checked_add(MEETING_PREP_FROM).unwrap_or(now),
        now.checked_add(MEETING_PREP_TO).unwrap_or(now),
    )
}

/// Formats `start` as `HH:MM` in `zone`, falling back to the raw string if unparseable.
#[must_use]
pub fn format_local_time(start: &str, zone: &TimeZone) -> String {
    start.parse::<Timestamp>().map_or_else(
        |_| start.to_owned(),
        |ts| zone.to_datetime(ts).strftime("%H:%M").to_string(),
    )
}

/// Builds the assistant prep task brief for `event` starting at `local_time`.
#[must_use]
pub fn format_prep_brief(event: &MeetingEventInput, local_time: &str) -> String {
    let location = event
        .location
        .as_deref()
        .map_or_else(String::new, |loc| format!(", {loc}"));
    let people = event
        .people_text
        .as_deref()
        .map_or_else(String::new, |count| format!(", with {count} people"));
    let notes = event
        .notes
        .as_deref()
        .map_or_else(String::new, |text| format!(" Notes: {text}"));
    format!(
        "The owner has \"{}\" at {local_time}{location}{people}.{notes} Prepare them in one \
         screen: who it is with and what they are to the owner (facts), what's open between \
         them (recent messages, tasks, threads, promises), what the owner should get out of \
         it, and 2-3 questions to ask. Finish with task_done: the brief itself is the summary.",
        event.title
    )
}

/// Plans prep tasks for `events` not already recorded in `already_prepped`, skipping `"focus"`
/// blocks and returning `(planned, updated_prepped_keys)` capped at [`MEETING_PREP_KEPT`].
#[must_use]
pub fn plan_meeting_preps(
    events: &[MeetingEventInput],
    already_prepped: &[String],
    zone: &TimeZone,
) -> (Vec<PlannedMeetingPrep>, Vec<String>) {
    let mut updated = already_prepped.to_vec();
    let mut planned = Vec::new();
    for event in events {
        if event.kind.as_deref() == Some("focus") {
            continue;
        }
        let dedup_key = format!("{}@{}", event.title, event.start);
        if updated.contains(&dedup_key) {
            continue;
        }
        updated.push(dedup_key.clone());
        let excess = updated.len().saturating_sub(MEETING_PREP_KEPT);
        updated.drain(..excess);

        let local_time = format_local_time(&event.start, zone);
        let task_title = format!("Prep: {} at {local_time}", event.title);
        let task_body = format_prep_brief(event, &local_time);
        planned.push(PlannedMeetingPrep {
            dedup_key,
            title: event.title.clone(),
            start: event.start.clone(),
            local_time,
            location: event.location.clone(),
            people_count: event.people_count,
            task_title,
            task_body,
        });
    }
    (planned, updated)
}

fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0 && !n.is_nan()),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

fn json_text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "null".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn brief_formats_location_people_and_notes() {
        let Value::Object(event) = json!({ "title": "Review", "start": "2026-10-21T10:00:00Z", "location": "Room 2", "people": 3, "notes": "bring the plan" })
        else {
            return;
        };
        let parsed = MeetingEventInput::from_json_map(&event);
        let text = format_prep_brief(&parsed, "10:00");
        assert!(text.starts_with(
            "The owner has \"Review\" at 10:00, Room 2, with 3 people. Notes: bring the plan \
             Prepare them"
        ));

        let plain = MeetingEventInput::from_json_map(
            json!({ "title": "Call", "start": "2026-10-21T09:30:00Z" })
                .as_object()
                .unwrap(),
        );
        let plain_text = format_prep_brief(&plain, "09:30");
        assert!(plain_text.starts_with("The owner has \"Call\" at 09:30. Prepare them"));
    }

    #[test]
    fn planner_filters_focus_blocks_deduplicates_and_caps_kept_keys() {
        let existing: Vec<String> = (0..MEETING_PREP_KEPT)
            .map(|i| format!("Old {i}@2026-10-20T09:00:00Z"))
            .collect();
        let events = vec![
            MeetingEventInput {
                title: "Deep work".to_owned(),
                start: "2026-10-21T11:00:00Z".to_owned(),
                kind: Some("focus".to_owned()),
                location: None,
                people_text: None,
                people_count: None,
                notes: None,
            },
            MeetingEventInput {
                title: "Sync".to_owned(),
                start: "2026-10-21T11:00:00Z".to_owned(),
                kind: Some("meeting".to_owned()),
                location: Some("Zoom".to_owned()),
                people_text: Some("2".to_owned()),
                people_count: Some(2),
                notes: None,
            },
            MeetingEventInput {
                title: "Sync".to_owned(),
                start: "2026-10-21T11:00:00Z".to_owned(),
                kind: Some("meeting".to_owned()),
                location: Some("Zoom".to_owned()),
                people_text: Some("2".to_owned()),
                people_count: Some(2),
                notes: None,
            },
        ];

        let (planned, updated) = plan_meeting_preps(&events, &existing, &TimeZone::UTC);
        assert_eq!(planned.len(), 1);
        assert_eq!(planned[0].task_title, "Prep: Sync at 11:00");
        assert_eq!(planned[0].dedup_key, "Sync@2026-10-21T11:00:00Z");
        assert_eq!(updated.len(), MEETING_PREP_KEPT);
        assert_eq!(updated.last().unwrap(), "Sync@2026-10-21T11:00:00Z");
        assert!(!updated.iter().any(|k| k.starts_with("Old 0@")));
    }

    #[test]
    fn prep_window_spans_35_to_80_minutes_ahead() {
        let now: Timestamp = "2026-10-21T10:00:00Z".parse().unwrap();
        let (from, to) = prep_window(now);
        assert_eq!(from.to_string(), "2026-10-21T10:35:00Z");
        assert_eq!(to.to_string(), "2026-10-21T11:20:00Z");
    }
}
