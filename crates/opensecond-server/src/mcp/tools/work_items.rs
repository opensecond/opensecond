// License: PolyForm-Noncommercial-1.0.0

//! Work-item lifecycle MCP tools (`thread_link_pr`, `thread_add_check`, `thread_link_relation`,
//! `thread_assign_helper`) and shared completion-outcome formatting.

use opensecond_api::ids::{ConfiguredAgentId, RoomId as ApiRoomId};
use opensecond_api::work_items::{
    ActorKind, AddWorkCheckRequest, AddWorkRelationRequest, AssignmentRole, CheckKind,
    LinkPrEvidenceRequest, RelationKind, UpsertWorkAssignmentRequest,
};
use opensecond_core::agents::AgentId;
use opensecond_core::work_item::WorkActor;
use opensecond_core::{RoomId, SpaceId};
use serde::Deserialize;
use serde_json::json;

use super::thread_ops::{ThreadArg, resolve_thread};
use super::{Tool, ToolContext, ToolError, ToolOutput, ensure_not_guest_or_revoked};
use crate::services::tasks::TaskDoneOutcome;
use crate::services::work_items::{WorkItemCaller, WorkItemServiceError};

/// Resolves an authenticated MCP agent actor with `is_lead = false` always (verified by store).
pub(super) fn mcp_work_actor(ctx: &ToolContext) -> WorkActor {
    let agent_id = ctx
        .identity
        .as_ref()
        .map_or(AgentId::MAIN.as_str(), |id| id.actor_agent_id.as_str());
    WorkActor::agent(agent_id, false)
}

/// Authorizes an MCP task mutation (`task_done`, `task_update`, `RunnerDone`) against guest
/// status, room membership, `bound_thread_id`, and caller Space containment.
pub(super) async fn authorize_task_mutation(
    ctx: &ToolContext,
    tool_name: &str,
    task_id: opensecond_core::task::TaskId,
) -> Result<RoomId, ToolError> {
    ensure_not_guest_or_revoked(ctx, tool_name).await?;
    let room_id = ctx.app.tasks().scope_of(task_id).await?;
    if let Some(identity) = ctx.identity.as_ref() {
        if identity.is_guest() {
            return Err(ToolError::refused(format!(
                "cross-space guests cannot call `{tool_name}`"
            )));
        }
        if let Some(bound_thread_id) = identity.thread_id
            && bound_thread_id != room_id
        {
            return Err(ToolError::refused(format!(
                "execution token is bound to thread-{}, cannot mutate thread-{}",
                bound_thread_id.get(),
                room_id.get()
            )));
        }
        let task_space = match ctx
            .app
            .work_items_store()
            .get(room_id)
            .await
            .map_err(ToolError::failed)?
            .map(|item| item.space_id)
        {
            Some(space) => Some(space),
            None => ctx
                .app
                .agent_turns()
                .scopes()
                .snapshot()
                .await
                .map_err(ToolError::failed)?
                .metas
                .get(&room_id)
                .map(|m| m.space),
        };
        if task_space != Some(identity.space_id) {
            return Err(ToolError::refused(
                "cannot mutate tasks across Space boundaries",
            ));
        }
    }
    Ok(room_id)
}

async fn mcp_work_caller(ctx: &ToolContext) -> Result<WorkItemCaller, ToolError> {
    ensure_not_guest_or_revoked(ctx, "work_item").await?;
    if let Some(ref identity) = ctx.identity {
        return Ok(WorkItemCaller::Agent {
            agent_id: identity.actor_agent_id.clone(),
            space_id: identity.space_id,
            bound_thread_id: identity.thread_id,
            is_guest: identity.is_guest,
        });
    }
    let space_id = ctx
        .app
        .agent_turns()
        .scopes()
        .snapshot()
        .await
        .ok()
        .and_then(|snap| snap.metas.get(&ctx.room).map(|m| m.space))
        .unwrap_or(SpaceId::PERSONAL);
    Ok(WorkItemCaller::Agent {
        agent_id: AgentId::MAIN,
        space_id,
        bound_thread_id: None,
        is_guest: false,
    })
}

fn map_service_err(err: &WorkItemServiceError) -> ToolError {
    ToolError::refused(err.to_string())
}

/// Formats a [`TaskDoneOutcome`] for MCP tools, returning structured JSON with `unmetChecks` when
/// required checks or children demoted the request to `in_review`.
pub(super) async fn format_done_outcome(
    ctx: &ToolContext,
    room_id: RoomId,
    outcome: TaskDoneOutcome,
    closed_text: String,
) -> Result<ToolOutput, ToolError> {
    ctx.app
        .work_items()
        .cascade_publish_after_task(room_id, "status")
        .await;
    match outcome {
        TaskDoneOutcome::Closed { .. } => Ok(ToolOutput::text(closed_text)),
        TaskDoneOutcome::DemotedToInReview {
            already_in_review,
            pending_check_ids,
            failed_check_ids,
            open_child_ids,
            ..
        } => {
            let checks = ctx
                .app
                .work_items_store()
                .list_checks(room_id)
                .await
                .unwrap_or_default();
            let unmet_checks: Vec<serde_json::Value> = checks
                .into_iter()
                .filter(|c| pending_check_ids.contains(&c.id) || failed_check_ids.contains(&c.id))
                .map(|c| {
                    json!({
                        "id": c.id,
                        "kind": c.kind.as_str(),
                        "label": c.label,
                        "status": c.status.as_str(),
                    })
                })
                .collect();
            ToolOutput::json(&json!({
                "status": "in_review",
                "threadId": room_id.get(),
                "alreadyInReview": already_in_review,
                "unmetChecks": unmet_checks,
                "pendingCheckIds": pending_check_ids,
                "failedCheckIds": failed_check_ids,
                "openChildIds": open_child_ids,
            }))
        }
    }
}

/// Arguments for `thread_link_pr`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadLinkPrArgs {
    /// Target Thread (`thread-<id>`, id, or `T-<n>`); omit inside a worker/runner.
    #[serde(default)]
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Repository slug (`owner/repo`).
    #[garde(length(chars, min = 3, max = 240))]
    repo: String,
    /// PR number.
    #[garde(range(min = 1))]
    number: u64,
    /// Optional PR URL.
    #[serde(default)]
    #[garde(length(chars, max = 2_000))]
    external_uri: Option<String>,
}

/// Binds a pull request as an unverified claim with pending `pr_merged` and `ci_green` checks.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadLinkPr;

impl Tool for ThreadLinkPr {
    type Args = ThreadLinkPrArgs;

    fn name(&self) -> &'static str {
        "thread_link_pr"
    }

    fn description(&self) -> &'static str {
        "Bind a pull request to a Thread as pending pr_merged/ci_green checks (never marks merged)."
    }

    async fn call(&self, ctx: &ToolContext, a: ThreadLinkPrArgs) -> Result<ToolOutput, ToolError> {
        let caller = mcp_work_caller(ctx).await?;
        let (room_id, _) = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let reply = ctx
            .app
            .work_items()
            .link_pr(
                &format!("thread-{}", room_id.get()),
                LinkPrEvidenceRequest {
                    repo: a.repo,
                    number: a.number,
                    external_uri: a.external_uri,
                },
                &caller,
                Some(ctx.room),
            )
            .await
            .map_err(|err| map_service_err(&err))?;
        ToolOutput::json(&json!({
            "threadId": room_id.get(),
            "evidenceId": reply.evidence.id,
            "trustLevel": reply.evidence.trust_level,
            "prMergedCheckId": reply.pr_merged_check.id,
            "ciGreenCheckId": reply.ci_green_check.id,
        }))
    }
}

/// Arguments for `thread_add_check`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadAddCheckArgs {
    /// Target Thread.
    #[serde(default)]
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Check kind.
    #[garde(skip)]
    kind: CheckKind,
    /// Check label.
    #[garde(length(chars, min = 1, max = 240))]
    label: String,
    /// Optional target ref.
    #[serde(default)]
    #[garde(length(chars, max = 500))]
    target_ref: Option<String>,
    /// Required gate (default true).
    #[serde(default)]
    #[garde(skip)]
    required: Option<bool>,
}

/// Adds a Definition-of-Done check row to a Thread (lead/owner only).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadAddCheck;

impl Tool for ThreadAddCheck {
    type Args = ThreadAddCheckArgs;

    fn name(&self) -> &'static str {
        "thread_add_check"
    }

    fn description(&self) -> &'static str {
        "Add a DoD check to a Thread (lead only)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        a: ThreadAddCheckArgs,
    ) -> Result<ToolOutput, ToolError> {
        let caller = mcp_work_caller(ctx).await?;
        let (room_id, _) = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let reply = ctx
            .app
            .work_items()
            .add_check(
                &format!("thread-{}", room_id.get()),
                AddWorkCheckRequest {
                    kind: a.kind,
                    label: a.label,
                    target_ref: a.target_ref,
                    required: a.required,
                },
                &caller,
                Some(ctx.room),
            )
            .await
            .map_err(|err| map_service_err(&err))?;
        ToolOutput::json(&reply.check)
    }
}

/// Arguments for `thread_link_relation`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadLinkRelationArgs {
    /// Source Thread.
    #[serde(default)]
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Target Thread.
    #[garde(skip)]
    to_thread: ThreadArg,
    /// Relation kind.
    #[garde(skip)]
    kind: RelationKind,
    /// Optional handoff note.
    #[serde(default)]
    #[garde(length(chars, max = 4_000))]
    note: Option<String>,
}

/// Adds a cycle-checked directed relation between same-Space Threads (lead/owner only).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadLinkRelation;

impl Tool for ThreadLinkRelation {
    type Args = ThreadLinkRelationArgs;

    fn name(&self) -> &'static str {
        "thread_link_relation"
    }

    fn description(&self) -> &'static str {
        "Link two same-Space Threads (blocks, depends_on, regression_of, duplicates, relates_to)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        a: ThreadLinkRelationArgs,
    ) -> Result<ToolOutput, ToolError> {
        let caller = mcp_work_caller(ctx).await?;
        let (from_room, _) = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let (to_room, _) = resolve_thread(ctx, Some(&a.to_thread), false).await?;
        let reply = ctx
            .app
            .work_items()
            .add_relation(
                &format!("thread-{}", from_room.get()),
                AddWorkRelationRequest {
                    to_thread_id: ApiRoomId::new(to_room.get()),
                    kind: a.kind,
                    note: a.note,
                },
                &caller,
                Some(ctx.room),
            )
            .await
            .map_err(|err| map_service_err(&err))?;
        ToolOutput::json(&reply.relation)
    }
}

/// Arguments for `thread_assign_helper`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadAssignHelperArgs {
    /// Target Thread.
    #[serde(default)]
    #[garde(skip)]
    thread: Option<ThreadArg>,
    /// Principal kind (`human` or `agent`).
    #[garde(skip)]
    principal_kind: ActorKind,
    /// Agent id (required for `agent`).
    #[serde(default)]
    #[garde(skip)]
    agent_id: Option<String>,
    /// Assignment role.
    #[garde(skip)]
    role: AssignmentRole,
}

/// Adds or replaces a helper or lead role assignment on a Thread (lead/owner only).
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadAssignHelper;

impl Tool for ThreadAssignHelper {
    type Args = ThreadAssignHelperArgs;

    fn name(&self) -> &'static str {
        "thread_assign_helper"
    }

    fn description(&self) -> &'static str {
        "Assign a contributor, reviewer, approver, or lead role on a Thread (lead only)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        a: ThreadAssignHelperArgs,
    ) -> Result<ToolOutput, ToolError> {
        let caller = mcp_work_caller(ctx).await?;
        let (room_id, _) = resolve_thread(ctx, a.thread.as_ref(), false).await?;
        let reply = ctx
            .app
            .work_items()
            .upsert_assignment(
                &format!("thread-{}", room_id.get()),
                UpsertWorkAssignmentRequest {
                    principal_kind: a.principal_kind,
                    agent_id: a.agent_id.map(ConfiguredAgentId::new),
                    role: a.role,
                },
                &caller,
                Some(ctx.room),
            )
            .await
            .map_err(|err| map_service_err(&err))?;
        ToolOutput::json(&reply.assignment)
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::{AgentBase, Runner};
    reg.register_room_eager(ThreadLinkPr, &[Runner, AgentBase]);
    reg.register_room_eager(ThreadAddCheck, &[AgentBase]);
    reg.register_room_eager(ThreadLinkRelation, &[AgentBase]);
    reg.register_room_eager(ThreadAssignHelper, &[AgentBase]);
}
