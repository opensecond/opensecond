//! Worker launch composition, git worktree snapshot capture, and lossless cross-engine
//! handoff execution on quota/rate-limit hits.

use std::path::{Path, PathBuf};
use std::time::Duration;

use opensecond_api::agent_permissions::AgentPermissionMode;
use opensecond_core::RoomId;
use opensecond_core::compute::{
    ActorKind, ComputePolicy, ComputeTarget, DriverKind, GitWorktreeSnapshot, QuotaHit,
    SwarmBudget, SwarmDemand, infer_worker_profile,
};
use opensecond_core::durable::FencedTaskClaim;
use opensecond_core::failover::says_out_of_usage_for;
use opensecond_core::providers::DriverKind as CoreDriverKind;
use opensecond_core::task::{Task, TaskId, Who};
use tokio::process::Command;

use super::engine::{Route, Wanted, WorkerRun};
use super::{WorkerError, WorkerRuntime, WorkerService, engine};
use crate::services::acp::worker::{AcpPolicy, AcpRun, AcpWorkerSession, AcpWorkers};
use crate::services::agent_provider::ProviderEnv;
use crate::services::claude::worker::{AgentWorker, WorkerLaunch, WorkerSession};
use crate::services::compute::handoff::{HandoffPlan, HandoffPlanRequest, task_is_terminal};

const GIT_SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(10);
const MAX_STAT_CHARS: usize = 4_000;

/// Full launch & failover context retained while streaming a local worker turn.
#[derive(Clone)]
pub(super) struct ActiveRunCtx {
    pub(super) task: Task,
    pub(super) agent: Option<AgentWorker>,
    pub(super) thread_room: Option<RoomId>,
    pub(super) folder: PathBuf,
    pub(super) runtime: Option<WorkerRuntime>,
    pub(super) provider: Option<ProviderEnv>,
    pub(super) acp: Option<AcpWorkers>,
    pub(super) token: String,
    pub(super) deny_outward: bool,
    pub(super) persisted_mode: AgentPermissionMode,
    pub(super) target: Option<ComputeTarget>,
    pub(super) policy: Option<ComputePolicy>,
    pub(super) swarm_demand: Option<SwarmDemand>,
}

/// Parameters for launching one CLI or ACP worker process inside a task folder.
pub(super) struct SpawnRunAsk<'a> {
    pub(super) task_id: TaskId,
    pub(super) route: &'a Route,
    pub(super) brief: &'a str,
    pub(super) session: Option<String>,
    pub(super) folder: &'a Path,
    pub(super) ultra: bool,
    pub(super) deny_outward: bool,
    pub(super) agent: Option<AgentWorker>,
    pub(super) fence_token: String,
    pub(super) swarm_budget: Option<SwarmBudget>,
    pub(super) persisted_mode: &'a AgentPermissionMode,
    pub(super) runtime: Option<&'a WorkerRuntime>,
    pub(super) provider: Option<&'a ProviderEnv>,
    pub(super) acp: Option<&'a AcpWorkers>,
    pub(super) token: &'a str,
}

/// Result of attempting a compute handoff after a worker hits a quota limit.
pub(super) enum HandoffOutcome {
    /// A replacement worker started under a new monotonic fence token inside the same folder.
    Continued {
        cli: WorkerRun,
        unit: String,
        claim: FencedTaskClaim,
        target: Box<ComputeTarget>,
        session: Option<String>,
    },
    /// Every permitted compute target is currently cooling down or exhausted.
    Exhausted(String),
}

/// Selects the worker engine [`Route`] for a resolved [`ComputeTarget`], honoring security and
/// ultra stream-counting constraints (`agent.is_some() || ultra` stays on the CLI).
pub(super) fn route_for_target(
    target: Option<&ComputeTarget>,
    wanted_fallback: Wanted,
    acp: Option<&AcpWorkers>,
    agent: Option<AgentWorker>,
    ultra: bool,
) -> Result<Route, WorkerError> {
    let Some(target) = target else {
        return engine::route(wanted_fallback, acp, agent, ultra).map_err(WorkerError::Refused);
    };
    if agent.is_some() || ultra {
        return Ok(if matches!(target.driver, DriverKind::Acp) {
            Route::Cli {
                model: None,
                account: None,
            }
        } else {
            Route::Cli {
                model: Some(target.model.clone()),
                account: Some(target.instance_id.clone()),
            }
        });
    }
    match target.driver {
        DriverKind::Acp => {
            engine::route(Wanted::Acp(Some(target.model.clone())), acp, agent, ultra)
                .map_err(WorkerError::Refused)
        }
        DriverKind::Claude | DriverKind::Codex | DriverKind::OpenCode | DriverKind::Http => {
            Ok(Route::Cli {
                model: Some(target.model.clone()),
                account: Some(target.instance_id.clone()),
            })
        }
    }
}

/// Determines whether a finished worker turn represents a quota/rate-limit failure.
pub(super) fn detect_quota_hit(
    driver: &CoreDriverKind,
    rate_hit: Option<&QuotaHit>,
    is_error: bool,
    result_text: &str,
) -> Option<QuotaHit> {
    if says_out_of_usage_for(driver, result_text) {
        let mut hit = rate_hit.cloned().unwrap_or(QuotaHit {
            kind: "usage_limit".to_owned(),
            retry_after_ms: None,
            reset_at_ms: None,
            message: String::new(),
        });
        if !result_text.trim().is_empty() {
            hit.message = result_text.chars().take(300).collect();
        }
        return Some(hit);
    }
    if (is_error || result_text.trim().is_empty())
        && let Some(hit) = rate_hit
    {
        return Some(hit.clone());
    }
    None
}

async fn run_git(folder: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(folder)
        .args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(GIT_SNAPSHOT_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// Captures a best-effort [`GitWorktreeSnapshot`] for `folder` if it is a git working tree.
pub(super) async fn capture_local_worktree(folder: &Path) -> Option<GitWorktreeSnapshot> {
    if run_git(folder, &["rev-parse", "--is-inside-work-tree"])
        .await
        .as_deref()
        != Some("true")
    {
        return None;
    }
    let branch = run_git(folder, &["rev-parse", "--abbrev-ref", "HEAD"])
        .await
        .unwrap_or_else(|| "HEAD".to_owned());
    let head_sha = run_git(folder, &["rev-parse", "HEAD"])
        .await
        .unwrap_or_default();
    let status = run_git(folder, &["status", "--porcelain"])
        .await
        .unwrap_or_default();
    let mut staged_files = Vec::new();
    let mut untracked_files = Vec::new();
    for line in status.lines().filter(|l| l.len() >= 4) {
        let code = &line[..2];
        let path = line[3..].trim().to_owned();
        if code == "??" {
            untracked_files.push(path);
        } else {
            staged_files.push(path);
        }
    }
    let diff_stat = run_git(folder, &["diff", "--stat"])
        .await
        .unwrap_or_default();
    let unstaged_diff_stat: String = diff_stat.chars().take(MAX_STAT_CHARS).collect();
    Some(GitWorktreeSnapshot {
        worktree_path: folder.display().to_string(),
        branch,
        base_sha: head_sha.clone(),
        head_sha,
        staged_files,
        unstaged_diff_stat,
        untracked_files,
    })
}

impl WorkerService {
    /// Launches either a CLI or ACP worker run with fence and swarm environment metadata.
    pub(super) fn spawn_worker_run(
        &self,
        ask: &SpawnRunAsk<'_>,
    ) -> Result<(WorkerRun, Option<String>), WorkerError> {
        match ask.route {
            Route::Cli { model, account } => {
                let runtime = ask.runtime.ok_or_else(|| {
                    WorkerError::Refused("this server runs no workers".to_owned())
                })?;
                let kept_account = account
                    .clone()
                    .filter(|wanted| runtime.config.accounts.iter().any(|a| &a.id == wanted))
                    .or_else(|| runtime.config.accounts.first().map(|a| a.id.clone()));
                let launch = runtime.config.launch_with_permissions(
                    &WorkerLaunch {
                        brief: ask.brief.to_owned(),
                        resume: ask.session.clone(),
                        ultra: ask.ultra,
                        deny_outward: ask.deny_outward,
                        model: model.clone(),
                        folder: ask.folder.to_path_buf(),
                        account: kept_account.clone(),
                        agent: ask.agent,
                        fence_token: Some(ask.fence_token.clone()),
                        swarm_budget: ask.swarm_budget.clone(),
                    },
                    ask.token,
                    ask.provider,
                    Some(ask.persisted_mode.clone()),
                );
                let cli = WorkerSession::start(runtime.spawner.as_ref(), &launch, ask.brief)
                    .map_err(|error| WorkerError::Refused(error.to_string()))?;
                Ok((WorkerRun::Cli(cli), kept_account))
            }
            Route::Acp { model } => {
                let acp = ask.acp.ok_or_else(|| {
                    WorkerError::Refused("the ACP agent isn't set up on this server".to_owned())
                })?;
                let run = AcpRun {
                    brief: ask.brief.to_owned(),
                    resume: ask
                        .session
                        .as_deref()
                        .and_then(crate::services::acp::worker::acp_session)
                        .map(str::to_owned),
                    model: model.clone().or_else(|| acp.config.models.first().cloned()),
                    folder: ask.folder.to_path_buf(),
                    token: ask.token.to_owned(),
                    policy: AcpPolicy {
                        deny_outward: ask.deny_outward,
                        agent: ask.agent,
                        open: crate::services::agent_permissions::resolve(
                            ask.persisted_mode,
                            acp.config.permission_mode.as_deref(),
                        )
                        .allows_all(),
                    },
                };
                let session = AcpWorkerSession::start(acp, run, self.gate_for(ask.task_id))
                    .map_err(|error| WorkerError::Refused(error.to_string()))?;
                Ok((WorkerRun::Acp(Box::new(session)), None))
            }
        }
    }

    /// Orchestrates same-family resume or lossless cross-engine handoff after a worker hits a quota limit.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "handoff needs active lease, worktree context, and accumulated failed targets"
    )]
    pub(super) async fn attempt_handoff(
        &self,
        ctx: &ActiveRunCtx,
        from_target: &ComputeTarget,
        policy: &ComputePolicy,
        quota_hit: &QuotaHit,
        failed_targets: &mut Vec<(String, String)>,
        active_claim: &FencedTaskClaim,
        session_seen: Option<&str>,
    ) -> Result<HandoffOutcome, WorkerError> {
        let Some(compute) = self.inner.compute.get().cloned() else {
            return Ok(HandoffOutcome::Exhausted(quota_hit.message.clone()));
        };
        let id = ctx.task.id;
        let task_now = self.task(id).await?;
        if task_is_terminal(task_now.status) {
            return Ok(HandoffOutcome::Exhausted(
                "task became terminal before handoff".to_owned(),
            ));
        }

        compute.release_session(&from_target.device, &from_target.instance_id);
        let from_key = (from_target.device.clone(), from_target.instance_id.clone());
        if !failed_targets.iter().any(|k| k == &from_key) {
            failed_targets.push(from_key);
        }

        let worktree = capture_local_worktree(&ctx.folder).await;
        let predicted_fence = active_claim.fence.get().saturating_add(1);
        let actor = ActorKind::TaskWorker {
            profile: infer_worker_profile(
                &task_now.title,
                task_now.body.as_deref(),
                task_now.ultra,
            ),
            task_id: id.get(),
        };
        let plan = compute
            .plan_handoff(HandoffPlanRequest {
                task: &task_now,
                from_target,
                quota_hit,
                worktree,
                failed_targets: failed_targets.clone(),
                fence_token: predicted_fence,
                actor,
                policy: policy.clone(),
                swarm_demand: ctx.swarm_demand.clone(),
                swarm_caps: self.inner.parts.limits.to_swarm_caps(),
                room_id: ctx.thread_room,
                session_id: session_seen.map(str::to_owned),
                extra_secrets: &[],
            })
            .await
            .map_err(|error| WorkerError::Refused(error.to_string()))?;

        let (decision, directive, cross_handoff, swarm) = match plan {
            HandoffPlan::Exhausted { reason, .. } => {
                if let Err(error) = self.tasks().note(id, Who::Assistant, &reason, false).await {
                    tracing::debug!(%error, task = id.get(), "could not record exhausted handoff note");
                }
                return Ok(HandoffOutcome::Exhausted(reason));
            }
            HandoffPlan::SameFamily {
                decision,
                directive,
                swarm,
            } => (decision, directive, None, swarm),
            HandoffPlan::CrossEngine {
                decision,
                directive,
                handoff,
                swarm,
            } => (decision, directive, Some(handoff), swarm),
        };

        let next_route = route_for_target(
            Some(&decision.selected),
            Wanted::Nothing,
            ctx.acp.as_ref(),
            ctx.agent,
            task_now.ultra,
        )?;
        let resume_session = if cross_handoff.is_none() {
            session_seen
                .filter(|s| next_route.resumes(s))
                .map(str::to_owned)
        } else {
            None
        };
        let brief = match &cross_handoff {
            Some(handoff) => handoff.user_turn_envelope.clone(),
            None => self
                .brief(
                    &task_now,
                    Some("The previous compute target hit a quota limit. Continue this task seamlessly from the current state."),
                    resume_session.is_some(),
                    ctx.agent.is_none(),
                )
                .await?,
        };

        let ms = self.now().as_millisecond();
        let next_unit = format!("worker-{}-h{ms}", id.get());
        let next_claim = self.claim_for_start(id, &next_unit)?;
        let ask = SpawnRunAsk {
            task_id: id,
            route: &next_route,
            brief: &brief,
            session: resume_session.clone(),
            folder: &ctx.folder,
            ultra: task_now.ultra,
            deny_outward: ctx.deny_outward,
            agent: ctx.agent,
            fence_token: next_claim.fence.get().to_string(),
            swarm_budget: directive.swarm_budget.clone(),
            persisted_mode: &ctx.persisted_mode,
            runtime: ctx.runtime.as_ref(),
            provider: ctx.provider.as_ref(),
            acp: ctx.acp.as_ref(),
            token: &ctx.token,
        };
        let (cli, kept_account) = match self.spawn_worker_run(&ask) {
            Ok(spawned) => spawned,
            Err(error) => {
                let release_res = self.live().claims.release(&next_claim, self.now());
                drop(release_res);
                return Err(error);
            }
        };

        compute.acquire_session(&decision.selected.device, &decision.selected.instance_id);
        if let Some(budget) = directive.swarm_budget.as_ref()
            && let Err(error) = self
                .set_run_swarm_budget(
                    id,
                    Some(budget.clone()),
                    swarm.as_ref().map(|s| s.reason.clone()),
                )
                .await
        {
            tracing::debug!(%error, task = id.get(), "could not update swarm budget on handoff");
        }
        {
            let mut live = self.live();
            if let Some(running) = live.running.get_mut(&id.get()) {
                running.unit.clone_from(&next_unit);
                running.session.clone_from(&resume_session);
                running.account = kept_account;
                running.claim = next_claim.clone();
            }
        }
        if let Err(error) = self
            .inner
            .store
            .set_worker(id, Some(next_unit.clone()), resume_session.clone())
            .await
        {
            tracing::debug!(%error, task = id.get(), "could not persist handoff worker metadata");
        }
        let kind_label = if cross_handoff.is_some() {
            "Cross-engine handoff"
        } else {
            "Failover resume"
        };
        let note = format!(
            "{kind_label}: {} -> {}/{} ({})",
            from_target.instance_id,
            decision.selected.device,
            decision.selected.instance_id,
            decision.selected.model
        );
        if let Err(error) = self.tasks().note(id, Who::Assistant, &note, false).await {
            tracing::debug!(%error, task = id.get(), "could not record handoff task note");
        }

        Ok(HandoffOutcome::Continued {
            cli,
            unit: next_unit,
            claim: next_claim,
            target: Box::new(decision.selected),
            session: resume_session,
        })
    }
}
