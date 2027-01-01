//! Lossless cross-engine task handoff planning on quota/rate-limit exhaustion.

use std::collections::BTreeSet;

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::compute::{
    ActorKind, ComputeDecision, ComputeDirective, ComputePolicy, ComputeRequest, ComputeTarget,
    GitWorktreeSnapshot, HandoffContext, HandoffDirective, HysteresisConfig, MAX_HANDOFF_CHARS,
    PlanStepSnapshot, QuotaHit, SwarmCaps, SwarmDecision, SwarmDemand, build_scrubbed_handoff,
    select_compute,
};
use opensecond_core::failover::FailoverEvent;
use opensecond_core::providers::continuation::ContinuationOutcome;
use opensecond_core::task::{Status, Task};

use super::ComputeError;

/// Maximum cross-engine or same-family handoffs attempted per worker turn.
pub const MAX_HANDOFFS_PER_TURN: usize = 3;

/// Plan produced by [`super::ComputeService::plan_handoff`] after a worker hits a quota limit.
#[derive(Clone, Debug)]
pub enum HandoffPlan {
    /// Replacement target shares the same `continuationFamily` (transcript relink or shared store).
    SameFamily {
        /// Selected replacement target and routing decision.
        decision: ComputeDecision,
        /// Authoritative directive for the replacement worker.
        directive: ComputeDirective,
        /// Computed swarm decision, if demand was supplied.
        swarm: Option<SwarmDecision>,
    },
    /// Replacement target uses a different engine family and receives a scrubbed `[Handoff]`.
    CrossEngine {
        /// Selected replacement target and routing decision.
        decision: ComputeDecision,
        /// Authoritative directive for the replacement worker.
        directive: ComputeDirective,
        /// Bounded, secret-scrubbed handoff directive carrying preserved git worktree state.
        handoff: HandoffDirective,
        /// Computed swarm decision, if demand was supplied.
        swarm: Option<SwarmDecision>,
    },
    /// Every permitted fallback target is exhausted or cooling down.
    Exhausted {
        /// Earliest Unix epoch milliseconds when a target may recover, if known.
        retry_after_ms: Option<i64>,
        /// Human-readable reason for task notes and logs.
        reason: String,
    },
}

/// Parameters required to plan a failover or cross-engine handoff for a bounded task.
#[derive(Clone, Debug)]
pub struct HandoffPlanRequest<'a> {
    /// Bounded task being executed.
    pub task: &'a Task,
    /// Active target that hit a limit.
    pub from_target: &'a ComputeTarget,
    /// Quota hit reported by the runner or CLI stream.
    pub quota_hit: &'a QuotaHit,
    /// Captured git worktree snapshot, when the task runs in a worktree.
    pub worktree: Option<GitWorktreeSnapshot>,
    /// `(device, instanceId)` targets already tried or exhausted in this turn.
    pub failed_targets: Vec<(String, String)>,
    /// Current fence token for the new successor worker claim.
    pub fence_token: u64,
    /// Workload actor (`TeamLead` or `TaskWorker`).
    pub actor: ActorKind,
    /// Policy governing failover and cross-provider handoff.
    pub policy: ComputePolicy,
    /// Optional swarm demand for recomputing worker concurrency budget.
    pub swarm_demand: Option<SwarmDemand>,
    /// Server-enforced swarm limits.
    pub swarm_caps: SwarmCaps,
    /// Optional room associated with this task (used in `failover_events`).
    pub room_id: Option<RoomId>,
    /// Session id that hit the limit, if known.
    pub session_id: Option<String>,
    /// Extra secrets to scrub from `[Handoff]` notes and diffs.
    pub extra_secrets: &'a [String],
}

impl super::ComputeService {
    /// Records the quota hit on `req.from_target` and plans either same-family resume,
    /// lossless cross-engine handoff, or clean exhaustion.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`] if reading task plans/notes or recording hysteresis/failover fails.
    #[expect(
        clippy::too_many_lines,
        reason = "coordinates quota recording, routing, and same-family/cross-engine handoff in one flow"
    )]
    pub async fn plan_handoff(
        &self,
        req: HandoffPlanRequest<'_>,
    ) -> Result<HandoffPlan, ComputeError> {
        let HandoffPlanRequest {
            task,
            from_target,
            quota_hit,
            worktree,
            mut failed_targets,
            fence_token,
            actor,
            policy,
            swarm_demand,
            swarm_caps,
            room_id,
            session_id,
            extra_secrets,
        } = req;

        let now = self.clock().now();
        let now_ms = now.as_millisecond();
        let from_key = (from_target.device.clone(), from_target.instance_id.clone());
        self.record_quota_hit(&from_key.0, &from_key.1, quota_hit, policy.max_cooldown_ms)
            .await?;
        if !failed_targets.iter().any(|k| k == &from_key) {
            failed_targets.push(from_key.clone());
        }

        let space_id = self.task_space_id(task).await?;
        let grants = self.effective_grants_for_space(space_id).await?;
        let snapshots = self
            .hydrate_snapshots(now, policy.max_cooldown_ms, true)
            .await?;

        let compute_req = ComputeRequest {
            space_id: space_id.get(),
            actor: actor.clone(),
            policy: policy.clone(),
            grants,
            snapshots,
            current_target: Some(from_key.clone()),
            exclude_targets: failed_targets,
            prefer_low_cost: false,
            swarm_demand,
            swarm_caps,
            hysteresis: HysteresisConfig::default(),
            now_ms,
        };

        let decision = match select_compute(&compute_req) {
            Ok(decision) => decision,
            Err(opensecond_core::compute::RoutingError::AllPermittedTargetsExhausted {
                earliest_recovery_ms,
            }) => {
                return self
                    .record_exhausted(
                        &policy,
                        from_target,
                        room_id,
                        session_id,
                        quota_hit,
                        earliest_recovery_ms,
                        now,
                    )
                    .await;
            }
            Err(err) => {
                return self
                    .record_exhausted(
                        &policy,
                        from_target,
                        room_id,
                        session_id,
                        quota_hit,
                        None,
                        now,
                    )
                    .await
                    .map(|plan| match plan {
                        HandoffPlan::Exhausted { retry_after_ms, .. } => HandoffPlan::Exhausted {
                            retry_after_ms,
                            reason: err.to_string(),
                        },
                        other => other,
                    });
            }
        };

        let swarm_budget = decision.swarm.as_ref().map(|sw| {
            opensecond_core::compute::SwarmBudget::from_decision(sw, swarm_caps.max_run_tokens)
        });
        let swarm = decision.swarm.clone();
        let directive = ComputeDirective {
            directive_id: self.next_directive_id(),
            space_id: space_id.get(),
            actor,
            target: decision.selected.clone(),
            fence_token: Some(fence_token),
            swarm_budget,
            strict_directive: true,
        };

        let same_family = !decision.requires_cross_engine_handoff
            && decision.selected.continuation_family == from_target.continuation_family;
        if same_family {
            self.record_failover_event(
                &policy.id,
                from_target,
                Some(&decision.selected),
                room_id,
                session_id,
                quota_hit,
                ContinuationOutcome::StartedAfresh,
                Some(format!(
                    "failover within {} from {}/{} to {}/{}",
                    decision.selected.continuation_family,
                    from_target.device,
                    from_target.instance_id,
                    decision.selected.device,
                    decision.selected.instance_id
                )),
                None,
                now,
            )
            .await;
            return Ok(HandoffPlan::SameFamily {
                decision,
                directive,
                swarm,
            });
        }

        let handoff = self
            .build_task_handoff(
                task,
                from_target,
                &decision.selected,
                fence_token,
                quota_hit,
                worktree,
                extra_secrets,
            )
            .await?;

        self.record_failover_event(
            &policy.id,
            from_target,
            Some(&decision.selected),
            room_id,
            session_id,
            quota_hit,
            ContinuationOutcome::CrossEngineHandoff,
            Some(format!(
                "cross-engine handoff {} ({}) -> {} ({}) at fence {}",
                from_target.instance_id,
                from_target.continuation_family,
                decision.selected.instance_id,
                decision.selected.continuation_family,
                fence_token
            )),
            None,
            now,
        )
        .await;

        Ok(HandoffPlan::CrossEngine {
            decision,
            directive,
            handoff,
            swarm,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "builds scrubbed HandoffDirective cleanly"
    )]
    async fn build_task_handoff(
        &self,
        task: &Task,
        from_target: &ComputeTarget,
        to_target: &ComputeTarget,
        fence_token: u64,
        quota_hit: &QuotaHit,
        worktree: Option<GitWorktreeSnapshot>,
        extra_secrets: &[String],
    ) -> Result<HandoffDirective, ComputeError> {
        let plan_steps: Vec<PlanStepSnapshot> = Vec::new();
        let recent_notes: Vec<String> =
            if let Some(room) = self.db().rooms().of_task(task.id).await? {
                self.db()
                    .messages()
                    .page(room.id, opensecond_core::message::HistoryQuery::default())
                    .await?
                    .into_iter()
                    .rev()
                    .take(12)
                    .rev()
                    .map(|m| {
                        let who = match m.author {
                            opensecond_core::message::Author::User => "user",
                            opensecond_core::message::Author::Assistant => "assistant",
                            opensecond_core::message::Author::Event => "event",
                        };
                        format!("{who}: {}", m.text)
                    })
                    .collect()
            } else {
                Vec::new()
            };

        let ctx = HandoffContext {
            task_id: task.id.get(),
            task_title: task.title.clone(),
            from_target: from_target.clone(),
            to_target: to_target.clone(),
            fence_token,
            quota_hit: quota_hit.clone(),
            worktree,
            plan_steps,
            recent_notes,
            max_chars: MAX_HANDOFF_CHARS,
        };
        Ok(build_scrubbed_handoff(ctx, extra_secrets))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "exhausted failover recording keeps single tx surface"
    )]
    async fn record_exhausted(
        &self,
        policy: &ComputePolicy,
        from_target: &ComputeTarget,
        room_id: Option<RoomId>,
        session_id: Option<String>,
        quota_hit: &QuotaHit,
        earliest_recovery_ms: Option<i64>,
        now: Timestamp,
    ) -> Result<HandoffPlan, ComputeError> {
        let resume_at = earliest_recovery_ms.and_then(|ms| Timestamp::from_millisecond(ms).ok());
        self.record_failover_event(
            &policy.id,
            from_target,
            None,
            room_id,
            session_id,
            quota_hit,
            ContinuationOutcome::Exhausted,
            Some(format!(
                "all targets in policy `{}` exhausted after {}/{}",
                policy.id, from_target.device, from_target.instance_id
            )),
            resume_at,
            now,
        )
        .await;
        Ok(HandoffPlan::Exhausted {
            retry_after_ms: earliest_recovery_ms,
            reason: format!(
                "All permitted compute targets in policy `{}` are currently exhausted.",
                policy.id
            ),
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "maps domain handoff metadata onto FailoverEvent"
    )]
    async fn record_failover_event(
        &self,
        policy_id: &str,
        from_target: &ComputeTarget,
        to_target: Option<&ComputeTarget>,
        room_id: Option<RoomId>,
        session_id: Option<String>,
        quota_hit: &QuotaHit,
        outcome: ContinuationOutcome,
        detail: Option<String>,
        resume_at: Option<Timestamp>,
        now: Timestamp,
    ) {
        let target_for_meta = to_target.unwrap_or(from_target);
        let reason = if quota_hit.message.trim().is_empty() {
            format!("hit {} limit", quota_hit.kind)
        } else {
            quota_hit.message.chars().take(240).collect()
        };
        let event = FailoverEvent {
            id: 0,
            at: now,
            pool_id: policy_id.to_owned(),
            continuation_family: target_for_meta.continuation_family.clone(),
            driver: opensecond_core::compute::compute_to_driver(target_for_meta.driver),
            device: target_for_meta.device.clone(),
            room_id,
            session_id,
            from_instance: from_target.instance_id.clone(),
            to_instance: to_target.map(|t| t.instance_id.clone()),
            reason,
            outcome,
            detail,
            resume_at,
        };
        if let Err(error) = self.failover_events().record(&event).await {
            tracing::warn!(%error, "could not persist compute handoff failover event");
        }
    }
}

/// Checks whether `target` already appears inside `failed_targets` (by `(device, instanceId)`).
#[must_use]
pub fn dedup_failed_targets(
    failed: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, String)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for item in failed {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

/// Whether `task` has finished or been cancelled and should never receive a handoff successor.
#[must_use]
pub const fn task_is_terminal(status: Status) -> bool {
    matches!(status, Status::Done | Status::Canceled)
}
