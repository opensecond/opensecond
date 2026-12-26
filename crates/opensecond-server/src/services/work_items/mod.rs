// License: PolyForm-Noncommercial-1.0.0

//! Application service for the canonical work-item lifecycle HTTP routes and MCP tools.
//!
//! Enforces Space isolation, anti-IDOR ownership checks, human-only verification endpoints, and
//! persisted lead authorization (never trusting any caller-supplied `is_lead` flag). Every
//! mutation cascades `thread_updated` SSE `v=5` events with the exact `changeKind` to both the
//! mutated thread and affected parents or relation endpoints.

mod project;

use std::collections::{BTreeSet, HashMap};

use jiff::SignedDuration;
use opensecond_api::work_items::{
    AcceptWorkItemRequest, AcceptWorkItemResponse, ActorKind as ApiActorKind, AddWorkCheckRequest,
    AddWorkRelationRequest, IssuesBoardQuery, IssuesBoardResponse, LinkPrEvidenceRequest,
    LinkPrEvidenceResponse, RevertBeforeShipRequest, RevertBeforeShipResponse,
    TransitionWorkStageRequest, TransitionWorkStageResponse, UpdateWorkCheckRequest,
    UpsertWorkAssignmentRequest, WorkAssignmentResponse, WorkCheckResponse, WorkItemDetail,
    WorkItemSummary, WorkRelationResponse,
};
use opensecond_core::agents::AgentId;
use opensecond_core::task::TaskId;
use opensecond_core::work_item::{AssignmentRole, PrincipalKind, WorkActor, WorkRefusal};
use opensecond_core::{DeviceId, RoomId, SpaceId};
use opensecond_db::{
    AddRelationInput, DbError, LinkPrBindingInput, NewWorkCheck, OwnerAcceptInput,
    RevertBeforeShipInput, StoredWorkAssignment, TransitionStageInput, UpdateWorkCheck,
    UpsertAssignmentInput, WorkItemBoardQuery, WorkItemStoreError,
};

use crate::app::AppState;
use crate::convert::room_from_api;
use crate::services::work_items::project::{
    NameBook, map_assignment_role_from_api, map_check, map_check_kind_from_api,
    map_check_status_from_api, map_event, map_evidence, map_relation_kind_from_api,
    map_status_from_api, project_board, project_detail, project_relation_ref, project_summary,
};

const DEFAULT_DONE_WINDOW_DAYS: u32 = 14;
const MAX_DONE_WINDOW_DAYS: u32 = 36_500;
const SECONDS_PER_DAY: i64 = 86_400;

/// Verified caller identity passed into [`WorkItemService`].
///
/// Lead status is never accepted from callers; it is always verified against persisted
/// `work_item_assignments` (`role == Lead`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkItemCaller {
    /// Authenticated human owner device session.
    HumanOwner {
        /// Paired device id, when present.
        device_id: Option<DeviceId>,
    },
    /// Authenticated agent execution token (HTTP bearer or MCP context).
    Agent {
        /// Verified configured agent id.
        agent_id: AgentId,
        /// Space bound to the execution token.
        space_id: SpaceId,
        /// Specific bounded thread bound to the execution token, when scoped.
        bound_thread_id: Option<RoomId>,
        /// Whether this caller is a cross-Space or thread guest.
        is_guest: bool,
    },
}

impl WorkItemCaller {
    fn as_work_actor(&self) -> WorkActor {
        match self {
            Self::HumanOwner { device_id } => {
                let id =
                    device_id.map_or_else(|| "owner".to_owned(), |d| format!("device:{}", d.get()));
                WorkActor::human_owner(id)
            }
            // Always pass `is_lead = false`; the store and service verify persisted lead status.
            Self::Agent { agent_id, .. } => WorkActor::agent(agent_id.as_str(), false),
        }
    }

    fn actor_label(&self) -> String {
        match self {
            Self::HumanOwner { .. } => "owner".to_owned(),
            Self::Agent { agent_id, .. } => agent_id.as_str().to_owned(),
        }
    }

    fn is_human(&self) -> bool {
        matches!(self, Self::HumanOwner { .. })
    }
}

/// Errors returned by [`WorkItemService`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum WorkItemServiceError {
    /// Referenced thread, check, assignment, relation, or agent was not found (`404`).
    #[error("{0}")]
    NotFound(String),
    /// Authorization, Space containment, or role guard denied the operation (`403`).
    #[error("{message}")]
    Forbidden {
        /// Human-readable denial reason.
        message: String,
        /// Stable wire error code.
        code: &'static str,
    },
    /// Invalid request parameter or input (`400`).
    #[error("{0}")]
    Invalid(String),
    /// Domain transition, `DoD` check, shipped lock, or cycle conflict (`409`).
    #[error("{message}")]
    Conflict {
        /// Human-readable conflict reason.
        message: String,
        /// Stable wire error code.
        code: &'static str,
    },
    /// Underlying database error (`500`).
    #[error("database error")]
    Database(#[from] DbError),
}

impl WorkItemServiceError {
    fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self::Forbidden {
            message: message.into(),
            code,
        }
    }

    fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self::Conflict {
            message: message.into(),
            code,
        }
    }
}

/// Maps a pure [`WorkRefusal`] into a stable wire error code and [`WorkItemServiceError`].
#[must_use]
pub fn refusal_to_service_error(refusal: &WorkRefusal) -> WorkItemServiceError {
    match refusal {
        WorkRefusal::OwnerRequired => {
            WorkItemServiceError::forbidden("owner_required", refusal.to_string())
        }
        WorkRefusal::LeadOrOwnerRequired => {
            WorkItemServiceError::forbidden("lead_or_owner_required", refusal.to_string())
        }
        WorkRefusal::ZeroChecksManualCloseRequired => {
            WorkItemServiceError::conflict("zero_checks_manual_close_required", refusal.to_string())
        }
        WorkRefusal::ManualCloseReasonRequired
        | WorkRefusal::WaiveReasonRequired
        | WorkRefusal::SelfRelation { .. } => WorkItemServiceError::Invalid(refusal.to_string()),
        WorkRefusal::InvalidTransition { .. } => {
            WorkItemServiceError::conflict("invalid_transition", refusal.to_string())
        }
        WorkRefusal::UnmetChecks { .. } => {
            WorkItemServiceError::conflict("unmet_checks", refusal.to_string())
        }
        WorkRefusal::AllRequiredChildrenCanceled => {
            WorkItemServiceError::conflict("all_required_children_canceled", refusal.to_string())
        }
        WorkRefusal::CannotRevertShippedItem => {
            WorkItemServiceError::conflict("cannot_revert_shipped_item", refusal.to_string())
        }
        WorkRefusal::InsufficientEvidenceTrust(_, _) => {
            WorkItemServiceError::conflict("insufficient_evidence_trust", refusal.to_string())
        }
        WorkRefusal::RelationCycle { .. } => {
            WorkItemServiceError::conflict("relation_cycle", refusal.to_string())
        }
        _ => WorkItemServiceError::conflict("work_item_refused", refusal.to_string()),
    }
}

impl From<WorkItemStoreError> for WorkItemServiceError {
    fn from(err: WorkItemStoreError) -> Self {
        match err {
            WorkItemStoreError::Refused(refusal) => refusal_to_service_error(&refusal),
            WorkItemStoreError::NotFound(rid) => {
                Self::NotFound(format!("work item thread-{} not found", rid.get()))
            }
            WorkItemStoreError::RecordNotFound { kind, id } => {
                Self::NotFound(format!("{kind} {id} not found"))
            }
            WorkItemStoreError::AgentNotFound(aid) => {
                Self::NotFound(format!("agent '{aid}' not found"))
            }
            WorkItemStoreError::CannotRemoveLead(_) => {
                Self::conflict("cannot_remove_lead", err.to_string())
            }
            WorkItemStoreError::Conflict(msg) => Self::conflict("work_item_conflict", msg),
            WorkItemStoreError::InvalidInput(msg) => Self::Invalid(msg),
            WorkItemStoreError::Db(db) => Self::Database(db),
            _ => Self::Invalid(err.to_string()),
        }
    }
}

/// Service coordinating work-item lifecycle reads, mutations, authorization, and sync cascades.
#[derive(Clone, Debug)]
pub struct WorkItemService {
    app: AppState,
}

impl WorkItemService {
    /// Constructs a new service over `app`.
    #[must_use]
    pub fn new(app: AppState) -> Self {
        Self { app }
    }

    /// Loads the Space issues board (`GET /api/issues/board`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn board(
        &self,
        query: &IssuesBoardQuery,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<IssuesBoardResponse, WorkItemServiceError> {
        let space_id_raw = query.space_id.unwrap_or(SpaceId::PERSONAL.get());
        if space_id_raw <= 0 {
            return Err(WorkItemServiceError::Invalid(
                "spaceId must be a positive integer".to_owned(),
            ));
        }
        let space_id = SpaceId::new(space_id_raw);
        let done_window_days = query.done_window_days.unwrap_or(DEFAULT_DONE_WINDOW_DAYS);
        if done_window_days == 0 || done_window_days > MAX_DONE_WINDOW_DAYS {
            return Err(WorkItemServiceError::Invalid(format!(
                "doneWindowDays must be between 1 and {MAX_DONE_WINDOW_DAYS}"
            )));
        }
        self.check_space_access(space_id, caller, caller_scope)
            .await?;
        let now = self.app.clock().now();
        let done_since = now
            - SignedDuration::from_secs(
                i64::from(done_window_days).saturating_mul(SECONDS_PER_DAY),
            );
        let board_query = WorkItemBoardQuery {
            space_id,
            include_backlog: query.include_backlog.unwrap_or(false),
            done_since,
            build_tracking_enabled: false,
        };
        let store = self.app.work_items_store();
        let data = store.board(&board_query).await?;
        let sync_seq = self.app.sync().latest_global_seq().await;
        let names = NameBook::load(&self.app).await;
        Ok(project_board(store, &data, done_window_days, sync_seq, &names).await)
    }

    /// Hydrates compact [`WorkItemSummary`] projections for `thread_ids` in a batch, loading
    /// `NameBook` once and sharing one relation target cache across all rows.
    pub async fn summaries_for_threads(
        &self,
        thread_ids: &[RoomId],
    ) -> HashMap<RoomId, WorkItemSummary> {
        if thread_ids.is_empty() {
            return HashMap::new();
        }
        let store = self.app.work_items_store();
        let names = NameBook::load(&self.app).await;
        let mut seen = BTreeSet::new();
        let mut snapshots = Vec::with_capacity(thread_ids.len());
        let mut item_cache = HashMap::new();
        for &thread_id in thread_ids {
            if !seen.insert(thread_id) {
                continue;
            }
            if let Ok(Some(snap)) = store.get_snapshot(thread_id, false).await {
                item_cache.insert(
                    snap.item.thread_id,
                    Some((
                        snap.item.key.clone(),
                        snap.item.title.clone(),
                        snap.item.stage,
                    )),
                );
                snapshots.push(snap);
            }
        }
        let mut out = HashMap::with_capacity(snapshots.len());
        for snap in &snapshots {
            let tid = snap.item.thread_id;
            let (summary, _) = project_summary(store, snap, &names, None, &mut item_cache).await;
            out.insert(tid, summary);
        }
        out
    }

    /// Hydrates a compact [`WorkItemSummary`] for `thread_id`, returning `None` when absent.
    pub async fn summary_for_thread(&self, thread_id: RoomId) -> Option<WorkItemSummary> {
        self.summaries_for_threads(&[thread_id])
            .await
            .remove(&thread_id)
    }

    /// Hydrates a full [`WorkItemDetail`] for `thread_id`, returning `None` when absent.
    pub async fn detail_for_thread(&self, thread_id: RoomId) -> Option<WorkItemDetail> {
        let store = self.app.work_items_store();
        let record = store.get_detail(thread_id, false).await.ok().flatten()?;
        let names = NameBook::load(&self.app).await;
        Some(project_detail(&self.app, &record, &names).await)
    }

    /// Transitions a work item's canonical lifecycle stage (`POST /api/threads/{id}/work/stage`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn transition_stage(
        &self,
        id_ref: &str,
        req: TransitionWorkStageRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<TransitionWorkStageResponse, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;

        let now = self.app.clock().now();
        let outcome = self
            .app
            .work_items_store()
            .transition_stage(
                TransitionStageInput {
                    thread_id,
                    to: map_status_from_api(req.stage),
                    actor: caller.as_work_actor(),
                    reason: req.reason,
                    manual_close: req.manual_close,
                    idempotency_key: None,
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        publish_ids.extend(outcome.reconciled_parents);
        self.cascade_publish(&publish_ids, "status").await;

        let names = NameBook::load(&self.app).await;
        let work_item = self.require_detail(thread_id, &names).await?;
        Ok(TransitionWorkStageResponse {
            work_item,
            event: outcome.event.as_ref().map(|ev| map_event(ev, &names)),
        })
    }

    /// Records verified human-owner acceptance (`POST /api/threads/{id}/work/accept`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn accept(
        &self,
        id_ref: &str,
        req: AcceptWorkItemRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<AcceptWorkItemResponse, WorkItemServiceError> {
        if !caller.is_human() {
            return Err(WorkItemServiceError::forbidden(
                "owner_required",
                "only the human owner may satisfy owner_accepted",
            ));
        }
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let now = self.app.clock().now();
        let outcome = self
            .app
            .work_items_store()
            .owner_accept(
                OwnerAcceptInput {
                    thread_id,
                    actor: caller.as_work_actor(),
                    note: req.note,
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "evidence").await;

        let names = NameBook::load(&self.app).await;
        let ev_view = map_evidence(&outcome.evidence);
        let ev_map = [(ev_view.id, ev_view.clone())].into_iter().collect();
        let check = map_check(
            &outcome.check,
            &names,
            &ev_map,
            std::slice::from_ref(&ev_view),
        );
        let work_item = self.require_detail(thread_id, &names).await?;
        Ok(AcceptWorkItemResponse {
            evidence: ev_view,
            check,
            work_item,
            event: outcome.event.as_ref().map(|ev| map_event(ev, &names)),
        })
    }

    /// Adds a Definition-of-Done check (`POST /api/threads/{id}/work/checks`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn add_check(
        &self,
        id_ref: &str,
        req: AddWorkCheckRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkCheckResponse, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;

        let label = req.label.trim();
        if label.is_empty() {
            return Err(WorkItemServiceError::Invalid(
                "check label must not be empty".to_owned(),
            ));
        }
        let now = self.app.clock().now();
        let stored = self
            .app
            .work_items_store()
            .add_check(
                NewWorkCheck {
                    thread_id,
                    kind: map_check_kind_from_api(req.kind),
                    label: label.to_owned(),
                    target_ref: req.target_ref,
                    required: req.required.unwrap_or(true),
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "check").await;

        let names = NameBook::load(&self.app).await;
        let check = map_check(&stored, &names, &HashMap::new(), &[]);
        let work_item = self.require_detail(thread_id, &names).await?;
        Ok(WorkCheckResponse { check, work_item })
    }

    /// Updates a Definition-of-Done check (`PATCH /api/threads/{id}/work/checks/{check_id}`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn update_check(
        &self,
        id_ref: &str,
        check_id: i64,
        req: UpdateWorkCheckRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkCheckResponse, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;
        let checks = self.app.work_items_store().list_checks(thread_id).await?;
        if !checks.iter().any(|c| c.id == check_id) {
            return Err(WorkItemServiceError::NotFound(format!(
                "check {check_id} not found on thread-{}",
                thread_id.get()
            )));
        }
        let now = self.app.clock().now();
        let updated = self
            .app
            .work_items_store()
            .update_check(
                check_id,
                UpdateWorkCheck {
                    status: req.status.map(map_check_status_from_api),
                    required: req.required,
                    evidence_id: None,
                    waive_reason: req.waive_reason,
                },
                &caller.as_work_actor(),
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "check").await;

        let names = NameBook::load(&self.app).await;
        let work_item = self.require_detail(thread_id, &names).await?;
        let check = work_item
            .proof_checks
            .iter()
            .find(|c| c.id == updated.id)
            .cloned()
            .unwrap_or_else(|| map_check(&updated, &names, &HashMap::new(), &[]));
        Ok(WorkCheckResponse { check, work_item })
    }

    /// Removes a Definition-of-Done check (`DELETE /api/threads/{id}/work/checks/{check_id}`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn delete_check(
        &self,
        id_ref: &str,
        check_id: i64,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkItemDetail, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;
        let checks = self.app.work_items_store().list_checks(thread_id).await?;
        if !checks.iter().any(|c| c.id == check_id) {
            return Err(WorkItemServiceError::NotFound(format!(
                "check {check_id} not found on thread-{}",
                thread_id.get()
            )));
        }
        let now = self.app.clock().now();
        self.app
            .work_items_store()
            .delete_check(check_id, &caller.as_work_actor(), now)
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "check").await;

        let names = NameBook::load(&self.app).await;
        self.require_detail(thread_id, &names).await
    }

    /// Inserts or replaces a role assignment (`POST /api/threads/{id}/work/assignments`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    #[expect(
        clippy::too_many_lines,
        reason = "authorizes caller, validates principal/role/Space bounds, upserts assignment, and cascades sync"
    )]
    pub async fn upsert_assignment(
        &self,
        id_ref: &str,
        req: UpsertWorkAssignmentRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkAssignmentResponse, WorkItemServiceError> {
        let (thread_id, space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;

        let principal_kind = match req.principal_kind {
            ApiActorKind::Human => PrincipalKind::Human,
            ApiActorKind::Agent => PrincipalKind::Agent,
            ApiActorKind::Plugin | ApiActorKind::System => {
                return Err(WorkItemServiceError::Invalid(
                    "principalKind must be 'human' or 'agent'".to_owned(),
                ));
            }
        };
        let agent_id = match (principal_kind, req.agent_id) {
            (PrincipalKind::Human, Some(_)) => {
                return Err(WorkItemServiceError::Invalid(
                    "agentId must be omitted when principalKind is 'human'".to_owned(),
                ));
            }
            (PrincipalKind::Human, None) => None,
            (PrincipalKind::Agent, None) => {
                return Err(WorkItemServiceError::Invalid(
                    "agentId is required when principalKind is 'agent'".to_owned(),
                ));
            }
            (PrincipalKind::Agent, Some(raw)) => {
                let parsed = AgentId::parse(raw.as_str()).map_err(|_| {
                    WorkItemServiceError::Invalid(format!("invalid agentId '{}'", raw.as_str()))
                })?;
                let agent = self
                    .app
                    .agents()
                    .store()
                    .get(&parsed)
                    .await?
                    .ok_or_else(|| {
                        WorkItemServiceError::NotFound(format!("agent '{parsed}' not found"))
                    })?;
                if !agent.enabled {
                    return Err(WorkItemServiceError::forbidden(
                        "agent_disabled",
                        format!("agent '{parsed}' is disabled"),
                    ));
                }
                if agent.home_space != space_id {
                    return Err(WorkItemServiceError::forbidden(
                        "cross_space_agent",
                        "agent does not belong to this thread's Space",
                    ));
                }
                Some(parsed)
            }
        };

        let role = map_assignment_role_from_api(req.role);
        let old_fence = if role == AssignmentRole::Lead {
            self.app
                .tasks()
                .store()
                .fence_token_of(thread_id)
                .await
                .ok()
                .flatten()
        } else {
            None
        };
        let now = self.app.clock().now();
        let stored = self
            .app
            .work_items_store()
            .upsert_assignment(
                UpsertAssignmentInput {
                    thread_id,
                    principal_kind,
                    agent_id,
                    role,
                    assigned_by: Some(caller.actor_label()),
                },
                now,
            )
            .await?;

        if role == AssignmentRole::Lead {
            let new_fence = self
                .app
                .tasks()
                .store()
                .fence_token_of(thread_id)
                .await
                .ok()
                .flatten();
            if let (Some(old), Some(new)) = (old_fence, new_fence)
                && new > old
            {
                self.app
                    .execution_gate()
                    .on_fence_bumped(thread_id, old)
                    .await;
            }
        }

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "assignment").await;

        let names = NameBook::load(&self.app).await;
        let assignment = names.assignment(&stored);
        let work_item = self.require_detail(thread_id, &names).await?;
        Ok(WorkAssignmentResponse {
            assignment,
            work_item,
        })
    }

    /// Removes a non-lead role assignment (`DELETE /api/threads/{id}/work/assignments/{assignment_id}`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn remove_assignment(
        &self,
        id_ref: &str,
        assignment_id: i64,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkItemDetail, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;
        if !assignments.iter().any(|a| a.id == assignment_id) {
            return Err(WorkItemServiceError::NotFound(format!(
                "assignment {assignment_id} not found on thread-{}",
                thread_id.get()
            )));
        }
        let now = self.app.clock().now();
        self.app
            .work_items_store()
            .remove_assignment(assignment_id, now)
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "assignment").await;

        let names = NameBook::load(&self.app).await;
        self.require_detail(thread_id, &names).await
    }

    /// Adds a directed relation edge (`POST /api/threads/{id}/work/relations`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn add_relation(
        &self,
        id_ref: &str,
        req: AddWorkRelationRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkRelationResponse, WorkItemServiceError> {
        let (from_thread_id, from_space, from_parent) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(from_thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;

        let to_thread_id = room_from_api(req.to_thread_id);
        let to_item = self
            .app
            .work_items_store()
            .get(to_thread_id)
            .await?
            .ok_or_else(|| {
                WorkItemServiceError::NotFound(format!(
                    "target work item thread-{} not found",
                    to_thread_id.get()
                ))
            })?;
        if to_item.space_id != from_space {
            return Err(WorkItemServiceError::forbidden(
                "cross_space_relation",
                "relations cannot cross Space boundaries",
            ));
        }

        let actor = caller.as_work_actor();
        let now = self.app.clock().now();
        let stored = self
            .app
            .work_items_store()
            .add_relation(
                AddRelationInput {
                    from_thread_id,
                    to_thread_id,
                    kind: map_relation_kind_from_api(req.kind),
                    note: req.note,
                    created_by: caller.actor_label(),
                    actor_kind: actor.kind,
                    actor_id: actor.id,
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![from_thread_id, to_thread_id];
        if let Some(pid) = from_parent {
            publish_ids.push(pid);
        }
        if let Some(pid) = to_item.parent_thread_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "relation").await;

        let relation = project_relation_ref(self.app.work_items_store(), from_thread_id, &stored)
            .await
            .ok_or_else(|| {
                WorkItemServiceError::NotFound("related work item not found".to_owned())
            })?;
        let names = NameBook::load(&self.app).await;
        let work_item = self.require_detail(from_thread_id, &names).await?;
        Ok(WorkRelationResponse {
            relation,
            work_item,
        })
    }

    /// Removes a directed relation edge (`DELETE /api/threads/{id}/work/relations/{relation_id}`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn remove_relation(
        &self,
        id_ref: &str,
        relation_id: i64,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<WorkItemDetail, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;
        let relations = self
            .app
            .work_items_store()
            .list_relations(thread_id)
            .await?;
        let target = relations
            .iter()
            .find(|r| r.id == relation_id)
            .ok_or_else(|| {
                WorkItemServiceError::NotFound(format!(
                    "relation {relation_id} not found on thread-{}",
                    thread_id.get()
                ))
            })?;
        let other_id = if target.from_thread_id == thread_id {
            target.to_thread_id
        } else {
            target.from_thread_id
        };
        let other_parent = self
            .app
            .work_items_store()
            .get(other_id)
            .await?
            .and_then(|item| item.parent_thread_id);
        let now = self.app.clock().now();
        self.app
            .work_items_store()
            .remove_relation(relation_id, now)
            .await?;

        let mut publish_ids = vec![thread_id, other_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        if let Some(pid) = other_parent {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "relation").await;

        let names = NameBook::load(&self.app).await;
        self.require_detail(thread_id, &names).await
    }

    /// Reverts an unshipped `Done` work item back to `InReview`
    /// (`POST /api/threads/{id}/work/revert-before-ship`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn revert_before_ship(
        &self,
        id_ref: &str,
        req: RevertBeforeShipRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<RevertBeforeShipResponse, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_lead_or_owner(caller, &assignments)?;

        let now = self.app.clock().now();
        let outcome = self
            .app
            .work_items_store()
            .revert_before_ship(
                RevertBeforeShipInput {
                    thread_id,
                    actor: caller.as_work_actor(),
                    reason: req.reason,
                    reverted_pr_uri: req.reverted_pr_uri,
                    idempotency_key: None,
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "status").await;

        let names = NameBook::load(&self.app).await;
        let work_item = self.require_detail(thread_id, &names).await?;
        Ok(RevertBeforeShipResponse {
            work_item,
            event: outcome.event.as_ref().map(|ev| map_event(ev, &names)),
            reverted_evidence_id: outcome.reverted_evidence_id,
        })
    }

    /// Creates an explicit pull-request binding as an unverified claim with pending `pr_merged`
    /// and `ci_green` checks (`POST /api/threads/{id}/work/evidence/link-pr`).
    ///
    /// # Errors
    ///
    /// [`WorkItemServiceError`].
    pub async fn link_pr(
        &self,
        id_ref: &str,
        req: LinkPrEvidenceRequest,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<LinkPrEvidenceResponse, WorkItemServiceError> {
        let (thread_id, _space_id, parent_id) = self
            .resolve_and_authorize(id_ref, caller, caller_scope)
            .await?;
        let assignments = self
            .app
            .work_items_store()
            .list_assignments(thread_id)
            .await?;
        Self::require_assigned_or_owner(caller, &assignments)?;

        let now = self.app.clock().now();
        let outcome = self
            .app
            .work_items_store()
            .link_pr_binding(
                LinkPrBindingInput {
                    thread_id,
                    repo: req.repo,
                    number: req.number,
                    external_uri: req.external_uri,
                    actor: caller.as_work_actor(),
                },
                now,
            )
            .await?;

        let mut publish_ids = vec![thread_id];
        if let Some(pid) = parent_id {
            publish_ids.push(pid);
        }
        self.cascade_publish(&publish_ids, "evidence").await;

        let reconciled = self
            .try_reconcile_linked_pr(
                outcome.evidence.external_id.as_deref(),
                req.number,
                thread_id,
            )
            .await;

        let names = NameBook::load(&self.app).await;
        let work_item = self.require_detail(thread_id, &names).await?;
        let (ev_view, pr_merged_check, ci_green_check) = if reconciled {
            let ev = work_item
                .evidence
                .iter()
                .find(|e| e.id == outcome.evidence.id)
                .cloned()
                .unwrap_or_else(|| map_evidence(&outcome.evidence));
            let pr_check = work_item
                .proof_checks
                .iter()
                .find(|c| c.id == outcome.pr_merged_check.id)
                .cloned()
                .unwrap_or_else(|| {
                    map_check(&outcome.pr_merged_check, &names, &HashMap::new(), &[])
                });
            let ci_check = work_item
                .proof_checks
                .iter()
                .find(|c| c.id == outcome.ci_green_check.id)
                .cloned()
                .unwrap_or_else(|| {
                    map_check(&outcome.ci_green_check, &names, &HashMap::new(), &[])
                });
            (ev, pr_check, ci_check)
        } else {
            let ev = map_evidence(&outcome.evidence);
            let ev_map = [(ev.id, ev.clone())].into_iter().collect();
            let pr_check = map_check(
                &outcome.pr_merged_check,
                &names,
                &ev_map,
                std::slice::from_ref(&ev),
            );
            let ci_check = map_check(
                &outcome.ci_green_check,
                &names,
                &ev_map,
                std::slice::from_ref(&ev),
            );
            (ev, pr_check, ci_check)
        };
        Ok(LinkPrEvidenceResponse {
            evidence: ev_view,
            pr_merged_check,
            ci_green_check,
            work_item,
        })
    }

    async fn try_reconcile_linked_pr(
        &self,
        external_id: Option<&str>,
        number: u64,
        thread_id: RoomId,
    ) -> bool {
        let Some(jisr) = self
            .app
            .plugins()
            .plugin_as::<opensecond_plugin_connectors::JisrPlugin>(
                opensecond_plugin_connectors::JISR_PLUGIN_ID,
            )
        else {
            return false;
        };
        let repo = external_id
            .and_then(|raw| {
                opensecond_core::work_item::parse_pr_target_ref(raw).map(|(repo, _)| repo)
            })
            .unwrap_or_default();
        match jisr.reconcile_pr_for_thread(&repo, number, thread_id).await {
            Ok(ran) => ran,
            Err(err) => {
                tracing::debug!(
                    error = %err,
                    number,
                    thread_id = thread_id.get(),
                    "best-effort PR reconciliation after link-pr skipped"
                );
                false
            }
        }
    }

    /// Publishes `thread_updated` with `change_kind` for `thread_id` and its parent, if nested.
    pub async fn cascade_publish_after_task(&self, thread_id: RoomId, change_kind: &str) {
        let parent_id = self
            .app
            .work_items_store()
            .get(thread_id)
            .await
            .ok()
            .flatten()
            .and_then(|item| item.parent_thread_id);
        let mut ids = vec![thread_id];
        if let Some(pid) = parent_id {
            ids.push(pid);
        }
        self.cascade_publish(&ids, change_kind).await;
    }

    /// Deduplicates `thread_ids` and emits `thread_updated` SSE `v=5` events with `change_kind`.
    pub async fn cascade_publish(&self, thread_ids: &[RoomId], change_kind: &str) {
        let mut seen = BTreeSet::new();
        for &tid in thread_ids {
            if seen.insert(tid) {
                Box::pin(
                    self.app
                        .sync()
                        .publish_thread_with_kind(tid, false, Some(change_kind)),
                )
                .await;
            }
        }
    }

    async fn require_detail(
        &self,
        thread_id: RoomId,
        names: &NameBook,
    ) -> Result<WorkItemDetail, WorkItemServiceError> {
        let record = self
            .app
            .work_items_store()
            .get_detail(thread_id, false)
            .await?
            .ok_or_else(|| {
                WorkItemServiceError::NotFound(format!(
                    "work item thread-{} not found",
                    thread_id.get()
                ))
            })?;
        Ok(project_detail(&self.app, &record, names).await)
    }

    async fn resolve_thread_id(&self, id_ref: &str) -> Result<RoomId, WorkItemServiceError> {
        let trimmed = id_ref.trim();
        if trimmed.is_empty() {
            return Err(WorkItemServiceError::Invalid(
                "thread id must not be empty".to_owned(),
            ));
        }
        let lower = trimmed.to_ascii_lowercase();
        let key_prefix = opensecond_core::task::wire::KEY_PREFIX.to_ascii_lowercase();
        if let Some(rest) = lower
            .strip_prefix("task:")
            .or_else(|| lower.strip_prefix(&key_prefix))
        {
            let id = rest
                .trim()
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| WorkItemServiceError::Invalid("invalid task id".to_owned()))?;
            let task_id = TaskId::new(id);
            if self
                .app
                .tasks()
                .get_task_row(task_id)
                .await
                .map_err(|e| match e {
                    crate::services::tasks::TaskError::Db(db) => WorkItemServiceError::Database(db),
                    crate::services::tasks::TaskError::Refused(msg) => {
                        WorkItemServiceError::Invalid(msg)
                    }
                })?
                .is_none()
            {
                return Err(WorkItemServiceError::NotFound(format!(
                    "thread for task {id} not found"
                )));
            }
            let room = self
                .app
                .tasks()
                .ensure_thread_room(task_id)
                .await
                .map_err(|e| WorkItemServiceError::Invalid(e.to_string()))?
                .ok_or_else(|| {
                    WorkItemServiceError::NotFound(format!("thread for task {id} not found"))
                })?;
            return Ok(room.id);
        }
        let numeric = lower
            .strip_prefix("thread-")
            .or_else(|| lower.strip_prefix("room:"))
            .unwrap_or(trimmed);
        let id = numeric
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| WorkItemServiceError::Invalid("invalid thread id".to_owned()))?;
        Ok(RoomId::new(id))
    }

    async fn resolve_and_authorize(
        &self,
        id_ref: &str,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<(RoomId, SpaceId, Option<RoomId>), WorkItemServiceError> {
        let thread_id = self.resolve_thread_id(id_ref).await?;
        let item = self
            .app
            .work_items_store()
            .get(thread_id)
            .await?
            .ok_or_else(|| {
                WorkItemServiceError::NotFound(format!(
                    "work item thread-{} not found",
                    thread_id.get()
                ))
            })?;
        self.check_space_access(item.space_id, caller, caller_scope)
            .await?;
        if let WorkItemCaller::Agent {
            bound_thread_id: Some(bound),
            ..
        } = caller
            && *bound != thread_id
        {
            return Err(WorkItemServiceError::forbidden(
                "thread_scope_mismatch",
                "execution token is bound to a different thread",
            ));
        }
        Ok((thread_id, item.space_id, item.parent_thread_id))
    }

    async fn check_space_access(
        &self,
        target_space: SpaceId,
        caller: &WorkItemCaller,
        caller_scope: Option<RoomId>,
    ) -> Result<(), WorkItemServiceError> {
        if let WorkItemCaller::Agent {
            space_id, is_guest, ..
        } = caller
        {
            if *is_guest {
                return Err(WorkItemServiceError::forbidden(
                    "guest_forbidden",
                    "cross-space guests cannot access or mutate work items",
                ));
            }
            if *space_id != target_space {
                return Err(WorkItemServiceError::forbidden(
                    "cross_space_forbidden",
                    "agent cannot access work items across Spaces",
                ));
            }
        }
        if let Some(scope_room) = caller_scope {
            let scope_space = self
                .app
                .agent_turns()
                .scopes()
                .snapshot()
                .await?
                .metas
                .get(&scope_room)
                .map(|m| m.space);
            match scope_space {
                Some(space) if space == target_space => {}
                _ => {
                    return Err(WorkItemServiceError::forbidden(
                        "cross_space_forbidden",
                        "calling scope cannot access work items across Spaces",
                    ));
                }
            }
        }
        Ok(())
    }

    fn require_lead_or_owner(
        caller: &WorkItemCaller,
        assignments: &[StoredWorkAssignment],
    ) -> Result<(), WorkItemServiceError> {
        match caller {
            WorkItemCaller::HumanOwner { .. } => Ok(()),
            WorkItemCaller::Agent { agent_id, .. } => {
                let is_lead = assignments.iter().any(|a| {
                    a.role == AssignmentRole::Lead
                        && a.principal_kind == PrincipalKind::Agent
                        && a.agent_id.as_ref() == Some(agent_id)
                });
                if is_lead {
                    Ok(())
                } else {
                    Err(WorkItemServiceError::forbidden(
                        "lead_or_owner_required",
                        "only the assigned lead or human owner may perform this action",
                    ))
                }
            }
        }
    }

    fn require_assigned_or_owner(
        caller: &WorkItemCaller,
        assignments: &[StoredWorkAssignment],
    ) -> Result<(), WorkItemServiceError> {
        match caller {
            WorkItemCaller::HumanOwner { .. } => Ok(()),
            WorkItemCaller::Agent { agent_id, .. } => {
                let assigned = assignments.iter().any(|a| {
                    a.principal_kind == PrincipalKind::Agent
                        && a.agent_id.as_ref() == Some(agent_id)
                });
                if assigned {
                    Ok(())
                } else {
                    Err(WorkItemServiceError::forbidden(
                        "assignment_required",
                        "only an assigned agent or human owner may link pull requests",
                    ))
                }
            }
        }
    }
}
