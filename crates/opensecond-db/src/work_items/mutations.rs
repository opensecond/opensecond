// License: PolyForm-Noncommercial-1.0.0

//! Transactional write mutations and DoD-gated parent reconciliation for [`super::WorkItemStore`].

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::task::ThreadAssignee;
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ClosureKind, DodOutcome, DoneResolution,
    EvidenceKind, EvidenceState, EvidenceTrustLevel, RelationEdge, RelationKind, WorkActor,
    WorkAssignment, WorkEventKind, WorkKind, WorkRefusal, WorkStatus, evaluate_dod,
    plan_pre_ship_revert, plan_transition, resolve_done_request, resolve_first_done_at,
    validate_assignment, validate_check_waive, validate_direct_check_pass, validate_owner_accept,
    validate_relation_acyclic,
};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, EntityTrait, IntoActiveModel,
    QueryFilter,
};
use serde_json::json;

use super::WorkItemStore;
use super::helpers::{
    actor_from_lead_check, append_event_in_tx, dual_write_legacy_status,
    ensure_agent_in_scope_in_tx, has_pending_owner_accepted_in_tx,
    has_verified_shipped_evidence_in_tx, load_assignments_in_tx, load_checks_with_trust_in_tx,
    load_domain_children_in_tx, load_evidence_in_tx, load_work_item_row, parse_relation_kind,
    record_thread_sync_in_tx, row_to_assignment, row_to_check, row_to_evidence, row_to_relation,
    row_to_work_item, stage_from_row, sync_lead_assignment_in_tx, withdraw_open_approvals_in_tx,
};
use super::types::{
    AddRelationInput, NewWorkCheck, NewWorkEvent, OwnerAcceptInput, OwnerAcceptOutcome,
    ResolveDoneInput, ResolveDoneOutcome, RevertBeforeShipInput, RevertBeforeShipOutcome,
    StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkItem, StoredWorkRelation,
    TransitionStageInput, TransitionStageOutcome, UpdateWorkCheck, UpsertAssignmentInput,
    WorkItemStoreError,
};
use crate::begin_write;
use crate::entity::{
    configured_agent, thread_work, work_item_assignment, work_item_check, work_item_evidence,
    work_item_relation,
};
use crate::time::millis;

/// Maximum ancestor depth walked by [`reconcile_parent_in_tx`].
const MAX_RECONCILE_DEPTH: usize = 50;

/// Reconciles one parent work item's `children_done` check and DoD-gated completion inside an
/// open transaction without ever auto-closing on all-canceled children or auto-reopening `Done`
/// parents.
#[expect(
    clippy::too_many_lines,
    reason = "children_done sync, DoD-gated close, event append, and recursive reconcile run atomically"
)]
pub(crate) async fn reconcile_parent_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
    now: Timestamp,
    depth: usize,
) -> Result<Vec<RoomId>, WorkItemStoreError> {
    if depth >= MAX_RECONCILE_DEPTH {
        return Ok(Vec::new());
    }
    let Some(parent_tw) = thread_work::Entity::find_by_id(parent_thread_id.get())
        .one(conn)
        .await?
    else {
        return Ok(Vec::new());
    };
    let parent_stage = stage_from_row(&parent_tw)?;
    let children = load_domain_children_in_tx(conn, parent_thread_id).await?;
    let required_children: Vec<_> = children.iter().filter(|c| c.required).collect();
    let ts = millis(now);

    // Keep any explicit `children_done` check row aligned with live required children.
    let all_terminal = required_children.iter().all(|c| c.stage.is_terminal());
    let any_done = required_children
        .iter()
        .any(|c| c.stage == WorkStatus::Done);
    let desired_status = if all_terminal && any_done {
        CheckStatus::Passed
    } else {
        CheckStatus::Pending
    };
    let existing_checks = work_item_check::Entity::find()
        .filter(work_item_check::Column::ThreadId.eq(parent_thread_id.get()))
        .filter(work_item_check::Column::Kind.eq(CheckKind::ChildrenDone.as_str()))
        .all(conn)
        .await?;
    for row in existing_checks {
        if row.status == CheckStatus::Waived.as_str() {
            continue;
        }
        if row.status != desired_status.as_str() {
            let mut active = row.into_active_model();
            active.status = Set(desired_status.as_str().to_owned());
            if desired_status == CheckStatus::Passed {
                active.satisfied_by_actor_kind = Set(Some(ActorKind::System.as_str().to_owned()));
                active.satisfied_by_actor_id = Set(Some("reconcile".to_owned()));
                active.satisfied_at_ms = Set(Some(ts));
            } else {
                active.satisfied_by_actor_kind = Set(None);
                active.satisfied_by_actor_id = Set(None);
                active.satisfied_at_ms = Set(None);
            }
            active.updated_at_ms = Set(ts);
            active.update(conn).await?;
        }
    }

    let evidence = load_evidence_in_tx(conn, parent_thread_id).await?;
    let checks = load_checks_with_trust_in_tx(conn, parent_thread_id, &evidence).await?;
    let domain_checks: Vec<_> = checks.iter().map(StoredWorkCheck::as_domain).collect();

    let mut reconciled = Vec::new();
    let grandparent = parent_tw.parent_thread_id.map(RoomId::new);

    // Never reopen a `Done` parent (shipped or unshipped) and never auto-close `Canceled`/`Backlog`.
    if matches!(
        parent_stage,
        WorkStatus::Todo | WorkStatus::Working | WorkStatus::InReview
    ) && (!required_children.is_empty() || domain_checks.iter().any(|c| c.required))
    {
        let dod = evaluate_dod(&domain_checks, &children, &WorkActor::system(), false);
        if matches!(dod, DodOutcome::SatisfiedVerified) {
            let first_done = resolve_first_done_at(parent_tw.first_done_at, WorkStatus::Done, ts);
            let preserved_done_at = parent_tw.done_at.or(Some(ts));
            let mut active = parent_tw.into_active_model();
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
            active.updated = Set(ts);
            active.update(conn).await?;
            let _ = Box::pin(
                crate::release_builds::propagate_child_builds_to_parent_in_tx(
                    conn,
                    parent_thread_id,
                    ActorKind::System,
                    now,
                ),
            )
            .await?;

            append_event_in_tx(
                conn,
                &NewWorkEvent {
                    thread_id: parent_thread_id,
                    kind: WorkEventKind::StatusChanged,
                    from_status: Some(parent_stage),
                    to_status: Some(WorkStatus::Done),
                    actor_kind: ActorKind::System,
                    actor_id: Some("reconcile".to_owned()),
                    reason: Some("All required children and parent checks satisfied".to_owned()),
                    evidence_id: None,
                    payload_json: "{}".to_owned(),
                    idempotency_key: None,
                    at: now,
                },
            )
            .await?;
            record_thread_sync_in_tx(conn, parent_thread_id, now).await?;
            reconciled.push(parent_thread_id);
            if let Some(gp) = grandparent {
                let mut higher = Box::pin(reconcile_parent_in_tx(conn, gp, now, depth + 1)).await?;
                reconciled.append(&mut higher);
            }
            return Ok(reconciled);
        }
    }

    thread_work::Entity::update_many()
        .col_expr(thread_work::Column::Updated, Expr::value(ts))
        .filter(thread_work::Column::RoomId.eq(parent_thread_id.get()))
        .exec(conn)
        .await?;
    record_thread_sync_in_tx(conn, parent_thread_id, now).await?;
    reconciled.push(parent_thread_id);
    Ok(reconciled)
}

async fn try_auto_close_after_check_change_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    actor: &WorkActor,
    now: Timestamp,
) -> Result<bool, WorkItemStoreError> {
    let (tw, _rm) = load_work_item_row(conn, thread_id).await?;
    let stage = stage_from_row(&tw)?;
    if !matches!(
        stage,
        WorkStatus::Todo | WorkStatus::Working | WorkStatus::InReview
    ) {
        return Ok(false);
    }
    let evidence = load_evidence_in_tx(conn, thread_id).await?;
    let checks = load_checks_with_trust_in_tx(conn, thread_id, &evidence).await?;
    let children = load_domain_children_in_tx(conn, thread_id).await?;
    let domain_checks: Vec<_> = checks.iter().map(StoredWorkCheck::as_domain).collect();

    if !matches!(
        evaluate_dod(&domain_checks, &children, actor, false),
        DodOutcome::SatisfiedVerified
    ) {
        return Ok(false);
    }

    let ts = millis(now);
    let first_done = resolve_first_done_at(tw.first_done_at, WorkStatus::Done, ts);
    let preserved_done_at = tw.done_at.or(Some(ts));
    let parent = tw.parent_thread_id.map(RoomId::new);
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
    active.updated = Set(ts);
    active.update(conn).await?;
    let _ = Box::pin(
        crate::release_builds::propagate_child_builds_to_parent_in_tx(
            conn,
            thread_id,
            ActorKind::System,
            now,
        ),
    )
    .await?;

    append_event_in_tx(
        conn,
        &NewWorkEvent {
            thread_id,
            kind: WorkEventKind::StatusChanged,
            from_status: Some(stage),
            to_status: Some(WorkStatus::Done),
            actor_kind: actor.kind,
            actor_id: actor.id.clone(),
            reason: Some("All required checks satisfied".to_owned()),
            evidence_id: None,
            payload_json: "{}".to_owned(),
            idempotency_key: None,
            at: now,
        },
    )
    .await?;
    if let Some(parent_id) = parent {
        let _ = reconcile_parent_in_tx(conn, parent_id, now, 0).await?;
    }
    Ok(true)
}

impl WorkItemStore {
    /// Updates `thread_work.work_kind` for `thread_id`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::NotFound`] or [`WorkItemStoreError::Db`].
    pub async fn set_work_kind(
        &self,
        thread_id: RoomId,
        work_kind: WorkKind,
        now: Timestamp,
    ) -> Result<StoredWorkItem, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (tw, rm) = load_work_item_row(&txn, thread_id).await?;
        let mut active = tw.into_active_model();
        active.work_kind = Set(work_kind.as_str().to_owned());
        active.updated = Set(millis(now));
        let updated = active.update(&txn).await?;
        record_thread_sync_in_tx(&txn, thread_id, now).await?;
        txn.commit().await?;
        Ok(row_to_work_item(&updated, &rm)?)
    }

    /// Updates `thread_work.child_required` and reconciles its parent when nested.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::NotFound`] or [`WorkItemStoreError::Db`].
    pub async fn set_child_required(
        &self,
        thread_id: RoomId,
        required: bool,
        now: Timestamp,
    ) -> Result<StoredWorkItem, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (tw, rm) = load_work_item_row(&txn, thread_id).await?;
        let parent = tw.parent_thread_id.map(RoomId::new);
        let mut active = tw.into_active_model();
        active.child_required = Set(required);
        active.updated = Set(millis(now));
        let updated = active.update(&txn).await?;
        record_thread_sync_in_tx(&txn, thread_id, now).await?;
        if let Some(parent_id) = parent {
            let _ = reconcile_parent_in_tx(&txn, parent_id, now, 0).await?;
        }
        txn.commit().await?;
        Ok(row_to_work_item(&updated, &rm)?)
    }

    /// Transitions a work item's canonical `work_status` using the pure state machine and 4-layer
    /// `DoD` evaluator, dual-writing legacy `thread_work.status` and preserving `first_done_at`
    /// and `done_at`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Refused`], [`WorkItemStoreError::NotFound`], or
    /// [`WorkItemStoreError::Db`].
    pub async fn transition_stage(
        &self,
        input: TransitionStageInput,
        now: Timestamp,
    ) -> Result<TransitionStageOutcome, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (tw, rm) = load_work_item_row(&txn, input.thread_id).await?;
        let from = stage_from_row(&tw)?;
        let assignments = load_assignments_in_tx(&txn, input.thread_id).await?;
        let lead = assignments.iter().find(|a| a.role == AssignmentRole::Lead);
        let actor = actor_from_lead_check(&input.actor, lead);
        let evidence = load_evidence_in_tx(&txn, input.thread_id).await?;
        let checks = load_checks_with_trust_in_tx(&txn, input.thread_id, &evidence).await?;
        let children = load_domain_children_in_tx(&txn, input.thread_id).await?;
        let domain_checks: Vec<_> = checks.iter().map(StoredWorkCheck::as_domain).collect();
        let is_shipped = has_verified_shipped_evidence_in_tx(&txn, input.thread_id).await?;
        let dod = evaluate_dod(&domain_checks, &children, &actor, input.manual_close);
        let plan = plan_transition(from, input.to, is_shipped, &dod, &actor, input.manual_close)?;

        if plan.event_kind == WorkEventKind::ManualClose
            && actor.kind == ActorKind::Agent
            && input.reason.as_deref().is_none_or(|r| r.trim().is_empty())
        {
            return Err(WorkRefusal::ManualCloseReasonRequired.into());
        }

        let ts = millis(now);
        let first_done = resolve_first_done_at(tw.first_done_at, plan.to, ts);
        let preserved_done_at = if plan.to == WorkStatus::Done {
            tw.done_at.or(Some(ts))
        } else {
            tw.done_at
        };
        let has_decision_or_action =
            tw.decision.is_some() || tw.action.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_pending_owner = has_pending_owner_accepted_in_tx(&txn, input.thread_id).await?;
        let legacy_status =
            dual_write_legacy_status(plan.to, has_decision_or_action, has_pending_owner);
        let parent = tw.parent_thread_id.map(RoomId::new);

        let mut active = tw.into_active_model();
        active.work_status = Set(Some(plan.to.as_str().to_owned()));
        active.status = Set(legacy_status.to_owned());
        active.first_done_at = Set(first_done);
        active.done_at = Set(preserved_done_at);
        active.closure_kind = Set(plan.closure_kind.map(|k| k.as_str().to_owned()));
        if plan.to == WorkStatus::Done {
            active.today = Set(false);
        }
        if plan.to.is_terminal() {
            active.eta = Set(None);
        }
        if plan.to == WorkStatus::Done || plan.to == WorkStatus::Canceled {
            active.decision = Set(None);
            active.action = Set(None);
            active.decide_by = Set(None);
        }
        active.updated = Set(ts);
        let updated = active.update(&txn).await?;
        if plan.to == WorkStatus::Done {
            let _ = Box::pin(
                crate::release_builds::propagate_child_builds_to_parent_in_tx(
                    &txn,
                    input.thread_id,
                    ActorKind::System,
                    now,
                ),
            )
            .await?;
        }

        let event = append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: plan.event_kind,
                from_status: Some(plan.from),
                to_status: Some(plan.to),
                actor_kind: actor.kind,
                actor_id: actor.id,
                reason: input
                    .reason
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned),
                evidence_id: None,
                payload_json: "{}".to_owned(),
                idempotency_key: input.idempotency_key,
                at: now,
            },
        )
        .await?;

        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        let reconciled_parents = if let Some(parent_id) = parent {
            reconcile_parent_in_tx(&txn, parent_id, now, 0).await?
        } else {
            Vec::new()
        };
        txn.commit().await?;
        Ok(TransitionStageOutcome {
            item: row_to_work_item(&updated, &rm)?,
            event,
            reconciled_parents,
        })
    }

    /// Resolves a `task_done` or `status=done` request through `resolve_done_request`.
    ///
    /// When required checks or children remain unmet, the item lands in `InReview` rather than
    /// bypassing `DoD`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Refused`], [`WorkItemStoreError::NotFound`], or
    /// [`WorkItemStoreError::Db`].
    #[expect(
        clippy::too_many_lines,
        reason = "DoD resolution, stage update, event append, sync, and parent reconcile run in one txn"
    )]
    pub async fn resolve_done(
        &self,
        input: ResolveDoneInput,
        now: Timestamp,
    ) -> Result<ResolveDoneOutcome, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (tw, rm) = load_work_item_row(&txn, input.thread_id).await?;
        let from = stage_from_row(&tw)?;
        let assignments = load_assignments_in_tx(&txn, input.thread_id).await?;
        let lead = assignments.iter().find(|a| a.role == AssignmentRole::Lead);
        let actor = actor_from_lead_check(&input.actor, lead);
        let evidence = load_evidence_in_tx(&txn, input.thread_id).await?;
        let checks = load_checks_with_trust_in_tx(&txn, input.thread_id, &evidence).await?;
        let children = load_domain_children_in_tx(&txn, input.thread_id).await?;
        let domain_checks: Vec<_> = checks.iter().map(StoredWorkCheck::as_domain).collect();

        let resolution = resolve_done_request(
            from,
            &domain_checks,
            &children,
            &actor,
            input.manual_close,
            input.reason.as_deref(),
        )?;
        let ts = millis(now);
        let parent = tw.parent_thread_id.map(RoomId::new);
        let trimmed_reason = input
            .reason
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let outcome = match resolution {
            DoneResolution::Closed {
                to,
                closure_kind,
                event_kind,
            } => {
                let first_done = resolve_first_done_at(tw.first_done_at, to, ts);
                let preserved_done_at = tw.done_at.or(Some(ts));
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(to.as_str().to_owned()));
                active.status = Set(to
                    .legacy_status_for_dual_write(false, false)
                    .as_str()
                    .to_owned());
                active.closure_kind = Set(Some(closure_kind.as_str().to_owned()));
                active.first_done_at = Set(first_done);
                active.done_at = Set(preserved_done_at);
                active.today = Set(false);
                active.eta = Set(None);
                active.decision = Set(None);
                active.action = Set(None);
                active.decide_by = Set(None);
                active.updated = Set(ts);
                let updated = active.update(&txn).await?;
                if to == WorkStatus::Done {
                    let _ = Box::pin(
                        crate::release_builds::propagate_child_builds_to_parent_in_tx(
                            &txn,
                            input.thread_id,
                            ActorKind::System,
                            now,
                        ),
                    )
                    .await?;
                }
                let event = append_event_in_tx(
                    &txn,
                    &NewWorkEvent {
                        thread_id: input.thread_id,
                        kind: event_kind,
                        from_status: Some(from),
                        to_status: Some(to),
                        actor_kind: actor.kind,
                        actor_id: actor.id,
                        reason: trimmed_reason,
                        evidence_id: None,
                        payload_json: "{}".to_owned(),
                        idempotency_key: input.idempotency_key,
                        at: now,
                    },
                )
                .await?;
                ResolveDoneOutcome::Closed {
                    item: row_to_work_item(&updated, &rm)?,
                    closure_kind,
                    event,
                }
            }
            DoneResolution::DemotedToInReview {
                to,
                already_in_review,
                pending_check_ids,
                failed_check_ids,
                open_child_ids,
            } => {
                let has_decision_or_action = tw.decision.is_some()
                    || tw.action.as_deref().is_some_and(|s| !s.trim().is_empty());
                let has_pending_owner =
                    has_pending_owner_accepted_in_tx(&txn, input.thread_id).await?;
                let legacy_status =
                    dual_write_legacy_status(to, has_decision_or_action, has_pending_owner);
                let preserved_first_done = tw.first_done_at;
                let preserved_done_at = tw.done_at;
                let mut active = tw.into_active_model();
                active.work_status = Set(Some(to.as_str().to_owned()));
                active.status = Set(legacy_status.to_owned());
                active.first_done_at = Set(preserved_first_done);
                active.done_at = Set(preserved_done_at);
                active.closure_kind = Set(None);
                active.updated = Set(ts);
                let updated = active.update(&txn).await?;
                if !already_in_review {
                    let _ = append_event_in_tx(
                        &txn,
                        &NewWorkEvent {
                            thread_id: input.thread_id,
                            kind: WorkEventKind::StatusChanged,
                            from_status: Some(from),
                            to_status: Some(to),
                            actor_kind: actor.kind,
                            actor_id: actor.id,
                            reason: Some(trimmed_reason.unwrap_or_else(|| {
                                "Unmet required checks; moved to in review".to_owned()
                            })),
                            evidence_id: None,
                            payload_json: "{}".to_owned(),
                            idempotency_key: input.idempotency_key,
                            at: now,
                        },
                    )
                    .await?;
                }
                ResolveDoneOutcome::DemotedToInReview {
                    item: row_to_work_item(&updated, &rm)?,
                    already_in_review,
                    pending_check_ids,
                    failed_check_ids,
                    open_child_ids,
                }
            }
        };

        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        if let Some(parent_id) = parent {
            let _ = Box::pin(reconcile_parent_in_tx(&txn, parent_id, now, 0)).await?;
        }
        txn.commit().await?;
        Ok(outcome)
    }

    /// Reverts an unshipped `Done` work item back to `InReview`, preserving `first_done_at` and
    /// `done_at` and refusing once verified `InBuild` or `Deployed` evidence exists.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError::Refused`], [`WorkItemStoreError::NotFound`], or
    /// [`WorkItemStoreError::Db`].
    pub async fn revert_before_ship(
        &self,
        input: RevertBeforeShipInput,
        now: Timestamp,
    ) -> Result<RevertBeforeShipOutcome, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let (tw, rm) = load_work_item_row(&txn, input.thread_id).await?;
        let current = stage_from_row(&tw)?;
        let assignments = load_assignments_in_tx(&txn, input.thread_id).await?;
        let lead = assignments.iter().find(|a| a.role == AssignmentRole::Lead);
        let actor = actor_from_lead_check(&input.actor, lead);
        let is_shipped = has_verified_shipped_evidence_in_tx(&txn, input.thread_id).await?;
        let plan = plan_pre_ship_revert(current, is_shipped, &actor, input.reason.as_deref())?;
        let ts = millis(now);

        let mut reverted_evidence_id = None;
        if let Some(uri) = input
            .reverted_pr_uri
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(ev) = work_item_evidence::Entity::find()
                .filter(work_item_evidence::Column::ThreadId.eq(input.thread_id.get()))
                .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::Pr.as_str()))
                .filter(work_item_evidence::Column::ExternalUri.eq(uri))
                .one(&txn)
                .await?
        {
            let ev_id = ev.id;
            let ev_ext_id = ev.external_id.clone();
            let mut ev_active = ev.into_active_model();
            ev_active.state = Set(EvidenceState::Reverted.as_str().to_owned());
            ev_active.updated_at_ms = Set(ts);
            ev_active.update(&txn).await?;
            reverted_evidence_id = Some(ev_id);

            let pr_checks = work_item_check::Entity::find()
                .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
                .filter(work_item_check::Column::Kind.eq(CheckKind::PrMerged.as_str()))
                .all(&txn)
                .await?;
            for check in pr_checks {
                let matches = check.satisfied_by_evidence_id == Some(ev_id)
                    || (check.target_ref.is_some() && check.target_ref == ev_ext_id);
                if matches && check.status != CheckStatus::Waived.as_str() {
                    let mut c_active = check.into_active_model();
                    c_active.status = Set(CheckStatus::Failed.as_str().to_owned());
                    c_active.satisfied_by_evidence_id = Set(Some(ev_id));
                    c_active.satisfied_by_actor_kind = Set(Some(actor.kind.as_str().to_owned()));
                    c_active.satisfied_by_actor_id = Set(actor.id.clone());
                    c_active.satisfied_at_ms = Set(Some(ts));
                    c_active.updated_at_ms = Set(ts);
                    c_active.update(&txn).await?;
                }
            }
        }

        let parent = tw.parent_thread_id.map(RoomId::new);
        let has_decision_or_action =
            tw.decision.is_some() || tw.action.as_deref().is_some_and(|s| !s.trim().is_empty());
        let has_pending_owner = has_pending_owner_accepted_in_tx(&txn, input.thread_id).await?;
        let legacy_status =
            dual_write_legacy_status(plan.to, has_decision_or_action, has_pending_owner);
        let preserved_first_done = tw.first_done_at;
        let preserved_done_at = tw.done_at;
        let mut active = tw.into_active_model();
        active.work_status = Set(Some(plan.to.as_str().to_owned()));
        active.status = Set(legacy_status.to_owned());
        active.closure_kind = Set(None);
        active.first_done_at = Set(preserved_first_done);
        active.done_at = Set(preserved_done_at);
        active.updated = Set(ts);
        let updated = active.update(&txn).await?;

        let event = append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: plan.event_kind,
                from_status: Some(plan.from),
                to_status: Some(plan.to),
                actor_kind: actor.kind,
                actor_id: actor.id,
                reason: plan.reason,
                evidence_id: reverted_evidence_id,
                payload_json: "{}".to_owned(),
                idempotency_key: input.idempotency_key,
                at: now,
            },
        )
        .await?;

        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        if let Some(parent_id) = parent {
            let _ = reconcile_parent_in_tx(&txn, parent_id, now, 0).await?;
        }
        txn.commit().await?;
        Ok(RevertBeforeShipOutcome {
            item: row_to_work_item(&updated, &rm)?,
            event,
            reverted_evidence_id,
        })
    }

    /// Inserts or replaces a role assignment. Setting `role == Lead` atomically swaps the single
    /// lead, updates `thread_work.assignee_*`/`owner` in lockstep, bumps `fence_token`, withdraws
    /// open approvals bound to the previous fence, and adds an assigned agent to `scope_agents`.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "lead bijection swap, fence bump, approval withdrawal, event append, and sync run in one txn"
    )]
    pub async fn upsert_assignment(
        &self,
        input: UpsertAssignmentInput,
        now: Timestamp,
    ) -> Result<StoredWorkAssignment, WorkItemStoreError> {
        let domain = WorkAssignment {
            thread_id: input.thread_id.get(),
            principal_kind: input.principal_kind,
            agent_id: input.agent_id.as_ref().map(|a| a.as_str().to_owned()),
            role: input.role,
            display_name: None,
        };
        validate_assignment(&domain)?;

        let txn = begin_write(&self.conn).await?;
        let (tw, _rm) = load_work_item_row(&txn, input.thread_id).await?;
        if let Some(ref aid) = input.agent_id {
            let exists = configured_agent::Entity::find_by_id(aid.as_str())
                .one(&txn)
                .await?
                .is_some();
            if !exists {
                return Err(WorkItemStoreError::AgentNotFound(aid.as_str().to_owned()));
            }
        }

        let ts = millis(now);
        let stored = if input.role == AssignmentRole::Lead {
            let target_agent_str = input.agent_id.as_ref().map(|a| a.as_str().to_owned());
            if let Some(existing_lead) = work_item_assignment::Entity::find()
                .filter(work_item_assignment::Column::ThreadId.eq(input.thread_id.get()))
                .filter(work_item_assignment::Column::Role.eq(AssignmentRole::Lead.as_str()))
                .one(&txn)
                .await?
                && existing_lead.principal_kind == input.principal_kind.as_str()
                && existing_lead.agent_id == target_agent_str
                && tw.assignee_kind == input.principal_kind.as_str()
                && tw.assignee_agent_id == target_agent_str
            {
                let stored = row_to_assignment(existing_lead)?;
                txn.commit().await?;
                return Ok(stored);
            }
            let assignee = match input.agent_id {
                Some(ref aid) => ThreadAssignee::Agent(aid.clone()),
                None => ThreadAssignee::Human,
            };
            let old_fence = tw.fence_token;
            let new_fence = old_fence.saturating_add(1);
            let mut active = tw.into_active_model();
            crate::tasks::apply_assignee_to_active_model(&mut active, &assignee);
            active.fence_token = Set(new_fence);
            active.updated = Set(ts);
            active.update(&txn).await?;
            crate::rooms::ensure_room_thread_in_tx(
                &txn,
                input.thread_id,
                &assignee,
                new_fence,
                None,
                now,
            )
            .await?;

            withdraw_open_approvals_in_tx(&txn, input.thread_id, old_fence, now).await?;
            if let Some(ref aid) = input.agent_id {
                ensure_agent_in_scope_in_tx(&txn, input.thread_id, aid, now).await?;
            }
            sync_lead_assignment_in_tx(
                &txn,
                input.thread_id,
                &assignee,
                input.assigned_by.as_deref(),
                now,
            )
            .await?
            .ok_or_else(|| {
                WorkItemStoreError::Conflict("failed to persist lead assignment".to_owned())
            })?
        } else {
            let agent_str = input.agent_id.as_ref().map(|a| a.as_str().to_owned());
            let mut query = work_item_assignment::Entity::find()
                .filter(work_item_assignment::Column::ThreadId.eq(input.thread_id.get()))
                .filter(
                    work_item_assignment::Column::PrincipalKind.eq(input.principal_kind.as_str()),
                )
                .filter(work_item_assignment::Column::Role.eq(input.role.as_str()));
            query = match agent_str.as_deref() {
                Some(id) => query.filter(work_item_assignment::Column::AgentId.eq(id)),
                None => query.filter(work_item_assignment::Column::AgentId.is_null()),
            };
            let model = if let Some(existing) = query.one(&txn).await? {
                existing
            } else {
                work_item_assignment::ActiveModel {
                    thread_id: Set(input.thread_id.get()),
                    principal_kind: Set(input.principal_kind.as_str().to_owned()),
                    agent_id: Set(agent_str),
                    role: Set(input.role.as_str().to_owned()),
                    assigned_by: Set(input.assigned_by.clone()),
                    assigned_at_ms: Set(ts),
                    ..Default::default()
                }
                .insert(&txn)
                .await?
            };
            row_to_assignment(model)?
        };

        let actor_kind = match input.assigned_by.as_deref() {
            Some("owner" | "human") => ActorKind::Human,
            Some("system" | "migration") | None => ActorKind::System,
            Some(_) => ActorKind::Agent,
        };
        let payload = json!({
            "role": input.role.as_str(),
            "principalKind": input.principal_kind.as_str(),
            "agentId": input.agent_id.as_ref().map(opensecond_core::agents::AgentId::as_str),
        })
        .to_string();
        append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: WorkEventKind::AssigneeChanged,
                from_status: None,
                to_status: None,
                actor_kind,
                actor_id: input.assigned_by,
                reason: None,
                evidence_id: None,
                payload_json: payload,
                idempotency_key: None,
                at: now,
            },
        )
        .await?;
        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        txn.commit().await?;
        Ok(stored)
    }

    /// Removes a non-lead assignment row. Removing the current `lead` without replacement returns
    /// [`WorkItemStoreError::CannotRemoveLead`].
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    pub async fn remove_assignment(
        &self,
        assignment_id: i64,
        now: Timestamp,
    ) -> Result<(), WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = work_item_assignment::Entity::find_by_id(assignment_id)
            .one(&txn)
            .await?
            .ok_or(WorkItemStoreError::RecordNotFound {
                kind: "assignment",
                id: assignment_id,
            })?;
        let thread_id = RoomId::new(row.thread_id);
        if row.role == AssignmentRole::Lead.as_str() {
            return Err(WorkItemStoreError::CannotRemoveLead(thread_id));
        }
        work_item_assignment::Entity::delete_by_id(assignment_id)
            .exec(&txn)
            .await?;
        record_thread_sync_in_tx(&txn, thread_id, now).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Adds a Definition-of-Done check row to a work item (idempotent on `(thread_id, kind, COALESCE(target_ref, ''))`).
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    pub async fn add_check(
        &self,
        input: NewWorkCheck,
        now: Timestamp,
    ) -> Result<StoredWorkCheck, WorkItemStoreError> {
        let label = input.label.trim();
        if label.is_empty() {
            return Err(WorkItemStoreError::InvalidInput(
                "check label must not be empty".to_owned(),
            ));
        }
        let target_ref = input
            .target_ref
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let txn = begin_write(&self.conn).await?;
        let _ = load_work_item_row(&txn, input.thread_id).await?;
        let mut query = work_item_check::Entity::find()
            .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
            .filter(work_item_check::Column::Kind.eq(input.kind.as_str()));
        query = match target_ref.as_deref() {
            Some(tr) => query.filter(work_item_check::Column::TargetRef.eq(tr)),
            None => query.filter(work_item_check::Column::TargetRef.is_null()),
        };

        let ts = millis(now);
        let model = if let Some(existing) = query.one(&txn).await? {
            let effective_required = existing.required || input.required;
            let mut active = existing.into_active_model();
            active.label = Set(label.to_owned());
            active.required = Set(effective_required);
            active.updated_at_ms = Set(ts);
            active.update(&txn).await?
        } else {
            work_item_check::ActiveModel {
                thread_id: Set(input.thread_id.get()),
                kind: Set(input.kind.as_str().to_owned()),
                label: Set(label.to_owned()),
                target_ref: Set(target_ref),
                required: Set(input.required),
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
            .insert(&txn)
            .await?
        };
        let evidence = load_evidence_in_tx(&txn, input.thread_id).await?;
        let trust_map = evidence.iter().map(|e| (e.id, e.trust_level)).collect();
        let stored = row_to_check(model, &trust_map)?;
        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        txn.commit().await?;
        Ok(stored)
    }

    /// Updates a check row while enforcing waiver and direct-pass trust guards, then attempts
    /// verified auto-close if `DoD` became satisfied.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "check validation, update, event append, DoD auto-close, and sync run in one txn"
    )]
    pub async fn update_check(
        &self,
        check_id: i64,
        patch: UpdateWorkCheck,
        actor: &WorkActor,
        now: Timestamp,
    ) -> Result<StoredWorkCheck, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = work_item_check::Entity::find_by_id(check_id)
            .one(&txn)
            .await?
            .ok_or(WorkItemStoreError::RecordNotFound {
                kind: "check",
                id: check_id,
            })?;
        let thread_id = RoomId::new(row.thread_id);
        let assignments = load_assignments_in_tx(&txn, thread_id).await?;
        let lead = assignments.iter().find(|a| a.role == AssignmentRole::Lead);
        let eff_actor = actor_from_lead_check(actor, lead);
        let evidence_list = load_evidence_in_tx(&txn, thread_id).await?;
        if let Some(eid) = patch.evidence_id
            && !evidence_list.iter().any(|e| e.id == eid)
        {
            return Err(WorkItemStoreError::RecordNotFound {
                kind: "evidence",
                id: eid,
            });
        }
        let trust_map = evidence_list
            .iter()
            .map(|e| (e.id, e.trust_level))
            .collect();
        let current = row_to_check(row.clone(), &trust_map)?;
        let ts = millis(now);

        let mut active = row.into_active_model();
        let mut event_kind = WorkEventKind::CheckUpdated;
        let mut event_reason = None;
        let mut event_evidence_id = None;

        if let Some(required) = patch.required {
            if !eff_actor.is_verified_human_owner() {
                return Err(WorkRefusal::OwnerRequired.into());
            }
            active.required = Set(required);
        }

        if let Some(next_status) = patch.status {
            match next_status {
                CheckStatus::Waived => {
                    let reason = validate_check_waive(&eff_actor, patch.waive_reason.as_deref())?;
                    active.status = Set(CheckStatus::Waived.as_str().to_owned());
                    active.satisfied_by_actor_kind = Set(Some(eff_actor.kind.as_str().to_owned()));
                    active.satisfied_by_actor_id = Set(eff_actor.id.clone());
                    active.satisfied_at_ms = Set(Some(ts));
                    active.waive_reason = Set(Some(reason.clone()));
                    event_kind = WorkEventKind::CheckWaived;
                    event_reason = Some(reason);
                }
                CheckStatus::Passed => {
                    let linked = match patch.evidence_id {
                        Some(eid) => evidence_list
                            .iter()
                            .find(|e| e.id == eid)
                            .map(super::types::StoredWorkEvidence::as_domain),
                        None => None,
                    };
                    let _ = validate_direct_check_pass(
                        &eff_actor,
                        &current.as_domain(),
                        linked.as_ref(),
                    )?;
                    active.status = Set(CheckStatus::Passed.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(patch.evidence_id);
                    active.satisfied_by_actor_kind = Set(Some(eff_actor.kind.as_str().to_owned()));
                    active.satisfied_by_actor_id = Set(eff_actor.id.clone());
                    active.satisfied_at_ms = Set(Some(ts));
                    active.waive_reason = Set(None);
                    event_evidence_id = patch.evidence_id;
                }
                CheckStatus::Pending | CheckStatus::Failed => {
                    let needs_owner = current.kind == CheckKind::OwnerAccepted
                        || current.status == CheckStatus::Waived
                        || (current.required && current.status == CheckStatus::Passed);
                    if needs_owner {
                        if !eff_actor.is_verified_human_owner() {
                            return Err(WorkRefusal::OwnerRequired.into());
                        }
                    } else if !eff_actor.can_manual_close() {
                        return Err(WorkRefusal::LeadOrOwnerRequired.into());
                    }
                    active.status = Set(next_status.as_str().to_owned());
                    active.satisfied_by_evidence_id = Set(patch.evidence_id);
                    active.satisfied_by_actor_kind = Set(Some(eff_actor.kind.as_str().to_owned()));
                    active.satisfied_by_actor_id = Set(eff_actor.id.clone());
                    active.satisfied_at_ms = Set(None);
                    active.waive_reason = Set(None);
                    event_evidence_id = patch.evidence_id;
                }
            }
        }
        active.updated_at_ms = Set(ts);
        let updated = active.update(&txn).await?;

        append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id,
                kind: event_kind,
                from_status: None,
                to_status: None,
                actor_kind: eff_actor.kind,
                actor_id: eff_actor.id.clone(),
                reason: event_reason,
                evidence_id: event_evidence_id,
                payload_json: json!({
                    "checkId": check_id,
                    "kind": current.kind.as_str(),
                    "status": updated.status,
                })
                .to_string(),
                idempotency_key: None,
                at: now,
            },
        )
        .await?;

        let _ = try_auto_close_after_check_change_in_tx(&txn, thread_id, &eff_actor, now).await?;
        record_thread_sync_in_tx(&txn, thread_id, now).await?;
        let stored = row_to_check(updated, &trust_map)?;
        txn.commit().await?;
        Ok(stored)
    }

    /// Deletes a check row (required checks require a verified human owner; optional checks
    /// require lead or human owner).
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    pub async fn delete_check(
        &self,
        check_id: i64,
        actor: &WorkActor,
        now: Timestamp,
    ) -> Result<(), WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = work_item_check::Entity::find_by_id(check_id)
            .one(&txn)
            .await?
            .ok_or(WorkItemStoreError::RecordNotFound {
                kind: "check",
                id: check_id,
            })?;
        let thread_id = RoomId::new(row.thread_id);
        let assignments = load_assignments_in_tx(&txn, thread_id).await?;
        let lead = assignments.iter().find(|a| a.role == AssignmentRole::Lead);
        let eff_actor = actor_from_lead_check(actor, lead);
        if row.required {
            if !eff_actor.is_verified_human_owner() {
                return Err(WorkRefusal::OwnerRequired.into());
            }
        } else if !eff_actor.can_manual_close() {
            return Err(WorkRefusal::LeadOrOwnerRequired.into());
        }
        work_item_check::Entity::delete_by_id(check_id)
            .exec(&txn)
            .await?;
        let _ = try_auto_close_after_check_change_in_tx(&txn, thread_id, &eff_actor, now).await?;
        record_thread_sync_in_tx(&txn, thread_id, now).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Records verified human-owner acceptance in one transaction: inserts `VerifiedHuman`
    /// `approval` evidence, satisfies (or creates and satisfies) the `owner_accepted` check,
    /// appends `owner_accepted`, and advances to `Done` if `DoD` is now satisfied.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "human approval evidence, check satisfaction, event append, and auto-close run in one txn"
    )]
    pub async fn owner_accept(
        &self,
        input: OwnerAcceptInput,
        now: Timestamp,
    ) -> Result<OwnerAcceptOutcome, WorkItemStoreError> {
        validate_owner_accept(&input.actor)?;
        let txn = begin_write(&self.conn).await?;
        let _ = load_work_item_row(&txn, input.thread_id).await?;
        let ts = millis(now);
        let actor_id = input.actor.id.clone().unwrap_or_else(|| "owner".to_owned());
        let note = input
            .note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let external_uri = format!(
            "opensecond://threads/{}/owner-acceptance",
            input.thread_id.get()
        );

        let ev_model = if let Some(existing) = work_item_evidence::Entity::find()
            .filter(work_item_evidence::Column::ThreadId.eq(input.thread_id.get()))
            .filter(work_item_evidence::Column::Kind.eq(EvidenceKind::Approval.as_str()))
            .filter(work_item_evidence::Column::ExternalUri.eq(&external_uri))
            .one(&txn)
            .await?
        {
            let mut active = existing.into_active_model();
            active.state = Set(EvidenceState::Passed.as_str().to_owned());
            active.trust_level = Set(EvidenceTrustLevel::VerifiedHuman.as_str().to_owned());
            active.source_plugin = Set("kernel".to_owned());
            active.payload_json = Set(json!({ "actorId": actor_id, "note": note }).to_string());
            active.observed_at_ms = Set(ts);
            active.updated_at_ms = Set(ts);
            active.update(&txn).await?
        } else {
            work_item_evidence::ActiveModel {
                thread_id: Set(input.thread_id.get()),
                kind: Set(EvidenceKind::Approval.as_str().to_owned()),
                external_uri: Set(external_uri),
                external_id: Set(None),
                commit_sha: Set(None),
                state: Set(EvidenceState::Passed.as_str().to_owned()),
                trust_level: Set(EvidenceTrustLevel::VerifiedHuman.as_str().to_owned()),
                source_plugin: Set("kernel".to_owned()),
                payload_json: Set(json!({ "actorId": actor_id, "note": note }).to_string()),
                observed_at_ms: Set(ts),
                updated_at_ms: Set(ts),
                ..Default::default()
            }
            .insert(&txn)
            .await?
        };
        let evidence = row_to_evidence(ev_model)?;

        let check_model = if let Some(existing) = work_item_check::Entity::find()
            .filter(work_item_check::Column::ThreadId.eq(input.thread_id.get()))
            .filter(work_item_check::Column::Kind.eq(CheckKind::OwnerAccepted.as_str()))
            .filter(work_item_check::Column::TargetRef.is_null())
            .one(&txn)
            .await?
        {
            let mut active = existing.into_active_model();
            active.status = Set(CheckStatus::Passed.as_str().to_owned());
            active.satisfied_by_evidence_id = Set(Some(evidence.id));
            active.satisfied_by_actor_kind = Set(Some(ActorKind::Human.as_str().to_owned()));
            active.satisfied_by_actor_id = Set(Some(actor_id.clone()));
            active.satisfied_at_ms = Set(Some(ts));
            active.waive_reason = Set(None);
            active.updated_at_ms = Set(ts);
            active.update(&txn).await?
        } else {
            work_item_check::ActiveModel {
                thread_id: Set(input.thread_id.get()),
                kind: Set(CheckKind::OwnerAccepted.as_str().to_owned()),
                label: Set("Owner accepted".to_owned()),
                target_ref: Set(None),
                required: Set(true),
                status: Set(CheckStatus::Passed.as_str().to_owned()),
                satisfied_by_evidence_id: Set(Some(evidence.id)),
                satisfied_by_actor_kind: Set(Some(ActorKind::Human.as_str().to_owned())),
                satisfied_by_actor_id: Set(Some(actor_id.clone())),
                satisfied_at_ms: Set(Some(ts)),
                waive_reason: Set(None),
                created_at_ms: Set(ts),
                updated_at_ms: Set(ts),
                ..Default::default()
            }
            .insert(&txn)
            .await?
        };
        let trust_map = [(evidence.id, evidence.trust_level)].into_iter().collect();
        let check = row_to_check(check_model, &trust_map)?;

        let event = append_event_in_tx(
            &txn,
            &NewWorkEvent {
                thread_id: input.thread_id,
                kind: WorkEventKind::OwnerAccepted,
                from_status: None,
                to_status: None,
                actor_kind: ActorKind::Human,
                actor_id: Some(actor_id),
                reason: note,
                evidence_id: Some(evidence.id),
                payload_json: "{}".to_owned(),
                idempotency_key: None,
                at: now,
            },
        )
        .await?;

        let _ = try_auto_close_after_check_change_in_tx(&txn, input.thread_id, &input.actor, now)
            .await?;
        let (tw, rm) = load_work_item_row(&txn, input.thread_id).await?;
        let item = row_to_work_item(&tw, &rm)?;
        record_thread_sync_in_tx(&txn, input.thread_id, now).await?;
        txn.commit().await?;
        Ok(OwnerAcceptOutcome {
            evidence,
            check,
            item,
            event,
        })
    }

    /// Inserts a directed relation edge after validating endpoints exist and that `blocks` /
    /// `depends_on` edges stay symmetrically acyclic. `regression_of` appends `regression_linked`
    /// events on both endpoints without modifying the target's `Done` stage.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    #[expect(
        clippy::too_many_lines,
        reason = "acyclicity check, edge upsert, dual regression events, and sync run in one txn"
    )]
    pub async fn add_relation(
        &self,
        input: AddRelationInput,
        now: Timestamp,
    ) -> Result<StoredWorkRelation, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let _ = load_work_item_row(&txn, input.from_thread_id).await?;
        let _ = load_work_item_row(&txn, input.to_thread_id).await?;

        if input.from_thread_id == input.to_thread_id {
            return Err(WorkRefusal::SelfRelation {
                thread_id: input.from_thread_id.get(),
            }
            .into());
        }

        if input.kind.requires_acyclicity() {
            let existing_rows = work_item_relation::Entity::find()
                .filter(work_item_relation::Column::Kind.is_in([
                    RelationKind::Blocks.as_str(),
                    RelationKind::DependsOn.as_str(),
                ]))
                .all(&txn)
                .await?;
            let mut edges = Vec::with_capacity(existing_rows.len());
            for row in existing_rows {
                edges.push(RelationEdge {
                    from_thread_id: row.from_thread_id,
                    to_thread_id: row.to_thread_id,
                    kind: parse_relation_kind(&row.kind)?,
                });
            }
            validate_relation_acyclic(
                &edges,
                input.from_thread_id.get(),
                input.to_thread_id.get(),
                input.kind,
            )?;
        }

        let note = input
            .note
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let ts = millis(now);
        let model = if let Some(existing) = work_item_relation::Entity::find()
            .filter(work_item_relation::Column::FromThreadId.eq(input.from_thread_id.get()))
            .filter(work_item_relation::Column::ToThreadId.eq(input.to_thread_id.get()))
            .filter(work_item_relation::Column::Kind.eq(input.kind.as_str()))
            .one(&txn)
            .await?
        {
            let mut active = existing.into_active_model();
            active.note = Set(note.clone());
            active.update(&txn).await?
        } else {
            let inserted = work_item_relation::ActiveModel {
                from_thread_id: Set(input.from_thread_id.get()),
                to_thread_id: Set(input.to_thread_id.get()),
                kind: Set(input.kind.as_str().to_owned()),
                note: Set(note.clone()),
                created_by: Set(input.created_by.clone()),
                created_at_ms: Set(ts),
                ..Default::default()
            }
            .insert(&txn)
            .await?;
            if input.kind == RelationKind::RegressionOf {
                let payload = json!({
                    "fromThreadId": input.from_thread_id.get(),
                    "toThreadId": input.to_thread_id.get(),
                    "relationId": inserted.id,
                })
                .to_string();
                for tid in [input.from_thread_id, input.to_thread_id] {
                    append_event_in_tx(
                        &txn,
                        &NewWorkEvent {
                            thread_id: tid,
                            kind: WorkEventKind::RegressionLinked,
                            from_status: None,
                            to_status: None,
                            actor_kind: input.actor_kind,
                            actor_id: input.actor_id.clone(),
                            reason: note.clone(),
                            evidence_id: None,
                            payload_json: payload.clone(),
                            idempotency_key: Some(format!(
                                "regression_linked:{}:{}",
                                inserted.id,
                                tid.get()
                            )),
                            at: now,
                        },
                    )
                    .await?;
                }
            }
            inserted
        };

        record_thread_sync_in_tx(&txn, input.from_thread_id, now).await?;
        record_thread_sync_in_tx(&txn, input.to_thread_id, now).await?;
        let stored = row_to_relation(model)?;
        txn.commit().await?;
        Ok(stored)
    }

    /// Removes a relation edge and publishes sync updates for both endpoint threads.
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    pub async fn remove_relation(
        &self,
        relation_id: i64,
        now: Timestamp,
    ) -> Result<(), WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let row = work_item_relation::Entity::find_by_id(relation_id)
            .one(&txn)
            .await?
            .ok_or(WorkItemStoreError::RecordNotFound {
                kind: "relation",
                id: relation_id,
            })?;
        let from_id = RoomId::new(row.from_thread_id);
        let to_id = RoomId::new(row.to_thread_id);
        work_item_relation::Entity::delete_by_id(relation_id)
            .exec(&txn)
            .await?;
        record_thread_sync_in_tx(&txn, from_id, now).await?;
        record_thread_sync_in_tx(&txn, to_id, now).await?;
        txn.commit().await?;
        Ok(())
    }

    /// Appends one immutable event to `work_item_events` (deduplicated by `idempotency_key`).
    ///
    /// # Errors
    ///
    /// [`WorkItemStoreError`].
    pub async fn append_event(
        &self,
        event: NewWorkEvent,
    ) -> Result<Option<StoredWorkEvent>, WorkItemStoreError> {
        let txn = begin_write(&self.conn).await?;
        let _ = load_work_item_row(&txn, event.thread_id).await?;
        let stored = append_event_in_tx(&txn, &event).await?;
        txn.commit().await?;
        Ok(stored)
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use opensecond_core::task::{Owner, Who};
    use sea_orm::sea_query::Expr;
    use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};

    use super::*;
    use crate::{Database, DatabaseUrl, NewTask};

    #[tokio::test]
    async fn revert_before_ship_preserves_waiting_when_open_action_present() {
        let dir = tempfile::tempdir().unwrap();
        let url = DatabaseUrl::from_path(&dir.path().join("test.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let wi = db.work_items();
        let owner = WorkActor::human_owner("owner-1");
        let now = Timestamp::from_second(1_700_000_000).unwrap();

        let (_, room) = db
            .tasks()
            .create_with_thread(
                NewTask {
                    title: "Waiting revert".to_owned(),
                    owner: Some(Owner::Assistant),
                    ..NewTask::default()
                },
                Who::Assistant,
                now,
            )
            .await
            .unwrap();
        let thread_id = room.unwrap().id;
        wi.transition_stage(
            TransitionStageInput {
                thread_id,
                to: WorkStatus::Done,
                actor: owner.clone(),
                reason: None,
                manual_close: true,
                idempotency_key: None,
            },
            now,
        )
        .await
        .unwrap();

        thread_work::Entity::update_many()
            .col_expr(
                thread_work::Column::Action,
                Expr::value(Some("Confirm follow-up".to_owned())),
            )
            .filter(thread_work::Column::RoomId.eq(thread_id.get()))
            .exec(&wi.conn)
            .await
            .unwrap();

        let reverted = wi
            .revert_before_ship(
                RevertBeforeShipInput {
                    thread_id,
                    actor: owner,
                    reason: Some("reopen".to_owned()),
                    reverted_pr_uri: None,
                    idempotency_key: None,
                },
                now,
            )
            .await
            .unwrap();
        assert_eq!(reverted.item.stage, WorkStatus::InReview);
        assert_eq!(reverted.item.legacy_status, "waiting");
    }
}
