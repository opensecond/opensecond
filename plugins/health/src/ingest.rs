//! Pure personal Health & Screen Time ingestion, timezone normalization, walk-task policy,
//! and tool formatting delegated by both `HealthPlugin` and the `HealthDataService` kernel shim.

use jiff::civil::{Date, DateTime, Time};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_api::health_today::{HealthToday, WalkTask};
use opensecond_api::ids::{ProjectId, TaskId};
use opensecond_api::time::Timestamp as WireTime;
use opensecond_core::calendar::{day, day_text};
use opensecond_core::health_data::{
    HealthDay, STEPS_TARGET, WALK_MINUTES, Workout, walk_evidence, walk_target, walk_title, walked,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Longest phone `why` diagnostic kept when the phone sends zero days.
pub const WHY_LENGTH: usize = 300;

/// Default daily steps goal when no override is configured.
pub const DEFAULT_STEPS_TARGET: f64 = STEPS_TARGET;

/// Default minimum walk/exercise duration in minutes that closes or logs a walk task.
pub const DEFAULT_MIN_WALK_MINUTES: f64 = WALK_MINUTES;

/// Why the phone last sent zero days, and when it reported that status.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotSent {
    /// Trimmed diagnostic message from the phone.
    pub why: String,
    /// UTC millisecond RFC 3339 timestamp string.
    pub at: String,
}

/// The active project named `"Health"` (any case), which walk tasks belong to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HealthProject {
    /// Project id.
    pub id: i64,
    /// Linked goal id, if any.
    pub goal: Option<i64>,
}

/// Planned task mutation when a day's walk meets the minimum threshold.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WalkDecision {
    /// Close an existing open walk task whose target the walk reached.
    Close {
        /// Task id to mark done.
        task_id: i64,
        /// Evidence note written onto the closed task.
        evidence: String,
        /// Timestamp when the walk occurred.
        done_at: Timestamp,
    },
    /// Log a new completed walk task under the Health project.
    Log {
        /// Title for the logged task (`Walked 32 min`, `Exercised 24 min`).
        title: String,
        /// Evidence note written onto the logged task.
        evidence: String,
        /// Timestamp when the walk occurred.
        done_at: Timestamp,
    },
}

/// JavaScript-compatible JSON text coercion matching `calendar::text_of`.
#[must_use]
pub fn text_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(text)) => text.clone(),
        Some(other) => other.to_string(),
        None => "null".to_owned(),
    }
}

/// JavaScript-compatible `Number(...)` coercion for incoming health summary JSON.
#[must_use]
pub fn number(value: Option<&Value>) -> f64 {
    match value {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        Some(Value::Bool(b)) => f64::from(u8::from(*b)),
        Some(Value::Null) => 0.0,
        Some(Value::String(s)) if s.trim().is_empty() => 0.0,
        Some(Value::String(s)) => s.trim().parse().unwrap_or(f64::NAN),
        _ => f64::NAN,
    }
}

/// Optional numeric field coerced via [`number`].
#[must_use]
pub fn figure(value: Option<&Value>) -> Option<f64> {
    value.map(|v| number(Some(v)))
}

/// Extracts a valid `YYYY-MM-DD` date string from a summary JSON object.
#[must_use]
pub fn date_of(day_json: &Value) -> Option<String> {
    let date = text_of(day_json.get("date"));
    day(&date).map(|_| date)
}

/// Returns `true` when `name` looks like an `Area/City` IANA time zone identifier.
#[must_use]
pub fn is_zone_name(name: &str) -> bool {
    let word = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '_' | '+' | '-'))
    };
    let mut parts = name.split('/');
    matches!(
        (parts.next(), parts.next()),
        (Some(area), Some(city)) if word(area) && word(city.split('/').next().unwrap_or_default())
    )
}

/// Resolves `name` from the system tzdb; `"UTC"` always succeeds.
#[must_use]
pub fn system_zone(name: &str) -> Option<TimeZone> {
    if name == "UTC" {
        return Some(TimeZone::UTC);
    }
    TimeZone::get(name).ok()
}

/// Returns the phone's calendar date `back` days before `now` in `zone`.
#[must_use]
pub fn phone_day_at(zone: &TimeZone, now: Timestamp, back: i64) -> Date {
    let at = now
        .checked_sub(SignedDuration::from_hours(24 * back))
        .unwrap_or(Timestamp::UNIX_EPOCH);
    zone.to_datetime(at).date()
}

/// Timestamp when a day's walk happened (`at` in `HH:MM` that day, else local noon in `zone`).
#[must_use]
pub fn walk_done_at(date: &str, at: Option<&str>, zone: &TimeZone) -> Timestamp {
    let day = day(date).unwrap_or_default();
    let time = at
        .and_then(|at| format!("{at}:00").parse::<Time>().ok())
        .unwrap_or_else(|| Time::constant(12, 0, 0, 0));
    zone.to_timestamp(DateTime::from_parts(day, time))
        .unwrap_or(Timestamp::UNIX_EPOCH)
}

/// Parses a stored daily health JSON blob into core [`HealthDay`] fields for walk evaluation.
#[must_use]
pub fn parse_health_day(data: &Value) -> HealthDay {
    let workouts = data
        .get("workouts")
        .and_then(Value::as_array)
        .map_or_default(|workouts| {
            workouts
                .iter()
                .map(|w| Workout {
                    kind: match w.get("type") {
                        Some(kind) => text_of(Some(kind)),
                        None => "undefined".to_owned(),
                    },
                    min: figure(w.get("min")),
                    at: w
                        .get("at")
                        .filter(|at| !at.is_null())
                        .map(|at| text_of(Some(at))),
                })
                .collect()
        });
    HealthDay {
        steps: figure(data.get("steps")),
        exercise_min: figure(data.get("exerciseMin")),
        workouts,
    }
}

/// Extracts `(date, serialized_json)` entries for each day carrying a valid `YYYY-MM-DD` date.
#[must_use]
pub fn extract_health_days(body: &Value) -> Vec<(String, String)> {
    body.get("days")
        .and_then(Value::as_array)
        .map_or_default(|days| {
            days.iter()
                .filter_map(|d| Some((date_of(d)?, d.to_string())))
                .collect()
        })
}

/// Extracts the trimmed bounded `why` message when present and non-blank.
#[must_use]
pub fn extract_not_sent_why(body: &Value) -> Option<String> {
    match body.get("why") {
        Some(Value::String(why)) if !why.trim().is_empty() => {
            Some(why.trim().chars().take(WHY_LENGTH).collect())
        }
        _ => None,
    }
}

/// Extracts a valid `Area/City` time zone name from `body["tz"]`.
#[must_use]
pub fn extract_time_zone(body: &Value) -> Option<String> {
    match body.get("tz") {
        Some(Value::String(tz)) if is_zone_name(tz) => Some(tz.clone()),
        _ => None,
    }
}

/// Extracts `(date, device, serialized_json)` entries from a screen-time upload payload.
#[must_use]
pub fn extract_screentime_days(body: &Value) -> Vec<(String, String, String)> {
    body.get("days")
        .and_then(Value::as_array)
        .map_or_default(|days| {
            days.iter()
                .filter_map(|d| {
                    let device = d.get("device")?.as_str()?.to_owned();
                    Some((date_of(d)?, device, d.to_string()))
                })
                .collect()
        })
}

/// Filters open Health project tasks down to walk-targeted `(task_id, target_minutes)` entries.
#[must_use]
pub fn select_walk_targets(open_tasks: Vec<(i64, String)>) -> Vec<(i64, f64)> {
    open_tasks
        .into_iter()
        .filter_map(|(id, title)| Some((id, walk_target(&title)?)))
        .collect()
}

/// Plans whether `date`'s stored health summary closes an open walk task or logs a new done task.
#[must_use]
pub fn plan_walk_action(
    date: &str,
    stored: &Value,
    zone: &TimeZone,
    min_walk_minutes: f64,
    open_targets: &[(i64, f64)],
    already_done_task: Option<i64>,
) -> Option<WalkDecision> {
    let summary = parse_health_day(stored);
    let walk = walked(&summary)?;
    if walk.min < min_walk_minutes || already_done_task.is_some_and(|task| task != 0) {
        return None;
    }
    let evidence = walk_evidence(&walk, &summary, date);
    let done_at = walk_done_at(date, walk.at.as_deref(), zone);
    let matched = open_targets
        .iter()
        .find(|(_, target)| *target <= walk.min)
        .map(|(id, _)| *id);
    Some(match matched {
        Some(task_id) => WalkDecision::Close {
            task_id,
            evidence,
            done_at,
        },
        None => WalkDecision::Log {
            title: walk_title(&walk),
            evidence,
            done_at,
        },
    })
}

/// Builds the [`HealthToday`] state projection for `today`'s phone summary and walk tasks.
#[must_use]
pub fn build_health_today(
    today: String,
    data: &Value,
    steps_target: f64,
    at: Option<WireTime>,
    project: Option<HealthProject>,
    tasks: Vec<(i64, f64)>,
) -> HealthToday {
    let walk = walked(&parse_health_day(data));
    HealthToday {
        date: today,
        steps: figure(data.get("steps")),
        exercise_min: figure(data.get("exerciseMin")),
        move_min: walk.map(|w| w.min),
        steps_target,
        at,
        project: project.map(|p| ProjectId::from(p.id)),
        tasks: tasks
            .into_iter()
            .map(|(id, target)| WalkTask {
                id: TaskId::from(id),
                target,
            })
            .collect(),
    }
}

/// Formats the `health` MCP tool JSON response, preserving `lastSync`, `days`, and `notSent`.
#[must_use]
pub fn format_health_days_tool_json(
    rows: &[Value],
    last_sync: Option<&WireTime>,
    not_sent: Option<&NotSent>,
) -> Option<Value> {
    if rows.is_empty() {
        return None;
    }
    let mut answer = json!({ "lastSync": last_sync, "days": rows });
    if let Some(phone) = not_sent
        && let Value::Object(map) = &mut answer
    {
        map.insert(
            "notSent".to_owned(),
            json!({ "why": phone.why, "at": phone.at }),
        );
    }
    Some(answer)
}

/// Formats the `screen_time` MCP tool JSON response.
#[must_use]
pub fn format_screentime_days_tool_json(
    rows: &[Value],
    last_sync: Option<&WireTime>,
) -> Option<Value> {
    if rows.is_empty() {
        return None;
    }
    Some(json!({ "lastSync": last_sync, "days": rows }))
}

/// Returns `true` when `prompt` mentions personal health, activity, sleep, or screen-time topics
/// as whole tokens so unrelated turns incur zero prompt clutter.
#[must_use]
pub fn prompt_mentions_health(prompt: &str) -> bool {
    const SINGLE_TERMS: &[&str] = &[
        "health",
        "step",
        "steps",
        "walk",
        "walked",
        "walking",
        "exercise",
        "workout",
        "workouts",
        "sleep",
        "hrv",
        "screentime",
    ];
    const PHRASES: &[&str] = &["heart rate", "screen time", "active energy"];

    let lower = prompt.to_lowercase();
    if PHRASES.iter().any(|phrase| lower.contains(phrase)) {
        return true;
    }
    lower
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .filter(|tok| !tok.is_empty())
        .any(|tok| SINGLE_TERMS.contains(&tok))
}

/// Returns the formatted UTC `YYYY-MM-DD` date string for a `Date`.
#[must_use]
pub fn format_day(date: Date) -> String {
    day_text(date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_parses_steps_exercise_and_workouts() {
        let day = parse_health_day(&json!({
            "date": "2026-10-12", "steps": 9120, "exerciseMin": "41",
            "workouts": [{ "type": "Walking", "min": 22, "at": "07:40" }, { "min": 5 }]
        }));
        assert_eq!(day.steps, Some(9120.0));
        assert_eq!(day.exercise_min, Some(41.0));
        assert_eq!(day.workouts[0].kind, "Walking");
        assert_eq!(day.workouts[1].kind, "undefined");
    }

    #[test]
    fn zone_names_and_walk_times() {
        assert!(is_zone_name("Europe/Paris"));
        assert!(is_zone_name("America/Argentina/Salta"));
        assert!(!is_zone_name("UTC"));
        assert!(!is_zone_name("/Paris"));
        let utc = TimeZone::UTC;
        assert_eq!(
            walk_done_at("2026-10-12", Some("07:40"), &utc).to_string(),
            "2026-10-12T07:40:00Z"
        );
        assert_eq!(
            walk_done_at("2026-10-12", None, &utc).to_string(),
            "2026-10-12T12:00:00Z"
        );
    }

    #[test]
    fn prompt_health_matcher_ignores_unrelated_prompts() {
        assert!(prompt_mentions_health("How many steps did I walk today?"));
        assert!(prompt_mentions_health("Check my screen time and sleep"));
        assert!(!prompt_mentions_health("Fix sidewalk deploy pipeline"));
        assert!(!prompt_mentions_health("Review Rust clippy warnings"));
    }
}
