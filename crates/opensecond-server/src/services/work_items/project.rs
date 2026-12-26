// License: PolyForm-Noncommercial-1.0.0

//! Projection helpers converting `opensecond_db::work_items` records into `opensecond_api::work_items`
//! wire DTOs.

use std::collections::{BTreeMap, HashMap};

use opensecond_api::ids::{ConfiguredAgentId, RoomId as ApiRoomId};
use opensecond_api::task_plan::PlanSummary;
use opensecond_api::work_items::{
    ActorKind as ApiActorKind, AssignmentRole as ApiAssignmentRole, BuildEvidenceMeta,
    CheckKind as ApiCheckKind, CheckStatus as ApiCheckStatus, CiSuiteEvidenceMeta,
    ClosureKind as ApiClosureKind, EvidenceKind as ApiEvidenceKind,
    EvidenceState as ApiEvidenceState, EvidenceTrustLevel as ApiEvidenceTrustLevel,
    IssuesBoardColumns, IssuesBoardResponse, MergeState as ApiMergeState, PrEvidenceMeta,
    ProofCheckView, ProofSummary as ApiProofSummary, RelationKind as ApiRelationKind,
    WorkAssignment as ApiWorkAssignment, WorkEventKind as ApiWorkEventKind, WorkEventView,
    WorkEvidenceView, WorkItemChildView, WorkItemDetail, WorkItemSummary, WorkKind as ApiWorkKind,
    WorkPrincipal, WorkRelationRef, WorkStatus as ApiWorkStatus,
};
use opensecond_core::RoomId;
use opensecond_core::task::TaskId;
use opensecond_core::work_item::{
    ActorKind, AssignmentRole, CheckKind, CheckStatus, ClosureKind, EvidenceDetail, EvidenceKind,
    EvidenceState, EvidenceTrustLevel, MergeState, PrincipalKind, RelationKind, WorkEventKind,
    WorkKind, WorkStatus,
};
use opensecond_db::{
    DbError, StoredWorkAssignment, StoredWorkCheck, StoredWorkEvent, StoredWorkEvidence,
    StoredWorkRelation, WorkItemBoardData, WorkItemChildSnapshot, WorkItemDetailRecord,
    WorkItemSnapshot, WorkItemStore,
};

use crate::app::AppState;
use crate::convert::{room_to_api, timestamp_to_api};

/// Resolves display names for humans, agents, plugins, and system actors.
pub(super) struct NameBook {
    agents: BTreeMap<String, String>,
}

impl NameBook {
    pub(super) async fn load(app: &AppState) -> Self {
        let mut agents = BTreeMap::new();
        if let Ok(list) = app.agents().store().list().await {
            for agent in list {
                agents.insert(agent.id.as_str().to_owned(), agent.name);
            }
        }
        Self { agents }
    }

    pub(super) fn principal(&self, kind: ActorKind, id: Option<&str>) -> WorkPrincipal {
        let display_name = match kind {
            ActorKind::Human => "Owner".to_owned(),
            ActorKind::Agent => id
                .and_then(|aid| self.agents.get(aid).cloned())
                .unwrap_or_else(|| id.unwrap_or("Agent").to_owned()),
            ActorKind::Plugin => id.unwrap_or("Plugin").to_owned(),
            ActorKind::System => id.unwrap_or("System").to_owned(),
        };
        WorkPrincipal {
            kind: map_actor_kind(kind),
            id: id.map(str::to_owned),
            display_name,
        }
    }

    pub(super) fn assignment(&self, a: &StoredWorkAssignment) -> ApiWorkAssignment {
        let (principal_kind, display_name) = match a.principal_kind {
            PrincipalKind::Human => (ApiActorKind::Human, "Owner".to_owned()),
            PrincipalKind::Agent => {
                let id_str = a
                    .agent_id
                    .as_ref()
                    .map(opensecond_core::agents::AgentId::as_str);
                let name = id_str
                    .and_then(|aid| self.agents.get(aid).cloned())
                    .unwrap_or_else(|| id_str.unwrap_or("Agent").to_owned());
                (ApiActorKind::Agent, name)
            }
        };
        ApiWorkAssignment {
            id: a.id,
            principal_kind,
            agent_id: a
                .agent_id
                .as_ref()
                .map(|aid| ConfiguredAgentId::new(aid.as_str())),
            display_name,
            role: map_assignment_role(a.role),
            assigned_at: timestamp_to_api(a.assigned_at),
        }
    }
}

pub(super) fn map_status(s: WorkStatus) -> ApiWorkStatus {
    match s {
        WorkStatus::Backlog => ApiWorkStatus::Backlog,
        WorkStatus::Todo => ApiWorkStatus::Todo,
        WorkStatus::Working => ApiWorkStatus::Working,
        WorkStatus::InReview => ApiWorkStatus::InReview,
        WorkStatus::Done => ApiWorkStatus::Done,
        WorkStatus::Canceled => ApiWorkStatus::Canceled,
    }
}

pub(super) fn map_status_from_api(s: ApiWorkStatus) -> WorkStatus {
    match s {
        ApiWorkStatus::Backlog => WorkStatus::Backlog,
        ApiWorkStatus::Todo => WorkStatus::Todo,
        ApiWorkStatus::Working => WorkStatus::Working,
        ApiWorkStatus::InReview => WorkStatus::InReview,
        ApiWorkStatus::Done => WorkStatus::Done,
        ApiWorkStatus::Canceled => WorkStatus::Canceled,
    }
}

pub(super) fn map_work_kind(k: WorkKind) -> ApiWorkKind {
    match k {
        WorkKind::Issue => ApiWorkKind::Issue,
        WorkKind::Subtask => ApiWorkKind::Subtask,
        WorkKind::PersonalTodo => ApiWorkKind::PersonalTodo,
        WorkKind::Finding => ApiWorkKind::Finding,
        WorkKind::SessionTask => ApiWorkKind::SessionTask,
    }
}

pub(super) fn map_closure_kind(k: ClosureKind) -> ApiClosureKind {
    match k {
        ClosureKind::Verified => ApiClosureKind::Verified,
        ClosureKind::Manual => ApiClosureKind::Manual,
    }
}

pub(super) fn map_assignment_role(r: AssignmentRole) -> ApiAssignmentRole {
    match r {
        AssignmentRole::Lead => ApiAssignmentRole::Lead,
        AssignmentRole::Contributor => ApiAssignmentRole::Contributor,
        AssignmentRole::Reviewer => ApiAssignmentRole::Reviewer,
        AssignmentRole::Approver => ApiAssignmentRole::Approver,
    }
}

pub(super) fn map_assignment_role_from_api(r: ApiAssignmentRole) -> AssignmentRole {
    match r {
        ApiAssignmentRole::Lead => AssignmentRole::Lead,
        ApiAssignmentRole::Contributor => AssignmentRole::Contributor,
        ApiAssignmentRole::Reviewer => AssignmentRole::Reviewer,
        ApiAssignmentRole::Approver => AssignmentRole::Approver,
    }
}

pub(super) fn map_check_kind(k: CheckKind) -> ApiCheckKind {
    match k {
        CheckKind::ChildrenDone => ApiCheckKind::ChildrenDone,
        CheckKind::PrMerged => ApiCheckKind::PrMerged,
        CheckKind::CiGreen => ApiCheckKind::CiGreen,
        CheckKind::OwnerAccepted => ApiCheckKind::OwnerAccepted,
        CheckKind::ArtifactAttached => ApiCheckKind::ArtifactAttached,
        CheckKind::Custom => ApiCheckKind::Custom,
    }
}

pub(super) fn map_check_kind_from_api(k: ApiCheckKind) -> CheckKind {
    match k {
        ApiCheckKind::ChildrenDone => CheckKind::ChildrenDone,
        ApiCheckKind::PrMerged => CheckKind::PrMerged,
        ApiCheckKind::CiGreen => CheckKind::CiGreen,
        ApiCheckKind::OwnerAccepted => CheckKind::OwnerAccepted,
        ApiCheckKind::ArtifactAttached => CheckKind::ArtifactAttached,
        ApiCheckKind::Custom => CheckKind::Custom,
    }
}

pub(super) fn map_check_status(s: CheckStatus) -> ApiCheckStatus {
    match s {
        CheckStatus::Pending => ApiCheckStatus::Pending,
        CheckStatus::Passed => ApiCheckStatus::Passed,
        CheckStatus::Failed => ApiCheckStatus::Failed,
        CheckStatus::Waived => ApiCheckStatus::Waived,
    }
}

pub(super) fn map_check_status_from_api(s: ApiCheckStatus) -> CheckStatus {
    match s {
        ApiCheckStatus::Pending => CheckStatus::Pending,
        ApiCheckStatus::Passed => CheckStatus::Passed,
        ApiCheckStatus::Failed => CheckStatus::Failed,
        ApiCheckStatus::Waived => CheckStatus::Waived,
    }
}

pub(super) fn map_evidence_kind(k: EvidenceKind) -> ApiEvidenceKind {
    match k {
        EvidenceKind::Pr => ApiEvidenceKind::Pr,
        EvidenceKind::CiSuite => ApiEvidenceKind::CiSuite,
        EvidenceKind::Commit => ApiEvidenceKind::Commit,
        EvidenceKind::InBuild => ApiEvidenceKind::InBuild,
        EvidenceKind::Deployed => ApiEvidenceKind::Deployed,
        EvidenceKind::Approval => ApiEvidenceKind::Approval,
        EvidenceKind::Artifact => ApiEvidenceKind::Artifact,
    }
}

pub(super) fn map_evidence_state(s: EvidenceState) -> ApiEvidenceState {
    match s {
        EvidenceState::Open => ApiEvidenceState::Open,
        EvidenceState::Pending => ApiEvidenceState::Pending,
        EvidenceState::Passed => ApiEvidenceState::Passed,
        EvidenceState::Failed => ApiEvidenceState::Failed,
        EvidenceState::Merged => ApiEvidenceState::Merged,
        EvidenceState::Closed => ApiEvidenceState::Closed,
        EvidenceState::Reverted => ApiEvidenceState::Reverted,
    }
}

pub(super) fn map_trust_level(t: EvidenceTrustLevel) -> ApiEvidenceTrustLevel {
    match t {
        EvidenceTrustLevel::VerifiedExternal => ApiEvidenceTrustLevel::VerifiedExternal,
        EvidenceTrustLevel::VerifiedHuman => ApiEvidenceTrustLevel::VerifiedHuman,
        EvidenceTrustLevel::KernelObserved => ApiEvidenceTrustLevel::KernelObserved,
        EvidenceTrustLevel::UnverifiedClaim => ApiEvidenceTrustLevel::UnverifiedClaim,
    }
}

pub(super) fn map_relation_kind(k: RelationKind) -> ApiRelationKind {
    match k {
        RelationKind::Blocks => ApiRelationKind::Blocks,
        RelationKind::DependsOn => ApiRelationKind::DependsOn,
        RelationKind::RegressionOf => ApiRelationKind::RegressionOf,
        RelationKind::Duplicates => ApiRelationKind::Duplicates,
        RelationKind::RelatesTo => ApiRelationKind::RelatesTo,
    }
}

pub(super) fn map_relation_kind_from_api(k: ApiRelationKind) -> RelationKind {
    match k {
        ApiRelationKind::Blocks => RelationKind::Blocks,
        ApiRelationKind::DependsOn => RelationKind::DependsOn,
        ApiRelationKind::RegressionOf => RelationKind::RegressionOf,
        ApiRelationKind::Duplicates => RelationKind::Duplicates,
        ApiRelationKind::RelatesTo => RelationKind::RelatesTo,
    }
}

pub(super) fn map_event_kind(k: WorkEventKind) -> ApiWorkEventKind {
    match k {
        WorkEventKind::Created => ApiWorkEventKind::Created,
        WorkEventKind::StatusChanged => ApiWorkEventKind::StatusChanged,
        WorkEventKind::ManualClose => ApiWorkEventKind::ManualClose,
        WorkEventKind::RevertedBeforeShip => ApiWorkEventKind::RevertedBeforeShip,
        WorkEventKind::RegressionLinked => ApiWorkEventKind::RegressionLinked,
        WorkEventKind::AssigneeChanged => ApiWorkEventKind::AssigneeChanged,
        WorkEventKind::CheckUpdated => ApiWorkEventKind::CheckUpdated,
        WorkEventKind::CheckWaived => ApiWorkEventKind::CheckWaived,
        WorkEventKind::OwnerAccepted => ApiWorkEventKind::OwnerAccepted,
        WorkEventKind::EvidenceRecorded => ApiWorkEventKind::EvidenceRecorded,
    }
}

pub(super) fn map_actor_kind(k: ActorKind) -> ApiActorKind {
    match k {
        ActorKind::Human => ApiActorKind::Human,
        ActorKind::Agent => ApiActorKind::Agent,
        ActorKind::Plugin => ApiActorKind::Plugin,
        ActorKind::System => ApiActorKind::System,
    }
}

pub(super) fn map_merge_state(s: MergeState) -> ApiMergeState {
    match s {
        MergeState::Draft => ApiMergeState::Draft,
        MergeState::Open => ApiMergeState::Open,
        MergeState::ChecksRunning => ApiMergeState::ChecksRunning,
        MergeState::ChecksFailed => ApiMergeState::ChecksFailed,
        MergeState::Approved => ApiMergeState::Approved,
        MergeState::AutoMergeEnabled => ApiMergeState::AutoMergeEnabled,
        MergeState::InMergeQueue => ApiMergeState::InMergeQueue,
        MergeState::Merged => ApiMergeState::Merged,
        MergeState::Closed => ApiMergeState::Closed,
        MergeState::Reverted => ApiMergeState::Reverted,
    }
}

pub(super) fn map_evidence(ev: &StoredWorkEvidence) -> WorkEvidenceView {
    let payload_meta = serde_json::from_str::<serde_json::Value>(&ev.payload_json).ok();
    let (pr, ci, build) = match &ev.detail {
        EvidenceDetail::Pr(info) => {
            let merged_at = payload_meta
                .as_ref()
                .and_then(|v| v.get("mergedAt").and_then(serde_json::Value::as_str))
                .map(opensecond_api::time::Timestamp::new);
            let confirmed_by = payload_meta
                .as_ref()
                .and_then(|v| v.get("confirmedBy").and_then(serde_json::Value::as_str))
                .unwrap_or(ev.source_plugin.as_str())
                .to_owned();
            (
                Some(PrEvidenceMeta {
                    repo: info.repo.clone(),
                    number: info.number,
                    head_sha: info.head_sha.clone(),
                    merge_commit_sha: info.merge_commit_sha.clone(),
                    merge_state: map_merge_state(info.merge_state),
                    merge_queue_position: info.merge_queue_position,
                    merged_at,
                    confirmed_by,
                }),
                None,
                None,
            )
        }
        EvidenceDetail::CiSuite(info) => {
            let repo = payload_meta
                .as_ref()
                .and_then(|v| v.get("repo").and_then(serde_json::Value::as_str))
                .unwrap_or_default()
                .to_owned();
            (
                None,
                Some(CiSuiteEvidenceMeta {
                    repo,
                    head_sha: info.head_sha.clone(),
                    passed_count: info.passed_count,
                    failed_count: info.failed_count,
                    pending_count: info.pending_count,
                    total_count: info.total_count,
                }),
                None,
            )
        }
        EvidenceDetail::Build(info) => {
            let published_at = payload_meta
                .as_ref()
                .and_then(|v| v.get("publishedAt").and_then(serde_json::Value::as_str))
                .map_or_else(
                    || timestamp_to_api(ev.observed_at),
                    opensecond_api::time::Timestamp::new,
                );
            (
                None,
                None,
                Some(BuildEvidenceMeta {
                    platform: info.platform.clone(),
                    build_number: info.build_number.clone(),
                    version: info.version.clone(),
                    commit_sha: info.commit_sha.clone(),
                    release_tag: info.release_tag.clone(),
                    published_at,
                }),
            )
        }
        EvidenceDetail::None => (None, None, None),
    };
    WorkEvidenceView {
        id: ev.id,
        kind: map_evidence_kind(ev.kind),
        external_uri: ev.external_uri.clone(),
        external_id: ev.external_id.clone(),
        commit_sha: ev.commit_sha.clone(),
        state: map_evidence_state(ev.state),
        trust_level: map_trust_level(ev.trust_level),
        source_plugin: ev.source_plugin.clone(),
        observed_at: timestamp_to_api(ev.observed_at),
        updated_at: timestamp_to_api(ev.updated_at),
        pr,
        ci,
        build,
    }
}

pub(super) fn map_check(
    c: &StoredWorkCheck,
    names: &NameBook,
    evidence_map: &HashMap<i64, WorkEvidenceView>,
    evidence_list: &[WorkEvidenceView],
) -> ProofCheckView {
    let linked_evidence = c
        .satisfied_by_evidence_id
        .and_then(|eid| evidence_map.get(&eid).cloned())
        .or_else(|| find_matching_pending_evidence(c, evidence_list));
    ProofCheckView {
        id: c.id,
        kind: map_check_kind(c.kind),
        label: c.label.clone(),
        target_ref: c.target_ref.clone(),
        required: c.required,
        status: map_check_status(c.status),
        satisfied_by_evidence_id: c.satisfied_by_evidence_id,
        satisfied_by: c
            .satisfied_by_actor_kind
            .map(|kind| names.principal(kind, c.satisfied_by_actor_id.as_deref())),
        satisfied_at: c.satisfied_at.map(timestamp_to_api),
        waive_reason: c.waive_reason.clone(),
        evidence: linked_evidence,
    }
}

fn target_ref_matches(expected: Option<&str>, actual: Option<&str>) -> bool {
    let Some(expected) = expected.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let Some(actual) = actual.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if actual == expected {
        return true;
    }
    match (
        opensecond_core::work_item::parse_pr_target_ref(expected),
        opensecond_core::work_item::parse_pr_target_ref(actual),
    ) {
        (Some(exp_pr), Some(act_pr)) => exp_pr == act_pr,
        _ => false,
    }
}

fn matching_verified_pr_head_sha<'a>(
    c: &StoredWorkCheck,
    ci_ev: &WorkEvidenceView,
    evidence_list: &'a [WorkEvidenceView],
) -> Option<&'a str> {
    let ref_key = c
        .target_ref
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            ci_ev
                .external_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let parsed_key = ref_key.and_then(opensecond_core::work_item::parse_pr_target_ref);
    evidence_list
        .iter()
        .filter(|ev| {
            ev.kind == ApiEvidenceKind::Pr
                && ev.trust_level == ApiEvidenceTrustLevel::VerifiedExternal
        })
        .filter_map(|ev| {
            let pr = ev.pr.as_ref()?;
            let matches_ref = target_ref_matches(ref_key, ev.external_id.as_deref())
                || parsed_key.as_ref().is_some_and(|(repo, num)| {
                    pr.repo.trim().eq_ignore_ascii_case(repo) && pr.number == *num
                });
            matches_ref.then_some((ev, pr))
        })
        .max_by_key(|(ev, _)| (ev.observed_at.as_str(), ev.id))
        .and_then(|(_, pr)| pr.head_sha.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn find_matching_pending_evidence(
    c: &StoredWorkCheck,
    evidence_list: &[WorkEvidenceView],
) -> Option<WorkEvidenceView> {
    let expected_kind = match c.kind {
        CheckKind::PrMerged => ApiEvidenceKind::Pr,
        CheckKind::CiGreen => ApiEvidenceKind::CiSuite,
        _ => return None,
    };
    evidence_list
        .iter()
        .filter(|ev| ev.kind == expected_kind)
        .filter(|ev| target_ref_matches(c.target_ref.as_deref(), ev.external_id.as_deref()))
        .filter(|ev| {
            if c.kind != CheckKind::CiGreen {
                return true;
            }
            if c.status == CheckStatus::Pending && ev.state == ApiEvidenceState::Passed {
                return false;
            }
            if let Some(pr_sha) = matching_verified_pr_head_sha(c, ev, evidence_list) {
                return ev
                    .ci
                    .as_ref()
                    .is_some_and(|ci| ci.head_sha.trim().eq_ignore_ascii_case(pr_sha));
            }
            true
        })
        .max_by_key(|ev| {
            let trust_rank = u8::from(ev.trust_level == ApiEvidenceTrustLevel::VerifiedExternal);
            (trust_rank, ev.observed_at.as_str(), ev.id)
        })
        .cloned()
}

pub(super) fn map_event(ev: &StoredWorkEvent, names: &NameBook) -> WorkEventView {
    WorkEventView {
        id: ev.id,
        kind: map_event_kind(ev.kind),
        from_status: ev.from_status.map(map_status),
        to_status: ev.to_status.map(map_status),
        actor: names.principal(ev.actor_kind, ev.actor_id.as_deref()),
        reason: ev.reason.clone(),
        evidence_id: ev.evidence_id,
        at: timestamp_to_api(ev.at),
    }
}

async fn hydrate_relation_refs(
    store: &WorkItemStore,
    subject_id: RoomId,
    raw_relations: &[StoredWorkRelation],
    cache: &mut HashMap<RoomId, Option<(String, String, WorkStatus)>>,
) -> Result<
    (
        Vec<WorkRelationRef>,
        Vec<WorkRelationRef>,
        Vec<WorkRelationRef>,
        Option<WorkRelationRef>,
        Vec<WorkRelationRef>,
    ),
    DbError,
> {
    let mut starts_after = Vec::new();
    let mut blocks = Vec::new();
    let mut regressions = Vec::new();
    let mut regression_of = None;
    let mut regression_links = Vec::new();

    for rel in raw_relations {
        let is_outgoing = rel.from_thread_id == subject_id;
        let other_id = if is_outgoing {
            rel.to_thread_id
        } else {
            rel.from_thread_id
        };
        let entry = if let Some(v) = cache.get(&other_id) {
            v.clone()
        } else {
            let loaded = store
                .get(other_id)
                .await
                .ok()
                .flatten()
                .map(|item| (item.key, item.title, item.stage));
            cache.insert(other_id, loaded.clone());
            loaded
        };
        let Some((key, title, stage)) = entry else {
            continue;
        };
        let view = WorkRelationRef {
            id: rel.id,
            kind: map_relation_kind(rel.kind),
            thread_id: room_to_api(other_id),
            key,
            title,
            stage: map_status(stage),
            note: rel.note.clone(),
            created_at: timestamp_to_api(rel.created_at),
        };
        match (rel.kind, is_outgoing) {
            (RelationKind::DependsOn, true) | (RelationKind::Blocks, false) => {
                starts_after.push(view);
            }
            (RelationKind::Blocks, true) | (RelationKind::DependsOn, false) => {
                blocks.push(view);
            }
            (RelationKind::RegressionOf, false) => {
                regressions.push(view.clone());
                regression_links.push(view);
            }
            (RelationKind::RegressionOf, true) => {
                if regression_of.is_none() {
                    regression_of = Some(view.clone());
                }
                regression_links.push(view);
            }
            (RelationKind::Duplicates | RelationKind::RelatesTo, _) => {}
        }
    }
    Ok((
        starts_after,
        blocks,
        regressions,
        regression_of,
        regression_links,
    ))
}

pub(super) async fn project_relation_ref(
    store: &WorkItemStore,
    subject_id: RoomId,
    rel: &StoredWorkRelation,
) -> Option<WorkRelationRef> {
    let other_id = if rel.from_thread_id == subject_id {
        rel.to_thread_id
    } else {
        rel.from_thread_id
    };
    let item = store.get(other_id).await.ok().flatten()?;
    Some(WorkRelationRef {
        id: rel.id,
        kind: map_relation_kind(rel.kind),
        thread_id: room_to_api(other_id),
        key: item.key,
        title: item.title,
        stage: map_status(item.stage),
        note: rel.note.clone(),
        created_at: timestamp_to_api(rel.created_at),
    })
}

pub(super) async fn project_summary(
    store: &WorkItemStore,
    snap: &WorkItemSnapshot,
    names: &NameBook,
    raw_relations: Option<&[StoredWorkRelation]>,
    item_cache: &mut HashMap<RoomId, Option<(String, String, WorkStatus)>>,
) -> (WorkItemSummary, Vec<WorkRelationRef>) {
    item_cache.insert(
        snap.item.thread_id,
        Some((
            snap.item.key.clone(),
            snap.item.title.clone(),
            snap.item.stage,
        )),
    );
    let owned_rels;
    let rels = if let Some(slice) = raw_relations {
        slice
    } else {
        owned_rels = store
            .list_relations(snap.item.thread_id)
            .await
            .unwrap_or_default();
        &owned_rels
    };
    let (starts_after, blocks, regressions, regression_of, regression_links) =
        hydrate_relation_refs(store, snap.item.thread_id, rels, item_cache)
            .await
            .unwrap_or_default();
    let summary = WorkItemSummary {
        thread_id: room_to_api(snap.item.thread_id),
        key: snap.item.key.clone(),
        work_kind: map_work_kind(snap.item.work_kind),
        stage: map_status(snap.item.stage),
        child_required: snap.item.child_required,
        closure_kind: snap.item.closure_kind.map(map_closure_kind),
        first_done_at: snap.item.first_done_at.map(timestamp_to_api),
        needs_you: snap.flags.needs_you,
        needs_decision: snap.flags.needs_decision,
        needs_decision_reason: snap.flags.needs_decision_reason.clone(),
        blocked: snap.flags.blocked,
        blocked_reason: snap.flags.blocked_reason.clone(),
        blocked_since: snap
            .flags
            .blocked_since_ms
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(timestamp_to_api),
        build_tracking_enabled: snap.build_tracking_enabled,
        build_label: snap.flags.build_label.clone(),
        shipped_label: snap.flags.shipped_label.clone(),
        regression_found: snap.flags.regression_found,
        regressions,
        regression_of,
        lead: snap.lead.as_ref().map(|a| names.assignment(a)),
        helpers: snap.helpers.iter().map(|a| names.assignment(a)).collect(),
        proof_summary: ApiProofSummary {
            required_total: snap.proof_summary.required_total,
            required_passed: snap.proof_summary.required_passed,
            required_failed: snap.proof_summary.required_failed,
            required_waived: snap.proof_summary.required_waived,
            children_required_total: snap.proof_summary.children_required_total,
            children_done: snap.proof_summary.children_done,
            children_canceled: snap.proof_summary.children_canceled,
            next_missing_proof: snap.proof_summary.next_missing_proof.clone(),
        },
        starts_after,
        blocks,
        latest_status_event: snap
            .latest_status_event
            .as_ref()
            .map(|ev| map_event(ev, names)),
        status_line: snap.status_line.clone(),
    };
    (summary, regression_links)
}

async fn project_child(
    app: &AppState,
    child: &WorkItemChildSnapshot,
    names: &NameBook,
) -> WorkItemChildView {
    let evidence: Vec<WorkEvidenceView> = child.evidence.iter().map(map_evidence).collect();
    let evidence_map: HashMap<i64, WorkEvidenceView> =
        evidence.iter().map(|ev| (ev.id, ev.clone())).collect();
    let plan: Option<PlanSummary> = if app.task_plans() {
        app.tasks()
            .store()
            .plan(TaskId::new(child.item.task_id))
            .await
            .ok()
            .flatten()
            .map(|stored| crate::services::tasks::plan::summary(&stored, false))
    } else {
        None
    };
    let depends_on_child_ids: Vec<ApiRoomId> = child
        .depends_on_child_ids
        .iter()
        .copied()
        .map(room_to_api)
        .collect();
    WorkItemChildView {
        thread_id: room_to_api(child.item.thread_id),
        key: child.item.key.clone(),
        title: child.item.title.clone(),
        stage: map_status(child.item.stage),
        child_required: child.item.child_required,
        lead: child.lead.as_ref().map(|a| names.assignment(a)),
        plan,
        handoff_note: child.handoff_note.clone(),
        depends_on_child_ids,
        proof_checks: child
            .checks
            .iter()
            .map(|c| map_check(c, names, &evidence_map, &evidence))
            .collect(),
        evidence,
    }
}

pub(super) async fn project_detail(
    app: &AppState,
    record: &WorkItemDetailRecord,
    names: &NameBook,
) -> WorkItemDetail {
    let store = app.work_items_store();
    let mut item_cache = HashMap::new();
    let (summary, regression_links) = project_summary(
        store,
        &record.snapshot,
        names,
        Some(&record.relations),
        &mut item_cache,
    )
    .await;
    let evidence: Vec<WorkEvidenceView> = record.evidence.iter().map(map_evidence).collect();
    let evidence_map: HashMap<i64, WorkEvidenceView> =
        evidence.iter().map(|ev| (ev.id, ev.clone())).collect();
    let proof_checks: Vec<ProofCheckView> = record
        .checks
        .iter()
        .map(|c| map_check(c, names, &evidence_map, &evidence))
        .collect();
    let mut children = Vec::with_capacity(record.children.len());
    for child in &record.children {
        children.push(project_child(app, child, names).await);
    }
    let status_history: Vec<WorkEventView> = record
        .events
        .iter()
        .map(|ev| map_event(ev, names))
        .collect();
    WorkItemDetail {
        summary,
        children,
        proof_checks,
        evidence,
        regression_links,
        status_history,
    }
}

pub(super) async fn project_board(
    store: &WorkItemStore,
    data: &WorkItemBoardData,
    done_window_days: u32,
    sync_seq: u64,
    names: &NameBook,
) -> IssuesBoardResponse {
    let mut item_cache = HashMap::new();
    let mut needs_you = Vec::with_capacity(data.needs_you.len());
    for snap in &data.needs_you {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        needs_you.push(summary);
    }
    let mut backlog = Vec::with_capacity(data.backlog.len());
    for snap in &data.backlog {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        backlog.push(summary);
    }
    let mut todo = Vec::with_capacity(data.todo.len());
    for snap in &data.todo {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        todo.push(summary);
    }
    let mut working = Vec::with_capacity(data.working.len());
    for snap in &data.working {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        working.push(summary);
    }
    let mut in_review = Vec::with_capacity(data.in_review.len());
    for snap in &data.in_review {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        in_review.push(summary);
    }
    let mut done = Vec::with_capacity(data.done.len());
    for snap in &data.done {
        let (summary, _) = project_summary(store, snap, names, None, &mut item_cache).await;
        done.push(summary);
    }
    IssuesBoardResponse {
        space_id: data.space_id.get(),
        done_window_days,
        needs_you,
        columns: IssuesBoardColumns {
            backlog,
            todo,
            working,
            in_review,
            done,
        },
        canceled_count: data.canceled_count,
        older_done_count: data.older_done_count,
        sync_seq,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensecond_api::time::Timestamp as ApiTimestamp;

    const SHA1: &str = "1111111111111111111111111111111111111111";
    const SHA2: &str = "2222222222222222222222222222222222222222";

    fn ci_check(status: CheckStatus) -> StoredWorkCheck {
        let now = "2026-12-26T12:00:00Z".parse().unwrap();
        StoredWorkCheck {
            id: 1,
            thread_id: RoomId::new(10),
            kind: CheckKind::CiGreen,
            label: "CI green".to_owned(),
            target_ref: Some("github:acme/app#42".to_owned()),
            required: true,
            status,
            satisfied_by_evidence_id: None,
            satisfied_trust_level: None,
            satisfied_by_actor_kind: None,
            satisfied_by_actor_id: None,
            satisfied_at: None,
            waive_reason: None,
            created_at: now,
            updated_at: now,
        }
    }

    fn pr_ev(id: i64, head_sha: Option<&str>, observed_at: &str) -> WorkEvidenceView {
        WorkEvidenceView {
            id,
            kind: ApiEvidenceKind::Pr,
            external_uri: "https://github.com/acme/app/pull/42".to_owned(),
            external_id: Some("github:acme/app#42".to_owned()),
            commit_sha: head_sha.map(str::to_owned),
            state: ApiEvidenceState::Open,
            trust_level: ApiEvidenceTrustLevel::VerifiedExternal,
            source_plugin: "jisr".to_owned(),
            observed_at: ApiTimestamp::new(observed_at),
            updated_at: ApiTimestamp::new(observed_at),
            pr: Some(PrEvidenceMeta {
                repo: "acme/app".to_owned(),
                number: 42,
                head_sha: head_sha.map(str::to_owned),
                merge_commit_sha: None,
                merge_state: ApiMergeState::Open,
                merge_queue_position: None,
                merged_at: None,
                confirmed_by: "github".to_owned(),
            }),
            ci: None,
            build: None,
        }
    }

    fn ci_ev(
        id: i64,
        head_sha: &str,
        state: ApiEvidenceState,
        observed_at: &str,
    ) -> WorkEvidenceView {
        WorkEvidenceView {
            id,
            kind: ApiEvidenceKind::CiSuite,
            external_uri: "https://github.com/acme/app/pull/42/checks".to_owned(),
            external_id: Some("github:acme/app#42".to_owned()),
            commit_sha: Some(head_sha.to_owned()),
            state,
            trust_level: ApiEvidenceTrustLevel::VerifiedExternal,
            source_plugin: "jisr".to_owned(),
            observed_at: ApiTimestamp::new(observed_at),
            updated_at: ApiTimestamp::new(observed_at),
            pr: None,
            ci: Some(CiSuiteEvidenceMeta {
                repo: "acme/app".to_owned(),
                head_sha: head_sha.to_owned(),
                passed_count: u32::from(state == ApiEvidenceState::Passed),
                failed_count: u32::from(state == ApiEvidenceState::Failed),
                pending_count: u32::from(state == ApiEvidenceState::Pending),
                total_count: 1,
            }),
            build: None,
        }
    }

    #[test]
    fn find_matching_pending_evidence_rejects_stale_ci_sha_and_passed_on_pending_check() {
        let pending_check = ci_check(CheckStatus::Pending);
        let failed_check = ci_check(CheckStatus::Failed);

        // SHA mismatch returns None even for Pending/Failed CI.
        let pr_sha2 = pr_ev(1, Some(SHA2), "2026-12-26T12:05:00Z");
        for state in [
            ApiEvidenceState::Pending,
            ApiEvidenceState::Failed,
            ApiEvidenceState::Passed,
        ] {
            let stale_ci = ci_ev(2, SHA1, state, "2026-12-26T12:04:00Z");
            let list = vec![pr_sha2.clone(), stale_ci];
            assert!(find_matching_pending_evidence(&pending_check, &list).is_none());
            assert!(find_matching_pending_evidence(&failed_check, &list).is_none());
        }

        // Stale Passed CiSuite is never attached to a reset Pending ci_green check even if pr.head_sha is None.
        let pr_no_sha = pr_ev(3, None, "2026-12-26T12:05:00Z");
        let passed_ci = ci_ev(4, SHA1, ApiEvidenceState::Passed, "2026-12-26T12:04:00Z");
        assert!(find_matching_pending_evidence(&pending_check, &[pr_no_sha, passed_ci]).is_none());

        // Case-insensitive matching SHA + Pending CI attaches cleanly.
        let upper_sha2 = SHA2.to_ascii_uppercase();
        let matching_pending = ci_ev(
            5,
            &upper_sha2,
            ApiEvidenceState::Pending,
            "2026-12-26T12:06:00Z",
        );
        let matched =
            find_matching_pending_evidence(&pending_check, &[pr_sha2, matching_pending]).unwrap();
        assert_eq!(matched.id, 5);
    }
}
