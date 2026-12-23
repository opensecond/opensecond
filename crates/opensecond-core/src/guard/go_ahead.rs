//! Go-ahead cards for the final steps of a job in the browser or on the owner's Mac: the
//! rules on words. A final step goes through on the job's grant ([`super::grants`]), on the
//! exact text the owner OK'd for a message or a post, or on that step's own Go ahead card; the
//! hard steps ask every time.

use std::sync::LazyLock;

use regex::Regex;

use super::go;

/// How long a planned job's OK lasts.
pub const PLAN_HOURS: i64 = 4;

/// How long the owner's request in a room carries: a task made there that long after their
/// last message there is still theirs.
pub const CARRY_HOURS: i64 = 72;

/// The owner's lines in a task's history that aren't words of theirs: a tap, and what their
/// app's buttons note.
static TAPPED: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"^(?:Chose: |Created$|Started$|Back to to do$|Waiting on .+$|Done$|Canceled$|Archived by .+$|Archived with [A-Z]+-\d+$|Unarchived by .+$|Decide by |No decide-by date$|Turned ultra mode |Changed the description$|Posted reply )").ok()
});

/// Whether a history line of the owner's is a tap or a button's note, not their words.
#[must_use]
pub fn tapped(text: &str) -> bool {
    TAPPED.as_ref().is_some_and(|re| re.is_match(text))
}

/// Whether a history line is the owner's tap (`Chose: <answer>`).
#[must_use]
pub fn is_choice(text: &str) -> bool {
    text.starts_with("Chose: ")
}

/// A plan's step and a button's label are the same step when one's words hold all of the
/// other's ("Create app" and "Create"); "Create app" never covers "Create API key".
#[must_use]
pub fn matches(step: &str, label: &str) -> bool {
    let a = go::loose_words(&go::loose(step));
    let b = go::loose_words(&go::loose(label));
    !a.is_empty()
        && !b.is_empty()
        && (a.iter().all(|w| b.contains(w)) || b.iter().all(|w| a.contains(w)))
}

/// Formatted content for a planned job's Go ahead approval card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlanCardContent {
    /// Short name of the job.
    pub what: String,
    /// Card question shown to the owner.
    pub question: String,
    /// Short action line.
    pub action: String,
    /// Summary bullet lines.
    pub brief: Vec<String>,
    /// Descriptions of each answer button.
    pub notes: Vec<String>,
}

/// Quotes and comma-joins a list of step labels.
#[must_use]
pub fn format_step_list(steps: &[String]) -> String {
    steps
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Builds the text content for a planned browser/Mac job's Go ahead card.
#[must_use]
pub fn build_plan_card(task_key: &str, job: &str, steps: &[String]) -> PlanCardContent {
    let joined = format_step_list(steps);
    PlanCardContent {
        what: job.to_owned(),
        question: format!(
            "The assistant's browser job on {task_key}: {job}. The final steps it will click: {joined}. OK the whole job?"
        ),
        action: format!("OK the job: {job}").chars().take(90).collect(),
        brief: vec![
            format!("Job: {job}").chars().take(160).collect(),
            format!("Final steps: {joined}").chars().take(160).collect(),
            "Payments, purchases, passwords and account security still ask you each time"
                .to_owned(),
        ],
        notes: vec![
            "Every step of this job goes through, in the browser and on your Mac, no card for each"
                .to_owned(),
            "Nothing is clicked".to_owned(),
        ],
    }
}

/// Every pattern here compiles.
#[must_use]
pub fn patterns_compile() -> bool {
    TAPPED.is_some()
}

#[cfg(test)]
mod plan_card_tests {
    use super::{build_plan_card, format_step_list};

    #[test]
    fn formats_steps_and_builds_plan_card_content() {
        let steps = vec!["Create app".to_owned(), "Enable webhook".to_owned()];
        assert_eq!(
            format_step_list(&steps),
            r#""Create app", "Enable webhook""#
        );
        let card = build_plan_card("K-12", "Setup Slack app", &steps);
        assert_eq!(card.what, "Setup Slack app");
        assert!(card.question.contains("K-12"));
        assert!(card.question.contains(r#""Create app", "Enable webhook""#));
        assert_eq!(card.action, "OK the job: Setup Slack app");
        assert_eq!(card.brief.len(), 3);
        assert_eq!(card.notes.len(), 2);
    }
}
