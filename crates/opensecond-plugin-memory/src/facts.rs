//! Pure facts domain orchestration, ADR 0034 write-trust enforcement, and DTO mapping.

use opensecond_core::agents::AgentId;
use opensecond_core::memory::facts::{
    CATEGORIES, Fact, PEOPLE, free_id, origin, person_name, plain, slug,
};
use opensecond_core::memory::forget::Tombstone;

use crate::cognition::{
    FactGroundingInfo, classify_fact_authority, classify_fact_grounding_status,
};
use crate::dto::MemoryFactsStatsView;
use crate::mnemonic::{FactRetentionSnapshot, PERSONAL_SPACE_ID};

/// What the assistant is told when it tries to keep what the owner forgot.
pub const FORGOTTEN: &str = "The owner asked to forget this, so it is not kept. Don't save it \
again unless the owner tells you to.";

/// What a change does to the project a fact belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ProjectChange {
    /// Left as it was.
    #[default]
    Keep,
    /// Shared by every room again.
    Shared,
    /// This project's (by name).
    In(String),
}

impl ProjectChange {
    /// The change a given project name asks for: none or empty is shared.
    #[must_use]
    pub fn given(project: Option<&str>) -> Self {
        match project {
            Some(name) if !name.is_empty() => Self::In(name.to_owned()),
            _ => Self::Shared,
        }
    }
}

/// What a change does to the ADR 0045 Space partition a fact belongs to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SpaceChange {
    /// Leave the existing Space partition unchanged (new facts default to Personal Space `1`).
    #[default]
    Keep,
    /// Bind exclusively to the Personal Space (`space_id = None, shared = false`).
    Personal,
    /// Bind to a specific Space identifier (`space_id = Some(id)`).
    In(i64),
    /// Mark globally shared across all Spaces (`shared = true`).
    Shared,
}

/// A fact to keep: new (no id, or a title its category doesn't have yet) or changed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetFact {
    /// The fact's id; none: the fact with this title in its category, or a new one.
    pub id: Option<String>,
    /// One of the categories.
    pub category: String,
    /// A few words.
    pub title: String,
    /// One or two sentences.
    pub text: String,
    /// Where it came from; none: what it had.
    pub source: Option<String>,
    /// The project it belongs to.
    pub project: ProjectChange,
    /// ADR 0045 Space partition change for this fact.
    pub space: SpaceChange,
    /// Who puts it there ([`origin`]), as the server decides; none: what it had (a new fact:
    /// the assistant).
    pub origin: Option<String>,
    /// Where in the record it was said; none: what it had.
    pub from: Option<String>,
    /// It waits for the owner to confirm it. A pending change to a fact the owner has
    /// confirmed is kept apart, as a new fact, so the confirmed one stays as it is.
    pub pending: bool,
}

/// A person's card to keep: found by id, by a chat that is theirs, or by name; made if new.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SetPerson {
    /// The card's id.
    pub id: Option<String>,
    /// The person's name (a description after it is cut off).
    pub who: Option<String>,
    /// What is going on with them now, rewritten whole.
    pub now: Option<String>,
    /// A chat that is theirs, added to their chats.
    pub chat: Option<String>,
    /// Whether their messages wake the assistant at once; none: as it was.
    pub important: Option<bool>,
    /// The project they belong to.
    pub project: ProjectChange,
}

/// Authority-entrenchment disposition returned by [`plan_fact_write`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FactWriteDisposition {
    /// Normal write updating a matched existing fact or creating a new one.
    Apply,
    /// A lower-authority write matched a higher-authority entrenched incumbent and was isolated as
    /// a separate pending proposal so the incumbent remains intact.
    IsolatedPendingByEntrenchment {
        /// Higher-authority incumbent fact id preserved in place.
        incumbent_id: String,
        /// Epistemic authority tier of the preserved incumbent.
        incumbent_authority: String,
        /// Epistemic authority tier of the lower-authority incoming write.
        incoming_authority: String,
    },
}

/// Planned atomic write output for `FactService::set_fact`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedFactWrite {
    /// Assigned or preserved fact identifier (`category/slug`).
    pub id: String,
    /// Full materialized [`Fact`] ready for serialization.
    pub fact: Fact,
    /// Old fact id whose markdown file should be removed after moving categories/titles.
    pub remove_old_id: Option<String>,
    /// Authority-entrenchment disposition of this write.
    pub disposition: FactWriteDisposition,
    /// Whether this write updated a matched existing fact in place rather than creating/isolating.
    pub updated_existing: bool,
}

/// Planned atomic write output for `FactService::set_person`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlannedPersonWrite {
    /// Assigned or preserved card identifier (`people/slug`).
    pub id: String,
    /// Full materialized person [`Fact`] ready for serialization.
    pub fact: Fact,
    /// Whether this write updated an existing person card rather than creating a new card.
    pub updated_existing: bool,
}

/// Converts a core [`Fact`] into its wire representation (`opensecond_api::facts::Fact`) using
/// static classification for authority and grounding status.
#[must_use]
pub fn fact_to_api(fact: Fact) -> opensecond_api::facts::Fact {
    fact_to_api_with_grounding(fact, None)
}

/// Converts a core [`Fact`] into its wire representation (`opensecond_api::facts::Fact`),
/// enriching it with cached cognition provenance when available.
#[must_use]
pub fn fact_to_api_with_grounding(
    fact: Fact,
    grounding: Option<&FactGroundingInfo>,
) -> opensecond_api::facts::Fact {
    fact_to_api_enriched(fact, grounding, None)
}

/// Converts a core [`Fact`] into its wire representation (`opensecond_api::facts::Fact`),
/// enriching it with cached cognition provenance and FSRS-5 retention status when available.
#[must_use]
pub fn fact_to_api_enriched(
    fact: Fact,
    grounding: Option<&FactGroundingInfo>,
    retention: Option<&FactRetentionSnapshot>,
) -> opensecond_api::facts::Fact {
    let scope_key = fact.scope_key();
    let tier = classify_fact_authority(
        fact.origin.as_deref(),
        fact.pending,
        fact.confidence.as_deref(),
    );
    let default_status = classify_fact_grounding_status(&fact);
    let superseded_by = fact
        .superseded_by
        .clone()
        .or_else(|| grounding.and_then(|info| info.superseded_by.clone()))
        .map(opensecond_api::ids::FactId::new);
    let authority =
        grounding.map_or_else(|| tier.as_str().to_owned(), |info| info.authority.clone());
    let grounding_status = if fact.superseded_by.is_some() {
        "superseded".to_owned()
    } else {
        grounding.map_or_else(
            || default_status.to_owned(),
            |info| info.grounding_status.clone(),
        )
    };
    let grounding_receipt_id = grounding.map(|info| info.receipt_id.clone());

    opensecond_api::facts::Fact {
        id: opensecond_api::ids::FactId::new(fact.id),
        category: opensecond_api::facts::FactCategory::from(fact.category),
        title: fact.title,
        text: fact.text,
        source: fact.source,
        updated: opensecond_api::time::Timestamp::from(fact.updated),
        now: fact.now,
        now_at: fact.now_at.map(opensecond_api::time::Timestamp::from),
        chats: fact.chats,
        important: fact.important,
        project: fact.project,
        origin: fact.origin,
        from: fact.from,
        pending: fact.pending,
        profile: fact.profile,
        confidence: fact.confidence,
        valid: fact.valid,
        superseded_by,
        authority: Some(authority),
        grounding_status: Some(grounding_status),
        grounding_receipt_id,
        space_id: fact.space_id,
        shared: fact.shared,
        scope_id: Some(scope_key),
        retention_health: retention.map(|r| r.health.clone()),
        below_threshold: retention.map(|r| r.below_threshold),
    }
}

/// Returns `true` when `category` belongs to a configured agent (`agent-<id>`).
#[must_use]
pub fn is_agent_category(category: &str) -> bool {
    AgentId::from_facts_category(category).is_some()
}

/// Extracts the agent-specific category prefix (`agent-<id>`) from a fact id, if applicable.
#[must_use]
pub fn agent_category_of(id: &str) -> Option<&str> {
    id.split_once('/')
        .map(|(category, _)| category)
        .filter(|category| is_agent_category(category))
}

/// Validates a fact category against standard owner categories and agent-scoped categories.
///
/// # Errors
///
/// Returns the caller-facing refusal message when `category` is unknown.
pub fn validate_category(category: &str) -> Result<(), String> {
    if CATEGORIES.contains(&category) || is_agent_category(category) {
        Ok(())
    } else {
        Err(format!("category must be one of {}", CATEGORIES.join(", ")))
    }
}

/// Normalizes and validates an owner profile override (`"pin"`, `"hide"`, or empty/`None`).
///
/// # Errors
///
/// Returns the caller-facing refusal message for unsupported values.
pub fn validate_profile_say(say: Option<&str>) -> Result<Option<String>, String> {
    match say.filter(|value| !value.is_empty()) {
        None => Ok(None),
        Some(value @ ("pin" | "hide")) => Ok(Some(value.to_owned())),
        Some(other) => Err(format!("profile must be pin, hide or empty, not {other}")),
    }
}

/// Resolves the updated project field from `change` and the prior value `was`.
#[must_use]
pub fn apply_project_change(change: ProjectChange, was: Option<String>) -> Option<String> {
    match change {
        ProjectChange::Keep => was,
        ProjectChange::Shared => None,
        ProjectChange::In(name) => Some(name),
    }
}

/// Resolves the updated `(space_id, shared)` partition pair from `change` and prior values.
#[must_use]
pub fn apply_space_change(
    change: SpaceChange,
    was_space: Option<i64>,
    was_shared: bool,
) -> (Option<i64>, bool) {
    match change {
        SpaceChange::Keep => (was_space, was_shared),
        SpaceChange::Personal => (None, false),
        SpaceChange::In(id) if id == PERSONAL_SPACE_ID || id < 1 => (None, false),
        SpaceChange::In(id) => (Some(id), false),
        SpaceChange::Shared => (None, true),
    }
}

/// Checks ADR 0034 tombstone rules: non-owner writes matching a forgotten tombstone are refused.
///
/// # Errors
///
/// Returns [`FORGOTTEN`] when a non-owner write matches any tombstone.
pub fn check_forgotten(
    title: &str,
    text: &str,
    write_origin: Option<&str>,
    tombstones: &[Tombstone],
) -> Result<(), String> {
    if write_origin == Some(origin::OWNER) || tombstones.is_empty() {
        return Ok(());
    }
    let said = format!("{title}\n{text}");
    if tombstones.iter().any(|tomb| tomb.matches(&said)) {
        return Err(FORGOTTEN.to_owned());
    }
    Ok(())
}

/// Plans an ADR 0034-compliant fact write (`set_fact`) without performing disk I/O.
///
/// # Errors
///
/// Returns a caller-facing refusal reason for invalid category, forgotten tombstone match, or
/// missing explicit `id`.
#[expect(
    clippy::too_many_lines,
    reason = "sequential ADR 0034 validation, incumbent entrenchment check, id allocation, and build"
)]
pub fn plan_fact_write(
    change: &SetFact,
    existing_in_scope: &[Fact],
    tombstones: &[Tombstone],
    file_exists: impl Fn(&str) -> bool,
) -> Result<PlannedFactWrite, String> {
    validate_category(&change.category)?;
    check_forgotten(
        &change.title,
        &change.text,
        change.origin.as_deref(),
        tombstones,
    )?;

    let (target_space, target_shared) = apply_space_change(change.space, None, false);
    let target_effective_space = if target_shared {
        None
    } else {
        Some(target_space.unwrap_or(PERSONAL_SPACE_ID))
    };

    let matched = match change.id.as_deref().filter(|id| !id.is_empty()) {
        Some(id) => Some(
            existing_in_scope
                .iter()
                .find(|fact| fact.id == id)
                .cloned()
                .ok_or_else(|| format!("no fact {id}"))?,
        ),
        None => existing_in_scope
            .iter()
            .filter(|fact| {
                fact.superseded_by.is_none()
                    && fact.category == change.category
                    && plain(&fact.title) == plain(&change.title)
                    && fact.shared == target_shared
                    && fact.effective_space_id() == target_effective_space
            })
            .max_by(|a, b| {
                let rank = |fact: &Fact| {
                    (
                        classify_fact_authority(
                            fact.origin.as_deref(),
                            fact.pending,
                            fact.confidence.as_deref(),
                        ),
                        !fact.pending,
                    )
                };
                rank(a).cmp(&rank(b)).then_with(|| b.id.cmp(&a.id))
            })
            .cloned(),
    };

    // Lower-authority claims and pending changes never silently overwrite an entrenched incumbent;
    // keep the incumbent intact and isolate the incoming write as a separate pending proposal.
    let incoming_origin = change
        .origin
        .as_deref()
        .or_else(|| matched.as_ref().and_then(|e| e.origin.as_deref()))
        .unwrap_or(origin::ASSISTANT);
    let incoming_tier = classify_fact_authority(Some(incoming_origin), change.pending, None);
    let entrenched_incumbent = matched.as_ref().filter(|existing| {
        if existing.pending {
            return false;
        }
        let existing_tier = classify_fact_authority(
            existing.origin.as_deref(),
            existing.pending,
            existing.confidence.as_deref(),
        );
        incoming_tier < existing_tier
    });

    let disposition = if let Some(existing) = entrenched_incumbent {
        let existing_tier = classify_fact_authority(
            existing.origin.as_deref(),
            existing.pending,
            existing.confidence.as_deref(),
        );
        FactWriteDisposition::IsolatedPendingByEntrenchment {
            incumbent_id: existing.id.clone(),
            incumbent_authority: existing_tier.as_str().to_owned(),
            incoming_authority: incoming_tier.as_str().to_owned(),
        }
    } else {
        FactWriteDisposition::Apply
    };

    let isolated_pending = !matches!(disposition, FactWriteDisposition::Apply);
    let old = if isolated_pending { None } else { matched };
    let updated_existing = old.is_some();

    let id = match &old {
        Some(existing)
            if existing.category == change.category
                && slug(&existing.title) == slug(&change.title) =>
        {
            existing.id.clone()
        }
        _ => free_id(
            &change.category,
            &change.title,
            old.as_ref().map(|existing| existing.id.as_str()),
            file_exists,
        ),
    };

    let remove_old_id = old
        .as_ref()
        .filter(|existing| existing.id != id)
        .map(|existing| existing.id.clone());

    let was = old.unwrap_or_default();
    let (space_id, shared) = apply_space_change(change.space, was.space_id, was.shared);
    let fact = Fact {
        id: id.clone(),
        category: change.category.clone(),
        title: change.title.clone(),
        text: change.text.clone(),
        source: change.source.clone().unwrap_or_else(|| was.source.clone()),
        project: apply_project_change(change.project.clone(), was.project.clone()),
        origin: change
            .origin
            .clone()
            .or_else(|| was.origin.clone())
            .or_else(|| Some(origin::ASSISTANT.to_owned())),
        from: change.from.clone().or_else(|| was.from.clone()),
        pending: change.pending || isolated_pending,
        space_id,
        shared,
        ..was
    };

    Ok(PlannedFactWrite {
        id,
        fact,
        remove_old_id,
        disposition,
        updated_existing,
    })
}

/// Plans an update or creation for a `people/*` card (`set_person`) without performing disk I/O.
///
/// # Errors
///
/// Returns a caller-facing refusal reason for an unknown card `id` or a new card missing `who`.
pub fn plan_person_write(
    mut change: SetPerson,
    people_facts: &[Fact],
    now: &str,
    file_exists: impl Fn(&str) -> bool,
) -> Result<PlannedPersonWrite, String> {
    if let Some(who) = change.who.as_mut().filter(|who| !who.is_empty()) {
        *who = person_name(who);
    }

    let by_id = change
        .id
        .as_deref()
        .and_then(|id| people_facts.iter().find(|fact| fact.id == id));
    let by_chat = || {
        change
            .chat
            .as_deref()
            .filter(|chat| !chat.is_empty())
            .and_then(|chat| find_person_by_chat(people_facts, chat))
    };
    let by_name = || {
        change
            .who
            .as_deref()
            .filter(|who| !who.is_empty())
            .and_then(|who| {
                people_facts
                    .iter()
                    .find(|fact| plain(&fact.title) == plain(who))
            })
    };

    let old = by_id.or_else(by_chat).or_else(by_name).cloned();
    if let Some(id) = change.id.as_deref().filter(|id| !id.is_empty())
        && old.is_none()
    {
        return Err(format!("no person {id}"));
    }

    let who = change.who.as_deref().map_or_default(str::trim);
    if old.is_none() && who.is_empty() {
        return Err("a new person needs who".to_owned());
    }

    let id = match &old {
        Some(existing) => existing.id.clone(),
        None => free_id(PEOPLE, who, None, file_exists),
    };

    let mut chats = old
        .as_ref()
        .and_then(|existing| existing.chats.clone())
        .unwrap_or_default();
    if let Some(chat) = change.chat.filter(|chat| !chat.is_empty())
        && !chats.contains(&chat)
    {
        chats.push(chat);
    }

    let updated_existing = old.is_some();
    let was = old.unwrap_or_default();
    let mut fact = Fact {
        id: id.clone(),
        category: PEOPLE.to_owned(),
        title: if was.title.is_empty() {
            who.to_owned()
        } else {
            was.title.clone()
        },
        chats: Some(chats),
        important: match change.important {
            Some(true) => Some(true),
            Some(false) => None,
            None => was.important,
        },
        project: apply_project_change(change.project, was.project.clone()),
        ..was
    };
    if let Some(running) = change.now {
        fact.now = Some(running);
        fact.now_at = Some(now.to_owned());
    }

    Ok(PlannedPersonWrite {
        id,
        fact,
        updated_existing,
    })
}

/// Finds the first person card in `people_facts` linked to `chat`.
#[must_use]
pub fn find_person_by_chat<'a>(people_facts: &'a [Fact], chat: &str) -> Option<&'a Fact> {
    people_facts.iter().find(|fact| {
        fact.chats
            .as_ref()
            .is_some_and(|chats| chats.iter().any(|known| known == chat))
    })
}

/// Aggregates ADR 0034 fact breakdown metrics for status reporting.
#[must_use]
pub fn summarize_facts(facts: &[Fact], tombstones_count: usize) -> MemoryFactsStatsView {
    let mut confirmed = 0;
    let mut pending = 0;
    let mut superseded = 0;
    let mut pinned = 0;
    let mut hidden = 0;
    let mut sensitive = 0;
    for fact in facts {
        if fact.superseded_by.is_some() {
            superseded += 1;
        }
        if fact.pending {
            pending += 1;
        } else {
            confirmed += 1;
        }
        match fact.profile.as_deref() {
            Some("pin") => pinned += 1,
            Some("hide") => hidden += 1,
            _ => {}
        }
        if fact.is_sensitive() {
            sensitive += 1;
        }
    }
    MemoryFactsStatsView {
        total: facts.len(),
        confirmed,
        pending,
        superseded,
        pinned,
        hidden,
        sensitive,
        tombstones: tombstones_count,
    }
}

#[cfg(test)]
mod tests {
    use opensecond_core::memory::forget::distinctive;

    use super::*;

    #[test]
    fn plan_fact_write_preserves_confirmed_fact_when_pending_arrives() {
        let confirmed = Fact {
            id: "preferences/orders".to_owned(),
            category: "preferences".to_owned(),
            title: "Orders".to_owned(),
            text: "Standard terms".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            pending: false,
            ..Fact::default()
        };
        let planned = plan_fact_write(
            &SetFact {
                category: "preferences".to_owned(),
                title: "Orders".to_owned(),
                text: "Pay upfront".to_owned(),
                origin: Some(origin::MESSAGE.to_owned()),
                pending: true,
                ..SetFact::default()
            },
            std::slice::from_ref(&confirmed),
            &[],
            |id| id == "preferences/orders",
        )
        .unwrap();

        assert_eq!(planned.id, "preferences/orders-2");
        assert!(planned.fact.pending);
        assert_eq!(planned.remove_old_id, None);
        assert_eq!(
            planned.disposition,
            FactWriteDisposition::IsolatedPendingByEntrenchment {
                incumbent_id: "preferences/orders".to_owned(),
                incumbent_authority: "assistant".to_owned(),
                incoming_authority: "external".to_owned(),
            }
        );
    }

    #[test]
    fn plan_fact_write_isolates_assistant_overwrite_of_owner_fact() {
        let owner_fact = Fact {
            id: "preferences/theme".to_owned(),
            category: "preferences".to_owned(),
            title: "Theme".to_owned(),
            text: "Dark mode always".to_owned(),
            origin: Some(origin::OWNER.to_owned()),
            pending: false,
            ..Fact::default()
        };
        let planned = plan_fact_write(
            &SetFact {
                category: "preferences".to_owned(),
                title: "Theme".to_owned(),
                text: "Light mode".to_owned(),
                origin: Some(origin::ASSISTANT.to_owned()),
                pending: false,
                ..SetFact::default()
            },
            std::slice::from_ref(&owner_fact),
            &[],
            |id| id == "preferences/theme",
        )
        .unwrap();

        assert_eq!(planned.id, "preferences/theme-2");
        assert!(planned.fact.pending);
        assert_eq!(planned.remove_old_id, None);
        assert_eq!(
            planned.disposition,
            FactWriteDisposition::IsolatedPendingByEntrenchment {
                incumbent_id: "preferences/theme".to_owned(),
                incumbent_authority: "owner".to_owned(),
                incoming_authority: "assistant".to_owned(),
            }
        );
    }

    #[test]
    fn plan_fact_write_skips_superseded_title_match_and_allows_owner_update() {
        let superseded = Fact {
            id: "preferences/drink".to_owned(),
            category: "preferences".to_owned(),
            title: "Drink".to_owned(),
            text: "Black coffee".to_owned(),
            origin: Some(origin::ASSISTANT.to_owned()),
            superseded_by: Some("preferences/drink-2".to_owned()),
            ..Fact::default()
        };
        let planned = plan_fact_write(
            &SetFact {
                category: "preferences".to_owned(),
                title: "Drink".to_owned(),
                text: "Matcha".to_owned(),
                origin: Some(origin::OWNER.to_owned()),
                ..SetFact::default()
            },
            &[superseded],
            &[],
            |id| id == "preferences/drink",
        )
        .unwrap();

        assert_eq!(planned.id, "preferences/drink-2");
        assert!(!planned.fact.pending);
        assert_eq!(planned.disposition, FactWriteDisposition::Apply);
        assert_eq!(planned.fact.superseded_by, None);
    }

    #[test]
    fn plan_fact_write_prefers_owner_incumbent_regardless_of_scan_order() {
        let pending = Fact {
            id: "preferences/theme-2".to_owned(),
            category: "preferences".to_owned(),
            title: "Theme".to_owned(),
            text: "Pastel mode".to_owned(),
            origin: Some(origin::MESSAGE.to_owned()),
            pending: true,
            ..Fact::default()
        };
        let owner = Fact {
            id: "preferences/theme".to_owned(),
            category: "preferences".to_owned(),
            title: "Theme".to_owned(),
            text: "Dark mode".to_owned(),
            origin: Some(origin::OWNER.to_owned()),
            pending: false,
            ..Fact::default()
        };
        let planned = plan_fact_write(
            &SetFact {
                category: "preferences".to_owned(),
                title: "Theme".to_owned(),
                text: "Light mode".to_owned(),
                origin: Some(origin::ASSISTANT.to_owned()),
                pending: false,
                ..SetFact::default()
            },
            &[pending, owner],
            &[],
            |id| id == "preferences/theme" || id == "preferences/theme-2",
        )
        .unwrap();

        assert_eq!(planned.id, "preferences/theme-3");
        assert!(planned.fact.pending);
        assert_eq!(
            planned.disposition,
            FactWriteDisposition::IsolatedPendingByEntrenchment {
                incumbent_id: "preferences/theme".to_owned(),
                incumbent_authority: "owner".to_owned(),
                incoming_authority: "assistant".to_owned(),
            }
        );
    }

    #[test]
    fn check_forgotten_refuses_non_owner_but_allows_owner() {
        let (words, keys) = distinctive("ferritin iron tablets", |_| {
            opensecond_core::memory::forget::Rarity::Key
        });
        let tomb = Tombstone::new("2026-12-06T10:00:00Z", &words, &keys);
        let err = check_forgotten(
            "Iron",
            "Ferritin is low; takes iron tablets",
            Some(origin::ASSISTANT),
            std::slice::from_ref(&tomb),
        )
        .unwrap_err();
        assert_eq!(err, FORGOTTEN);
        assert!(
            check_forgotten(
                "Iron",
                "Ferritin is low; takes iron tablets",
                Some(origin::OWNER),
                &[tomb],
            )
            .is_ok()
        );
    }
}
