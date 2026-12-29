//! MCP `thread_delegate` tool for parallel fan-out delegation under the 8-state engine.
//!
//! Enforces `allow_reentry: true` rejection on all Agent MCP calls with HTTP `403` and error code
//! `"human_owner_required"`.

use opensecond_api::delegation::{
    DelegateChildSpec, DelegateThreadRequest, DependencyFailurePolicy, RollupPolicy,
};
use opensecond_api::ids::ConfiguredAgentId;
use opensecond_core::agents::AgentId;
use serde::Deserialize;

use super::thread_ops::{ThreadArg, resolve_thread};
use super::{Tool, ToolContext, ToolError, ToolOutput};
use crate::services::delegation::{DelegateCaller, DelegationServiceError};

/// Arguments for one delegated child inside `thread_delegate`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct DelegateChildArg {
    /// Concise child Thread title.
    #[garde(length(chars, min = 1, max = 500))]
    title: String,
    /// Brief instructions for the child Thread.
    #[serde(default)]
    #[garde(length(chars, max = 20_000))]
    brief: String,
    /// Assigned Agent id.
    #[serde(alias = "assigneeAgentId")]
    #[garde(skip)]
    assignee_agent_id: String,
    /// Zero-based sibling indices that must complete before this child runs.
    #[serde(default, alias = "dependsOnIndices")]
    #[garde(skip)]
    depends_on_indices: Vec<usize>,
    /// Optional allocated USD execution budget in cents.
    #[serde(default, alias = "budgetAllocatedCents")]
    #[garde(skip)]
    budget_allocated_cents: Option<u64>,
    /// Invite target Agent as an isolated `thread_guest`.
    #[serde(default)]
    #[garde(skip)]
    guest: bool,
    /// Optional runtime kind (`chat_turn`, `guarded_worker`, `coding_runner`, `cloud_vm`).
    #[serde(default, alias = "runtimeKind")]
    #[garde(length(max = 32))]
    runtime_kind: Option<String>,
}

/// Arguments for `thread_delegate`.
#[derive(Clone, Debug, Deserialize, utoipa::ToSchema, garde::Validate)]
pub(crate) struct ThreadDelegateArgs {
    /// Parent bounded Thread (`<id>`, `thread-<id>`, or `T-<n>`); omit inside a Thread.
    #[serde(default, alias = "parentThreadId")]
    #[garde(skip)]
    parent: Option<ThreadArg>,
    /// Child Threads to create (`1..=6`).
    #[garde(dive)]
    children: Vec<DelegateChildArg>,
    /// Optional concise group title.
    #[serde(default, alias = "summaryTitle")]
    #[garde(length(chars, max = 200))]
    summary_title: Option<String>,
    /// Rollup policy (`on_all_siblings_terminal`, `on_each_terminal`, `manual`).
    #[serde(default, alias = "rollupPolicy")]
    #[garde(skip)]
    rollup_policy: Option<String>,
    /// Dependency failure policy (`cancel_dependents`, `block_dependents`).
    #[serde(default, alias = "dependencyFailurePolicy")]
    #[garde(skip)]
    dependency_failure_policy: Option<String>,
    /// Whether the first failure cancels remaining siblings.
    #[serde(default, alias = "failFast")]
    #[garde(skip)]
    fail_fast: bool,
    /// Suspend parent into `waiting_children` (releases concurrency slot).
    #[serde(default = "default_true", alias = "suspendParent")]
    #[garde(skip)]
    suspend_parent: bool,
    /// Human-only override; ALWAYS rejected with HTTP `403 human_owner_required` over Agent MCP.
    #[serde(default, alias = "allowReentry")]
    #[garde(skip)]
    allow_reentry: bool,
}

const fn default_true() -> bool {
    true
}

/// Delegates one or more child bounded Threads under a parent Thread.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ThreadDelegate;

impl Tool for ThreadDelegate {
    type Args = ThreadDelegateArgs;

    fn name(&self) -> &'static str {
        "thread_delegate"
    }

    fn description(&self) -> &'static str {
        "Delegate 1..=6 child bounded Threads under a parent Thread with optional sibling \
         dependencies (`depends_on_indices`), USD budget allocations, and automatic rollup. \
         `allow_reentry: true` is forbidden for agent callers (returns 403 human_owner_required)."
    }

    async fn call(
        &self,
        ctx: &ToolContext,
        a: ThreadDelegateArgs,
    ) -> Result<ToolOutput, ToolError> {
        super::ensure_not_guest_or_revoked(ctx, self.name()).await?;
        // Hard guard before resolving parent: agents may NEVER self-reenter.
        if a.allow_reentry {
            return Err(ToolError::Forbidden {
                code: "human_owner_required",
                message: "allow_reentry requires a human owner HTTP request".to_owned(),
            });
        }
        let parent_room = match a.parent.as_ref() {
            Some(arg) => resolve_thread(ctx, Some(arg), false).await?.0,
            None => match ctx.thread {
                Some(tid) => tid,
                None => ctx.room,
            },
        };
        let rollup_policy = match a.rollup_policy.as_deref() {
            None | Some("on_all_siblings_terminal") => RollupPolicy::OnAllSiblingsTerminal,
            Some("on_each_terminal") => RollupPolicy::OnEachTerminal,
            Some("manual") => RollupPolicy::Manual,
            Some(other) => {
                return Err(ToolError::refused(format!(
                    "invalid rollup_policy `{other}`"
                )));
            }
        };
        let dependency_failure_policy = match a.dependency_failure_policy.as_deref() {
            None | Some("cancel_dependents") => DependencyFailurePolicy::CancelDependents,
            Some("block_dependents") => DependencyFailurePolicy::BlockDependents,
            Some(other) => {
                return Err(ToolError::refused(format!(
                    "invalid dependency_failure_policy `{other}`"
                )));
            }
        };
        let req = DelegateThreadRequest {
            children: a
                .children
                .into_iter()
                .map(|c| DelegateChildSpec {
                    title: c.title,
                    brief: c.brief,
                    assignee_agent_id: ConfiguredAgentId::new(c.assignee_agent_id),
                    depends_on_indices: c.depends_on_indices,
                    budget_allocated_cents: c.budget_allocated_cents,
                    guest: c.guest,
                    runtime_kind: c.runtime_kind,
                })
                .collect(),
            summary_title: a.summary_title,
            rollup_policy,
            dependency_failure_policy,
            fail_fast: a.fail_fast,
            suspend_parent: a.suspend_parent,
            allow_reentry: a.allow_reentry,
        };
        let actor_agent_id = ctx
            .identity
            .as_ref()
            .map_or(AgentId::MAIN, |id| id.actor_agent_id.clone());
        let reply = ctx
            .app
            .delegation()
            .delegate(
                &format!("thread-{}", parent_room.get()),
                req,
                DelegateCaller::AgentMcp { actor_agent_id },
            )
            .await
            .map_err(|err| match err {
                DelegationServiceError::HumanOwnerRequired => ToolError::Forbidden {
                    code: "human_owner_required",
                    message: err.to_string(),
                },
                DelegationServiceError::Refused(refusal) if refusal.http_status() == 403 => {
                    ToolError::Forbidden {
                        code: refusal.code(),
                        message: refusal.to_string(),
                    }
                }
                other => ToolError::refused(other.to_string()),
            })?;
        ToolOutput::json(&reply)
    }
}

pub(super) fn register(reg: &mut crate::plugins::tool_registry::CoreToolRegistrar) {
    use crate::plugins::tool_registry::CoreToolScope::AgentBase;
    reg.register_room_eager(ThreadDelegate, &[AgentBase]);
}
