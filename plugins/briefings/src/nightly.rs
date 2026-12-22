//! Pure domain orchestration for the nightly memory review and weekly learning digest.
//!
//! Evaluates trial rules against recent corrections, selects candidates for triage and weekly
//! review cards, formats the Main room `Event:` prompt, and computes due/next-run scheduling.

use std::time::Duration;

use jiff::civil::{Time, Weekday};
use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use opensecond_core::memory::cut;
use opensecond_core::memory::facts::Fact;
use opensecond_core::memory::forget::{Tombstone, words};
use opensecond_core::memory::learning::{Correction, Trial};

/// Local wall-clock time when the nightly memory review runs (`03:30`).
pub const NIGHTLY_AT: Time = Time::constant(3, 30, 0, 0);

/// Day of the week when the weekly review card accompanies the nightly run.
pub const NIGHTLY_WEEKLY: Weekday = Weekday::Sunday;

/// Maximum noticed correction candidates sent for triage in a single night.
pub const NIGHTLY_MOST_CANDIDATES: usize = 40;

/// Lookahead window (in hours) for trial rules ending within the current review day.
const TRIAL_SOON_HOURS: i64 = 26;

/// Pure inputs required to plan one nightly review run.
#[derive(Clone, Debug)]
pub struct NightlyPlanInput {
    /// Current instant.
    pub now: Timestamp,
    /// Server local time zone.
    pub zone: TimeZone,
    /// All active trial rules.
    pub trials: Vec<Trial>,
    /// Corrections observed over the review lookback (`TRIAL_DAYS * 2`).
    pub corrections: Vec<Correction>,
    /// Untriaged correction candidates.
    pub untriaged: Vec<Correction>,
    /// Facts awaiting owner confirmation.
    pub pending_facts: Vec<Fact>,
}

/// Pure decision plan emitted by [`plan_nightly_review`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NightlyPlan {
    /// Trial IDs that ended cleanly without repeat mistakes and should be kept as standing rules.
    pub to_keep: Vec<i64>,
    /// Trial IDs whose mistake recurred and should be put to the owner tonight.
    pub held: Vec<i64>,
    /// Count of untriaged correction candidates included in the brief.
    pub triage: usize,
    /// Whether this run includes the weekly "What I learned this week" card.
    pub weekly: bool,
    /// Formatted `Event:` prompt for Main's assistant (`None` when nothing requires action).
    pub prompt: Option<String>,
}

/// Computes trial promotions, held trials, candidate triage lines, weekly cards, and the optional
/// assistant prompt without performing I/O.
#[must_use]
pub fn plan_nightly_review(input: NightlyPlanInput) -> NightlyPlan {
    let soon = input.now + SignedDuration::from_hours(TRIAL_SOON_HOURS);
    let mut to_keep = Vec::new();
    let mut held = Vec::new();
    let mut remaining_trials = Vec::new();

    for trial in input.trials {
        if trial.ends > soon {
            remaining_trials.push(trial);
        } else if trial_repeated(&trial, &input.corrections) {
            held.push(trial.id);
            remaining_trials.push(trial);
        } else {
            to_keep.push(trial.id);
        }
    }

    let mut candidates = input.untriaged;
    candidates.truncate(NIGHTLY_MOST_CANDIDATES);
    let triage = candidates.len();

    let weekday = input.now.to_zoned_datetime(input.zone).weekday();
    let weekly = weekday == NIGHTLY_WEEKLY
        && (!remaining_trials.is_empty() || !input.pending_facts.is_empty());

    // The card holds every running trial and pending fact on the weekly night, plus any trial
    // ending today whose mistake recurred so nothing lapses unjudged.
    let card: Vec<&Trial> = remaining_trials
        .iter()
        .filter(|trial| weekly || held.contains(&trial.id))
        .collect();

    if candidates.is_empty() && card.is_empty() {
        return NightlyPlan {
            to_keep,
            held,
            triage,
            weekly,
            prompt: None,
        };
    }

    let mut brief: Vec<String> = vec!["Nightly memory review.".to_owned()];
    if !candidates.is_empty() {
        brief.push(
            "\nThe server noticed these messages of the owner's that may be corrections of \
             you. For each, decide: a real correction of something you did gets \
             correction_triage with its id, the lesson that would have avoided it, and \
             lessonToOwner (that lesson as one short line to the owner, in the second \
             person); a bug report, a question or anything else gets correction_triage with \
             its id alone."
                .to_owned(),
        );
        brief.extend(candidates.iter().map(candidate_line));
    }

    if !card.is_empty() || weekly {
        brief.push(if weekly {
            "\nIt is the weekly review. Write the owner one short message, \"What I \
             learned this week\": each rule on trial below with your advice (keep or drop, \
             and why in a few words), then each fact waiting for them to confirm it, with \
             your advice (confirm or drop). End by asking them to reply \"yes\" to apply all \
             of your advice, or to say what to change. When they answer, apply it: lesson_set \
             with trial to keep a rule, trial_drop to drop one, fact_confirm or fact_drop \
             for the facts."
                .to_owned()
        } else {
            "\nThese rules on trial end today, but the owner corrected you on the same thing \
             since. Ask the owner in one short message whether to keep each (reworded, if \
             it should be) or drop it, with your advice. When they answer, apply it: \
             lesson_set with trial to keep a rule, trial_drop to drop one."
                .to_owned()
        });
        for trial in &card {
            brief.push(format!(
                "- T{} ({}{}): {}",
                trial.id,
                trial.at.strftime("%-d %b"),
                if held.contains(&trial.id) {
                    ", the mistake came back since"
                } else {
                    ""
                },
                cut(&trial.text, 300)
            ));
        }
        for fact in input.pending_facts.iter().filter(|_| weekly) {
            brief.push(format!(
                "- To confirm: {}: {}{}",
                fact.id,
                cut(&fact.text, 300),
                fact.from
                    .as_deref()
                    .map_or_else(String::new, |from| format!(" (from {from})"))
            ));
        }
    } else {
        brief.push("\nThen reply exactly NO_REPLY.".to_owned());
    }

    NightlyPlan {
        to_keep,
        held,
        triage,
        weekly,
        prompt: Some(brief.join("\n")),
    }
}

/// Whether the owner corrected the assistant on the same thing again after `trial` started: a
/// later correction holding two of its lesson's words (or all when it has fewer).
#[must_use]
pub fn trial_repeated(trial: &Trial, corrections: &[Correction]) -> bool {
    let lesson = Tombstone::new("", &words(&trial.text), &[]);
    corrections
        .iter()
        .filter(|correction| correction.id != trial.id && correction.at > trial.at)
        .any(|correction| {
            lesson.matches(&format!(
                "{}\n{}\n{}",
                correction.said,
                correction.wrong,
                correction.lesson.as_deref().unwrap_or_default()
            ))
        })
}

/// Formats one noticed correction candidate line for the nightly review brief.
#[must_use]
pub fn candidate_line(candidate: &Correction) -> String {
    format!(
        "- #{} ({}) they said: \"{}\". {}",
        candidate.id,
        candidate.at.strftime("%-d %b"),
        cut(&candidate.said, 400),
        cut(&candidate.wrong, 400)
    )
}

/// Returns `Some(today_yyyy_mm_dd)` when tonight's review is past [`NIGHTLY_AT`] in `zone` and has
/// not yet run on `today`.
#[must_use]
pub fn is_nightly_due(now: Timestamp, zone: &TimeZone, last_day: Option<&str>) -> Option<String> {
    let local = now.to_zoned_datetime(zone.clone());
    if local.time() < NIGHTLY_AT {
        return None;
    }
    let today = local.date().to_string();
    if last_day == Some(today.as_str()) {
        None
    } else {
        Some(today)
    }
}

/// How long until the next [`NIGHTLY_AT`] in `zone`, clamped between 1 minute and 24 hours.
#[must_use]
pub fn duration_until_next(now: Timestamp, zone: &TimeZone) -> Duration {
    let zoned = now.to_zoned_datetime(zone.clone());
    let next = zoned
        .date()
        .to_datetime(NIGHTLY_AT)
        .to_zoned_datetime(zone.clone())
        .ok()
        .map(|at| at.timestamp())
        .map_or_else(
            || now + SignedDuration::from_hours(24),
            |at| {
                if at <= now {
                    at + SignedDuration::from_hours(24)
                } else {
                    at
                }
            },
        );
    next.duration_since(now)
        .unsigned_abs()
        .clamp(Duration::from_secs(60), Duration::from_hours(24))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    #[test]
    fn nightly_planner_keeps_quiet_holds_repeated_and_builds_weekly_card() {
        let t1 = Trial {
            id: 1,
            text: "Put the VAT number on every invoice".to_owned(),
            at: ts("2026-11-07T09:00:00Z"),
            ends: ts("2026-11-21T09:00:00Z"),
            said: "Invoice needs VAT".to_owned(),
            lesson_to_owner: None,
        };
        let t2 = Trial {
            id: 2,
            text: "Book calls in the owner's timezone".to_owned(),
            at: ts("2026-11-07T09:00:00Z"),
            ends: ts("2026-11-21T09:00:00Z"),
            said: "Wrong timezone".to_owned(),
            lesson_to_owner: None,
        };
        let repeat_corr = Correction {
            id: 3,
            at: ts("2026-11-15T09:00:00Z"),
            said: "The call timezone is wrong again".to_owned(),
            wrong: "Booked in UTC".to_owned(),
            lesson: Some("Check timezone before booking calls".to_owned()),
            lesson_to_owner: None,
            source: "assistant".to_owned(),
        };
        let candidate = Correction {
            id: 4,
            at: ts("2026-11-20T12:00:00Z"),
            said: "why did you send it twice?".to_owned(),
            wrong: "Sent.".to_owned(),
            lesson: None,
            lesson_to_owner: None,
            source: "auto".to_owned(),
        };

        // Saturday: quiet ends today, repeated ends today + held, candidate triaged.
        let sat = plan_nightly_review(NightlyPlanInput {
            now: ts("2026-11-21T03:30:00Z"),
            zone: TimeZone::UTC,
            trials: vec![t1, t2.clone()],
            corrections: vec![repeat_corr],
            untriaged: vec![candidate],
            pending_facts: Vec::new(),
        });
        assert_eq!(sat.to_keep, vec![1]);
        assert_eq!(sat.held, vec![2]);
        assert_eq!(sat.triage, 1);
        assert!(!sat.weekly);
        let sat_prompt = sat.prompt.unwrap();
        assert!(sat_prompt.contains("correction_triage"));
        assert!(sat_prompt.contains("T2") && sat_prompt.contains("the mistake came back"));

        // Sunday: weekly card with pending fact and running trial.
        let fact = Fact {
            id: "preferences/orders".to_owned(),
            text: "Pays upfront".to_owned(),
            from: Some("chat #5".to_owned()),
            pending: true,
            ..Fact::default()
        };
        let sun = plan_nightly_review(NightlyPlanInput {
            now: ts("2026-11-22T03:30:00Z"),
            zone: TimeZone::UTC,
            trials: vec![Trial {
                id: 3,
                text: "Check timezone before booking calls".to_owned(),
                at: ts("2026-11-15T09:00:00Z"),
                ends: ts("2026-11-29T09:00:00Z"),
                said: "Wrong timezone again".to_owned(),
                lesson_to_owner: None,
            }],
            corrections: Vec::new(),
            untriaged: Vec::new(),
            pending_facts: vec![fact],
        });
        assert!(sun.weekly);
        let sun_prompt = sun.prompt.unwrap();
        assert!(sun_prompt.contains("What I learned this week"));
        assert!(sun_prompt.contains("preferences/orders: Pays upfront (from chat #5)"));
    }

    #[test]
    fn nightly_due_and_next_wait_respect_wall_clock_schedule() {
        let before = ts("2026-11-21T03:29:00Z");
        assert_eq!(is_nightly_due(before, &TimeZone::UTC, None), None);
        assert_eq!(
            duration_until_next(before, &TimeZone::UTC),
            Duration::from_secs(60)
        );

        let at = ts("2026-11-21T03:30:00Z");
        assert_eq!(
            is_nightly_due(at, &TimeZone::UTC, None).as_deref(),
            Some("2026-11-21")
        );
        assert_eq!(is_nightly_due(at, &TimeZone::UTC, Some("2026-11-21")), None);
        assert_eq!(
            duration_until_next(at, &TimeZone::UTC),
            Duration::from_hours(24)
        );
    }
}
