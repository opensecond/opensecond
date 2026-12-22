//! Grounding provenance receipts (`opensecond-ground`) and truth-maintenance belief revision
//! (`opensecond-revision`) for `MemoryPlugin`.
//!
//! Coordinates:
//! - Deterministic Stage 0 subject grounding, EDC canonicalization, and temporal anchoring;
//! - Strict epistemic authority entrenchment (`Owner > OwnerConfirmed > Assistant > External`);
//! - Bi-temporal auto-supersession linking (`superseded_by`) and unresolved `ConflictRecord` tracking;
//! - Perceived chat [`GroundingPacket`] ingestion alongside context-folder fact writes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use opensecond_core::memory::cut;
use opensecond_core::memory::facts::{Fact, origin, plain};
use opensecond_ground::{
    AttributeSpec, Cardinality as GroundCardinality, ClaimAction, EntityType, ExternalKey,
    GroundEngine, InMemoryGroundStore, IngestBatch, Mention, Polarity, RawClaim, RawTemporalExpr,
    ScopeId as GroundScopeId, TimeInterval, Timestamp as GroundTimestamp, parse_timestamp,
};
use opensecond_plugin_sdk::{GroundingPacket, GroundingPolarity, Speaker};
use opensecond_revision::{
    Admission, Authority, Claim, ClaimId, ClaimStatus, ConflictId, ConflictRecord,
    InMemoryRevisionStore, RevisionEngine, RevisionError, RevisionOutcome, RevisionStore as _,
    ScopeId as RevisionScopeId, SlotKey, SourceRef, StoreError, Timestamp as RevisionTimestamp,
    TrustTable,
};
use serde::{Deserialize, Serialize};

use crate::dto::{
    MemoryCognitionSummaryView, MemoryConflictContenderView, MemoryConflictView,
    MemoryGroundingReceiptView, MemoryRevisionReceiptView,
};

/// Ground scope used for structured context-folder facts.
pub const MEMORY_FACT_SCOPE: &str = "memory:facts";
/// Ground scope used for perceived chat turns.
pub const MEMORY_CHAT_SCOPE: &str = "memory:chat";
/// Revision scope used for all memory belief claims and conflicts.
pub const MEMORY_REVISION_SCOPE: &str = "memory";

const FACT_VALUE_ATTR: &str = "fact_value";

/// Valid grounding statuses accepted on `GET /api/plugins/memory/grounding`.
pub const VALID_GROUNDING_STATUSES: &[&str] = &[
    "grounded",
    "low_trust",
    "ungrounded",
    "held",
    "superseded",
    "contested",
    "filtered_speculation",
    "deferred",
];

/// Valid revision outcomes accepted on `GET /api/plugins/memory/revisions`.
pub const VALID_REVISION_OUTCOMES: &[&str] = &[
    "expanded",
    "reinforced",
    "superseded",
    "contested",
    "rejected_by_entrenchment",
    "held",
    "retracted",
    "expired",
    "conflict_resolved",
];

/// Ordered epistemic entrenchment tiers for memory facts and claims:
/// `External < Assistant < OwnerConfirmed < Owner`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAuthorityTier {
    /// Pending or external/event-derived claim (`Authority::Inferred`).
    External,
    /// Assistant assertion from an owner-started turn (`Authority::Reported`).
    Assistant,
    /// External or assistant claim explicitly confirmed by the owner (`Authority::Observed`).
    OwnerConfirmed,
    /// Direct owner statement or settings correction (`Authority::Authoritative`).
    Owner,
}

impl MemoryAuthorityTier {
    /// Canonical wire label for this authority tier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::External => "external",
            Self::Assistant => "assistant",
            Self::OwnerConfirmed => "owner_confirmed",
            Self::Owner => "owner",
        }
    }

    /// Corresponding `opensecond-revision` entrenchment rank.
    #[must_use]
    pub const fn authority(self) -> Authority {
        match self {
            Self::External => Authority::Inferred,
            Self::Assistant => Authority::Reported,
            Self::OwnerConfirmed => Authority::Observed,
            Self::Owner => Authority::Authoritative,
        }
    }

    /// Baseline confidence prior associated with this authority tier.
    #[must_use]
    pub const fn confidence(self) -> f64 {
        match self {
            Self::External => 0.45,
            Self::Assistant => 0.75,
            Self::OwnerConfirmed => 0.92,
            Self::Owner => 0.98,
        }
    }
}

/// Classifies a fact's [`MemoryAuthorityTier`] from its `origin`, `pending` flag, and optional
/// `confidence` confirmation marker.
#[must_use]
pub fn classify_fact_authority(
    fact_origin: Option<&str>,
    pending: bool,
    confidence: Option<&str>,
) -> MemoryAuthorityTier {
    if pending {
        return MemoryAuthorityTier::External;
    }
    match fact_origin.map(str::trim) {
        Some(origin::OWNER) => MemoryAuthorityTier::Owner,
        Some(origin::MESSAGE | origin::WEB | origin::IMPORT) => MemoryAuthorityTier::OwnerConfirmed,
        Some(origin::ASSISTANT) | None => {
            if confidence.map(str::trim) == Some("owner_confirmed") {
                MemoryAuthorityTier::OwnerConfirmed
            } else {
                MemoryAuthorityTier::Assistant
            }
        }
        Some(_) => MemoryAuthorityTier::External,
    }
}

/// Classifies a fact's grounding status (`superseded`, `grounded`, `low_trust`, or `ungrounded`).
#[must_use]
pub fn classify_fact_grounding_status(fact: &Fact) -> &'static str {
    if fact.superseded_by.is_some() {
        return "superseded";
    }
    let tier = classify_fact_authority(
        fact.origin.as_deref(),
        fact.pending,
        fact.confidence.as_deref(),
    );
    let has_provenance = fact.from.as_deref().is_some_and(|s| !s.trim().is_empty())
        || !fact.source.trim().is_empty()
        || fact.origin.as_deref() == Some(origin::OWNER);
    match tier {
        MemoryAuthorityTier::Owner | MemoryAuthorityTier::OwnerConfirmed => "grounded",
        MemoryAuthorityTier::Assistant => {
            if has_provenance {
                "grounded"
            } else {
                "ungrounded"
            }
        }
        MemoryAuthorityTier::External => {
            if has_provenance {
                "low_trust"
            } else {
                "ungrounded"
            }
        }
    }
}

/// Builds a deterministic provenance citation string for `fact`.
#[must_use]
pub fn fact_source_ref(fact: &Fact) -> String {
    if let Some(from) = fact
        .from
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        format!("{from} (fact:{})", fact.id)
    } else if !fact.source.trim().is_empty() {
        format!("{} (fact:{})", fact.source.trim(), fact.id)
    } else if fact.origin.as_deref() == Some(origin::OWNER) {
        format!("owner (fact:{})", fact.id)
    } else {
        format!("fact:{}", fact.id)
    }
}

/// Per-fact grounding & revision state cached for O(1) enrichment of API responses and context frames.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactGroundingInfo {
    /// Authority tier (`owner`, `owner_confirmed`, `assistant`, `external`).
    pub authority: String,
    /// Grounding status (`grounded`, `low_trust`, `ungrounded`, `superseded`, `contested`).
    pub grounding_status: String,
    /// Latest grounding receipt identifier.
    pub receipt_id: String,
    /// Canonical entity identifier assigned by `opensecond-ground`.
    pub entity_id: String,
    /// Canonical `(scope, entity, attribute)` slot address.
    pub slot_key: String,
    /// Latest claim identifier in `RevisionEngine`.
    pub claim_id: String,
    /// Exact provenance citation.
    pub source_ref: String,
    /// Whether this fact currently participates in an open `ConflictRecord`.
    pub contested: bool,
    /// Superseded-by target fact id when superseded via revision or conflict resolution.
    #[serde(default)]
    pub superseded_by: Option<String>,
}

/// Serializable snapshot of the memory grounding and belief-revision state.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct CognitionSnapshot {
    ground: InMemoryGroundStore,
    revision: InMemoryRevisionStore,
    fact_latest_claim: BTreeMap<String, String>,
    claim_to_fact: BTreeMap<String, String>,
    fact_grounding: BTreeMap<String, FactGroundingInfo>,
    seq: u64,
}

/// Result of grounding and revising a single context-folder fact write.
#[derive(Clone, Debug, PartialEq)]
pub struct FactCognitionOutcome {
    /// Emitted grounding receipt.
    pub grounding_receipt: MemoryGroundingReceiptView,
    /// Emitted belief-revision receipt.
    pub revision_receipt: MemoryRevisionReceiptView,
    /// Prior active/contested fact ids superseded by this write (excluding the written fact itself).
    pub superseded_fact_ids: Vec<String>,
    /// True when a higher-authority incumbent blocked overwriting via entrenchment.
    pub rejected_by_entrenchment: bool,
    /// Higher-authority incumbent id when rejected by entrenchment.
    pub incumbent_id: Option<String>,
    /// Open or resolved conflict id, if applicable.
    pub conflict_id: Option<String>,
}

/// Result of grounding and revising one perceived chat [`GroundingPacket`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatGroundingOutcome {
    /// Grounding receipts recorded for the packet's claims and filtered items.
    pub grounding_receipts: Vec<MemoryGroundingReceiptView>,
    /// Revision receipts recorded for assertions, held claims, and retractions.
    pub revision_receipts: Vec<MemoryRevisionReceiptView>,
}

/// Error returned when resolving a belief conflict fails.
#[derive(Debug)]
pub enum CognitionResolveError {
    /// Target conflict identifier was not found.
    NotFound(String),
    /// Invalid winning claim or non-open conflict transition.
    Invalid(String),
}

impl fmt::Display for CognitionResolveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) | Self::Invalid(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for CognitionResolveError {}

/// Synchronized grounding & truth-maintenance engine backing `MemoryPlugin`.
#[derive(Debug)]
pub struct MemoryCognition {
    ground: GroundEngine<InMemoryGroundStore>,
    revision: RevisionEngine<InMemoryRevisionStore>,
    chat_trust: TrustTable,
    fact_latest_claim: BTreeMap<String, String>,
    claim_to_fact: BTreeMap<String, String>,
    fact_grounding: BTreeMap<String, FactGroundingInfo>,
    seq: u64,
}

impl Default for MemoryCognition {
    fn default() -> Self {
        Self::from_snapshot(CognitionSnapshot::default())
    }
}

impl MemoryCognition {
    /// Reconstructs [`MemoryCognition`] from a persisted [`CognitionSnapshot`].
    #[must_use]
    pub fn from_snapshot(snapshot: CognitionSnapshot) -> Self {
        let mut ground = GroundEngine::with_defaults(snapshot.ground);
        let fact_scope = GroundScopeId::new(MEMORY_FACT_SCOPE);
        drop(ground.register_attribute(
            &fact_scope,
            AttributeSpec::new(
                FACT_VALUE_ATTR,
                "Canonical context-folder fact assertion value",
                GroundCardinality::Functional,
            ),
        ));
        let chat_trust = TrustTable::empty(Admission::Hold)
            .with_rule("user", Admission::Set(Authority::Observed))
            .with_rule("document", Admission::Set(Authority::Inferred))
            .with_rule("assistant", Admission::Hold);

        Self {
            ground,
            revision: RevisionEngine::with_defaults(snapshot.revision),
            chat_trust,
            fact_latest_claim: snapshot.fact_latest_claim,
            claim_to_fact: snapshot.claim_to_fact,
            fact_grounding: snapshot.fact_grounding,
            seq: snapshot.seq,
        }
    }

    /// Exports a serializable snapshot of the grounding & revision state.
    #[must_use]
    pub fn snapshot(&self) -> CognitionSnapshot {
        CognitionSnapshot {
            ground: self.ground.store().clone(),
            revision: self.revision.store().clone(),
            fact_latest_claim: self.fact_latest_claim.clone(),
            claim_to_fact: self.claim_to_fact.clone(),
            fact_grounding: self.fact_grounding.clone(),
            seq: self.seq,
        }
    }

    /// Returns a cloned map of `fact_id -> FactGroundingInfo` for fast read-side enrichment.
    #[must_use]
    pub fn fact_grounding_map(&self) -> BTreeMap<String, FactGroundingInfo> {
        self.fact_grounding.clone()
    }

    /// Returns cached grounding metadata for `fact_id`, if present.
    #[must_use]
    pub fn grounding_for_fact(&self, fact_id: &str) -> Option<&FactGroundingInfo> {
        self.fact_grounding.get(fact_id)
    }

    /// Returns true if `fact_id` already has a tracked claim in `RevisionEngine`.
    #[must_use]
    pub fn has_fact(&self, fact_id: &str) -> bool {
        self.fact_latest_claim.contains_key(fact_id)
    }

    fn next(&mut self, prefix: &str) -> String {
        self.seq = self.seq.saturating_add(1);
        format!("{prefix}-{}", self.seq)
    }

    /// Grounds a context-folder [`Fact`] write via `opensecond-ground` and revises the belief
    /// state via `opensecond-revision`.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error string if the grounding or revision store fails.
    #[expect(
        clippy::too_many_lines,
        reason = "coordinates mention grounding, valid-time succession bump, AGM revision, and receipt mapping"
    )]
    pub fn record_fact_write(
        &mut self,
        fact: &Fact,
        same_fact_update: bool,
        at_secs: i64,
    ) -> Result<FactCognitionOutcome, String> {
        let tier = classify_fact_authority(
            fact.origin.as_deref(),
            fact.pending,
            fact.confidence.as_deref(),
        );
        let source_ref = fact_source_ref(fact);
        let scope = GroundScopeId::new(format!("{MEMORY_FACT_SCOPE}:{}", fact.scope_key()));
        drop(self.ground.register_attribute(
            &scope,
            AttributeSpec::new(
                FACT_VALUE_ATTR,
                "Canonical context-folder fact assertion value",
                GroundCardinality::Functional,
            ),
        ));
        let mention_id = self.next("mment");
        let raw_claim_id = self.next("mraw");

        let mention = build_fact_mention(fact, &mention_id, &scope, &source_ref, at_secs);
        let raw_claim = build_fact_raw_claim(
            fact,
            &raw_claim_id,
            &mention_id,
            &scope,
            tier,
            &source_ref,
            at_secs,
        );

        let ground_receipt = self
            .ground
            .ingest(IngestBatch::new(scope, vec![mention], vec![raw_claim]))
            .map_err(|err| err.to_string())?;
        let grounded = ground_receipt
            .grounded_claims
            .into_iter()
            .next()
            .ok_or_else(|| "grounding emitted no claim for fact write".to_owned())?;
        let decision_id = ground_receipt
            .decisions
            .first()
            .map(|d| d.id.as_str().to_owned());

        let rev_scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        let slot = SlotKey::functional(
            rev_scope,
            format!(
                "fact/{}/{}",
                fact.scope_key(),
                grounded.slot.entity.as_str()
            ),
            grounded.slot.attribute.as_str(),
        );
        let slot_key = slot.to_string();

        let mut valid_from_secs = grounded.valid_from.as_secs();
        if same_fact_update {
            let slot_claims = self
                .revision
                .store()
                .list_claims_for_slot(&slot)
                .map_err(|err| err.to_string())?;
            if let Some(max_active_from) = slot_claims
                .iter()
                .filter(|c| {
                    c.status == ClaimStatus::Active
                        && c.value != grounded.value
                        && self.claim_to_fact.get(c.id.as_str()) == Some(&fact.id)
                        && c.valid_from.unix_secs() >= valid_from_secs
                })
                .map(|c| c.valid_from.unix_secs())
                .max()
            {
                valid_from_secs = max_active_from.saturating_add(1);
            }
        }

        let claim_id = self.next("mclaim");
        let mut claim = Claim::new(
            claim_id.clone(),
            slot,
            grounded.value.clone(),
            rev_ts(valid_from_secs),
            rev_ts(at_secs),
            tier.authority(),
        )
        .with_confidence(tier.confidence())
        .with_source(SourceRef::new(source_ref.clone()).with_excerpt(cut(&fact.text, 200)));
        if let Some(until) = grounded.valid_until
            && until.as_secs() > valid_from_secs
        {
            claim = claim.with_valid_until(rev_ts(until.as_secs()));
        }

        let rev_receipt = self
            .revision
            .assert_claim(claim)
            .map_err(|err| err.to_string())?;

        let grounding_receipt_id = self.next("grcpt");
        let revision_receipt_id = self.next("rrcpt");
        let base_grounding_status = classify_fact_grounding_status(fact);

        let applied = self.apply_revision_outcome(
            fact,
            &claim_id,
            &slot_key,
            &source_ref,
            tier,
            base_grounding_status,
            &grounding_receipt_id,
            grounded.slot.entity.as_str(),
            &rev_receipt.outcome,
        );

        let grounding_receipt = MemoryGroundingReceiptView {
            receipt_id: grounding_receipt_id,
            fact_id: Some(fact.id.clone()),
            claim_id: applied.recorded_claim_id.clone(),
            entity_id: grounded.slot.entity.as_str().to_owned(),
            slot_key: slot_key.clone(),
            speaker: tier.as_str().to_owned(),
            source_ref: source_ref.clone(),
            authority: tier.as_str().to_owned(),
            polarity: "assert".to_owned(),
            grounding_status: applied.grounding_status,
            confidence: grounded.confidence,
            value: grounded.value,
            decision_id,
            at: at_secs,
        };

        let revision_receipt = MemoryRevisionReceiptView {
            receipt_id: revision_receipt_id,
            fact_id: Some(fact.id.clone()),
            claim_id: applied.recorded_claim_id,
            slot_key,
            outcome: applied.outcome_label,
            authority: tier.as_str().to_owned(),
            speaker: tier.as_str().to_owned(),
            source_ref,
            superseded_by: applied.superseded_by,
            superseded_ids: applied.superseded_ids,
            incumbent_id: applied.incumbent_id.clone(),
            conflict_id: applied.conflict_id.clone(),
            reason: applied.reason,
            at: at_secs,
        };

        Ok(FactCognitionOutcome {
            grounding_receipt,
            revision_receipt,
            superseded_fact_ids: applied.superseded_fact_ids,
            rejected_by_entrenchment: applied.rejected_by_entrenchment,
            incumbent_id: applied.incumbent_id,
            conflict_id: applied.conflict_id,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "maps all AGM RevisionOutcome variants into durable fact state and receipts"
    )]
    fn apply_revision_outcome(
        &mut self,
        fact: &Fact,
        claim_id: &str,
        slot_key: &str,
        source_ref: &str,
        tier: MemoryAuthorityTier,
        base_grounding_status: &str,
        grounding_receipt_id: &str,
        entity_id: &str,
        outcome: &RevisionOutcome,
    ) -> AppliedOutcome {
        let mut recorded_claim_id = claim_id.to_owned();
        let mut grounding_status = base_grounding_status.to_owned();
        let mut superseded_by = None;
        let mut superseded_ids = Vec::new();
        let mut superseded_fact_ids = Vec::new();
        let mut incumbent_id = None;
        let mut conflict_id = None;
        let mut rejected_by_entrenchment = false;
        let mut contested = false;
        let outcome_label;
        let reason;

        match outcome {
            RevisionOutcome::Expanded { claim_id: cid } => {
                outcome_label = "expanded".to_owned();
                cid.as_str().clone_into(&mut recorded_claim_id);
                reason = format!(
                    "Accepted '{}' at {} authority on empty or non-overlapping slot",
                    fact.id,
                    tier.as_str()
                );
            }
            RevisionOutcome::Reinforced {
                claim_id: existing_cid,
                ..
            } => {
                outcome_label = "reinforced".to_owned();
                existing_cid.as_str().clone_into(&mut recorded_claim_id);
                reason = format!(
                    "Corroborated existing active claim '{}' via Noisy-OR reinforcement",
                    existing_cid.as_str()
                );
            }
            RevisionOutcome::Superseded {
                new_claim_id,
                superseded_claim_ids,
                resolved_conflict_ids,
            } => {
                outcome_label = "superseded".to_owned();
                new_claim_id.as_str().clone_into(&mut recorded_claim_id);
                superseded_by = Some(fact.id.clone());
                let mut seen_facts = BTreeSet::new();
                for old_cid in superseded_claim_ids {
                    superseded_ids.push(old_cid.as_str().to_owned());
                    if let Some(old_fact_id) = self.claim_to_fact.get(old_cid.as_str()).cloned()
                        && old_fact_id != fact.id
                        && seen_facts.insert(old_fact_id.clone())
                    {
                        superseded_fact_ids.push(old_fact_id.clone());
                        if let Some(info) = self.fact_grounding.get_mut(&old_fact_id) {
                            "superseded".clone_into(&mut info.grounding_status);
                            info.contested = false;
                            info.superseded_by = Some(fact.id.clone());
                        }
                    }
                }
                if let Some(first_cid) = resolved_conflict_ids.first() {
                    conflict_id = Some(first_cid.as_str().to_owned());
                }
                reason = if superseded_fact_ids.is_empty() {
                    format!(
                        "Superseded prior claim version(s) [{}] at {} authority",
                        superseded_ids.join(", "),
                        tier.as_str()
                    )
                } else {
                    format!(
                        "Superseded prior fact(s) [{}] at {} authority",
                        superseded_fact_ids.join(", "),
                        tier.as_str()
                    )
                };
            }
            RevisionOutcome::RejectedByEntrenchment {
                incoming_claim_id,
                incumbent_claim_id,
            } => {
                outcome_label = "rejected_by_entrenchment".to_owned();
                incoming_claim_id
                    .as_str()
                    .clone_into(&mut recorded_claim_id);
                rejected_by_entrenchment = true;
                let resolved_incumbent = self
                    .claim_to_fact
                    .get(incumbent_claim_id.as_str())
                    .cloned()
                    .unwrap_or_else(|| incumbent_claim_id.as_str().to_owned());
                superseded_by = Some(resolved_incumbent.clone());
                incumbent_id = Some(resolved_incumbent.clone());
                if grounding_status == "grounded" {
                    "low_trust".clone_into(&mut grounding_status);
                }
                reason = format!(
                    "Preserved higher-authority incumbent '{resolved_incumbent}' against {} claim",
                    tier.as_str()
                );
            }
            RevisionOutcome::Contested {
                incoming_claim_id,
                conflict_id: cid,
                contested_claim_ids,
            } => {
                outcome_label = "contested".to_owned();
                incoming_claim_id
                    .as_str()
                    .clone_into(&mut recorded_claim_id);
                conflict_id = Some(cid.as_str().to_owned());
                "contested".clone_into(&mut grounding_status);
                contested = true;
                for participant_cid in contested_claim_ids {
                    if let Some(participant_fact_id) =
                        self.claim_to_fact.get(participant_cid.as_str()).cloned()
                        && let Some(info) = self.fact_grounding.get_mut(&participant_fact_id)
                    {
                        "contested".clone_into(&mut info.grounding_status);
                        info.contested = true;
                    }
                }
                reason = format!(
                    "Opened or extended conflict '{}' across {} contending claims",
                    cid.as_str(),
                    contested_claim_ids.len()
                );
            }
            RevisionOutcome::Held { claim_id: cid } => {
                outcome_label = "held".to_owned();
                cid.as_str().clone_into(&mut recorded_claim_id);
                "held".clone_into(&mut grounding_status);
                reason = format!(
                    "Held claim '{}' without promoting to belief state",
                    cid.as_str()
                );
            }
            RevisionOutcome::Retracted { claim_id: cid } => {
                outcome_label = "retracted".to_owned();
                cid.as_str().clone_into(&mut recorded_claim_id);
                reason = format!("Retracted claim '{}'", cid.as_str());
            }
            RevisionOutcome::Expired { expired_claim_ids } => {
                outcome_label = "expired".to_owned();
                superseded_ids = expired_claim_ids
                    .iter()
                    .map(|id| id.as_str().to_owned())
                    .collect();
                reason = format!("Expired {} claim(s)", superseded_ids.len());
            }
            RevisionOutcome::ConflictResolved {
                conflict_id: cid,
                winning_claim_id,
                superseded_claim_ids,
            } => {
                outcome_label = "conflict_resolved".to_owned();
                winning_claim_id.as_str().clone_into(&mut recorded_claim_id);
                conflict_id = Some(cid.as_str().to_owned());
                superseded_ids = superseded_claim_ids
                    .iter()
                    .map(|id| id.as_str().to_owned())
                    .collect();
                reason = format!(
                    "Resolved conflict '{}' in favor of '{}'",
                    cid.as_str(),
                    winning_claim_id.as_str()
                );
            }
        }

        self.fact_latest_claim
            .insert(fact.id.clone(), recorded_claim_id.clone());
        self.claim_to_fact
            .insert(recorded_claim_id.clone(), fact.id.clone());
        self.fact_grounding.insert(
            fact.id.clone(),
            FactGroundingInfo {
                authority: tier.as_str().to_owned(),
                grounding_status: grounding_status.clone(),
                receipt_id: grounding_receipt_id.to_owned(),
                entity_id: entity_id.to_owned(),
                slot_key: slot_key.to_owned(),
                claim_id: recorded_claim_id.clone(),
                source_ref: source_ref.to_owned(),
                contested,
                superseded_by: fact.superseded_by.clone(),
            },
        );

        AppliedOutcome {
            recorded_claim_id,
            grounding_status,
            outcome_label,
            superseded_by,
            superseded_ids,
            superseded_fact_ids,
            incumbent_id,
            conflict_id,
            rejected_by_entrenchment,
            reason,
        }
    }

    /// Retracts the latest active or contested claim associated with `fact_id` (when a fact is
    /// moved, dropped, or forgotten) and returns an audit receipt if a claim was retracted.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error string if retraction fails inside `RevisionEngine`.
    pub fn record_fact_retracted(
        &mut self,
        fact_id: &str,
        reason: &str,
        at_secs: i64,
    ) -> Result<Option<MemoryRevisionReceiptView>, String> {
        let old_info = self.fact_grounding.remove(fact_id);
        let Some(claim_id_raw) = self.fact_latest_claim.remove(fact_id) else {
            return Ok(None);
        };
        let scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        let claim_id = ClaimId::new(claim_id_raw.clone());
        let Some(existing) = self
            .revision
            .store()
            .get_claim(&scope, &claim_id)
            .map_err(|err| err.to_string())?
        else {
            return Ok(None);
        };
        if !matches!(
            existing.status,
            ClaimStatus::Active | ClaimStatus::Contested
        ) {
            return Ok(None);
        }

        let slot_key = existing.slot.to_string();
        let source_ref = existing
            .sources
            .first()
            .map_or_else(|| format!("fact:{fact_id}"), |s| s.uri.clone());
        let authority = old_info
            .as_ref()
            .map_or_else(|| existing.authority.to_string(), |i| i.authority.clone());

        let rev_receipt = self
            .revision
            .retract_claim(&scope, &claim_id, rev_ts(at_secs), Some(reason.to_owned()))
            .map_err(|err| err.to_string())?;

        // If retracting one side of a 2-way conflict restored the survivor, clear its contested flag.
        let open_conflicts = self
            .revision
            .open_conflicts(&scope)
            .map_err(|err| err.to_string())?;
        let still_contested: BTreeSet<String> = open_conflicts
            .into_iter()
            .flat_map(|c| c.claim_ids.into_iter())
            .filter_map(|cid| self.claim_to_fact.get(cid.as_str()).cloned())
            .collect();
        for (fid, info) in &mut self.fact_grounding {
            if info.contested && !still_contested.contains(fid) {
                info.contested = false;
                if info.grounding_status == "contested" {
                    "grounded".clone_into(&mut info.grounding_status);
                }
            }
        }

        let receipt_id = self.next("rrcpt");
        let _ = rev_receipt.affected_claim_ids;
        Ok(Some(MemoryRevisionReceiptView {
            receipt_id,
            fact_id: Some(fact_id.to_owned()),
            claim_id: claim_id_raw,
            slot_key,
            outcome: "retracted".to_owned(),
            authority: authority.clone(),
            speaker: authority,
            source_ref,
            superseded_by: None,
            superseded_ids: Vec::new(),
            incumbent_id: None,
            conflict_id: None,
            reason: reason.to_owned(),
            at: at_secs,
        }))
    }

    /// Ingests one perceived chat [`GroundingPacket`] through `opensecond-ground` and
    /// `opensecond-revision`, recording durable grounding and revision receipts.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error string if grounding or revision fails.
    pub fn ingest_chat_packet(
        &mut self,
        packet: &GroundingPacket,
    ) -> Result<ChatGroundingOutcome, String> {
        self.ingest_chat_packet_in_space(packet, None)
    }

    /// Ingests one perceived chat [`GroundingPacket`] partitioned by optional Space identifier,
    /// isolating non-personal Space ground scopes and revision slots from the Personal Space.
    ///
    /// # Errors
    ///
    /// Returns a descriptive error string if grounding or revision fails.
    #[expect(
        clippy::too_many_lines,
        reason = "grounds packet mentions/claims, skips speculations, and records assert/retract revision receipts"
    )]
    pub fn ingest_chat_packet_in_space(
        &mut self,
        packet: &GroundingPacket,
        space_id: Option<i64>,
    ) -> Result<ChatGroundingOutcome, String> {
        let at_secs = packet.observed_at.as_second();
        let speaker_label = packet.speaker.as_str().to_owned();
        let source_kind = chat_source_kind(packet.speaker);
        let space_partition = space_id.filter(|&sid| sid != crate::mnemonic::PERSONAL_SPACE_ID);
        let scope_label = match space_partition {
            Some(sid) => format!("{MEMORY_CHAT_SCOPE}:space:{sid}"),
            None => MEMORY_CHAT_SCOPE.to_owned(),
        };
        let scope = GroundScopeId::new(scope_label.clone());
        let source_ref = match space_id {
            Some(sid) => format!(
                "message:{} (room:{}, space:{sid})",
                packet.message_id.get(),
                packet.room.get()
            ),
            None => format!(
                "message:{} (room:{})",
                packet.message_id.get(),
                packet.room.get()
            ),
        };
        let batch = chat_packet_to_batch(packet, &scope, &source_ref);

        let ground_receipt = self.ground.ingest(batch).map_err(|err| err.to_string())?;
        let mut out = ChatGroundingOutcome::default();

        for spec in ground_receipt.filtered_speculations {
            let receipt_id = self.next("grcpt");
            out.grounding_receipts.push(MemoryGroundingReceiptView {
                receipt_id,
                fact_id: None,
                claim_id: spec.raw_claim_id,
                entity_id: spec.entity.as_str().to_owned(),
                slot_key: format!(
                    "{scope_label}/{}.{}",
                    spec.entity.as_str(),
                    spec.raw_predicate
                ),
                speaker: speaker_label.clone(),
                source_ref: source_ref.clone(),
                authority: chat_authority_label(packet.speaker).to_owned(),
                polarity: "speculate".to_owned(),
                grounding_status: "filtered_speculation".to_owned(),
                confidence: 0.0,
                value: spec.value,
                decision_id: None,
                at: at_secs,
            });
        }

        for mid in ground_receipt.deferred_mentions {
            let receipt_id = self.next("grcpt");
            out.grounding_receipts.push(MemoryGroundingReceiptView {
                receipt_id,
                fact_id: None,
                claim_id: mid.as_str().to_owned(),
                entity_id: "deferred".to_owned(),
                slot_key: format!("{scope_label}/{}", mid.as_str()),
                speaker: speaker_label.clone(),
                source_ref: source_ref.clone(),
                authority: chat_authority_label(packet.speaker).to_owned(),
                polarity: "assert".to_owned(),
                grounding_status: "deferred".to_owned(),
                confidence: 0.5,
                value: mid.as_str().to_owned(),
                decision_id: ground_receipt
                    .decisions
                    .iter()
                    .find(|d| d.mention_id == mid)
                    .map(|d| d.id.as_str().to_owned()),
                at: at_secs,
            });
        }

        let rev_scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        for grounded in ground_receipt.grounded_claims {
            let entity = match space_partition {
                Some(sid) => format!("chat/space:{sid}/{}", grounded.slot.entity.as_str()),
                None => format!("chat/{}", grounded.slot.entity.as_str()),
            };
            let attribute = grounded.slot.attribute.as_str();
            let slot = match grounded.slot.cardinality {
                GroundCardinality::Functional => {
                    SlotKey::functional(rev_scope.clone(), entity, attribute)
                }
                GroundCardinality::SetValued => {
                    SlotKey::set_valued(rev_scope.clone(), entity, attribute)
                }
            };
            let slot_key = slot.to_string();
            let decision_id = ground_receipt
                .decisions
                .iter()
                .find(|d| d.mention_id == grounded.source_mention_id)
                .map(|d| d.id.as_str().to_owned());
            let claim_id = match space_partition {
                Some(sid) => format!("chat-s{sid}-{}", grounded.claim_id),
                None => format!("chat-{}", grounded.claim_id),
            };

            match grounded.action {
                ClaimAction::Assert => {
                    let mut claim = Claim::new(
                        claim_id.clone(),
                        slot,
                        grounded.value.clone(),
                        rev_ts(grounded.valid_from.as_secs()),
                        rev_ts(at_secs),
                        Authority::Inferred,
                    )
                    .with_confidence(grounded.confidence.clamp(0.0, 1.0))
                    .with_source(SourceRef::new(grounded.source_ref.clone()));
                    if let Some(until) = grounded.valid_until
                        && until.as_secs() > grounded.valid_from.as_secs()
                    {
                        claim = claim.with_valid_until(rev_ts(until.as_secs()));
                    }
                    let claim = self.chat_trust.admit(source_kind, claim);
                    if self
                        .revision
                        .store()
                        .get_claim(&rev_scope, &claim.id)
                        .map_err(|err| err.to_string())?
                        .is_some()
                    {
                        continue;
                    }
                    let rev_receipt = self
                        .revision
                        .assert_claim(claim)
                        .map_err(|err| err.to_string())?;
                    let (outcome_str, grounding_status, conflict_id, incumbent_id, superseded_ids) =
                        summarize_chat_outcome(&rev_receipt.outcome, packet.speaker);
                    out.grounding_receipts.push(MemoryGroundingReceiptView {
                        receipt_id: self.next("grcpt"),
                        fact_id: None,
                        claim_id: claim_id.clone(),
                        entity_id: grounded.slot.entity.as_str().to_owned(),
                        slot_key: slot_key.clone(),
                        speaker: speaker_label.clone(),
                        source_ref: grounded.source_ref.clone(),
                        authority: chat_authority_label(packet.speaker).to_owned(),
                        polarity: "assert".to_owned(),
                        grounding_status: grounding_status.to_owned(),
                        confidence: grounded.confidence,
                        value: grounded.value.clone(),
                        decision_id,
                        at: at_secs,
                    });
                    out.revision_receipts.push(MemoryRevisionReceiptView {
                        receipt_id: self.next("rrcpt"),
                        fact_id: None,
                        claim_id,
                        slot_key,
                        outcome: outcome_str.to_owned(),
                        authority: chat_authority_label(packet.speaker).to_owned(),
                        speaker: speaker_label.clone(),
                        source_ref: grounded.source_ref,
                        superseded_by: incumbent_id.clone(),
                        superseded_ids,
                        incumbent_id,
                        conflict_id,
                        reason: format!(
                            "Processed perceived chat assertion from '{speaker_label}' -> {outcome_str}"
                        ),
                        at: at_secs,
                    });
                }
                ClaimAction::Retract => {
                    let admission = self.chat_trust.admission(source_kind);
                    match admission {
                        Admission::Hold => {
                            out.grounding_receipts.push(MemoryGroundingReceiptView {
                                receipt_id: self.next("grcpt"),
                                fact_id: None,
                                claim_id: claim_id.clone(),
                                entity_id: grounded.slot.entity.as_str().to_owned(),
                                slot_key: slot_key.clone(),
                                speaker: speaker_label.clone(),
                                source_ref: grounded.source_ref.clone(),
                                authority: chat_authority_label(packet.speaker).to_owned(),
                                polarity: "retract".to_owned(),
                                grounding_status: "held".to_owned(),
                                confidence: grounded.confidence,
                                value: grounded.value,
                                decision_id,
                                at: at_secs,
                            });
                            out.revision_receipts.push(MemoryRevisionReceiptView {
                                receipt_id: self.next("rrcpt"),
                                fact_id: None,
                                claim_id,
                                slot_key,
                                outcome: "held".to_owned(),
                                authority: chat_authority_label(packet.speaker).to_owned(),
                                speaker: speaker_label.clone(),
                                source_ref: grounded.source_ref,
                                superseded_by: None,
                                superseded_ids: Vec::new(),
                                incumbent_id: None,
                                conflict_id: None,
                                reason: "Assistant retraction held without altering beliefs"
                                    .to_owned(),
                                at: at_secs,
                            });
                        }
                        Admission::Set(authority) => {
                            let targets: Vec<Claim> = self
                                .revision
                                .store()
                                .list_claims_for_slot(&slot)
                                .map_err(|err| err.to_string())?
                                .into_iter()
                                .filter(|c| {
                                    c.status == ClaimStatus::Active
                                        && c.value == grounded.value
                                        && c.authority <= authority
                                })
                                .collect();
                            for target in targets {
                                let _ = self
                                    .revision
                                    .retract_claim(
                                        &rev_scope,
                                        &target.id,
                                        rev_ts(at_secs),
                                        Some(grounded.source_ref.clone()),
                                    )
                                    .map_err(|err| err.to_string())?;
                                out.revision_receipts.push(MemoryRevisionReceiptView {
                                    receipt_id: self.next("rrcpt"),
                                    fact_id: None,
                                    claim_id: target.id.as_str().to_owned(),
                                    slot_key: slot_key.clone(),
                                    outcome: "retracted".to_owned(),
                                    authority: chat_authority_label(packet.speaker).to_owned(),
                                    speaker: speaker_label.clone(),
                                    source_ref: grounded.source_ref.clone(),
                                    superseded_by: None,
                                    superseded_ids: Vec::new(),
                                    incumbent_id: None,
                                    conflict_id: None,
                                    reason: format!(
                                        "Retracted chat claim '{}' from '{speaker_label}'",
                                        target.id.as_str()
                                    ),
                                    at: at_secs,
                                });
                            }
                            out.grounding_receipts.push(MemoryGroundingReceiptView {
                                receipt_id: self.next("grcpt"),
                                fact_id: None,
                                claim_id,
                                entity_id: grounded.slot.entity.as_str().to_owned(),
                                slot_key,
                                speaker: speaker_label.clone(),
                                source_ref: grounded.source_ref,
                                authority: chat_authority_label(packet.speaker).to_owned(),
                                polarity: "retract".to_owned(),
                                grounding_status: if packet.speaker == Speaker::Other {
                                    "low_trust".to_owned()
                                } else {
                                    "grounded".to_owned()
                                },
                                confidence: grounded.confidence,
                                value: grounded.value,
                                decision_id,
                                at: at_secs,
                            });
                        }
                    }
                }
            }
        }

        Ok(out)
    }

    /// Adjudicates an open [`ConflictRecord`] in favor of `winning_claim_id`, returning the
    /// audit receipt, optional winning fact id, and losing fact ids.
    ///
    /// # Errors
    ///
    /// Returns [`CognitionResolveError::NotFound`] when `conflict_id` does not exist or
    /// [`CognitionResolveError::Invalid`] if the conflict is closed or `winning_claim_id` is not
    /// a valid contender.
    pub fn resolve_conflict(
        &mut self,
        conflict_id: &str,
        winning_claim_id: &str,
        note: Option<String>,
        at_secs: i64,
    ) -> Result<(MemoryRevisionReceiptView, Option<String>, Vec<String>), CognitionResolveError>
    {
        let scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        let conflict = self
            .revision
            .store()
            .get_conflict(&scope, &ConflictId::new(conflict_id))
            .map_err(|err| CognitionResolveError::Invalid(err.to_string()))?
            .ok_or_else(|| {
                CognitionResolveError::NotFound(format!("conflict '{conflict_id}' not found"))
            })?;
        let slot_key = conflict.slot.to_string();

        let rev_receipt = self
            .revision
            .resolve_conflict(
                &scope,
                &ConflictId::new(conflict_id),
                &ClaimId::new(winning_claim_id),
                rev_ts(at_secs),
                note.clone(),
            )
            .map_err(|err| match err {
                RevisionError::Store(StoreError::ConflictNotFound { .. }) => {
                    CognitionResolveError::NotFound(format!("conflict '{conflict_id}' not found"))
                }
                other => CognitionResolveError::Invalid(other.to_string()),
            })?;

        let winning_fact_id = self.claim_to_fact.get(winning_claim_id).cloned();
        let mut losing_fact_ids = Vec::new();
        let mut superseded_ids = Vec::new();

        if let RevisionOutcome::ConflictResolved {
            superseded_claim_ids,
            ..
        } = &rev_receipt.outcome
        {
            for loser_cid in superseded_claim_ids {
                superseded_ids.push(loser_cid.as_str().to_owned());
                if let Some(loser_fact_id) = self.claim_to_fact.get(loser_cid.as_str()).cloned() {
                    if !losing_fact_ids.contains(&loser_fact_id) {
                        losing_fact_ids.push(loser_fact_id.clone());
                    }
                    if let Some(info) = self.fact_grounding.get_mut(&loser_fact_id) {
                        "superseded".clone_into(&mut info.grounding_status);
                        info.contested = false;
                        info.superseded_by.clone_from(&winning_fact_id);
                    }
                }
            }
        }

        let winning_claim = self
            .revision
            .store()
            .get_claim(&scope, &ClaimId::new(winning_claim_id))
            .map_err(|err| CognitionResolveError::Invalid(err.to_string()))?;
        let winner_source = winning_claim
            .as_ref()
            .and_then(|c| c.sources.first().map(|s| s.uri.clone()))
            .unwrap_or_else(|| format!("conflict:{conflict_id}"));
        let winner_auth = if let Some(ref wf) = winning_fact_id
            && let Some(info) = self.fact_grounding.get_mut(wf)
        {
            info.contested = false;
            info.grounding_status = if info.authority == "external" {
                "low_trust".to_owned()
            } else {
                "grounded".to_owned()
            };
            info.authority.clone()
        } else {
            winning_claim
                .as_ref()
                .map_or_else(|| "assistant".to_owned(), |c| c.authority.to_string())
        };

        let receipt_superseded_by = (!superseded_ids.is_empty()).then(|| {
            winning_fact_id
                .clone()
                .unwrap_or_else(|| winning_claim_id.to_owned())
        });

        let receipt = MemoryRevisionReceiptView {
            receipt_id: self.next("rrcpt"),
            fact_id: winning_fact_id.clone(),
            claim_id: winning_claim_id.to_owned(),
            slot_key,
            outcome: "conflict_resolved".to_owned(),
            authority: winner_auth.clone(),
            speaker: winner_auth,
            source_ref: winner_source,
            superseded_by: receipt_superseded_by,
            superseded_ids,
            incumbent_id: None,
            conflict_id: Some(conflict_id.to_owned()),
            reason: note.unwrap_or_else(|| {
                format!("Resolved conflict '{conflict_id}' in favor of '{winning_claim_id}'")
            }),
            at: at_secs,
        };

        Ok((receipt, winning_fact_id, losing_fact_ids))
    }

    /// Lists all open [`ConflictRecord`]s hydrated with contender claims and linked fact ids.
    #[must_use]
    pub fn open_conflicts(&self) -> Vec<MemoryConflictView> {
        let scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        let conflicts = self.revision.open_conflicts(&scope).unwrap_or_default();
        let claims = self
            .revision
            .store()
            .list_claims(&scope)
            .unwrap_or_default();
        let claim_map: BTreeMap<&str, &Claim> = claims.iter().map(|c| (c.id.as_str(), c)).collect();

        conflicts
            .iter()
            .map(|c| self.conflict_to_view(c, &claim_map))
            .collect()
    }

    fn conflict_to_view(
        &self,
        conflict: &ConflictRecord,
        claim_map: &BTreeMap<&str, &Claim>,
    ) -> MemoryConflictView {
        let contenders = conflict
            .claim_ids
            .iter()
            .map(|cid| {
                let claim = claim_map.get(cid.as_str()).copied();
                MemoryConflictContenderView {
                    claim_id: cid.as_str().to_owned(),
                    fact_id: self.claim_to_fact.get(cid.as_str()).cloned(),
                    value: claim.map_or_else(String::new, |cl| cl.value.clone()),
                    authority: claim.map_or_else(String::new, |cl| cl.authority.to_string()),
                    confidence: claim.map_or(0.0, |cl| cl.confidence),
                    sources: claim.map_or_else(Vec::new, |cl| {
                        cl.sources.iter().map(|s| s.uri.clone()).collect()
                    }),
                }
            })
            .collect();
        MemoryConflictView {
            conflict_id: conflict.id.as_str().to_owned(),
            slot_key: conflict.slot.to_string(),
            opened_at: conflict.opened_at.unix_secs(),
            contenders,
        }
    }

    /// Computes live [`MemoryCognitionSummaryView`] counters combined with persisted receipt totals.
    #[must_use]
    pub fn summary(
        &self,
        grounding_receipts: usize,
        revision_receipts: usize,
        rejected_by_entrenchment: usize,
    ) -> MemoryCognitionSummaryView {
        let scope = RevisionScopeId::new(MEMORY_REVISION_SCOPE);
        let claims = self
            .revision
            .store()
            .list_claims(&scope)
            .unwrap_or_default();
        let open_conflicts = self
            .revision
            .open_conflicts(&scope)
            .map_or(0, |list| list.len());

        let mut active_claims = 0;
        let mut superseded_claims = 0;
        let mut held_claims = 0;
        let mut contested_claims = 0;
        for claim in claims {
            match claim.status {
                ClaimStatus::Active => active_claims += 1,
                ClaimStatus::Superseded => superseded_claims += 1,
                ClaimStatus::Held => held_claims += 1,
                ClaimStatus::Contested => contested_claims += 1,
                ClaimStatus::Retracted | ClaimStatus::Expired => {}
            }
        }

        let low_trust_facts = self
            .fact_grounding
            .values()
            .filter(|info| matches!(info.grounding_status.as_str(), "low_trust" | "ungrounded"))
            .count();

        MemoryCognitionSummaryView {
            active_claims,
            superseded_claims,
            held_claims,
            contested_claims,
            open_conflicts,
            low_trust_facts,
            grounding_receipts,
            revision_receipts,
            rejected_by_entrenchment,
        }
    }
}

struct AppliedOutcome {
    recorded_claim_id: String,
    grounding_status: String,
    outcome_label: String,
    superseded_by: Option<String>,
    superseded_ids: Vec<String>,
    superseded_fact_ids: Vec<String>,
    incumbent_id: Option<String>,
    conflict_id: Option<String>,
    rejected_by_entrenchment: bool,
    reason: String,
}

fn build_fact_mention(
    fact: &Fact,
    mention_id: &str,
    scope: &GroundScopeId,
    source_ref: &str,
    at_secs: i64,
) -> Mention {
    let surface = if fact.title.trim().is_empty() {
        fact.id.as_str()
    } else {
        fact.title.trim()
    };
    let entity_type = match fact.category.as_str() {
        "people" => EntityType::Person,
        "work" | "projects" => EntityType::System,
        "preferences" | "health" | "money" | "home" => EntityType::Concept,
        _ => EntityType::Unknown,
    };
    let subject_key = format!("{}:{}:{}", fact.scope_key(), fact.category, plain(surface));
    let mut mention = Mention::new(
        mention_id,
        scope.clone(),
        surface,
        entity_type,
        ground_ts(at_secs),
    )
    .with_external_key(ExternalKey::exclusive("fact_subject", subject_key))
    .with_source_ref(source_ref);

    if let Some(chats) = &fact.chats {
        for chat in chats {
            if !chat.trim().is_empty() {
                mention = mention.with_neighbor("chat", chat.trim());
            }
        }
    }
    if let Some(project) = fact.project.as_deref().filter(|p| !p.trim().is_empty()) {
        mention = mention.with_neighbor("project", project.trim());
    }
    mention
}

fn build_fact_raw_claim(
    fact: &Fact,
    raw_claim_id: &str,
    mention_id: &str,
    scope: &GroundScopeId,
    tier: MemoryAuthorityTier,
    source_ref: &str,
    at_secs: i64,
) -> RawClaim {
    let value = normalized_fact_value(fact);
    let mut raw = RawClaim::new(
        raw_claim_id,
        scope.clone(),
        mention_id,
        FACT_VALUE_ATTR,
        value,
        ground_ts(at_secs),
    )
    .with_polarity(Polarity::Assert)
    .with_authority(tier.as_str(), tier.confidence())
    .with_source_ref(source_ref);

    if let Some(interval) = parse_fact_valid_interval(fact.valid.as_deref(), at_secs) {
        raw = raw.with_temporal(RawTemporalExpr::explicit(interval));
    }
    raw
}

fn normalized_fact_value(fact: &Fact) -> String {
    let primary = fact.text.trim();
    if !primary.is_empty() {
        return primary.to_owned();
    }
    if let Some(now) = fact.now.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        return now.to_owned();
    }
    let title = fact.title.trim();
    if !title.is_empty() {
        return title.to_owned();
    }
    fact.id.clone()
}

fn parse_fact_valid_interval(valid: Option<&str>, fallback_at: i64) -> Option<TimeInterval> {
    let raw = valid?.trim();
    let (start_raw, end_raw) = raw.split_once("..")?;
    let start_trimmed = start_raw.trim();
    let end_trimmed = end_raw.trim();
    if start_trimmed.is_empty() && end_trimmed.is_empty() {
        return None;
    }
    let start = if start_trimmed.is_empty() {
        ground_ts(fallback_at)
    } else {
        parse_timestamp(start_trimmed).ok()?
    };
    let end = if end_trimmed.is_empty() {
        None
    } else {
        Some(parse_timestamp(end_trimmed).ok()?)
    };
    let interval = TimeInterval { start, end };
    interval.is_valid().then_some(interval)
}

fn chat_packet_to_batch(
    packet: &GroundingPacket,
    scope: &GroundScopeId,
    source_ref: &str,
) -> IngestBatch {
    let at = ground_ts(packet.observed_at.as_second());
    let tag = format!("m{}", packet.message_id.get());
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
            .with_source_ref(source_ref);
            for key in &m.keys {
                mention = mention.with_external_key(if key.exclusive {
                    ExternalKey::exclusive(key.kind.clone(), key.value.clone())
                } else {
                    ExternalKey::non_exclusive(key.kind.clone(), key.value.clone())
                });
            }
            mention
        })
        .collect();
    let authority_label = chat_authority_label(packet.speaker);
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
            .with_authority(authority_label, c.confidence)
            .with_source_ref(format!("{source_ref} | {}", cut(&c.evidence, 120)));
            if let Some(when) = &c.when {
                raw = raw.with_temporal(RawTemporalExpr::relative(when.clone()));
            }
            raw
        })
        .collect();
    IngestBatch::new(scope.clone(), mentions, claims)
}

const fn chat_source_kind(speaker: Speaker) -> &'static str {
    match speaker {
        Speaker::Person => "user",
        Speaker::Assistant => "assistant",
        Speaker::Other => "document",
    }
}

const fn chat_authority_label(speaker: Speaker) -> &'static str {
    match speaker {
        Speaker::Person => "owner_confirmed",
        Speaker::Assistant => "assistant",
        Speaker::Other => "external",
    }
}

fn summarize_chat_outcome(
    outcome: &RevisionOutcome,
    speaker: Speaker,
) -> (
    &'static str,
    &'static str,
    Option<String>,
    Option<String>,
    Vec<String>,
) {
    let base_status = match speaker {
        Speaker::Person => "grounded",
        Speaker::Assistant => "held",
        Speaker::Other => "low_trust",
    };
    match outcome {
        RevisionOutcome::Expanded { .. } => ("expanded", base_status, None, None, Vec::new()),
        RevisionOutcome::Reinforced { .. } => ("reinforced", base_status, None, None, Vec::new()),
        RevisionOutcome::Superseded {
            superseded_claim_ids,
            resolved_conflict_ids,
            ..
        } => (
            "superseded",
            base_status,
            resolved_conflict_ids
                .first()
                .map(|id| id.as_str().to_owned()),
            None,
            superseded_claim_ids
                .iter()
                .map(|id| id.as_str().to_owned())
                .collect(),
        ),
        RevisionOutcome::RejectedByEntrenchment {
            incumbent_claim_id, ..
        } => (
            "rejected_by_entrenchment",
            "low_trust",
            None,
            Some(incumbent_claim_id.as_str().to_owned()),
            Vec::new(),
        ),
        RevisionOutcome::Contested { conflict_id, .. } => (
            "contested",
            "contested",
            Some(conflict_id.as_str().to_owned()),
            None,
            Vec::new(),
        ),
        RevisionOutcome::Held { .. } => ("held", "held", None, None, Vec::new()),
        RevisionOutcome::Retracted { .. } => ("retracted", base_status, None, None, Vec::new()),
        RevisionOutcome::Expired { .. } => ("expired", base_status, None, None, Vec::new()),
        RevisionOutcome::ConflictResolved { conflict_id, .. } => (
            "conflict_resolved",
            base_status,
            Some(conflict_id.as_str().to_owned()),
            None,
            Vec::new(),
        ),
    }
}

const fn ground_ts(secs: i64) -> GroundTimestamp {
    GroundTimestamp::from_secs(secs)
}

const fn rev_ts(secs: i64) -> RevisionTimestamp {
    RevisionTimestamp::from_unix_secs(secs)
}

#[cfg(test)]
mod tests {
    use opensecond_core::{MessageId, RoomId};
    use opensecond_plugin_sdk::{GroundingClaim, GroundingKey, GroundingMention};

    use super::*;

    fn sample_fact(id: &str, title: &str, text: &str, origin_val: &str, pending: bool) -> Fact {
        Fact {
            id: id.to_owned(),
            category: "preferences".to_owned(),
            title: title.to_owned(),
            text: text.to_owned(),
            source: "said in room".to_owned(),
            origin: Some(origin_val.to_owned()),
            from: Some("chat #10".to_owned()),
            pending,
            ..Fact::default()
        }
    }

    #[test]
    fn authority_entrenchment_ordering_matches_specification() {
        assert!(MemoryAuthorityTier::External < MemoryAuthorityTier::Assistant);
        assert!(MemoryAuthorityTier::Assistant < MemoryAuthorityTier::OwnerConfirmed);
        assert!(MemoryAuthorityTier::OwnerConfirmed < MemoryAuthorityTier::Owner);

        assert_eq!(
            classify_fact_authority(Some(origin::OWNER), false, None),
            MemoryAuthorityTier::Owner
        );
        assert_eq!(
            classify_fact_authority(Some(origin::MESSAGE), false, None),
            MemoryAuthorityTier::OwnerConfirmed
        );
        assert_eq!(
            classify_fact_authority(Some(origin::ASSISTANT), false, Some("owner_confirmed")),
            MemoryAuthorityTier::OwnerConfirmed
        );
        assert_eq!(
            classify_fact_authority(Some(origin::ASSISTANT), false, None),
            MemoryAuthorityTier::Assistant
        );
        assert_eq!(
            classify_fact_authority(Some(origin::MESSAGE), true, None),
            MemoryAuthorityTier::External
        );
        assert_eq!(
            classify_fact_authority(Some(origin::OWNER), true, None),
            MemoryAuthorityTier::External
        );
    }

    #[test]
    fn owner_fact_rejects_lower_authority_overwrite_and_records_receipt() {
        let mut cog = MemoryCognition::default();
        let owner = sample_fact(
            "preferences/orders",
            "Orders",
            "Pay net-30 on invoice",
            origin::OWNER,
            false,
        );
        let first = cog.record_fact_write(&owner, false, 1_765_000_000).unwrap();
        assert_eq!(first.revision_receipt.outcome, "expanded");
        assert_eq!(first.grounding_receipt.grounding_status, "grounded");

        let external = sample_fact(
            "preferences/orders-2",
            "Orders",
            "Pay upfront",
            origin::MESSAGE,
            true,
        );
        let blocked = cog
            .record_fact_write(&external, false, 1_765_000_010)
            .unwrap();
        assert!(blocked.rejected_by_entrenchment);
        assert_eq!(blocked.incumbent_id.as_deref(), Some("preferences/orders"));
        assert_eq!(blocked.revision_receipt.outcome, "rejected_by_entrenchment");
        assert_eq!(blocked.grounding_receipt.grounding_status, "low_trust");
    }

    #[test]
    fn higher_authority_supersedes_assistant_fact_with_superseded_ids() {
        let mut cog = MemoryCognition::default();
        let assistant = sample_fact(
            "preferences/orders",
            "Orders",
            "Standard shipping",
            origin::ASSISTANT,
            false,
        );
        cog.record_fact_write(&assistant, false, 1_765_000_000)
            .unwrap();

        let confirmed = Fact {
            id: "preferences/orders-2".to_owned(),
            category: "preferences".to_owned(),
            title: "Orders".to_owned(),
            text: "Express shipping only".to_owned(),
            source: "owner confirmed".to_owned(),
            origin: Some(origin::MESSAGE.to_owned()),
            from: Some("chat #12".to_owned()),
            pending: false,
            confidence: Some("owner_confirmed".to_owned()),
            ..Fact::default()
        };
        let out = cog
            .record_fact_write(&confirmed, true, 1_765_000_000)
            .unwrap();
        assert_eq!(out.revision_receipt.outcome, "superseded");
        assert_eq!(out.superseded_fact_ids, vec!["preferences/orders"]);
        assert_eq!(
            cog.grounding_for_fact("preferences/orders")
                .unwrap()
                .grounding_status,
            "superseded"
        );
    }

    #[test]
    fn concurrent_equal_authority_claims_open_conflict_and_resolve_cleanly() {
        let mut cog = MemoryCognition::default();
        let first = sample_fact(
            "preferences/orders",
            "Orders",
            "Pay net-15",
            origin::MESSAGE,
            true,
        );
        let second = Fact {
            id: "preferences/orders-2".to_owned(),
            from: Some("chat #19".to_owned()),
            ..sample_fact(
                "preferences/orders-2",
                "Orders",
                "Pay net-45",
                origin::MESSAGE,
                true,
            )
        };
        cog.record_fact_write(&first, false, 1_765_000_000).unwrap();
        let second_out = cog
            .record_fact_write(&second, false, 1_765_000_000)
            .unwrap();
        assert_eq!(second_out.revision_receipt.outcome, "contested");
        let conflict_id = second_out.conflict_id.clone().unwrap();
        let open = cog.open_conflicts();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].contenders.len(), 2);

        let winning_cid = open[0]
            .contenders
            .iter()
            .find(|c| c.fact_id.as_deref() == Some("preferences/orders-2"))
            .unwrap()
            .claim_id
            .clone();
        let (receipt, winner, losers) = cog
            .resolve_conflict(&conflict_id, &winning_cid, None, 1_765_000_050)
            .unwrap();
        assert_eq!(receipt.outcome, "conflict_resolved");
        assert_eq!(winner.as_deref(), Some("preferences/orders-2"));
        assert_eq!(losers, vec!["preferences/orders"]);
        assert_eq!(cog.open_conflicts(), Vec::new());
        assert_eq!(
            cog.grounding_for_fact("preferences/orders")
                .unwrap()
                .grounding_status,
            "superseded"
        );
    }

    #[test]
    fn empty_fact_text_falls_back_cleanly_for_person_cards() {
        let mut cog = MemoryCognition::default();
        let person = Fact {
            id: "people/ada".to_owned(),
            category: "people".to_owned(),
            title: "Ada Lovelace".to_owned(),
            text: String::new(),
            now: Some("Reviewing PR".to_owned()),
            origin: Some(origin::ASSISTANT.to_owned()),
            ..Fact::default()
        };
        let out = cog
            .record_fact_write(&person, false, 1_765_000_000)
            .unwrap();
        assert_eq!(out.grounding_receipt.value, "Reviewing PR");
    }

    #[test]
    fn chat_packet_holds_assistant_marks_other_low_trust_and_grounds_person() {
        let mut cog = MemoryCognition::default();
        let make_pkt = |id: i64, speaker: Speaker, val: &str, with_key: bool| GroundingPacket {
            room: RoomId::new(1),
            message_id: MessageId::new(id),
            speaker,
            observed_at: jiff::Timestamp::from_second(1_765_000_000).unwrap(),
            mentions: vec![GroundingMention {
                id: "m1".to_owned(),
                surface: "checkout-api".to_owned(),
                keys: if with_key {
                    vec![GroundingKey {
                        kind: "service".to_owned(),
                        value: "checkout-api".to_owned(),
                        exclusive: true,
                    }]
                } else {
                    vec![]
                },
            }],
            claims: vec![GroundingClaim {
                id: "c1".to_owned(),
                subject_mention_id: "m1".to_owned(),
                predicate: "runs on".to_owned(),
                value: val.to_owned(),
                polarity: GroundingPolarity::Assert,
                when: None,
                confidence: 0.9,
                evidence: format!("checkout-api runs on {val}"),
            }],
        };

        let assistant_out = cog
            .ingest_chat_packet(&make_pkt(1, Speaker::Assistant, "aws", true))
            .unwrap();
        assert_eq!(assistant_out.grounding_receipts[0].grounding_status, "held");
        assert_eq!(assistant_out.revision_receipts[0].outcome, "held");

        let other_out = cog
            .ingest_chat_packet(&make_pkt(2, Speaker::Other, "azure", true))
            .unwrap();
        assert_eq!(
            other_out.grounding_receipts[0].grounding_status,
            "low_trust"
        );
        assert_eq!(other_out.revision_receipts[0].outcome, "expanded");

        let person_out = cog
            .ingest_chat_packet(&make_pkt(3, Speaker::Person, "gcp", true))
            .unwrap();
        assert_eq!(
            person_out.grounding_receipts[0].grounding_status,
            "grounded"
        );
        assert_eq!(person_out.revision_receipts[0].outcome, "superseded");
        assert_ne!(
            person_out.revision_receipts[0].superseded_ids,
            Vec::<String>::new()
        );

        let deferred_out = cog
            .ingest_chat_packet(&make_pkt(4, Speaker::Other, "digitalocean", false))
            .unwrap();
        assert!(
            deferred_out
                .grounding_receipts
                .iter()
                .any(|r| r.grounding_status == "deferred"),
            "{deferred_out:?}"
        );
    }

    #[test]
    fn chat_packets_are_partitioned_across_spaces() {
        let mut cog = MemoryCognition::default();
        let make_pkt = |msg_id: i64, val: &str| GroundingPacket {
            room: RoomId::new(msg_id),
            message_id: MessageId::new(msg_id),
            speaker: Speaker::Person,
            observed_at: jiff::Timestamp::from_second(1_796_000_000 + msg_id).unwrap(),
            mentions: vec![GroundingMention {
                id: "m1".to_owned(),
                surface: "checkout-api".to_owned(),
                keys: vec![GroundingKey {
                    kind: "service".to_owned(),
                    value: "checkout-api".to_owned(),
                    exclusive: true,
                }],
            }],
            claims: vec![GroundingClaim {
                id: "c1".to_owned(),
                subject_mention_id: "m1".to_owned(),
                predicate: "runs on".to_owned(),
                value: val.to_owned(),
                polarity: GroundingPolarity::Assert,
                when: None,
                confidence: 0.92,
                evidence: format!("checkout-api runs on {val}"),
            }],
        };

        let p1 = cog
            .ingest_chat_packet_in_space(&make_pkt(10, "gcp"), Some(1))
            .unwrap();
        let p2 = cog
            .ingest_chat_packet_in_space(&make_pkt(11, "aws"), Some(2))
            .unwrap();

        assert_eq!(p1.revision_receipts[0].outcome, "expanded");
        assert_eq!(p2.revision_receipts[0].outcome, "expanded");
        assert!(!p1.grounding_receipts[0].slot_key.contains("space:2"));
        assert!(p2.grounding_receipts[0].slot_key.contains("space:2"));
        assert!(p1.grounding_receipts[0].source_ref.contains("space:1"));
        assert!(p2.grounding_receipts[0].source_ref.contains("space:2"));
    }
}
