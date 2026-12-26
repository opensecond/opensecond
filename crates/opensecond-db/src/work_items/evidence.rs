// License: PolyForm-Noncommercial-1.0.0

//! Evidence recording, stale-update guarding, CI head-SHA reset, PR binding creation, and
//! verified stage auto-advancement for [`super::WorkItemStore`].

use std::collections::HashMap;

use jiff::Timestamp;
use opensecond_core::work_item::{
    ActorKind, CheckKind, CheckStatus, ClosureKind, DodOutcome, EvidenceDetail, EvidenceKind,
    EvidenceState, EvidenceTrustLevel, MergeState, WorkActor, WorkEventKind, WorkRefusal,
    WorkStatus, can_evidence_satisfy_check, canonicalize_github_repo, does_evidence_fail_check,
    evaluate_dod, format_pr_target_ref, parse_pr_target_ref, resolve_first_done_at,
    should_reset_ci_check_on_sha_advance,
};
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, IntoActiveModel, QueryFilter,
};
use serde_json::json;

use super::WorkItemStore;
use super::helpers::{
    append_event_in_tx, dual_write_legacy_status, evidence_detail_from_json,
    has_pending_owner_accepted_in_tx, has_verified_shipped_evidence_in_tx,
    load_checks_with_trust_in_tx, load_domain_children_in_tx, load_evidence_in_tx,
    load_work_item_row, record_thread_sync_in_tx, row_to_check, row_to_evidence, stage_from_row,
};
use super::mutations::reconcile_parent_in_tx;
use super::types::{
    LinkPrBindingInput, LinkPrBindingOutcome, NewWorkEvent, RecordEvidenceInput,
    RecordEvidenceOutcome, StoredWorkCheck, WorkItemStoreError,
};
use crate::begin_write;
use crate::entity::{work_item_check, work_item_evidence};
use crate::time::millis;

fn head_sha_of_evidence(ev: &super::types::StoredWorkEvidence) -> Option<&str> {
    match &ev.detail {
        EvidenceDetail::CiSuite(ci) => Some(ci.head_sha.as_str()),
        EvidenceDetail::Pr(pr) => {
            if ev.state == EvidenceState::Merged {
                pr.head_sha.as_deref()
            } else {
                pr.head_sha.as_deref().or(ev.commit_sha.as_deref())
            }
        }
        EvidenceDetail::Build(b) => Some(b.commit_sha.as_str()),
        EvidenceDetail::None => ev.commit_sha.as_deref(),
    }
}

fn head_sha_from_input(input: &RecordEvidenceInput, detail: &EvidenceDetail) -> Option<String> {
    match detail {
        EvidenceDetail::CiSuite(ci) => Some(ci.head_sha.clone()),
        EvidenceDetail::Pr(pr) => {
            if input.state == EvidenceState::Merged {
                pr.head_sha.clone()
            } else {
                pr.head_sha.clone().or_else(|| input.commit_sha.clone())
            }
        }
        EvidenceDetail::Build(b) => Some(b.commit_sha.clone()),
        EvidenceDetail::None => input.commit_sha.clone(),
    }
}

fn target_refs_match_ref(target_ref: Option<&str>, external_id: Option<&str>) -> bool {
    let Some(expected) = target_ref.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(actual) = external_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if actual == expected {
        return true;
    }
    match (parse_pr_target_ref(expected), parse_pr_target_ref(actual)) {
        (Some(exp_pr), Some(act_pr)) => exp_pr == act_pr,
        _ => false,
    }
}

fn should_pr_move_to_in_review(ev: &super::types::StoredWorkEvidence) -> bool {
    if ev.kind != EvidenceKind::Pr {
        return false;
    }
    if ev.state == EvidenceState::Merged {
        return true;
    }
    if ev.state != EvidenceState::Open {
        return false;
    }
    match &ev.detail {
        EvidenceDetail::Pr(pr) => matches!(
            pr.merge_state,
            MergeState::Open
                | MergeState::ChecksRunning
                | MergeState::ChecksFailed
                | MergeState::Approved
                | MergeState::AutoMergeEnabled
                | MergeState::InMergeQueue
        ),
        _ => true,
    }
}

impl WorkItemStore {
    /// Records or updates typed evidence idempotently on `(thread_id, kind, external_uri)`,
    /// rejecting stale observations, resetting `ci_green` checks when a `CiSuite` head SHA
    /// advances, updating matching non-waived checks, and auto-advancing lifecycle stage when
    /// `auto_advance` is enabled and `trust_level != UnverifiedClaim`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "evidence upsert, SHA reset, check sync, auto-transition, and parent reconcile run atomically in one txn"
    )]
    pub async fn record_evidence(
        &self,
        input: RecordEvidenceInput,
        now: Timestamp,
    ) -> Result<RecordEvidenceOutcome, WorkItemStoreError> {
        let external_uri = input.external_uri.trim();
        if external_uri.is_empty() {
            return Err(WorkItemStoreError::InvalidInput(
                "evidence external_uri must not be empty".to_owned(),
            ));
        }
        let source_plugin = input.source_plugin.trim();
        if source_plugin.is_empty() {
            return Err(WorkItemStoreError::InvalidInput(
                "evidence source_plugin must not be empty".to_owned(),
            ));
        }

        let txn = begin_write(&self.conn).await?;
        let (tw, _rm) = load_work_item_row(&txn, input.thread_id).await?;
        let parent_thread_id = tw.parent_thread_id.map(opensecond_core::RoomId::new);
        let current_stage = stage_from_row(&tw)?;
        if input.kind == EvidenceKind::Pr
            && input.state == EvidenceState::Reverted
            && current_stage == WorkStatus::Done
            && has_verified_shipped_evidence_in_tx(&txn, input.thread_id).await?
        {
            return Err(WorkItemStoreError::Refused(
                WorkRefusal::CannotRevertShippedItem,
            ));
        }
        let payload_json = serde_json::to_string(&input.payload_json)
            .map_err(|e| WorkItemStoreError::InvalidInput(format!("invalid payload_json: {e}")))?;
        let incoming_detail = evidence_detail_from_json(input.kind, &payload_json);
        let observed_ms = millis(input.observed_at);
        let updated_ms = millis(now);

        let existing = work_item_evidence::Entity::find()
            .filter(work_item_evidence::Column::ThreadId.eq(input.thread_id.get()))
            .filter(work_item_evidence::Column::Kind.eq(input.kind.as_str()))
            .filter(work_item_evidence::Column::ExternalUri.eq(external_uri))
            .one(&txn)
            .await?;

        let mut prev_head_sha: Option<String> = None;
        let ev_model = if let Some(prev) = existing {
            let prev_stored = row_to_evidence(prev.clone())?;
            if prev_stored.trust_level != EvidenceTrustLevel::UnverifiedClaim
                && input.trust_level == EvidenceTrustLevel::UnverifiedClaim
            {
                return Err(WorkItemStoreError::Conflict(format!(
                    "cannot downgrade verified {} evidence ({}) to unverified_claim",
                    prev_stored.kind.as_str(),
                    prev_stored.external_uri
                )));
            }
            if observed_ms < prev.observed_at_ms {
                txn.commit().await?;
                return Ok(RecordEvidenceOutcome {
                    evidence: prev_stored,
                    stale_ignored: true,
                    ci_reset_on_sha_advance: false,
                    transitioned_to: None,
                    reconciled_parents: Vec::new(),
                });
            }
            prev_head_sha = head_sha_of_evidence(&prev_stored).map(str::to_owned);
            let mut active = prev.into_active_model();
            active.external_id = Set(input.external_id.clone());
            active.commit_sha = Set(input.commit_sha.clone());
            active.state = Set(input.state.as_str().to_owned());
            active.trust_level = Set(input.trust_level.as_str().to_owned());
            active.source_plugin = Set(source_plugin.to_owned());
            active.payload_json = Set(payload_json);
            active.observed_at_ms = Set(observed_ms);
            active.updated_at_ms = Set(updated_ms);
            active.update(&txn).await?
        } else {
            work_item_evidence::ActiveModel {
                thread_id: Set(input.thread_id.get()),
                kind: Set(input.kind.as_str().to_owned()),
                external_uri: Set(external_uri.to_owned()),
                external_id: Set(input.external_id.clone()),
                commit_sha: Set(input.commit_sha.clone()),
                state: Set(input.state.as_str().to_owned()),
                trust_level: Set(input.trust_level.as_str().to_owned()),
                source_plugin: Set(source_plugin.to_owned()),
                payload_json: Set(payload_json),
                observed_at_ms: Set(observed_ms),
                updated_at_ms: Set(updated_ms),
                ..Default::default()
            }
            .insert(&txn)
            .await?
        };
        let evidence = row_to_evidence(ev_model)?;
        let domain_ev = evidence.as_domain();

        let event_actor_kind = match input.trust_level {
            EvidenceTrustLevel::VerifiedExternal => ActorKind::Plugin,
            EvidenceTrustLevel::VerifiedHuman => ActorKind::Human,
            EvidenceTrustLevel::KernelObserved => ActorKind::System,
            EvidenceTrustLevel::UnverifiedClaim => ActorKind::Agent,
        };
        append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: WorkEventKind::EvidenceRecorded,
                from_status: None,
                to_status: None,
                actor_kind: event_actor_kind,
                actor_id: Some(source_plugin.to_owned()),
                reason: None,
                evidence_id: Some(evidence.id),
                payload_json: json!({
                    "kind": evidence.kind.as_str(),
                    "state": evidence.state.as_str(),
                    "trustLevel": evidence.trust_level.as_str(),
                })
                .to_string(),
                idempotency_key: input.idempotency_key.clone(),
                at: now,
            },
        )
        .await?;

        // Reset `ci_green` checks back to `Pending` when a verified `CiSuite`, open `Pr`, or
        // merged `Pr` head SHA advances past the previous URI observation or the evidence
        // referenced by the check, so stale green from a prior commit can never satisfy the new
        // commit (even on a force-merge).
        let mut ci_reset_on_sha_advance = false;
        if input.trust_level != EvidenceTrustLevel::UnverifiedClaim
            && (input.kind == EvidenceKind::CiSuite
                || (input.kind == EvidenceKind::Pr
                    && matches!(input.state, EvidenceState::Open | EvidenceState::Merged)))
            && let Some(new_sha) = head_sha_from_input(&input, &incoming_detail)
        {
            let evidence_list = load_evidence_in_tx(&txn, input.thread_id).await?;
            let ev_head_sha_map: HashMap<i64, String> = evidence_list
                .iter()
                .filter_map(|e| head_sha_of_evidence(e).map(|sha| (e.id, sha.to_owned())))
                .collect();
            let ci_checks = work_item_check::Entity::find()
                .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
                .filter(work_item_check::Column::Kind.eq(CheckKind::CiGreen.as_str()))
                .all(&txn)
                .await?;
            for check_row in ci_checks {
                if check_row.status == CheckStatus::Waived.as_str() {
                    continue;
                }
                let matches_target = target_refs_match_ref(
                    check_row.target_ref.as_deref(),
                    evidence.external_id.as_deref(),
                );
                if !matches_target {
                    continue;
                }
                let check_prev_sha = check_row.satisfied_by_evidence_id.and_then(|eid| {
                    if eid == evidence.id {
                        prev_head_sha.as_deref()
                    } else {
                        ev_head_sha_map.get(&eid).map(String::as_str)
                    }
                });
                let already_on_new_sha =
                    check_prev_sha.is_some_and(|s| s.trim().eq_ignore_ascii_case(new_sha.trim()));
                let sha_advanced = !already_on_new_sha
                    && (should_reset_ci_check_on_sha_advance(prev_head_sha.as_deref(), &new_sha)
                        || should_reset_ci_check_on_sha_advance(check_prev_sha, &new_sha));
                if sha_advanced {
                    let mut active = check_row.into_active_model();
                    active.status = Set(CheckStatus::Pending.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(None);
                    active.satisfied_by_actor_kind = Set(None);
                    active.satisfied_by_actor_id = Set(None);
                    active.satisfied_at_ms = Set(None);
                    active.updated_at_ms = Set(updated_ms);
                    active.update(&txn).await?;
                    ci_reset_on_sha_advance = true;
                }
            }
        }

        // Apply trusted evidence to matching non-waived checks (`InBuild`/`Deployed` are post-Done
        // news and never gate or alter checks).
        if input.trust_level != EvidenceTrustLevel::UnverifiedClaim
            && !matches!(input.kind, EvidenceKind::InBuild | EvidenceKind::Deployed)
        {
            let check_rows = work_item_check::Entity::find()
                .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
                .all(&txn)
                .await?;
            let evidence_list = load_evidence_in_tx(&txn, input.thread_id).await?;
            let trust_map = evidence_list
                .iter()
                .map(|e| (e.id, e.trust_level))
                .collect();
            for check_row in check_rows {
                if check_row.status == CheckStatus::Waived.as_str() {
                    continue;
                }
                let stored_check = row_to_check(check_row.clone(), &trust_map)?;
                let domain_check = stored_check.as_domain();
                if can_evidence_satisfy_check(&domain_check, &domain_ev) {
                    let mut active = check_row.into_active_model();
                    active.status = Set(CheckStatus::Passed.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(Some(evidence.id));
                    active.satisfied_by_actor_kind =
                        Set(Some(event_actor_kind.as_str().to_owned()));
                    active.satisfied_by_actor_id = Set(Some(source_plugin.to_owned()));
                    active.satisfied_at_ms = Set(Some(updated_ms));
                    active.updated_at_ms = Set(updated_ms);
                    active.update(&txn).await?;
                } else if does_evidence_fail_check(&domain_check, &domain_ev) {
                    let mut active = check_row.into_active_model();
                    active.status = Set(CheckStatus::Failed.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(Some(evidence.id));
                    active.satisfied_by_actor_kind =
                        Set(Some(event_actor_kind.as_str().to_owned()));
                    active.satisfied_by_actor_id = Set(Some(source_plugin.to_owned()));
                    active.satisfied_at_ms = Set(Some(updated_ms));
                    active.updated_at_ms = Set(updated_ms);
                    active.update(&txn).await?;
                } else if domain_check.kind == CheckKind::CiGreen
                    && domain_ev.kind == EvidenceKind::CiSuite
                    && domain_ev.state == EvidenceState::Pending
                    && matches!(check_row.status.as_str(), "passed" | "failed")
                    && target_refs_match_ref(
                        check_row.target_ref.as_deref(),
                        evidence.external_id.as_deref(),
                    )
                {
                    let mut active = check_row.into_active_model();
                    active.status = Set(CheckStatus::Pending.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(None);
                    active.satisfied_by_actor_kind = Set(None);
                    active.satisfied_by_actor_id = Set(None);
                    active.satisfied_at_ms = Set(None);
                    active.updated_at_ms = Set(updated_ms);
                    active.update(&txn).await?;
                }
            }
        }

        // Auto-advance lifecycle stage strictly on verified evidence (never UnverifiedClaim or
        // post-Done build/deploy evidence).
        let mut transitioned_to = None;
        let mut reconciled_parents = Vec::new();
        if input.auto_advance
            && input.trust_level != EvidenceTrustLevel::UnverifiedClaim
            && !matches!(input.kind, EvidenceKind::InBuild | EvidenceKind::Deployed)
        {
            let parent = tw.parent_thread_id.map(opensecond_core::RoomId::new);
            let evidence_list = load_evidence_in_tx(&txn, input.thread_id).await?;
            let checks =
                load_checks_with_trust_in_tx(&txn, input.thread_id, &evidence_list).await?;
            let children = load_domain_children_in_tx(&txn, input.thread_id).await?;
            let domain_checks: Vec<_> = checks.iter().map(StoredWorkCheck::as_domain).collect();
            let has_decision_or_action =
                tw.decision.is_some() || tw.action.as_deref().is_some_and(|s| !s.trim().is_empty());
            let has_pending_owner = has_pending_owner_accepted_in_tx(&txn, input.thread_id).await?;

            if input.kind == EvidenceKind::Pr
                && input.state == EvidenceState::Reverted
                && current_stage == WorkStatus::Done
                && !has_verified_shipped_evidence_in_tx(&txn, input.thread_id).await?
            {
                let preserved_first_done = tw.first_done_at;
                let preserved_done_at = tw.done_at;
                let legacy_status = dual_write_legacy_status(
                    WorkStatus::InReview,
                    has_decision_or_action,
                    has_pending_owner,
                );
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(WorkStatus::InReview.as_str().to_owned()));
                active.status = Set(legacy_status.to_owned());
                active.closure_kind = Set(None);
                active.first_done_at = Set(preserved_first_done);
                active.done_at = Set(preserved_done_at);
                active.updated = Set(updated_ms);
                active.update(&txn).await?;
                append_event_in_tx(
                    &txn,
                    &NewWorkEvent {
                        thread_id: input.thread_id,
                        kind: WorkEventKind::RevertedBeforeShip,
                        from_status: Some(WorkStatus::Done),
                        to_status: Some(WorkStatus::InReview),
                        actor_kind: event_actor_kind,
                        actor_id: Some(source_plugin.to_owned()),
                        reason: Some("Merged PR reverted before shipping".to_owned()),
                        evidence_id: Some(evidence.id),
                        payload_json: "{}".to_owned(),
                        idempotency_key: input
                            .idempotency_key
                            .as_ref()
                            .map(|k| format!("{k}:revert")),
                        at: now,
                    },
                )
                .await?;
                transitioned_to = Some(WorkStatus::InReview);
            } else if matches!(
                current_stage,
                WorkStatus::Todo | WorkStatus::Working | WorkStatus::InReview
            ) && matches!(
                evaluate_dod(
                    &domain_checks,
                    &children,
                    &WorkActor::plugin(source_plugin),
                    false
                ),
                DodOutcome::SatisfiedVerified
            ) {
                let first_done =
                    resolve_first_done_at(tw.first_done_at, WorkStatus::Done, updated_ms);
                let preserved_done_at = tw.done_at.or(Some(updated_ms));
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(WorkStatus::Done.as_str().to_owned()));
                active.status = Set(WorkStatus::Done
                    .legacy_status_for_dual_write(false, false)
                    .as_str()
                    .to_owned());
                active.closure_kind = Set(Some(ClosureKind::Verified.as_str().to_owned()));
                active.first_done_at = Set(first_done);
                active.done_at = Set(preserved_done_at);
                active.today = Set(false);
                active.eta = Set(None);
                active.decision = Set(None);
                active.action = Set(None);
                active.decide_by = Set(None);
                active.updated = Set(updated_ms);
                active.update(&txn).await?;
                let _ = Box::pin(
                    crate::release_builds::propagate_child_builds_to_parent_in_tx(
                        &txn,
                        input.thread_id,
                        ActorKind::System,
                        now,
                    ),
                )
                .await?;
                append_event_in_tx(
                    &txn,
                    &NewWorkEvent {
                        thread_id: input.thread_id,
                        kind: WorkEventKind::StatusChanged,
                        from_status: Some(current_stage),
                        to_status: Some(WorkStatus::Done),
                        actor_kind: event_actor_kind,
                        actor_id: Some(source_plugin.to_owned()),
                        reason: Some(
                            "All required checks satisfied by verified evidence".to_owned(),
                        ),
                        evidence_id: Some(evidence.id),
                        payload_json: "{}".to_owned(),
                        idempotency_key: None,
                        at: now,
                    },
                )
                .await?;
                transitioned_to = Some(WorkStatus::Done);
            } else if should_pr_move_to_in_review(&evidence)
                && matches!(current_stage, WorkStatus::Todo | WorkStatus::Working)
            {
                let legacy_status = dual_write_legacy_status(
                    WorkStatus::InReview,
                    has_decision_or_action,
                    has_pending_owner,
                );
                let reason = if input.state == EvidenceState::Merged {
                    "Pull request merged; awaiting remaining required checks"
                } else {
                    "Pull request ready for review"
                };
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(WorkStatus::InReview.as_str().to_owned()));
                active.status = Set(legacy_status.to_owned());
                active.updated = Set(updated_ms);
                active.update(&txn).await?;
                append_event_in_tx(
                    &txn,
                    &NewWorkEvent {
                        thread_id: input.thread_id,
                        kind: WorkEventKind::StatusChanged,
                        from_status: Some(current_stage),
                        to_status: Some(WorkStatus::InReview),
                        actor_kind: event_actor_kind,
                        actor_id: Some(source_plugin.to_owned()),
                        reason: Some(reason.to_owned()),
                        evidence_id: Some(evidence.id),
                        payload_json: "{}".to_owned(),
                        idempotency_key: None,
                        at: now,
                    },
                )
                .await?;
                transitioned_to = Some(WorkStatus::InReview);
            } else if input.kind == EvidenceKind::Pr
                && input.state == EvidenceState::Open
                && current_stage == WorkStatus::Todo
            {
                let legacy_status = dual_write_legacy_status(
                    WorkStatus::Working,
                    has_decision_or_action,
                    has_pending_owner,
                );
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(WorkStatus::Working.as_str().to_owned()));
                active.status = Set(legacy_status.to_owned());
                active.updated = Set(updated_ms);
                active.update(&txn).await?;
                append_event_in_tx(
                    &txn,
                    &NewWorkEvent {
                        thread_id: input.thread_id,
                        kind: WorkEventKind::StatusChanged,
                        from_status: Some(WorkStatus::Todo),
                        to_status: Some(WorkStatus::Working),
                        actor_kind: event_actor_kind,
                        actor_id: Some(source_plugin.to_owned()),
                        reason: Some("Pull request opened".to_owned()),
                        evidence_id: Some(evidence.id),
                        payload_json: "{}".to_owned(),
                        idempotency_key: None,
                        at: now,
                    },
                )
                .await?;
                transitioned_to = Some(WorkStatus::Working);
            }

            if transitioned_to.is_some()
                && let Some(parent_id) = parent
            {
                reconciled_parents =
                    Box::pin(reconcile_parent_in_tx(&txn, parent_id, now, 0)).await?;
            }
        }

        if input.trust_level != EvidenceTrustLevel::UnverifiedClaim
            && ((input.kind == EvidenceKind::Pr && input.state == EvidenceState::Merged)
                || (input.kind == EvidenceKind::Commit && input.state == EvidenceState::Passed))
            && let Some(ref commit_sha) = evidence.commit_sha
            && let Some(repo) = crate::release_builds::repo_from_evidence_fields(
                evidence.kind,
                evidence.external_id.as_deref(),
                &evidence.external_uri,
                &evidence.payload_json,
            )
        {
            let propagated = Box::pin(
                crate::release_builds::attach_existing_builds_for_commit_in_tx(
                    &txn,
                    input.thread_id,
                    parent_thread_id,
                    &repo,
                    commit_sha,
                    now,
                ),
            )
            .await?;
            for pid in propagated {
                if !reconciled_parents.contains(&pid) {
                    reconciled_parents.push(pid);
                }
            }
        }

        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        txn.commit().await?;
        Ok(RecordEvidenceOutcome {
            evidence,
            stale_ignored: false,
            ci_reset_on_sha_advance,
            transitioned_to,
            reconciled_parents,
        })
    }

    /// Creates an explicit pull-request binding as an `UnverifiedClaim` placeholder plus pending
    /// required `pr_merged` and `ci_green` checks (`target_ref = "github:<repo>#<number>"`).
    ///
    /// Existing verified PR evidence at the same URI is never downgraded.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "placeholder PR evidence, pending checks, event append, and sync execute in one txn"
    )]
    pub async fn link_pr_binding(
        &self,
        input: LinkPrBindingInput,
        now: Timestamp,
    ) -> Result<LinkPrBindingOutcome, WorkItemStoreError> {
        let repo = canonicalize_github_repo(&input.repo).ok_or_else(|| {
            WorkItemStoreError::InvalidInput("repo must be formatted as owner/repo".to_owned())
        })?;
        let target_ref = format_pr_target_ref(&repo, input.number).ok_or_else(|| {
            WorkItemStoreError::InvalidInput("pull request number must be > 0".to_owned())
        })?;
        let external_uri = input
            .external_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(
                || format!("https://github.com/{repo}/pull/{}", input.number),
                str::to_owned,
            );

        let txn = begin_write(&self.conn).await?;
        let _ = load_work_item_row(&txn, input.thread_id).await?;
        let ts = millis(now);

        let ev_model = if let Some(existing) = work_item_evidence::Entity::find()
            .filter(work_item_evidence::Column::ThreadId.eq(input.thread_id.get()))
            .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::Pr.as_str()))
            .filter(work_item_evidence::Column::ExternalUri.eq(&external_uri))
            .one(&txn)
            .await?
        {
            existing
        } else {
            let payload = json!({
                "repo": repo,
                "number": input.number,
                "mergeState": MergeState::Open.as_str(),
            })
            .to_string();
            work_item_evidence::ActiveModel {
                thread_id: Set(input.thread_id.get()),
                kind: Set(EvidenceKind::Pr.as_str().to_owned()),
                external_uri: Set(external_uri),
                external_id: Set(Some(target_ref.clone())),
                commit_sha: Set(None),
                state: Set(EvidenceState::Open.as_str().to_owned()),
                trust_level: Set(EvidenceTrustLevel::UnverifiedClaim.as_str().to_owned()),
                source_plugin: Set("manual_link".to_owned()),
                payload_json: Set(payload),
                observed_at_ms: Set(ts),
                updated_at_ms: Set(ts),
                ..Default::default()
            }
            .insert(&txn)
            .await?
        };
        let evidence = row_to_evidence(ev_model)?;

        let upsert_pending = |kind: CheckKind, label: String| {
            let txn = &txn;
            let target_ref = &target_ref;
            async move {
                if let Some(existing) = work_item_check::Entity::find()
                    .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
                    .filter(work_item_check::Column::Kind.eq(kind.as_str()))
                    .filter(work_item_check::Column::TargetRef.eq(target_ref.as_str()))
                    .one(txn)
                    .await?
                {
                    Ok::<_, sea_orm::DbErr>(existing)
                } else {
                    work_item_check::ActiveModel {
                        thread_id: Set(input.thread_id.get()),
                        kind: Set(kind.as_str().to_owned()),
                        label: Set(label),
                        target_ref: Set(Some(target_ref.clone())),
                        required: Set(true),
                        status: Set(CheckStatus::Pending.as_str().to_owned()),
                        satisfied_by_evidence_id: Set(None),
                        satisfied_by_actor_kind: Set(None),
                        satisfied_by_actor_id: Set(None),
                        satisfied_at_ms: Set(None),
                        waive_reason: Set(None),
                        created_at_ms: Set(ts),
                        updated_at_ms: Set(ts),
                        ..Default::default()
                    }
                    .insert(txn)
                    .await
                }
            }
        };

        let pr_row =
            upsert_pending(CheckKind::PrMerged, format!("PR #{} merged", input.number)).await?;
        let ci_row = upsert_pending(
            CheckKind::CiGreen,
            format!("PR #{} checks green", input.number),
        )
        .await?;

        let trust_map = [(evidence.id, evidence.trust_level)].into_iter().collect();
        let pr_merged_check = row_to_check(pr_row, &trust_map)?;
        let ci_green_check = row_to_check(ci_row, &trust_map)?;

        append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: WorkEventKind::EvidenceRecorded,
                from_status: None,
                to_status: None,
                actor_kind: input.actor.kind,
                actor_id: input.actor.id,
                reason: Some(format!("Linked {target_ref} (awaiting verification)")),
                evidence_id: Some(evidence.id),
                payload_json: json!({ "targetRef": target_ref }).to_string(),
                idempotency_key: None,
                at: now,
            },
        )
        .await?;
        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        txn.commit().await?;
        Ok(LinkPrBindingOutcome {
            evidence,
            pr_merged_check,
            ci_green_check,
        })
    }
}
