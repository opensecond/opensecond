// License: PolyForm-Noncommercial-1.0.0

//! Internal mapping, hydration, sync-change, and transactional invariant helpers for
//! [`super::WorkItemStore`].

use std::collections::{HashMap, HashSet};

use jiff::Timestamp;
use opensecond_core::agents::AgentId;
use opensecond_core::sync::{SyncEntityKind, SyncOp};
use opensecond_core::task::wire::KEY_PREFIX;
use opensecond_core::task::{Status as LegacyStatus, ThreadAssignee};
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, BuildEvidenceInfo, CheckKind, CheckStatus, CiSuiteEvidenceInfo,
    ClosureKind, DeriveFlagsInput, EvidenceDetail, EvidenceKind, EvidenceState, EvidenceTrustLevel,
    PrEvidenceInfo, PrincipalKind, RelationDirection, RelationEdge, RelationKind, RelationTarget,
    StatusLineInput, WorkActor, WorkCheck, WorkEventKind, WorkKind, WorkStatus,
    compose_status_line, derive_flags, sort_finish_line_children_with_relations, summarize_proof,
};
use opensecond_core::{RoomId, SpaceId};
use sea_orm::sea_query::Expr;
use sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, ConnectionTrait, EntityTrait,
    PaginatorTrait, QueryFilter, QueryOrder, QuerySelect,
};

use super::types::{
    NewWorkEvent, StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkEvidence,
    StoredWorkItem, StoredWorkRelation, WorkItemChildSnapshot, WorkItemStoreError,
};
use crate::DbError;
use crate::entity::{
    approval_request, connection_outage, dependency_link, plan_step, room, scope_agent,
    thread_work, work_item_assignment, work_item_check, work_item_event, work_item_evidence,
    work_item_relation,
};
use crate::sync_changes::{NewSyncChange, SyncChangeStore, room_space_in_tx};
use crate::time::{instant, millis};

pub(super) fn format_key(task_id: i64) -> String {
    format!("{KEY_PREFIX}{task_id}")
}

pub(super) fn parse_work_status(raw: &str) -> Result<WorkStatus, DbError> {
    WorkStatus::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "thread_work.work_status",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_work_kind(raw: &str) -> Result<WorkKind, DbError> {
    WorkKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "thread_work.work_kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_closure_kind(raw: &str) -> Result<ClosureKind, DbError> {
    ClosureKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "thread_work.closure_kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_principal_kind(
    raw: &str,
    column: &'static str,
) -> Result<PrincipalKind, DbError> {
    PrincipalKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column,
        value: raw.to_owned(),
    })
}

pub(super) fn parse_role(raw: &str) -> Result<AssignmentRole, DbError> {
    AssignmentRole::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_assignments.role",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_check_kind(raw: &str) -> Result<CheckKind, DbError> {
    CheckKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_checks.kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_check_status(raw: &str) -> Result<CheckStatus, DbError> {
    CheckStatus::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_checks.status",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_evidence_kind(raw: &str) -> Result<EvidenceKind, DbError> {
    EvidenceKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_evidence.kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_evidence_state(raw: &str) -> Result<EvidenceState, DbError> {
    EvidenceState::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_evidence.state",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_trust_level(raw: &str) -> Result<EvidenceTrustLevel, DbError> {
    EvidenceTrustLevel::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_evidence.trust_level",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_relation_kind(raw: &str) -> Result<RelationKind, DbError> {
    RelationKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_relations.kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_event_kind(raw: &str) -> Result<WorkEventKind, DbError> {
    WorkEventKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column: "work_item_events.kind",
        value: raw.to_owned(),
    })
}

pub(super) fn parse_actor_kind(raw: &str, column: &'static str) -> Result<ActorKind, DbError> {
    ActorKind::parse(raw).ok_or_else(|| DbError::CorruptValue {
        column,
        value: raw.to_owned(),
    })
}

pub(super) fn parse_agent_id(raw: &str, column: &'static str) -> Result<AgentId, DbError> {
    AgentId::parse(raw).map_err(|_| DbError::CorruptValue {
        column,
        value: raw.to_owned(),
    })
}

pub(super) fn evidence_detail_from_json(kind: EvidenceKind, payload_json: &str) -> EvidenceDetail {
    if payload_json.trim().is_empty() || payload_json.trim() == "{}" {
        return EvidenceDetail::None;
    }
    match kind {
        EvidenceKind::Pr => serde_json::from_str::<PrEvidenceInfo>(payload_json)
            .map_or(EvidenceDetail::None, EvidenceDetail::Pr),
        EvidenceKind::CiSuite => serde_json::from_str::<CiSuiteEvidenceInfo>(payload_json)
            .map_or(EvidenceDetail::None, EvidenceDetail::CiSuite),
        EvidenceKind::InBuild | EvidenceKind::Deployed => {
            serde_json::from_str::<BuildEvidenceInfo>(payload_json)
                .map_or(EvidenceDetail::None, EvidenceDetail::Build)
        }
        EvidenceKind::Commit | EvidenceKind::Approval | EvidenceKind::Artifact => {
            EvidenceDetail::None
        }
    }
}

pub(super) fn parse_pr_target_ref(raw: &str) -> Option<(String, u64)> {
    opensecond_core::work_item::parse_pr_target_ref(raw)
}

pub(super) fn stage_from_row(tw: &thread_work::Model) -> Result<WorkStatus, DbError> {
    if let Some(raw) = tw.work_status.as_deref() {
        return parse_work_status(raw);
    }
    let legacy = LegacyStatus::parse(&tw.status).unwrap_or(LegacyStatus::Todo);
    Ok(WorkStatus::from_legacy_status(legacy, false))
}

pub(super) fn row_to_work_item(
    tw: &thread_work::Model,
    rm: &room::Model,
) -> Result<StoredWorkItem, DbError> {
    let stage = stage_from_row(tw)?;
    let work_kind = parse_work_kind(&tw.work_kind)?;
    let closure_kind = tw
        .closure_kind
        .as_deref()
        .map(parse_closure_kind)
        .transpose()?;
    let assignee_kind = parse_principal_kind(&tw.assignee_kind, "thread_work.assignee_kind")?;
    let assignee_agent_id = tw
        .assignee_agent_id
        .as_deref()
        .map(|s| parse_agent_id(s, "thread_work.assignee_agent_id"))
        .transpose()?;
    let has_open_decision_or_action =
        tw.decision.is_some() || tw.action.as_deref().is_some_and(|s| !s.trim().is_empty());
    Ok(StoredWorkItem {
        thread_id: RoomId::new(tw.room_id),
        task_id: tw.task_id,
        key: format_key(tw.task_id),
        space_id: SpaceId::new(rm.space_id),
        title: rm.name.clone(),
        work_kind,
        stage,
        legacy_status: tw.status.clone(),
        parent_thread_id: tw.parent_thread_id.map(RoomId::new),
        child_required: tw.child_required,
        closure_kind,
        first_done_at: tw.first_done_at.map(instant).transpose()?,
        done_at: tw.done_at.map(instant).transpose()?,
        updated_at: instant(tw.updated)?,
        created_at: instant(rm.created_at)?,
        assignee_kind,
        assignee_agent_id,
        has_open_decision_or_action,
    })
}

pub(super) fn row_to_assignment(
    row: work_item_assignment::Model,
) -> Result<StoredWorkAssignment, DbError> {
    let principal_kind =
        parse_principal_kind(&row.principal_kind, "work_item_assignments.principal_kind")?;
    let agent_id = row
        .agent_id
        .as_deref()
        .map(|s| parse_agent_id(s, "work_item_assignments.agent_id"))
        .transpose()?;
    let role = parse_role(&row.role)?;
    Ok(StoredWorkAssignment {
        id: row.id,
        thread_id: RoomId::new(row.thread_id),
        principal_kind,
        agent_id,
        role,
        assigned_by: row.assigned_by,
        assigned_at: instant(row.assigned_at_ms)?,
    })
}

pub(super) fn row_to_evidence(
    row: work_item_evidence::Model,
) -> Result<StoredWorkEvidence, DbError> {
    let kind = parse_evidence_kind(&row.kind)?;
    let state = parse_evidence_state(&row.state)?;
    let trust_level = parse_trust_level(&row.trust_level)?;
    let detail = evidence_detail_from_json(kind, &row.payload_json);
    Ok(StoredWorkEvidence {
        id: row.id,
        thread_id: RoomId::new(row.thread_id),
        kind,
        external_uri: row.external_uri,
        external_id: row.external_id,
        commit_sha: row.commit_sha,
        state,
        trust_level,
        source_plugin: row.source_plugin,
        payload_json: row.payload_json,
        detail,
        observed_at: instant(row.observed_at_ms)?,
        updated_at: instant(row.updated_at_ms)?,
    })
}

pub(super) fn row_to_check(
    row: work_item_check::Model,
    trust_map: &HashMap<i64, EvidenceTrustLevel>,
) -> Result<StoredWorkCheck, DbError> {
    let kind = parse_check_kind(&row.kind)?;
    let status = parse_check_status(&row.status)?;
    let satisfied_by_actor_kind = row
        .satisfied_by_actor_kind
        .as_deref()
        .map(|s| parse_actor_kind(s, "work_item_checks.satisfied_by_actor_kind"))
        .transpose()?;
    let satisfied_trust_level = row
        .satisfied_by_evidence_id
        .and_then(|id| trust_map.get(&id).copied());
    Ok(StoredWorkCheck {
        id: row.id,
        thread_id: RoomId::new(row.thread_id),
        kind,
        label: row.label,
        target_ref: row.target_ref,
        required: row.required,
        status,
        satisfied_by_evidence_id: row.satisfied_by_evidence_id,
        satisfied_trust_level,
        satisfied_by_actor_kind,
        satisfied_by_actor_id: row.satisfied_by_actor_id,
        satisfied_at: row.satisfied_at_ms.map(instant).transpose()?,
        waive_reason: row.waive_reason,
        created_at: instant(row.created_at_ms)?,
        updated_at: instant(row.updated_at_ms)?,
    })
}

pub(super) fn row_to_relation(
    row: work_item_relation::Model,
) -> Result<StoredWorkRelation, DbError> {
    let kind = parse_relation_kind(&row.kind)?;
    Ok(StoredWorkRelation {
        id: row.id,
        from_thread_id: RoomId::new(row.from_thread_id),
        to_thread_id: RoomId::new(row.to_thread_id),
        kind,
        note: row.note,
        created_by: row.created_by,
        created_at: instant(row.created_at_ms)?,
    })
}

pub(super) fn row_to_event(row: work_item_event::Model) -> Result<StoredWorkEvent, DbError> {
    let kind = parse_event_kind(&row.kind)?;
    let from_status = row
        .from_status
        .as_deref()
        .map(parse_work_status)
        .transpose()?;
    let to_status = row
        .to_status
        .as_deref()
        .map(parse_work_status)
        .transpose()?;
    let actor_kind = parse_actor_kind(&row.actor_kind, "work_item_events.actor_kind")?;
    Ok(StoredWorkEvent {
        id: row.id,
        thread_id: RoomId::new(row.thread_id),
        kind,
        from_status,
        to_status,
        actor_kind,
        actor_id: row.actor_id,
        reason: row.reason,
        evidence_id: row.evidence_id,
        payload_json: row.payload_json,
        idempotency_key: row.idempotency_key,
        at: instant(row.at_ms)?,
    })
}

pub(crate) async fn record_thread_sync_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    now: Timestamp,
) -> Result<(), DbError> {
    let space_id = room_space_in_tx(conn, thread_id).await?;
    let _ = SyncChangeStore::record_in_tx(
        conn,
        &NewSyncChange::new(
            SyncEntityKind::Thread,
            thread_id.get().to_string(),
            Some(thread_id),
            space_id,
            SyncOp::Upsert,
            now,
        ),
    )
    .await?;
    Ok(())
}

/// Synchronizes the single `lead` row in `work_item_assignments` to match `assignee` inside an
/// open write transaction (used by both [`super::WorkItemStore`] and legacy stores).
pub(crate) async fn sync_lead_assignment_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    assignee: &ThreadAssignee,
    assigned_by: Option<&str>,
    now: Timestamp,
) -> Result<Option<StoredWorkAssignment>, DbError> {
    let (principal_kind, agent_id) = match assignee {
        ThreadAssignee::Human => (PrincipalKind::Human, None),
        ThreadAssignee::Agent(id) => (PrincipalKind::Agent, Some(id.as_str().to_owned())),
    };
    let existing = work_item_assignment::Entity::find()
        .filter(work_item_assignment::Column::ThreadId.eq(thread_id.get()))
        .filter(work_item_assignment::Column::Role.eq(AssignmentRole::Lead.as_str()))
        .one(conn)
        .await?;

    let ts = millis(now);
    let model = if let Some(prev) = existing {
        if prev.principal_kind == principal_kind.as_str() && prev.agent_id == agent_id {
            return Ok(Some(row_to_assignment(prev)?));
        }
        work_item_assignment::Entity::delete_by_id(prev.id)
            .exec(conn)
            .await?;
        work_item_assignment::ActiveModel {
            thread_id: Set(thread_id.get()),
            principal_kind: Set(principal_kind.as_str().to_owned()),
            agent_id: Set(agent_id),
            role: Set(AssignmentRole::Lead.as_str().to_owned()),
            assigned_by: Set(assigned_by.map(str::to_owned)),
            assigned_at_ms: Set(ts),
            ..Default::default()
        }
        .insert(conn)
        .await?
    } else {
        work_item_assignment::ActiveModel {
            thread_id: Set(thread_id.get()),
            principal_kind: Set(principal_kind.as_str().to_owned()),
            agent_id: Set(agent_id),
            role: Set(AssignmentRole::Lead.as_str().to_owned()),
            assigned_by: Set(assigned_by.map(str::to_owned)),
            assigned_at_ms: Set(ts),
            ..Default::default()
        }
        .insert(conn)
        .await?
    };
    Ok(Some(row_to_assignment(model)?))
}

/// Appends one immutable audit event inside an open transaction, returning `Ok(None)` when
/// `idempotency_key` already exists.
pub(crate) async fn append_event_in_tx(
    conn: &impl ConnectionTrait,
    event: &NewWorkEvent,
) -> Result<Option<StoredWorkEvent>, DbError> {
    if let Some(key) = event.idempotency_key.as_deref()
        && work_item_event::Entity::find()
            .filter(work_item_event::Column::IdempotencyKey.eq(key))
            .one(conn)
            .await?
            .is_some()
    {
        return Ok(None);
    }
    let payload_json = if event.payload_json.trim().is_empty() {
        "{}".to_owned()
    } else {
        event.payload_json.clone()
    };
    let model = work_item_event::ActiveModel {
        thread_id: Set(event.thread_id.get()),
        kind: Set(event.kind.as_str().to_owned()),
        from_status: Set(event.from_status.map(|s| s.as_str().to_owned())),
        to_status: Set(event.to_status.map(|s| s.as_str().to_owned())),
        actor_kind: Set(event.actor_kind.as_str().to_owned()),
        actor_id: Set(event.actor_id.clone()),
        reason: Set(event.reason.clone()),
        evidence_id: Set(event.evidence_id),
        payload_json: Set(payload_json),
        idempotency_key: Set(event.idempotency_key.clone()),
        at_ms: Set(millis(event.at)),
        ..Default::default()
    }
    .insert(conn)
    .await?;
    Ok(Some(row_to_event(model)?))
}

pub(super) async fn load_work_item_row(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<(thread_work::Model, room::Model), WorkItemStoreError> {
    let tw = thread_work::Entity::find_by_id(thread_id.get())
        .one(conn)
        .await?
        .ok_or(WorkItemStoreError::NotFound(thread_id))?;
    let rm = room::Entity::find_by_id(thread_id.get())
        .one(conn)
        .await?
        .ok_or(WorkItemStoreError::NotFound(thread_id))?;
    Ok((tw, rm))
}

pub(super) async fn load_evidence_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Vec<StoredWorkEvidence>, DbError> {
    let rows = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::ThreadId.eq(thread_id.get()))
        .order_by_asc(work_item_evidence::Column::Id)
        .all(conn)
        .await?;
    rows.into_iter().map(row_to_evidence).collect()
}

pub(super) async fn load_checks_with_trust_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    evidence: &[StoredWorkEvidence],
) -> Result<Vec<StoredWorkCheck>, DbError> {
    let trust_map: HashMap<i64, EvidenceTrustLevel> =
        evidence.iter().map(|ev| (ev.id, ev.trust_level)).collect();
    let rows = work_item_check::Entity::find()
        .filter(work_item_check::Column::ThreadId.eq(thread_id.get()))
        .order_by_asc(work_item_check::Column::Id)
        .all(conn)
        .await?;
    rows.into_iter()
        .map(|row| row_to_check(row, &trust_map))
        .collect()
}

pub(super) async fn load_assignments_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Vec<StoredWorkAssignment>, DbError> {
    let rows = work_item_assignment::Entity::find()
        .filter(work_item_assignment::Column::ThreadId.eq(thread_id.get()))
        .order_by_asc(work_item_assignment::Column::Id)
        .all(conn)
        .await?;
    rows.into_iter().map(row_to_assignment).collect()
}

pub(super) async fn load_relations_for_thread_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Vec<StoredWorkRelation>, DbError> {
    let rows = work_item_relation::Entity::find()
        .filter(
            Condition::any()
                .add(work_item_relation::Column::FromThreadId.eq(thread_id.get()))
                .add(work_item_relation::Column::ToThreadId.eq(thread_id.get())),
        )
        .order_by_asc(work_item_relation::Column::Id)
        .all(conn)
        .await?;
    rows.into_iter().map(row_to_relation).collect()
}

pub(super) async fn load_events_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Vec<StoredWorkEvent>, DbError> {
    let rows = work_item_event::Entity::find()
        .filter(work_item_event::Column::ThreadId.eq(thread_id.get()))
        .order_by_asc(work_item_event::Column::AtMs)
        .order_by_asc(work_item_event::Column::Id)
        .all(conn)
        .await?;
    rows.into_iter().map(row_to_event).collect()
}

pub(super) async fn load_child_models_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
) -> Result<Vec<(thread_work::Model, room::Model)>, DbError> {
    let tws = thread_work::Entity::find()
        .filter(thread_work::Column::ParentThreadId.eq(parent_thread_id.get()))
        .filter(thread_work::Column::Kind.is_null())
        .order_by_asc(thread_work::Column::RoomId)
        .all(conn)
        .await?;
    if tws.is_empty() {
        return Ok(Vec::new());
    }
    let room_ids: Vec<i64> = tws.iter().map(|t| t.room_id).collect();
    let rooms: HashMap<i64, room::Model> = room::Entity::find()
        .filter(room::Column::Id.is_in(room_ids))
        .all(conn)
        .await?
        .into_iter()
        .map(|r| (r.id, r))
        .collect();
    let mut out = Vec::with_capacity(tws.len());
    for tw in tws {
        if let Some(rm) = rooms.get(&tw.room_id) {
            out.push((tw, rm.clone()));
        }
    }
    Ok(out)
}

pub(super) async fn load_domain_children_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
) -> Result<Vec<opensecond_core::work_item::ChildWorkItem>, DbError> {
    let pairs = load_child_models_in_tx(conn, parent_thread_id).await?;
    let mut children = Vec::with_capacity(pairs.len());
    for (tw, rm) in pairs {
        children.push(opensecond_core::work_item::ChildWorkItem {
            thread_id: tw.room_id,
            key: format_key(tw.task_id),
            title: rm.name,
            stage: stage_from_row(&tw)?,
            required: tw.child_required,
            depends_on_child_ids: Vec::new(),
        });
    }
    Ok(children)
}

pub(super) async fn has_verified_shipped_evidence_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<bool, DbError> {
    let count = work_item_evidence::Entity::find()
        .filter(work_item_evidence::Column::ThreadId.eq(thread_id.get()))
        .filter(work_item_evidence::Column::Kind.is_in([
            EvidenceKind::InBuild.as_str(),
            EvidenceKind::Deployed.as_str(),
        ]))
        .filter(work_item_evidence::Column::State.eq(EvidenceState::Passed.as_str()))
        .filter(
            work_item_evidence::Column::TrustLevel.ne(EvidenceTrustLevel::UnverifiedClaim.as_str()),
        )
        .count(conn)
        .await?;
    Ok(count > 0)
}

pub(super) async fn has_pending_owner_accepted_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<bool, DbError> {
    let count = work_item_check::Entity::find()
        .filter(work_item_check::Column::ThreadId.eq(thread_id.get()))
        .filter(work_item_check::Column::Kind.eq(CheckKind::OwnerAccepted.as_str()))
        .filter(work_item_check::Column::Required.eq(true))
        .filter(work_item_check::Column::Status.eq(CheckStatus::Pending.as_str()))
        .count(conn)
        .await?;
    Ok(count > 0)
}

pub(super) async fn has_pending_approval_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<bool, DbError> {
    let count = approval_request::Entity::find()
        .filter(approval_request::Column::ThreadId.eq(thread_id.get()))
        .filter(approval_request::Column::State.eq("pending"))
        .count(conn)
        .await?;
    Ok(count > 0)
}

pub(super) async fn blocked_plan_step_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Option<(Option<String>, Option<i64>)>, DbError> {
    let row = plan_step::Entity::find()
        .filter(plan_step::Column::ThreadId.eq(thread_id.get()))
        .filter(plan_step::Column::State.eq("blocked"))
        .order_by_asc(plan_step::Column::Updated)
        .one(conn)
        .await?;
    Ok(row.map(|s| (s.blocked_reason.or(s.note), Some(s.updated))))
}

pub(super) async fn open_connection_outage_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
) -> Result<Option<(String, i64)>, DbError> {
    let dep_ids: Vec<String> = dependency_link::Entity::find()
        .select_only()
        .column(dependency_link::Column::ConnectionId)
        .filter(dependency_link::Column::ThreadId.eq(thread_id.get()))
        .into_tuple()
        .all(conn)
        .await?;
    if dep_ids.is_empty() {
        return Ok(None);
    }
    let outage = connection_outage::Entity::find()
        .filter(connection_outage::Column::ConnectionId.is_in(dep_ids))
        .order_by_asc(connection_outage::Column::SinceMs)
        .one(conn)
        .await?;
    Ok(outage.map(|o| (format!("{} ({})", o.label, o.reason), o.since_ms)))
}

pub(super) async fn enrich_relations_in_tx(
    conn: &impl ConnectionTrait,
    subject_id: RoomId,
    raw_relations: &[StoredWorkRelation],
) -> Result<Vec<RelationTarget>, DbError> {
    if raw_relations.is_empty() {
        return Ok(Vec::new());
    }
    let other_ids: Vec<i64> = raw_relations
        .iter()
        .map(|rel| {
            if rel.from_thread_id == subject_id {
                rel.to_thread_id.get()
            } else {
                rel.from_thread_id.get()
            }
        })
        .collect();
    let other_tws: HashMap<i64, thread_work::Model> = thread_work::Entity::find()
        .filter(thread_work::Column::RoomId.is_in(other_ids))
        .all(conn)
        .await?
        .into_iter()
        .map(|tw| (tw.room_id, tw))
        .collect();
    let mut targets = Vec::with_capacity(raw_relations.len());
    for rel in raw_relations {
        let (direction, other_id) = if rel.from_thread_id == subject_id {
            (RelationDirection::Outgoing, rel.to_thread_id.get())
        } else {
            (RelationDirection::Incoming, rel.from_thread_id.get())
        };
        let Some(other) = other_tws.get(&other_id) else {
            continue;
        };
        targets.push(RelationTarget {
            kind: rel.kind,
            direction,
            thread_id: other_id,
            key: format_key(other.task_id),
            stage: stage_from_row(other)?,
            note: rel.note.clone(),
            created_at_ms: rel.created_at.as_millisecond(),
        });
    }
    Ok(targets)
}

pub(super) async fn hydrate_children_ordered_in_tx(
    conn: &impl ConnectionTrait,
    parent_thread_id: RoomId,
) -> Result<Vec<WorkItemChildSnapshot>, DbError> {
    let pairs = load_child_models_in_tx(conn, parent_thread_id).await?;
    if pairs.is_empty() {
        return Ok(Vec::new());
    }
    let child_ids: Vec<i64> = pairs.iter().map(|(tw, _)| tw.room_id).collect();
    let child_rels = work_item_relation::Entity::find()
        .filter(work_item_relation::Column::FromThreadId.is_in(child_ids.clone()))
        .filter(work_item_relation::Column::ToThreadId.is_in(child_ids.clone()))
        .filter(work_item_relation::Column::Kind.is_in([
            RelationKind::DependsOn.as_str(),
            RelationKind::Blocks.as_str(),
        ]))
        .all(conn)
        .await?;

    let mut edges = Vec::with_capacity(child_rels.len());
    let mut depends_by_child: HashMap<i64, Vec<RoomId>> = HashMap::new();
    let mut handoff_note_by_child: HashMap<i64, Option<String>> = HashMap::new();
    for rel in child_rels {
        let kind = parse_relation_kind(&rel.kind)?;
        edges.push(RelationEdge {
            from_thread_id: rel.from_thread_id,
            to_thread_id: rel.to_thread_id,
            kind,
        });
        match kind {
            RelationKind::DependsOn => {
                depends_by_child
                    .entry(rel.from_thread_id)
                    .or_default()
                    .push(RoomId::new(rel.to_thread_id));
                if rel.note.is_some() {
                    handoff_note_by_child
                        .entry(rel.from_thread_id)
                        .or_insert(rel.note);
                }
            }
            RelationKind::Blocks => {
                depends_by_child
                    .entry(rel.to_thread_id)
                    .or_default()
                    .push(RoomId::new(rel.from_thread_id));
                if rel.note.is_some() {
                    handoff_note_by_child
                        .entry(rel.to_thread_id)
                        .or_insert(rel.note);
                }
            }
            _ => {}
        }
    }

    let mut snapshots: HashMap<i64, WorkItemChildSnapshot> = HashMap::with_capacity(pairs.len());
    let mut domain_children = Vec::with_capacity(pairs.len());
    for (tw, rm) in pairs {
        let item = row_to_work_item(&tw, &rm)?;
        let tid = item.thread_id;
        let deps = depends_by_child.remove(&tid.get()).unwrap_or_default();
        let dep_ids_i64: Vec<i64> = deps.iter().map(|id| id.get()).collect();
        domain_children.push(opensecond_core::work_item::ChildWorkItem {
            thread_id: tid.get(),
            key: item.key.clone(),
            title: item.title.clone(),
            stage: item.stage,
            required: item.child_required,
            depends_on_child_ids: dep_ids_i64,
        });
        let assignments = load_assignments_in_tx(conn, tid).await?;
        let lead = assignments
            .into_iter()
            .find(|a| a.role == AssignmentRole::Lead);
        let evidence = load_evidence_in_tx(conn, tid).await?;
        let checks = load_checks_with_trust_in_tx(conn, tid, &evidence).await?;
        let handoff_note = handoff_note_by_child.remove(&tid.get()).flatten();
        snapshots.insert(
            tid.get(),
            WorkItemChildSnapshot {
                item,
                lead,
                handoff_note,
                depends_on_child_ids: deps,
                checks,
                evidence,
            },
        );
    }

    let ordered = sort_finish_line_children_with_relations(&domain_children, &edges);
    let mut out = Vec::with_capacity(ordered.len());
    for child in ordered {
        if let Some(snap) = snapshots.remove(&child.thread_id) {
            out.push(snap);
        }
    }
    Ok(out)
}

pub(super) async fn ensure_agent_in_scope_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    agent_id: &AgentId,
    now: Timestamp,
) -> Result<(), DbError> {
    let existing = scope_agent::Entity::find_by_id((thread_id.get(), agent_id.as_str().to_owned()))
        .one(conn)
        .await?;
    if existing.is_none() {
        scope_agent::ActiveModel {
            scope_id: Set(thread_id.get()),
            agent: Set(agent_id.as_str().to_owned()),
            mode: Set(opensecond_core::scope::AgentMode::Mention
                .as_str()
                .to_owned()),
            lane_policy: Set(opensecond_core::scope::LanePolicy::PerChannel
                .as_str()
                .to_owned()),
            role: Set(opensecond_core::scope::ScopeRole::Member
                .as_str()
                .to_owned()),
            added_by: Set(Some("owner".to_owned())),
            added_at: Set(millis(now)),
            share_past_messages: Set(true),
            history_cutoff_message_id: Set(None),
        }
        .insert(conn)
        .await?;
    }
    Ok(())
}

pub(super) async fn withdraw_open_approvals_in_tx(
    conn: &impl ConnectionTrait,
    thread_id: RoomId,
    old_fence: i64,
    now: Timestamp,
) -> Result<(), DbError> {
    approval_request::Entity::update_many()
        .col_expr(approval_request::Column::State, Expr::value("withdrawn"))
        .col_expr(
            approval_request::Column::StateReason,
            Expr::value("thread_reassigned_or_canceled"),
        )
        .col_expr(approval_request::Column::ClosedAt, Expr::value(millis(now)))
        .filter(approval_request::Column::ThreadId.eq(thread_id.get()))
        .filter(approval_request::Column::FenceToken.eq(old_fence))
        .filter(approval_request::Column::State.is_in(["pending", "approved"]))
        .exec(conn)
        .await?;
    Ok(())
}

fn collect_repos_from_checks_and_evidence(
    checks: &[StoredWorkCheck],
    evidence: &[StoredWorkEvidence],
    out: &mut HashSet<String>,
) {
    for ev in evidence {
        if let Some(repo) = crate::release_builds::repo_from_evidence_fields(
            ev.kind,
            ev.external_id.as_deref(),
            &ev.external_uri,
            &ev.payload_json,
        ) {
            out.insert(repo);
        }
    }
    for check in checks {
        if matches!(check.kind, CheckKind::PrMerged | CheckKind::CiGreen)
            && let Some(target_ref) = check.target_ref.as_deref()
            && let Some((repo, _)) = parse_pr_target_ref(target_ref)
        {
            out.insert(repo);
        }
    }
}

fn has_verified_shipped_evidence(evidence: &[StoredWorkEvidence]) -> bool {
    evidence.iter().any(|ev| {
        ev.trust_level != EvidenceTrustLevel::UnverifiedClaim
            && ev.state == EvidenceState::Passed
            && matches!(ev.kind, EvidenceKind::InBuild | EvidenceKind::Deployed)
    })
}

#[expect(
    clippy::too_many_lines,
    reason = "hydrates assignments, evidence, checks, child signals, relations, flags, and status line in one snapshot pass"
)]
pub(super) async fn build_snapshot_in_tx(
    conn: &impl ConnectionTrait,
    tw: &thread_work::Model,
    rm: &room::Model,
    force_build_tracking: bool,
    tracked_repos: &HashSet<String>,
) -> Result<super::types::WorkItemSnapshot, DbError> {
    let item = row_to_work_item(tw, rm)?;
    let tid = item.thread_id;
    let assignments = load_assignments_in_tx(conn, tid).await?;
    let mut lead = None;
    let mut helpers = Vec::new();
    for a in assignments {
        if a.role == AssignmentRole::Lead {
            lead = Some(a);
        } else {
            helpers.push(a);
        }
    }
    let evidence = load_evidence_in_tx(conn, tid).await?;
    let checks = load_checks_with_trust_in_tx(conn, tid, &evidence).await?;
    let child_pairs = load_child_models_in_tx(conn, tid).await?;
    let mut children = Vec::with_capacity(child_pairs.len());
    let mut referenced_repos = HashSet::new();
    collect_repos_from_checks_and_evidence(&checks, &evidence, &mut referenced_repos);

    let mut child_verified_code_evidence: Vec<opensecond_core::work_item::WorkEvidence> =
        Vec::new();
    for (ctw, crm) in &child_pairs {
        let child_stage = stage_from_row(ctw)?;
        children.push(opensecond_core::work_item::ChildWorkItem {
            thread_id: ctw.room_id,
            key: format_key(ctw.task_id),
            title: crm.name.clone(),
            stage: child_stage,
            required: ctw.child_required,
            depends_on_child_ids: Vec::new(),
        });
        if child_stage != WorkStatus::Canceled {
            let child_tid = RoomId::new(ctw.room_id);
            let child_ev = load_evidence_in_tx(conn, child_tid).await?;
            let child_checks = load_checks_with_trust_in_tx(conn, child_tid, &child_ev).await?;
            if !tracked_repos.is_empty() {
                collect_repos_from_checks_and_evidence(
                    &child_checks,
                    &child_ev,
                    &mut referenced_repos,
                );
            }
            for ev in &child_ev {
                if ev.trust_level == EvidenceTrustLevel::VerifiedExternal
                    && matches!(ev.kind, EvidenceKind::Pr | EvidenceKind::CiSuite)
                {
                    child_verified_code_evidence.push(ev.as_domain());
                }
            }
        }
    }

    let build_tracking_enabled = force_build_tracking
        || has_verified_shipped_evidence(&evidence)
        || referenced_repos
            .iter()
            .any(|repo| tracked_repos.contains(repo));

    let raw_relations = load_relations_for_thread_in_tx(conn, tid).await?;
    let relations = enrich_relations_in_tx(conn, tid, &raw_relations).await?;
    let events = load_events_in_tx(conn, tid).await?;
    let latest_status_event = events
        .iter()
        .rev()
        .find(|ev| {
            matches!(
                ev.kind,
                WorkEventKind::StatusChanged
                    | WorkEventKind::ManualClose
                    | WorkEventKind::RevertedBeforeShip
                    | WorkEventKind::Created
            )
        })
        .cloned();

    let domain_checks: Vec<WorkCheck> = checks.iter().map(StoredWorkCheck::as_domain).collect();
    let domain_evidence: Vec<opensecond_core::work_item::WorkEvidence> =
        evidence.iter().map(StoredWorkEvidence::as_domain).collect();
    let status_evidence: Vec<opensecond_core::work_item::WorkEvidence> =
        if !child_verified_code_evidence.is_empty()
            && !domain_evidence.iter().any(|ev| {
                ev.trust_level == EvidenceTrustLevel::VerifiedExternal
                    && matches!(ev.kind, EvidenceKind::Pr | EvidenceKind::CiSuite)
            })
        {
            let mut combined = domain_evidence.clone();
            combined.extend(child_verified_code_evidence);
            combined
        } else {
            domain_evidence.clone()
        };

    let has_pending_approval = has_pending_approval_in_tx(conn, tid).await?;
    let blocked_plan = blocked_plan_step_in_tx(conn, tid).await?;
    let outage = open_connection_outage_in_tx(conn, tid).await?;
    let lead_is_human_or_unavailable = lead
        .as_ref()
        .is_none_or(|a| a.principal_kind == PrincipalKind::Human);

    let flags = derive_flags(&DeriveFlagsInput {
        stage: item.stage,
        has_open_decision_or_action: item.has_open_decision_or_action,
        has_pending_approval_request: has_pending_approval,
        has_blocked_plan_step: blocked_plan.is_some(),
        blocked_plan_step_reason: blocked_plan.as_ref().and_then(|(r, _)| r.as_deref()),
        blocked_plan_step_since_ms: blocked_plan.as_ref().and_then(|(_, ts)| *ts),
        has_open_connection_outage: outage.is_some(),
        connection_outage_reason: outage.as_ref().map(|(r, _)| r.as_str()),
        connection_outage_since_ms: outage.as_ref().map(|(_, ts)| *ts),
        build_tracking_enabled,
        lead_is_human_or_unavailable,
        checks: &domain_checks,
        children: &children,
        evidence: &domain_evidence,
        relations: &relations,
    });
    let proof_summary = summarize_proof(&domain_checks, &children, &status_evidence);
    let status_line = compose_status_line(&StatusLineInput {
        stage: item.stage,
        closure_kind: item.closure_kind,
        flags: &flags,
        proof: &proof_summary,
        checks: &domain_checks,
        children: &children,
        evidence: &status_evidence,
    });

    Ok(super::types::WorkItemSnapshot {
        item,
        flags,
        proof_summary,
        lead,
        helpers,
        relations,
        latest_status_event,
        status_line,
        build_tracking_enabled,
    })
}

pub(super) fn dual_write_legacy_status(
    stage: WorkStatus,
    has_open_decision_or_action: bool,
    has_pending_owner_accepted: bool,
) -> &'static str {
    let needs_you = has_open_decision_or_action
        || (stage == WorkStatus::InReview && has_pending_owner_accepted);
    stage
        .legacy_status_for_dual_write(needs_you, has_open_decision_or_action)
        .as_str()
}

pub(super) fn actor_from_lead_check(
    actor: &WorkActor,
    lead: Option<&StoredWorkAssignment>,
) -> WorkActor {
    let matches_lead = lead.is_some_and(|l| match (actor.kind, l.principal_kind) {
        (ActorKind::Human, PrincipalKind::Human) => true,
        (ActorKind::Agent, PrincipalKind::Agent) => actor
            .id
            .as_deref()
            .is_some_and(|aid| Some(aid) == l.agent_id.as_ref().map(AgentId::as_str)),
        _ => false,
    });
    WorkActor {
        is_lead: matches_lead,
        ..actor.clone()
    }
}
