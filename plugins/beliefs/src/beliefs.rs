//! The plugin's whole belief state, pure and synchronous, persisted whole after each change:
//!
//! - **ground** (opensecond-ground): what things are. Every thing an ask or an event names
//!   (a task, a pull request, a release, a build) is a mention with an external key, linked to
//!   its entity by the Stage 0 fast path; chat mentions are grounded the full way (pair
//!   scoring, predicate matching, time anchoring).
//! - **revision** (opensecond-revision): what is believed about them. Each ask waiting on the
//!   person is a dependent whose support sets are its premises (one per thing it names: that
//!   task or pull request still open, that release not yet overtaken, that build not yet
//!   uploaded). When every premise is superseded, the TMS cascade says the ask is settled.
//!
//! Only a structured fact (a task closing, a program's event) may settle an ask; a premise a
//! chat message knocks over leaves a "may be stale" receipt, and an assistant's own claims are
//! held, never believed.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_core::task::TaskId;
use opensecond_ground::{
    ClaimAction, EntityType, ExternalKey, GroundEngine, GroundStore, InMemoryGroundStore,
    IngestBatch, Mention, Polarity, RawClaim, RawTemporalExpr,
};
use opensecond_plugin_sdk::{GroundingPacket, GroundingPolarity, Speaker};
use opensecond_revision::{
    Authority, Claim, ClaimId, ClaimStatus, Dependency, InMemoryRevisionStore, InvalidationEvent,
    MAX_SUPPORT_SETS, RevisionEngine, RevisionOutcome, RevisionStore, SlotKey, SourceRef,
    TrustTable,
};
use serde::{Deserialize, Serialize};

use crate::refs::{Ref, RefKind, Version, premises_in, refs_in};

/// The one revision scope: everything the hut believes.
pub(crate) const SCOPE: &str = "hut";
/// The ground scope chat mentions are grounded in (world things get one scope per kind, so
/// a task and a build with the same number never link).
const CHAT_SCOPE: &str = "hut:chat";

/// A belief-state failure (a store or engine refusal).
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub(crate) struct BeliefError(String);

fn fail(err: impl std::fmt::Display) -> BeliefError {
    BeliefError(err.to_string())
}

/// Who a structured fact or a chat claim came from, for the trust table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The kernel itself (a task closed).
    System,
    /// A program or routine (an event).
    Tool,
    /// The hut's owner, in chat.
    Person,
    /// The assistant, in chat: held.
    Assistant,
    /// Anyone else, in chat.
    Other,
}

impl Source {
    const fn kind(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Tool => "tool",
            Self::Person => "user",
            Self::Assistant => "assistant",
            Self::Other => "document",
        }
    }

    pub(crate) const fn from_speaker(speaker: Speaker) -> Self {
        match speaker {
            Speaker::Person => Self::Person,
            Speaker::Assistant => Self::Assistant,
            Speaker::Other => Self::Other,
        }
    }
}

/// An ask the plugin watches.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct WatchedAsk {
    /// Its dependent id in the revision store.
    pub(crate) dependent: String,
    /// When it was asked (unix seconds).
    pub(crate) asked_at: i64,
    /// Its action line or question, for receipts.
    pub(crate) label: String,
    /// The things it waits on (`kind:value` keys).
    pub(crate) refs: Vec<String>,
    /// Still waiting (not answered, withdrawn or closed since).
    pub(crate) open: bool,
}

/// What a settled premise says, for a receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Settled {
    /// The ask's task.
    pub(crate) task: TaskId,
    /// The ask's label.
    pub(crate) label: String,
    /// One line per thing it waited on: what became of it.
    pub(crate) reasons: Vec<String>,
    /// Every premise fell to a structured fact (so the ask may be withdrawn).
    pub(crate) structured: bool,
    /// Stable id of this settling (the triggering invalidation event).
    pub(crate) event_id: String,
}

impl Settled {
    /// The note the ask's history gets.
    pub(crate) fn note(&self) -> String {
        format!("settled elsewhere: {}", self.reasons.join("; "))
    }
}

/// What chat grounding came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChatOutcome {
    /// Claims believed (set or reinforced).
    pub(crate) believed: usize,
    /// Claims held (an assistant's, or a source not trusted to set a value).
    pub(crate) held: usize,
    /// Claims retracted.
    pub(crate) retracted: usize,
}

/// How the watching of one ask went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Watch {
    /// Watched on these things.
    Watching(Vec<Ref>),
    /// It names nothing still outstanding: nothing can settle it.
    Nothing,
    /// It names more things than a dependency may hold: never settled automatically.
    TooBroad,
}

/// Counts over the belief state (see [`Beliefs::tallies`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct BeliefTallies {
    pub(crate) linked_entities: usize,
    pub(crate) open_asks: usize,
    pub(crate) settled_asks: usize,
    pub(crate) active_claims: usize,
    pub(crate) held_claims: usize,
    pub(crate) superseded_claims: usize,
    pub(crate) retracted_claims: usize,
    pub(crate) contested_claims: usize,
    pub(crate) other_claims: usize,
}

/// The persisted form.
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Snapshot {
    ground: InMemoryGroundStore,
    revision: InMemoryRevisionStore,
    asks: BTreeMap<i64, WatchedAsk>,
    entities: BTreeMap<String, String>,
    seq: u64,
}

/// The belief state.
#[derive(Debug)]
pub(crate) struct Beliefs {
    ground: GroundEngine<InMemoryGroundStore>,
    revision: RevisionEngine<InMemoryRevisionStore>,
    trust: TrustTable,
    asks: BTreeMap<i64, WatchedAsk>,
    /// `kind:value` → the revision entity naming it (`kind/<ground entity id>`).
    entities: BTreeMap<String, String>,
    seq: u64,
}

impl Default for Beliefs {
    fn default() -> Self {
        Self::from_snapshot(Snapshot::default())
    }
}

fn ground_ts(secs: i64) -> opensecond_ground::Timestamp {
    opensecond_ground::Timestamp::from_secs(secs)
}

fn rev_ts(secs: i64) -> opensecond_revision::Timestamp {
    opensecond_revision::Timestamp::from_unix_secs(secs)
}

impl Beliefs {
    pub(crate) fn from_snapshot(snapshot: Snapshot) -> Self {
        Self {
            ground: GroundEngine::with_defaults(snapshot.ground),
            revision: RevisionEngine::with_defaults(snapshot.revision),
            trust: TrustTable::standard(),
            asks: snapshot.asks,
            entities: snapshot.entities,
            seq: snapshot.seq,
        }
    }

    pub(crate) fn snapshot(&self) -> Snapshot {
        Snapshot {
            ground: self.ground.store().clone(),
            revision: self.revision.store().clone(),
            asks: self.asks.clone(),
            entities: self.entities.clone(),
            seq: self.seq,
        }
    }

    fn next(&mut self, prefix: &str) -> String {
        self.seq = self.seq.saturating_add(1);
        format!("{prefix}-{}", self.seq)
    }

    fn scope() -> opensecond_revision::ScopeId {
        opensecond_revision::ScopeId::new(SCOPE)
    }

    /// The asks watched now, by task.
    pub(crate) const fn asks(&self) -> &BTreeMap<i64, WatchedAsk> {
        &self.asks
    }

    /// The thing named by `r`, through opensecond-ground's Stage 0 external-key fast path: its
    /// revision entity. Unknown things are made only when `create` (an ask names them); a
    /// fact about a thing no ask ever named is not kept.
    fn entity(&mut self, r: &Ref, at: i64, create: bool) -> Result<Option<String>, BeliefError> {
        let key = r.key();
        if !create && !self.entities.contains_key(&key) {
            return Ok(None);
        }
        let scope = opensecond_ground::ScopeId::new(format!("hut:{}", r.kind.key_kind()));
        let mention_id = self.next("m");
        let mention = Mention::new(
            mention_id,
            scope.clone(),
            r.label(),
            EntityType::Unknown,
            ground_ts(at),
        )
        .with_external_key(ExternalKey::exclusive(r.kind.key_kind(), r.value.clone()));
        self.ground
            .ingest(IngestBatch::new(scope.clone(), vec![mention], Vec::new()))
            .map_err(fail)?;
        let found = self
            .ground
            .store()
            .list_entities(&scope)
            .map_err(fail)?
            .into_iter()
            .find(|e| {
                e.external_keys
                    .iter()
                    .any(|k| k.kind == r.kind.key_kind() && k.value == r.value)
            })
            .map(|e| format!("{}/{}", r.kind.key_kind(), e.id.as_str()));
        if let Some(entity) = &found {
            self.entities.insert(key, entity.clone());
        }
        Ok(found)
    }

    fn slot(entity: &str, attribute: &str) -> SlotKey {
        SlotKey::functional(Self::scope(), entity, attribute)
    }

    /// The active claim on `slot` believed at `at`, if any.
    fn active_at(&self, slot: &SlotKey, at: i64) -> Result<Option<Claim>, BeliefError> {
        Ok(self
            .revision
            .store()
            .list_claims_for_slot(slot)
            .map_err(fail)?
            .into_iter()
            .find(|c| c.status == ClaimStatus::Active && c.is_valid_at(rev_ts(at))))
    }

    /// Starts watching `task`'s ask (asked at `asked_at`, in the words `text`): one support set
    /// per thing it says it waits on that is still outstanding then. `closed_before` lists things already
    /// known settled when it was asked; those are not premises.
    pub(crate) fn watch_ask(
        &mut self,
        task: TaskId,
        text: &str,
        label: &str,
        asked_at: i64,
        closed_before: &BTreeSet<Ref>,
    ) -> Result<Watch, BeliefError> {
        let dependent = format!("ask:{}:{asked_at}", task.get());
        if self
            .asks
            .get(&task.get())
            .is_some_and(|a| a.open && a.dependent == dependent)
        {
            let refs = self.asks[&task.get()]
                .refs
                .iter()
                .filter_map(|k| Ref::from_key(k))
                .collect();
            return Ok(Watch::Watching(refs));
        }
        self.end_ask(task);
        let refs: Vec<Ref> = premises_in(text, Some(task))
            .into_iter()
            .filter(|r| !closed_before.contains(r))
            .collect();
        if refs.len() > MAX_SUPPORT_SETS {
            return Ok(Watch::TooBroad);
        }
        let mut premises: Vec<(Ref, ClaimId)> = Vec::new();
        for r in refs {
            let Some(entity) = self.entity(&r, asked_at, true)? else {
                continue;
            };
            let (attribute, presumed) = r.kind.premise();
            let slot = Self::slot(&entity, attribute);
            match self.active_at(&slot, asked_at)? {
                Some(claim) if claim.value == presumed => premises.push((r, claim.id)),
                Some(_) => {}
                None => {
                    let id = self.next("premise");
                    let claim = Claim::new(
                        id.clone(),
                        slot,
                        presumed,
                        rev_ts(asked_at),
                        rev_ts(asked_at),
                        Authority::Inferred,
                    )
                    .with_source(SourceRef::new(format!("ask:{}", task.get())));
                    let receipt = self.revision.assert_claim(claim).map_err(fail)?;
                    if matches!(receipt.outcome, RevisionOutcome::Expanded { .. }) {
                        premises.push((r, ClaimId::new(id)));
                    }
                }
            }
        }
        let Some(((_, first), rest)) = premises.split_first() else {
            return Ok(Watch::Nothing);
        };
        let mut dependency = Dependency::new(
            Self::scope(),
            dependent.clone(),
            "ask",
            label,
            vec![first.clone()],
            rev_ts(asked_at),
        );
        for (_, id) in rest {
            dependency = dependency.or_supported_by([id.clone()]);
        }
        self.revision
            .register_dependency(dependency)
            .map_err(fail)?;
        let refs: Vec<Ref> = premises.into_iter().map(|(r, _)| r).collect();
        self.asks.insert(
            task.get(),
            WatchedAsk {
                dependent,
                asked_at,
                label: label.to_owned(),
                refs: refs.iter().map(Ref::key).collect(),
                open: true,
            },
        );
        Ok(Watch::Watching(refs))
    }

    /// The task's ask is no longer waiting (answered, withdrawn, or its task moved on).
    pub(crate) fn end_ask(&mut self, task: TaskId) -> bool {
        self.asks.get_mut(&task.get()).is_some_and(|ask| {
            let was = ask.open;
            ask.open = false;
            was
        })
    }

    /// A structured fact: `r`'s `attribute` is `value` from `at`, from `source`. Ignored for
    /// things no ask ever named. The asks it settles.
    pub(crate) fn observe(
        &mut self,
        r: &Ref,
        attribute: &str,
        value: &str,
        at: i64,
        source: Source,
        note: Option<&str>,
    ) -> Result<Vec<Settled>, BeliefError> {
        let Some(entity) = self.entity(r, at, false)? else {
            return Ok(Vec::new());
        };
        let slot = Self::slot(&entity, attribute);
        if self.active_at(&slot, at)?.is_some_and(|c| c.value == value) {
            return Ok(Vec::new());
        }
        let id = self.next("fact");
        let mut claim = Claim::new(id, slot, value, rev_ts(at), rev_ts(at), Authority::Inferred)
            .with_source(SourceRef::new(source.kind()));
        if let Some(note) = note {
            claim = claim.with_note(note);
        }
        let claim = self.trust.admit(source.kind(), claim);
        let receipt = self.revision.assert_claim(claim).map_err(fail)?;
        self.settled(&receipt.invalidation_events)
    }

    /// A release went out: every release an ask named that it overtakes is overtaken.
    pub(crate) fn release_published(
        &mut self,
        version: &Ref,
        at: i64,
        source: Source,
    ) -> Result<Vec<Settled>, BeliefError> {
        let Some(newer) = Version::parse(&version.value) else {
            return Ok(Vec::new());
        };
        let older: Vec<Ref> = self
            .entities
            .keys()
            .filter_map(|k| Ref::from_key(k))
            .filter(|r| r.kind == RefKind::Release)
            .filter(|r| Version::parse(&r.value).is_some_and(|old| newer.overtakes(&old)))
            .collect();
        let note = format!("by {}", version.label());
        let mut out = Vec::new();
        for r in older {
            out.extend(self.observe(&r, "overtaken", "yes", at, source, Some(&note))?);
        }
        Ok(out)
    }

    /// The open asks the cascade `events` settled, one each, with what became of every thing
    /// they waited on.
    fn settled(&self, events: &[InvalidationEvent]) -> Result<Vec<Settled>, BeliefError> {
        let fallen: BTreeSet<&str> = events.iter().map(|e| e.dependent_id.as_str()).collect();
        if fallen.is_empty() {
            return Ok(Vec::new());
        }
        let claims: BTreeMap<String, Claim> = self
            .revision
            .store()
            .list_claims(&Self::scope())
            .map_err(fail)?
            .into_iter()
            .map(|c| (c.id.as_str().to_owned(), c))
            .collect();
        let by_entity: BTreeMap<&str, &str> = self
            .entities
            .iter()
            .map(|(key, entity)| (entity.as_str(), key.as_str()))
            .collect();
        let stale = self
            .revision
            .stale_dependents(&Self::scope())
            .map_err(fail)?;
        let mut out = Vec::new();
        for (task, ask) in &self.asks {
            if !ask.open || !fallen.contains(ask.dependent.as_str()) {
                continue;
            }
            let Some(item) = stale
                .iter()
                .find(|s| s.dependent_id.as_str() == ask.dependent)
            else {
                continue;
            };
            let mut reasons = Vec::new();
            let mut structured = true;
            for reason in &item.reasons {
                let premise = claims.get(reason.claim_id.as_str());
                let by = reason
                    .superseded_by
                    .as_ref()
                    .and_then(|id| claims.get(id.as_str()));
                let what = premise
                    .and_then(|p| by_entity.get(p.slot.entity.as_str()))
                    .and_then(|key| Ref::from_key(key))
                    .map_or_else(|| "something it named".to_owned(), |r| r.label());
                structured &= by.is_some_and(|c| c.authority >= Authority::Observed);
                let became = by.map_or_else(
                    || {
                        format!(
                            "no longer {}",
                            premise.map_or("as it was", |p| p.value.as_str())
                        )
                    },
                    |c| match (c.slot.attribute.as_str(), c.note.as_deref()) {
                        ("overtaken", Some(note)) => format!("overtaken {note}"),
                        ("upload", _) => "uploaded".to_owned(),
                        (_, _) => c.value.clone(),
                    },
                );
                reasons.push(format!("{what} {became}"));
            }
            reasons.sort();
            reasons.dedup();
            let event_id = events
                .iter()
                .find(|e| e.dependent_id.as_str() == ask.dependent)
                .map_or_else(String::new, |e| e.event_id.clone());
            out.push(Settled {
                task: TaskId::new(*task),
                label: ask.label.clone(),
                reasons,
                structured,
                event_id,
            });
        }
        Ok(out)
    }

    /// Grounds one perceived chat message the full way and revises beliefs with what it
    /// claims: the person's claims are reported, others' inferred, the assistant's held.
    pub(crate) fn ground_chat(
        &mut self,
        packet: &GroundingPacket,
    ) -> Result<(ChatOutcome, Vec<Settled>), BeliefError> {
        let at = packet.observed_at.as_second();
        let source = Source::from_speaker(packet.speaker);
        let receipt = self.ground.ingest(chat_batch(packet)).map_err(fail)?;
        let mut outcome = ChatOutcome::default();
        let mut settled = Vec::new();
        for grounded in receipt.grounded_claims {
            let entity = format!("chat/{}", grounded.slot.entity.as_str());
            let attribute = grounded.slot.attribute.as_str();
            let slot = match grounded.slot.cardinality {
                opensecond_ground::Cardinality::Functional => {
                    SlotKey::functional(Self::scope(), entity, attribute)
                }
                opensecond_ground::Cardinality::SetValued => {
                    SlotKey::set_valued(Self::scope(), entity, attribute)
                }
            };
            match grounded.action {
                ClaimAction::Assert => {
                    settled.extend(self.believe_chat(&grounded, slot, at, source, &mut outcome)?);
                }
                ClaimAction::Retract => {
                    let note = format!("message {}", packet.message_id.get());
                    settled.extend(self.retract_chat(
                        &grounded.value,
                        &slot,
                        at,
                        source,
                        &note,
                        &mut outcome,
                    )?);
                }
            }
        }
        Ok((outcome, settled))
    }

    /// Believes (or holds) one grounded chat assertion.
    fn believe_chat(
        &mut self,
        grounded: &opensecond_ground::GroundedClaim,
        slot: SlotKey,
        at: i64,
        source: Source,
        outcome: &mut ChatOutcome,
    ) -> Result<Vec<Settled>, BeliefError> {
        let mut claim = Claim::new(
            format!("chat-{}", grounded.claim_id),
            slot,
            grounded.value.clone(),
            rev_ts(grounded.valid_from.as_secs()),
            rev_ts(at),
            Authority::Inferred,
        )
        .with_confidence(grounded.confidence.clamp(0.0, 1.0))
        .with_source(SourceRef::new(grounded.source_ref.clone()));
        if let Some(until) = grounded.valid_until
            && until.as_secs() > grounded.valid_from.as_secs()
        {
            claim = claim.with_valid_until(rev_ts(until.as_secs()));
        }
        let claim = self.trust.admit(source.kind(), claim);
        if self
            .revision
            .store()
            .get_claim(&Self::scope(), &claim.id)
            .map_err(fail)?
            .is_some()
        {
            return Ok(Vec::new());
        }
        let receipt = self.revision.assert_claim(claim).map_err(fail)?;
        match receipt.outcome {
            RevisionOutcome::Held { .. } => outcome.held += 1,
            RevisionOutcome::RejectedByEntrenchment { .. } => {}
            _ => outcome.believed += 1,
        }
        self.settled(&receipt.invalidation_events)
    }

    /// Retracts the active claims of `value` on `slot` that `source` is entrenched enough to
    /// withdraw; an assistant's retraction is held.
    fn retract_chat(
        &mut self,
        value: &str,
        slot: &SlotKey,
        at: i64,
        source: Source,
        note: &str,
        outcome: &mut ChatOutcome,
    ) -> Result<Vec<Settled>, BeliefError> {
        let authority = match self.trust.admission(source.kind()) {
            opensecond_revision::Admission::Set(authority) => authority,
            opensecond_revision::Admission::Hold => {
                outcome.held += 1;
                return Ok(Vec::new());
            }
        };
        let targets: Vec<Claim> = self
            .revision
            .store()
            .list_claims_for_slot(slot)
            .map_err(fail)?
            .into_iter()
            .filter(|c| {
                c.status == ClaimStatus::Active && c.value == value && c.authority <= authority
            })
            .collect();
        let mut settled = Vec::new();
        for target in targets {
            let receipt = self
                .revision
                .retract_claim(
                    &Self::scope(),
                    &target.id,
                    rev_ts(at),
                    Some(note.to_owned()),
                )
                .map_err(fail)?;
            outcome.retracted += 1;
            settled.extend(self.settled(&receipt.invalidation_events)?);
        }
        Ok(settled)
    }

    /// How many of each kind of claim the revision store keeps, and how many things are linked
    /// to an entity; what the Lab shows of the belief state.
    pub(crate) fn tallies(&self) -> Result<BeliefTallies, BeliefError> {
        let claims = self
            .revision
            .store()
            .list_claims(&Self::scope())
            .map_err(fail)?;
        let mut tallies = BeliefTallies {
            linked_entities: self.entities.len(),
            open_asks: self.asks.values().filter(|a| a.open).count(),
            settled_asks: self.asks.values().filter(|a| !a.open).count(),
            ..BeliefTallies::default()
        };
        for claim in &claims {
            match claim.status {
                ClaimStatus::Active => tallies.active_claims += 1,
                ClaimStatus::Held => tallies.held_claims += 1,
                ClaimStatus::Superseded => tallies.superseded_claims += 1,
                ClaimStatus::Retracted => tallies.retracted_claims += 1,
                ClaimStatus::Contested => tallies.contested_claims += 1,
                ClaimStatus::Expired => tallies.other_claims += 1,
            }
        }
        Ok(tallies)
    }

    /// The beliefs chat grounding holds now: active ones, then held ones.
    pub(crate) fn chat_beliefs(&self, now: i64) -> Result<(Vec<Claim>, Vec<Claim>), BeliefError> {
        let claims = self
            .revision
            .store()
            .list_claims(&Self::scope())
            .map_err(fail)?;
        let chat = |c: &&Claim| c.slot.entity.as_str().starts_with("chat/");
        let active = claims
            .iter()
            .filter(chat)
            .filter(|c| c.status == ClaimStatus::Active && c.is_valid_at(rev_ts(now)))
            .cloned()
            .collect();
        let held = claims
            .iter()
            .filter(chat)
            .filter(|c| c.status == ClaimStatus::Held)
            .cloned()
            .collect();
        Ok((active, held))
    }
}

/// One perceived chat message as a opensecond-ground batch: its mentions (keys in this plugin's
/// namespace where they name a thing it knows) and its claims.
fn chat_batch(packet: &GroundingPacket) -> IngestBatch {
    let scope = opensecond_ground::ScopeId::new(CHAT_SCOPE);
    let at = ground_ts(packet.observed_at.as_second());
    let tag = format!("c{}", packet.message_id.get());
    let source_ref = format!("message:{}", packet.message_id.get());
    let mentions = packet
        .mentions
        .iter()
        .map(|m| {
            let mut mention = Mention::new(
                format!("{tag}-{}", m.id),
                scope.clone(),
                m.surface.clone(),
                EntityType::Unknown,
                at,
            )
            .with_source_ref(source_ref.clone());
            for key in &m.keys {
                let (kind, value) = normalized_key(&key.kind, &key.value);
                mention = mention.with_external_key(if key.exclusive {
                    ExternalKey::exclusive(kind, value)
                } else {
                    ExternalKey::non_exclusive(kind, value)
                });
            }
            mention
        })
        .collect();
    let claims = packet
        .claims
        .iter()
        .map(|c| {
            let mut raw = RawClaim::new(
                format!("{tag}-{}", c.id),
                scope.clone(),
                format!("{tag}-{}", c.subject_mention_id),
                c.predicate.clone(),
                c.value.clone(),
                at,
            )
            .with_polarity(match c.polarity {
                GroundingPolarity::Assert => Polarity::Assert,
                GroundingPolarity::Retract => Polarity::Retract,
            })
            .with_authority("reported", c.confidence)
            .with_source_ref(source_ref.clone());
            if let Some(when) = &c.when {
                raw = raw.with_temporal(RawTemporalExpr::relative(when.clone()));
            }
            raw
        })
        .collect();
    IngestBatch::new(scope, mentions, claims)
}

/// A perceived key, in this plugin's namespace when it names a thing it knows (a task, a pull
/// request, a release, a build), else as it came.
fn normalized_key(kind: &str, value: &str) -> (String, String) {
    match refs_in(value, None).as_slice() {
        [one] => (one.kind.key_kind().to_owned(), one.value.clone()),
        _ => (kind.to_owned(), value.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask_text(task: &str) -> String {
        format!("Say merge it on the fix ({task}) and PR #699")
    }

    #[test]
    fn an_ask_settles_only_when_everything_it_waits_on_is_settled() {
        let mut b = Beliefs::default();
        let other = TaskId::new(87);
        let watch = b
            .watch_ask(
                TaskId::new(97),
                &ask_text(&other.key()),
                "Merge it",
                100,
                &BTreeSet::new(),
            )
            .unwrap();
        assert_eq!(
            watch,
            Watch::Watching(vec![
                Ref::new(RefKind::Task, "87"),
                Ref::new(RefKind::Pull, "#699")
            ])
        );
        let first = b
            .observe(
                &Ref::new(RefKind::Task, "87"),
                "state",
                "done",
                200,
                Source::System,
                None,
            )
            .unwrap();
        assert_eq!(first, Vec::new(), "the pull request still holds it");
        let second = b
            .observe(
                &Ref::new(RefKind::Pull, "#699"),
                "state",
                "merged",
                300,
                Source::Tool,
                None,
            )
            .unwrap();
        assert_eq!(second.len(), 1);
        assert_eq!(second[0].task, TaskId::new(97));
        assert!(second[0].structured);
        let mut expected = vec![format!("{} done", other.key()), "PR #699 merged".to_owned()];
        expected.sort();
        assert_eq!(second[0].reasons, expected);
    }

    #[test]
    fn a_thing_settled_before_the_ask_is_no_premise() {
        let mut b = Beliefs::default();
        let closed: BTreeSet<Ref> = [Ref::new(RefKind::Task, "87")].into();
        let watch = b
            .watch_ask(
                TaskId::new(97),
                &format!("Merge it once {} lands", TaskId::new(87).key()),
                "Merge it",
                100,
                &closed,
            )
            .unwrap();
        assert_eq!(watch, Watch::Nothing);
    }

    #[test]
    fn a_newer_release_overtakes_an_older_one_an_ask_waits_on() {
        let mut b = Beliefs::default();
        b.watch_ask(
            TaskId::new(53),
            "Upload v0.1.0-alpha.11 to the store",
            "OK the upload",
            100,
            &BTreeSet::new(),
        )
        .unwrap();
        let same_line_older = b
            .release_published(
                &Ref::new(RefKind::Release, "0.1.0-alpha.10"),
                150,
                Source::Tool,
            )
            .unwrap();
        assert_eq!(same_line_older, Vec::new());
        let settled = b
            .release_published(
                &Ref::new(RefKind::Release, "0.1.0-alpha.16"),
                200,
                Source::Tool,
            )
            .unwrap();
        assert_eq!(settled.len(), 1);
        assert_eq!(
            settled[0].reasons,
            ["v0.1.0-alpha.11 overtaken by v0.1.0-alpha.16"]
        );
    }

    #[test]
    fn a_fact_about_an_unwatched_thing_is_not_kept() {
        let mut b = Beliefs::default();
        let none = b
            .observe(
                &Ref::new(RefKind::Pull, "#1"),
                "state",
                "merged",
                10,
                Source::Tool,
                None,
            )
            .unwrap();
        assert_eq!(none, Vec::new());
        assert_eq!(b.snapshot().entities.len(), 0);
    }

    #[test]
    fn a_chat_fact_never_settles_an_ask_on_its_own() {
        let mut b = Beliefs::default();
        b.watch_ask(
            TaskId::new(5),
            "Merge PR #8",
            "Merge it",
            100,
            &BTreeSet::new(),
        )
        .unwrap();
        // A person's word is reported, below observed: the ask is not withdrawn.
        let settled = b
            .observe(
                &Ref::new(RefKind::Pull, "#8"),
                "state",
                "merged",
                200,
                Source::Person,
                None,
            )
            .unwrap();
        assert_eq!(settled.len(), 1);
        assert!(!settled[0].structured);
        // The assistant's word is held: nothing moves at all.
        let mut b = Beliefs::default();
        b.watch_ask(
            TaskId::new(5),
            "Merge PR #8",
            "Merge it",
            100,
            &BTreeSet::new(),
        )
        .unwrap();
        let held = b
            .observe(
                &Ref::new(RefKind::Pull, "#8"),
                "state",
                "merged",
                200,
                Source::Assistant,
                None,
            )
            .unwrap();
        assert_eq!(held, Vec::new());
    }

    #[test]
    fn too_many_things_are_never_settled_automatically() {
        let mut b = Beliefs::default();
        let text = format!(
            "Merge {}",
            (1..=9)
                .map(|n| format!("PR #{n}"))
                .collect::<Vec<_>>()
                .join(", ")
        );
        assert_eq!(
            b.watch_ask(TaskId::new(5), &text, "All of them", 1, &BTreeSet::new())
                .unwrap(),
            Watch::TooBroad
        );
    }

    #[test]
    fn the_state_survives_its_snapshot() {
        let mut b = Beliefs::default();
        b.watch_ask(
            TaskId::new(5),
            "Merge PR #8",
            "Merge it",
            100,
            &BTreeSet::new(),
        )
        .unwrap();
        let json = serde_json::to_string(&b.snapshot()).unwrap();
        let mut back = Beliefs::from_snapshot(serde_json::from_str(&json).unwrap());
        let settled = back
            .observe(
                &Ref::new(RefKind::Pull, "#8"),
                "state",
                "merged",
                200,
                Source::Tool,
                None,
            )
            .unwrap();
        assert_eq!(settled.len(), 1);
    }

    #[test]
    fn chat_claims_are_grounded_and_the_assistants_held() {
        use opensecond_core::{MessageId, RoomId};
        use opensecond_plugin_sdk::{GroundingClaim, GroundingMention};
        let packet = |id: i64, speaker: Speaker, value: &str| GroundingPacket {
            room: RoomId::new(1),
            message_id: MessageId::new(id),
            speaker,
            observed_at: jiff::Timestamp::from_second(1_765_000_000).unwrap(),
            mentions: vec![GroundingMention {
                id: "m1".to_owned(),
                surface: "checkout-api".to_owned(),
                keys: vec![],
            }],
            claims: vec![GroundingClaim {
                id: "c1".to_owned(),
                subject_mention_id: "m1".to_owned(),
                predicate: "runs on".to_owned(),
                value: value.to_owned(),
                polarity: GroundingPolarity::Assert,
                when: None,
                confidence: 0.9,
                evidence: "checkout-api runs on gcp".to_owned(),
            }],
        };
        let mut b = Beliefs::default();
        let (said, _) = b
            .ground_chat(&packet(1, Speaker::Assistant, "aws"))
            .unwrap();
        assert_eq!(
            said,
            ChatOutcome {
                held: 1,
                ..ChatOutcome::default()
            }
        );
        let (told, _) = b.ground_chat(&packet(2, Speaker::Person, "gcp")).unwrap();
        assert_eq!(told.believed, 1);
        let (active, held) = b.chat_beliefs(1_765_000_100).unwrap();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].value, "gcp");
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].value, "aws");
    }
}
