//! Plain words read as a Tasks filter: "website blocked this week", "garden tasks waiting on
//! me". The assistant's model reads them first; without it (or when it doesn't answer in time,
//! or answers something that isn't a filter) known words are matched. Either way the result is
//! only offered: chips the person sees and changes, the words no chip took searched as text, and
//! a word that could mean two things left as a word rather than guessed.

use api::task_filter::{Facet, FacetPick, ParseSource, ParsedChip, ParsedFilter, TaskFilter};
use opensecond_api as api;
use serde::Deserialize;

use super::filter::Facts;

/// One phrase the keyword reading knows, and the chip it makes.
#[derive(Debug, Clone)]
struct Entry {
    words: Vec<String>,
    facet: Facet,
    values: Vec<String>,
    label: String,
}

fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';' | '.' | '?' | '!'))
        .filter(|w| !w.is_empty())
        .map(|w| {
            w.trim_matches(|c: char| c == '"' || c == '\'')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Words that say nothing on their own: dropped from what's left.
const FILLER: &[&str] = &[
    "tasks", "task", "the", "a", "an", "in", "on", "for", "that", "are", "is", "with", "and", "of",
    "show", "me", "my", "all", "which", "what", "to", "due", "by", "from", "things",
];

/// Every phrase the keyword reading knows: the fixed ones and the names in `facts`.
#[expect(clippy::too_many_lines, reason = "one line per known phrase")]
fn lexicon(facts: &Facts) -> Vec<Entry> {
    let fixed: &[(&str, Facet, &[&str], &str)] = &[
        ("needs me", Facet::State, &["needs_you"], "Needs you"),
        ("needs you", Facet::State, &["needs_you"], "Needs you"),
        ("waiting on me", Facet::State, &["needs_you"], "Needs you"),
        ("waiting for me", Facet::State, &["needs_you"], "Needs you"),
        (
            "waiting on others",
            Facet::State,
            &["waiting_others"],
            "Waiting on others",
        ),
        (
            "waiting on someone",
            Facet::State,
            &["waiting_others"],
            "Waiting on others",
        ),
        (
            "waiting on someone else",
            Facet::State,
            &["waiting_others"],
            "Waiting on others",
        ),
        ("blocked", Facet::State, &["blocked"], "Blocked"),
        ("running", Facet::State, &["running"], "Running"),
        ("not started", Facet::State, &["not_started"], "Not started"),
        ("idle", Facet::State, &["idle"], "Idle"),
        ("done", Facet::State, &["done"], "Done"),
        ("finished", Facet::State, &["done"], "Done"),
        ("archived", Facet::State, &["archived"], "Archived"),
        ("stuck", Facet::Fresh, &["stuck"], "Stuck"),
        ("stale", Facet::Fresh, &["stale"], "No live run"),
        ("quiet", Facet::Fresh, &["quiet:6"], "Quiet 6h+"),
        ("updated today", Facet::Fresh, &["today"], "Moved today"),
        ("mine", Facet::Owner, &["mine"], "Mine"),
        ("my own", Facet::Owner, &["mine"], "Mine"),
        ("ember's", Facet::Owner, &["ember"], "Ember's"),
        ("embers", Facet::Owner, &["ember"], "Ember's"),
        ("overdue", Facet::Deadline, &["overdue"], "Overdue"),
        ("late", Facet::Deadline, &["overdue"], "Overdue"),
        ("today", Facet::Deadline, &["overdue", "today"], "Due today"),
        (
            "this week",
            Facet::Deadline,
            &["overdue", "today", "week"],
            "Due this week",
        ),
        (
            "this month",
            Facet::Deadline,
            &["overdue", "today", "week", "month"],
            "Due this month",
        ),
        ("no deadline", Facet::Deadline, &["none"], "No deadline"),
        ("hard deadline", Facet::Hard, &["hard"], "Hard deadline"),
        ("soft deadline", Facet::Hard, &["soft"], "Soft deadline"),
        ("no plan", Facet::Plan, &["none"], "No plan"),
        ("with a plan", Facet::Plan, &["has"], "Has a plan"),
        ("planned", Facet::Plan, &["has"], "Has a plan"),
        ("urgent", Facet::Priority, &["1"], "Urgent"),
        (
            "high priority",
            Facet::Priority,
            &["1", "2"],
            "High priority",
        ),
        ("low priority", Facet::Priority, &["4"], "Low priority"),
        ("small", Facet::Size, &["S"], "Size S"),
        ("big", Facet::Size, &["L", "XL"], "Size L, XL"),
        ("pr", Facet::Link, &["pr"], "Pull request"),
        ("prs", Facet::Link, &["pr"], "Pull request"),
        ("pull request", Facet::Link, &["pr"], "Pull request"),
        ("ticket", Facet::Link, &["ticket"], "Ticket"),
        ("tickets", Facet::Link, &["ticket"], "Ticket"),
        ("chat", Facet::Link, &["chat"], "Chat"),
    ];
    let mut entries: Vec<Entry> = fixed
        .iter()
        .map(|(words, facet, values, label)| Entry {
            words: words_of(words),
            facet: facet.clone(),
            values: values.iter().map(|v| (*v).to_owned()).collect(),
            label: (*label).to_owned(),
        })
        .collect();
    let mut named = |name: &str, facet: Facet, value: String| {
        let words = words_of(name);
        if !words.is_empty() {
            entries.push(Entry {
                words,
                facet,
                values: vec![value],
                label: name.to_owned(),
            });
        }
    };
    for p in &facts.projects {
        named(&p.name, Facet::Project, p.id.to_string());
    }
    for (id, name) in &facts.areas {
        named(name, Facet::Area, id.to_string());
    }
    for (id, name) in &facts.goals {
        named(name, Facet::Goal, id.to_string());
    }
    for (id, name) in &facts.huts {
        named(name, Facet::Hut, id.clone());
    }
    entries
}

/// A filter from chips and leftover words.
fn filter_of(chips: &[ParsedChip], rest: &str) -> TaskFilter {
    let mut filter = TaskFilter {
        text: rest.to_owned(),
        facets: Vec::new(),
    };
    for chip in chips {
        match filter.facets.iter_mut().find(|p| p.facet == chip.facet) {
            Some(pick) => {
                for v in &chip.values {
                    if !pick.values.contains(v) {
                        pick.values.push(v.clone());
                    }
                }
            }
            None => filter.facets.push(FacetPick {
                facet: chip.facet.clone(),
                values: chip.values.clone(),
            }),
        }
    }
    filter
}

/// Reads `text` by known words alone: the longest phrase first at each place; a phrase that
/// names two different things is left as words and said to be unsure.
#[must_use]
pub(crate) fn by_keywords(text: &str, facts: &Facts) -> ParsedFilter {
    let entries = lexicon(facts);
    let words = words_of(text);
    let mut chips: Vec<ParsedChip> = Vec::new();
    let mut rest: Vec<String> = Vec::new();
    let mut unsure: Vec<String> = Vec::new();
    let mut at = 0;
    while at < words.len() {
        let longest = entries
            .iter()
            .filter(|e| words[at..].starts_with(&e.words))
            .map(|e| e.words.len())
            .max();
        let Some(len) = longest else {
            if !FILLER.contains(&words[at].as_str()) {
                rest.push(words[at].clone());
            }
            at += 1;
            continue;
        };
        let phrase = words[at..at + len].join(" ");
        let mut hits: Vec<&Entry> = entries
            .iter()
            .filter(|e| e.words.len() == len && words[at..].starts_with(&e.words))
            .collect();
        hits.dedup_by(|a, b| a.facet == b.facet && a.values == b.values);
        if hits.len() > 1 {
            let what: Vec<String> = hits
                .iter()
                .map(|e| e.facet.label().to_lowercase())
                .collect();
            unsure.push(format!("{phrase} ({})", what.join(" or ")));
            rest.push(phrase);
        } else if let Some(hit) = hits.first() {
            chips.push(ParsedChip {
                facet: hit.facet.clone(),
                values: hit.values.clone(),
                label: hit.label.clone(),
                from: phrase,
            });
        }
        at += len;
    }
    let rest = rest.join(" ");
    ParsedFilter {
        filter: filter_of(&chips, &rest),
        chips,
        rest,
        source: ParseSource::Keywords,
        unsure,
    }
}

/// The instructions the model reads the words under.
#[must_use]
pub(crate) fn model_rules(facts: &Facts) -> String {
    let names = |list: Vec<(String, String)>| {
        list.into_iter()
            .map(|(id, name)| format!("{id}={name}"))
            .collect::<Vec<_>>()
            .join("; ")
    };
    format!(
        "You turn a person's words into a filter for their task list. Answer with JSON only, no \
         prose: {{\"chips\":[{{\"facet\":F,\"values\":[V...],\"label\":L,\"from\":W}}],\"rest\":R,\
         \"unsure\":[U...]}}. F and V must come from this list; W is the exact words the chip \
         came from; R is the words no chip took (searched in titles), filler words dropped; U \
         lists words that could mean two things, which you leave in R instead of guessing. Never \
         invent a value.\n\
         state: needs_you (waits on the person, \"waiting on me\"), blocked, running, \
         waiting_others, not_started, idle, done, archived.\n\
         owner: mine, ember (the assistant's).\n\
         deadline: overdue, today, week, month, later, none (\"this week\" = overdue,today,week).\n\
         hard: hard, soft. decide: today, week, month, later (when an ask must be decided).\n\
         fresh: today, week, quiet:N (no movement for N hours), stale (no live run), stuck.\n\
         plan: has, none. size: S, M, L, XL, none. priority: 1 urgent, 2 high, 3 medium, 4 low, \
         0 none. link: pr, ticket, chat, thread, none.\n\
         project: {}.\narea: {}.\ngoal: {}.\nhut: {}.",
        names(
            facts
                .projects
                .iter()
                .map(|p| (p.id.to_string(), p.name.clone()))
                .collect()
        ),
        names(
            facts
                .areas
                .iter()
                .map(|(i, n)| (i.to_string(), n.clone()))
                .collect()
        ),
        names(
            facts
                .goals
                .iter()
                .map(|(i, n)| (i.to_string(), n.clone()))
                .collect()
        ),
        names(
            facts
                .huts
                .iter()
                .map(|(i, n)| (i.clone(), n.clone()))
                .collect()
        ),
    )
}

#[derive(Deserialize)]
struct ModelAnswer {
    #[serde(default)]
    chips: Vec<ModelChip>,
    #[serde(default)]
    rest: String,
    #[serde(default)]
    unsure: Vec<String>,
}

#[derive(Deserialize)]
struct ModelChip {
    facet: String,
    #[serde(default)]
    values: Vec<String>,
    #[serde(default)]
    label: String,
    #[serde(default)]
    from: String,
}

/// Whether `value` is one `facet` can have, given the names in `facts`.
fn known(facet: &Facet, value: &str, facts: &Facts) -> bool {
    let one_of = |list: &[&str]| list.contains(&value);
    match facet {
        Facet::State => api::task_filter::TaskState::from(value).is_known(),
        Facet::Owner => one_of(&["mine", "ember"]),
        Facet::Deadline => one_of(&["overdue", "today", "week", "month", "later", "none"]),
        Facet::Hard => one_of(&["hard", "soft"]),
        Facet::Decide => one_of(&["today", "week", "month", "later"]),
        Facet::Fresh => {
            one_of(&["today", "week", "stale", "stuck"])
                || value
                    .strip_prefix("quiet:")
                    .is_some_and(|h| h.parse::<u32>().is_ok_and(|h| h > 0))
        }
        Facet::Plan => one_of(&["has", "none"]),
        Facet::Size => one_of(&["S", "M", "L", "XL", "none"]),
        Facet::Priority => one_of(&["0", "1", "2", "3", "4"]),
        Facet::Link => one_of(&["pr", "ticket", "chat", "thread", "none"]),
        Facet::Project => {
            value == "none"
                || value
                    .parse::<i64>()
                    .is_ok_and(|id| facts.projects.iter().any(|p| p.id == id))
        }
        Facet::Area => {
            value == "none"
                || value
                    .parse::<i64>()
                    .is_ok_and(|id| facts.areas.contains_key(&id))
        }
        Facet::Goal => {
            value == "none"
                || value
                    .parse::<i64>()
                    .is_ok_and(|id| facts.goals.contains_key(&id))
        }
        Facet::Hut => value == "none" || facts.huts.contains_key(value),
        _ => false,
    }
}

/// The model's answer as a filter, when it is one: JSON (perhaps fenced), every chip's facet
/// and values known. A chip with anything unknown is dropped and its words searched instead.
#[must_use]
pub(crate) fn from_model(answer: &str, facts: &Facts) -> Option<ParsedFilter> {
    let start = answer.find('{')?;
    let end = answer.rfind('}')?;
    let parsed: ModelAnswer = serde_json::from_str(answer.get(start..=end)?).ok()?;
    let mut rest: Vec<String> = words_of(&parsed.rest);
    let mut chips = Vec::new();
    for chip in parsed.chips {
        let facet = Facet::from(chip.facet.as_str());
        let ok = facet.is_known()
            && !chip.values.is_empty()
            && chip.values.iter().all(|v| known(&facet, v, facts));
        if ok {
            let label = if chip.label.trim().is_empty() {
                facet.label().to_owned()
            } else {
                chip.label.trim().to_owned()
            };
            chips.push(ParsedChip {
                facet,
                values: chip.values,
                label,
                from: chip.from,
            });
        } else {
            rest.extend(words_of(&chip.from));
        }
    }
    let rest = rest.join(" ");
    Some(ParsedFilter {
        filter: filter_of(&chips, &rest),
        chips,
        rest,
        source: ParseSource::Model,
        unsure: parsed.unsure,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::tasks::filter::ProjectFact;

    fn facts() -> Facts {
        Facts {
            now: "2026-11-28T12:00:00Z".parse().unwrap(),
            zone: jiff::tz::TimeZone::UTC,
            projects: vec![
                ProjectFact {
                    id: 1,
                    name: "Garden".to_owned(),
                    resting: false,
                    goal: None,
                },
                ProjectFact {
                    id: 2,
                    name: "Big Website".to_owned(),
                    resting: false,
                    goal: None,
                },
            ],
            areas: BTreeMap::new(),
            goals: BTreeMap::from([(5, "Garden".to_owned())]),
            huts: BTreeMap::from([("pc".to_owned(), "Pc".to_owned())]),
        }
    }

    fn chips(parsed: &ParsedFilter) -> Vec<(String, Vec<String>)> {
        parsed
            .chips
            .iter()
            .map(|c| (c.facet.as_str().to_owned(), c.values.clone()))
            .collect()
    }

    #[test]
    fn known_words_become_chips_and_the_rest_stays_words() {
        let parsed = by_keywords("big website blocked this week sign-in", &facts());
        assert_eq!(
            chips(&parsed),
            [
                ("project".to_owned(), vec!["2".to_owned()]),
                ("state".to_owned(), vec!["blocked".to_owned()]),
                (
                    "deadline".to_owned(),
                    vec!["overdue".to_owned(), "today".to_owned(), "week".to_owned()]
                ),
            ]
        );
        assert_eq!(parsed.rest, "sign-in");
        assert_eq!(parsed.filter.text, "sign-in");
        assert_eq!(parsed.source, ParseSource::Keywords);
        let me = by_keywords("tasks waiting on me", &facts());
        assert_eq!(
            chips(&me),
            [("state".to_owned(), vec!["needs_you".to_owned()])]
        );
        assert_eq!(me.rest, "");
    }

    #[test]
    fn a_name_of_two_things_is_left_as_a_word() {
        let parsed = by_keywords("garden blocked", &facts());
        assert_eq!(
            chips(&parsed),
            [("state".to_owned(), vec!["blocked".to_owned()])]
        );
        assert_eq!(parsed.rest, "garden");
        assert_eq!(parsed.unsure, ["garden (project or goal)"]);
    }

    #[test]
    fn the_models_answer_is_kept_only_where_it_is_a_filter() {
        let answer = r#"Here: ```json
            {"chips":[{"facet":"project","values":["2"],"label":"Big Website","from":"website"},
                      {"facet":"state","values":["sleepy"],"from":"sleepy"},
                      {"facet":"hut","values":["pc"],"from":"on the pc"}],
             "rest":"login","unsure":[]}```"#;
        let parsed = from_model(answer, &facts()).unwrap();
        assert_eq!(
            chips(&parsed),
            [
                ("project".to_owned(), vec!["2".to_owned()]),
                ("hut".to_owned(), vec!["pc".to_owned()]),
            ]
        );
        assert_eq!(parsed.rest, "login sleepy");
        assert_eq!(parsed.source, ParseSource::Model);
        assert!(from_model("I can't help with that", &facts()).is_none());
    }
}
