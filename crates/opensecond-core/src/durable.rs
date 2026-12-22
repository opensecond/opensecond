//! Durable execution bridge mapping OpenSecond tasks, runs, sessions, and Focus items onto
//! zero-I/O [`opensecond_durable`] primitives.
//!
//! This module stays strictly zero-I/O and preserves backwards compatibility with all existing
//! OpenSecond wire, DB, and API contracts while providing:
//! - Deterministic projection of OpenSecond [`Task`], [`Live`], [`Run`], [`SessionWork`], and Focus
//!   stack entries into validated [`opensecond_durable::WorkItem`] snapshots.
//! - Persistent [`IdempotencyKey`] generation (`stalled:<task_id>:<run_id>`) and
//!   [`task_missing_handler`] detection for level-triggered stall reconciliation.
//! - Fenced lease ownership ([`FencedTaskClaim`] and [`TaskClaimRegistry`]) so superseded or
//!   zombie workers presenting an old [`FenceToken`] are rejected with [`LeaseError::StaleFence`].

use std::collections::BTreeMap;

use jiff::Timestamp;
pub use opensecond_durable::{
    ApplyReport, ContentDigest, DurableError, DurableSnapshot, FenceError, FenceToken, HolderId,
    ID_MAX_LEN, IdError, IdempotencyKey, Lease, LeaseConfig, LeaseError, LeaseId, ReconcileAction,
    ReconcilePlan, ReconcilePolicy, RetryPolicy, StallKind, SuspendReason, TransitionError, WorkId,
    WorkItem, WorkState, acquire_lease, apply_plan, cancel_unleased_work, cancel_work,
    complete_work, fail_work, reconcile, release_lease, renew_lease, requeue_failed, resume_work,
    suspend_work,
};

use crate::execution::{Execution, ExecutionState, SessionWork};
use crate::task::live::{Live, LiveState, Run};
use crate::task::{Owner, RunId, Status, Task, TaskId};

/// Default worker lease duration in seconds (30 minutes, matching `STALL_AFTER`).
pub const DEFAULT_WORKER_LEASE_TTL_SECS: u64 = 1_800;

/// Maximum permitted worker lease duration in seconds (24 hours).
pub const MAX_WORKER_LEASE_TTL_SECS: u64 = 86_400;

/// Converts a `jiff::Timestamp` to non-negative Unix seconds (`0` for pre-epoch timestamps).
#[must_use]
pub fn timestamp_secs(ts: Timestamp) -> u64 {
    u64::try_from(ts.as_second()).unwrap_or(0)
}

/// Sanitizes an arbitrary label into a valid [`opensecond_durable`] identifier segment bounded by
/// `max_len` bytes using only `[a-zA-Z0-9._:/-]`, starting with ASCII alphanumeric, and free of
/// `..` traversal sequences.
fn sanitize_id_segment(raw: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    let mut cleaned = String::with_capacity(raw.len().min(max_len));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | ':' | '/' | '-') {
            cleaned.push(ch);
        } else {
            cleaned.push('-');
        }
    }
    while cleaned.contains("..") {
        cleaned = cleaned.replace("..", "--");
    }
    let trimmed = cleaned.trim_start_matches(|c: char| !c.is_ascii_alphanumeric());
    let mut out = if trimmed.is_empty() {
        let hex = ContentDigest::of_bytes(raw.as_bytes()).to_hex();
        format!("id-{}", &hex[..16])
    } else {
        trimmed.to_owned()
    };
    if out.len() > max_len {
        out.truncate(max_len);
    }
    out
}

/// Maps an OpenSecond [`TaskId`] into a canonical [`WorkId`] (`"task:<id>"`).
///
/// # Errors
///
/// Returns [`IdError`] if the formatted identifier fails [`WorkId`] validation.
pub fn task_work_id(task: TaskId) -> Result<WorkId, IdError> {
    WorkId::new(format!("task:{}", task.get()))
}

/// Extracts a [`TaskId`] from a canonical [`WorkId`] of the form `"task:<id>"`.
#[must_use]
pub fn parse_task_work_id(id: &WorkId) -> Option<TaskId> {
    let raw = id.as_str().strip_prefix("task:")?;
    raw.parse::<i64>().ok().map(TaskId::new)
}

/// Maps an OpenSecond session identifier into a canonical [`WorkId`] (`"session:<id>"`).
///
/// # Errors
///
/// Returns [`IdError`] if the resulting identifier fails [`WorkId`] validation.
pub fn session_work_id(session_id: &str) -> Result<WorkId, IdError> {
    let prefix = "session:";
    let seg = sanitize_id_segment(session_id, ID_MAX_LEN.saturating_sub(prefix.len()));
    WorkId::new(format!("{prefix}{seg}"))
}

/// Maps an OpenSecond Focus frame identifier into a canonical [`WorkId`].
///
/// Task-backed Focus frames (`"task-<n>"`) map to `"task:<n>"` so terminal task pruning shares the
/// exact same [`WorkId`] namespace as tasks; non-task frames map to `"focus:<frame_id>"`.
///
/// # Errors
///
/// Returns [`IdError`] if the resulting identifier fails [`WorkId`] validation.
pub fn focus_frame_work_id(frame_id: &str) -> Result<WorkId, IdError> {
    if let Some(rest) = frame_id.strip_prefix("task-")
        && !rest.is_empty()
        && rest.bytes().all(|b| b.is_ascii_digit())
        && let Ok(num) = rest.parse::<i64>()
    {
        return task_work_id(TaskId::new(num));
    }
    let prefix = "focus:";
    let seg = sanitize_id_segment(frame_id, ID_MAX_LEN.saturating_sub(prefix.len()));
    WorkId::new(format!("{prefix}{seg}"))
}

/// Maps a worker unit name into a validated [`HolderId`].
///
/// # Errors
///
/// Returns [`IdError`] if the sanitized unit fails [`HolderId`] validation.
pub fn worker_holder_id(unit: &str) -> Result<HolderId, IdError> {
    HolderId::new(sanitize_id_segment(unit, ID_MAX_LEN))
}

/// Builds a deterministic, validated [`LeaseId`] for `(task, unit, fence)`.
///
/// # Errors
///
/// Returns [`IdError`] if the resulting identifier fails [`LeaseId`] validation.
pub fn worker_lease_id(task: TaskId, unit: &str, fence: FenceToken) -> Result<LeaseId, IdError> {
    let prefix = format!("lease:{}:{}:", task.get(), fence.get());
    let seg = sanitize_id_segment(unit, ID_MAX_LEN.saturating_sub(prefix.len()));
    LeaseId::new(format!("{prefix}{seg}"))
}

/// Builds the persistent stall notification [`IdempotencyKey`] (`"stalled:<task_id>:<run_id>"`),
/// preserving backwards compatibility with OpenSecond's existing persistent event keys.
///
/// # Errors
///
/// Returns [`IdError`] if the formatted key fails [`IdempotencyKey`] validation.
pub fn stall_idempotency_key(
    task: TaskId,
    last_run: Option<RunId>,
) -> Result<IdempotencyKey, IdError> {
    IdempotencyKey::new(format!(
        "stalled:{}:{}",
        task.get(),
        last_run.map_or(0, RunId::get)
    ))
}

/// Returns `true` when `task` carries a non-blank brief (`body`).
#[must_use]
pub fn task_has_brief(task: &Task) -> bool {
    task.body.as_deref().is_some_and(|b| !b.trim().is_empty())
}

/// Returns `true` when an open assistant task lacks both a brief and any active handler (thread,
/// worker, or unit), so reconciliation should surface [`StallKind::MissingHandler`].
///
/// Covers:
/// - Assistant tasks marked `Working` with `body: None` (or blank) and no active or prior run.
/// - Assistant tasks in `Todo` after owner approval or answer (`next.is_some()` or
///   `requested.is_some()`) with `body: None` (or blank) and no active runner, thread, or unit,
///   preventing them from vanishing into `idle: no_brief`.
#[must_use]
pub fn task_missing_handler(
    task: &Task,
    live: &Live,
    last_run: Option<&Run>,
    now: Timestamp,
) -> bool {
    if task.owner != Owner::Assistant || task.finding || task.tracked {
        return false;
    }
    if task.runner.is_some() || task.worker.is_some() || live.run.is_some() {
        return false;
    }
    if task_has_brief(task) {
        return false;
    }
    if task
        .parked_until
        .as_deref()
        .is_some_and(|until| until > now.to_string().as_str())
    {
        return false;
    }
    match (task.status, live.state) {
        (Status::Working, LiveState::Stalled) => last_run.is_none(),
        (Status::Todo, LiveState::Todo) => task.next.is_some() || task.requested.is_some(),
        _ => false,
    }
}

/// Input projection describing an OpenSecond [`Task`] alongside its computed [`Live`] state and
/// optional active worker [`Lease`].
#[derive(Clone, Debug, PartialEq)]
pub struct TaskDurableView<'a> {
    /// Stored OpenSecond task record.
    pub task: &'a Task,
    /// Computed live state of `task`.
    pub live: &'a Live,
    /// Most recent ended run on `task`, if any.
    pub last_run: Option<&'a Run>,
    /// Active fenced worker lease, when held in memory.
    pub active_lease: Option<Lease>,
    /// Lease TTL in seconds when synthesizing an active lease from `live.run`.
    pub lease_ttl_secs: u64,
}

/// Maps an OpenSecond [`TaskDurableView`] into a validated [`WorkItem`].
///
/// Preserves [`WorkItem::validate`] invariants across all timestamps, leases, and terminal states.
///
/// # Errors
///
/// Returns [`DurableError`] if identifier construction or [`WorkItem`] validation fails.
pub fn task_to_work_item(
    view: &TaskDurableView<'_>,
    now: Timestamp,
) -> Result<WorkItem, DurableError> {
    let task = view.task;
    let live = view.live;
    let work_id = task_work_id(task.id)?;
    let created_at = timestamp_secs(task.created);
    let updated_at = timestamp_secs(task.updated).max(created_at);
    let now_secs = timestamp_secs(now).max(updated_at);

    if let Some(terminal) = terminal_task_item(&work_id, task, live, created_at, updated_at) {
        terminal.validate()?;
        return Ok(terminal);
    }

    let missing_handler = task_missing_handler(task, live, view.last_run, now);
    let has_handler = !missing_handler;
    let (state, current_fence, attempts, item_updated) =
        open_task_state(view, created_at, updated_at, now_secs, missing_handler)?;

    let item = WorkItem {
        id: work_id,
        state,
        current_fence,
        attempts,
        max_attempts: 3,
        created_at,
        updated_at: item_updated,
        last_checkpoint_seq: 0,
        has_handler,
    };
    item.validate()?;
    Ok(item)
}

fn open_task_state(
    view: &TaskDurableView<'_>,
    created_at: u64,
    updated_at: u64,
    now_secs: u64,
    missing_handler: bool,
) -> Result<(WorkState, FenceToken, u32, u64), DurableError> {
    let task = view.task;
    let live = view.live;
    Ok(match live.state {
        LiveState::Running | LiveState::Queued => {
            let lease = normalize_task_lease(task, live, view, created_at, now_secs)?;
            let fence = lease.fence;
            let lease_updated = lease.heartbeat_at.max(updated_at);
            (WorkState::Leased { lease }, fence, 1, lease_updated)
        }
        LiveState::Waiting => (
            WorkState::Suspended {
                reason: SuspendReason::AwaitingHuman,
                since: updated_at,
                resume_after: None,
            },
            FenceToken::ZERO,
            0,
            updated_at,
        ),
        LiveState::Parked => {
            let resume_after = task
                .parked_until
                .as_deref()
                .and_then(|raw| raw.parse::<Timestamp>().ok())
                .map(timestamp_secs);
            (
                WorkState::Suspended {
                    reason: SuspendReason::Scheduled,
                    since: updated_at,
                    resume_after,
                },
                FenceToken::ZERO,
                0,
                updated_at,
            )
        }
        LiveState::Held | LiveState::Between => {
            let since = live
                .since
                .map_or(updated_at, timestamp_secs)
                .max(created_at);
            (
                WorkState::Suspended {
                    reason: SuspendReason::AwaitingDependency,
                    since,
                    resume_after: None,
                },
                FenceToken::ZERO,
                0,
                updated_at.max(since),
            )
        }
        LiveState::Stalled => {
            let ready_at = live.since.map_or(updated_at, timestamp_secs);
            (
                WorkState::Pending { ready_at },
                FenceToken::ZERO,
                0,
                updated_at,
            )
        }
        LiveState::Todo => {
            let ready_at = if missing_handler {
                updated_at
            } else {
                now_secs.saturating_add(1)
            };
            (
                WorkState::Pending { ready_at },
                FenceToken::ZERO,
                0,
                updated_at,
            )
        }
        LiveState::Done | LiveState::Canceled => (
            WorkState::Pending { ready_at: now_secs },
            FenceToken::ZERO,
            0,
            updated_at,
        ),
    })
}

fn terminal_task_item(
    work_id: &WorkId,
    task: &Task,
    live: &Live,
    created_at: u64,
    updated_at: u64,
) -> Option<WorkItem> {
    if task.status == Status::Done || live.state == LiveState::Done {
        let completed_at = task
            .done_at
            .map_or(updated_at, timestamp_secs)
            .max(created_at);
        let outcome = task.last.as_deref().unwrap_or(&task.title);
        return Some(WorkItem {
            id: work_id.clone(),
            state: WorkState::Completed {
                completed_at,
                outcome_digest: ContentDigest::of_bytes(outcome.as_bytes()),
            },
            current_fence: FenceToken::ZERO,
            attempts: 0,
            max_attempts: 3,
            created_at,
            updated_at: updated_at.max(completed_at),
            last_checkpoint_seq: 0,
            has_handler: true,
        });
    }
    if task.status == Status::Canceled || live.state == LiveState::Canceled {
        return Some(WorkItem {
            id: work_id.clone(),
            state: WorkState::Canceled {
                canceled_at: updated_at,
                reason: "canceled".to_owned(),
            },
            current_fence: FenceToken::ZERO,
            attempts: 0,
            max_attempts: 3,
            created_at,
            updated_at,
            last_checkpoint_seq: 0,
            has_handler: true,
        });
    }
    None
}

fn normalize_task_lease(
    task: &Task,
    live: &Live,
    view: &TaskDurableView<'_>,
    created_at: u64,
    now_secs: u64,
) -> Result<Lease, DurableError> {
    if let Some(existing) = &view.active_lease {
        let acquired_at = existing.acquired_at.max(created_at);
        let heartbeat_at = existing.heartbeat_at.max(acquired_at);
        let expires_at = existing.expires_at.max(heartbeat_at.saturating_add(1));
        let fence = if existing.fence.is_zero() {
            FenceToken::FIRST
        } else {
            existing.fence
        };
        return Ok(Lease {
            lease_id: existing.lease_id.clone(),
            holder: existing.holder.clone(),
            fence,
            acquired_at,
            heartbeat_at,
            expires_at,
        });
    }
    let ttl = view.lease_ttl_secs.max(1);
    let raw_unit = live
        .run
        .as_ref()
        .map(|r| r.thread.as_str())
        .or(task.worker.as_deref())
        .unwrap_or("active-run");
    let holder = worker_holder_id(raw_unit)?;
    let lease_id = worker_lease_id(task.id, raw_unit, FenceToken::FIRST)?;
    let acquired_at = live
        .since
        .map_or(now_secs, timestamp_secs)
        .clamp(created_at, now_secs);
    let heartbeat_at = now_secs.max(acquired_at);
    let expires_at = heartbeat_at.saturating_add(ttl);
    Ok(Lease {
        lease_id,
        holder,
        fence: FenceToken::FIRST,
        acquired_at,
        heartbeat_at,
        expires_at,
    })
}

/// Maps an OpenSecond [`SessionWork`] into a validated [`WorkItem`].
///
/// # Errors
///
/// Returns [`DurableError`] if identifier construction or validation fails.
pub fn session_to_work_item(
    session: &SessionWork,
    now: Timestamp,
    lease_ttl_secs: u64,
) -> Result<WorkItem, DurableError> {
    let work_id = session_work_id(&session.id)?;
    let now_secs = timestamp_secs(now);
    let updated_at = timestamp_secs(session.updated);
    let since = session.since.map_or(updated_at, timestamp_secs);
    let created_at = since.min(updated_at);
    let updated_at = updated_at.max(created_at);
    let now_secs = now_secs.max(updated_at);

    let (state, current_fence, attempts) = match session.state {
        Some(ExecutionState::Running | ExecutionState::Queued) => {
            let holder = worker_holder_id(&session.id)?;
            let lease_id = LeaseId::new(sanitize_id_segment(
                &format!("session-lease:{}", session.id),
                ID_MAX_LEN,
            ))?;
            let acquired_at = since.clamp(created_at, now_secs);
            let heartbeat_at = now_secs.max(acquired_at);
            let expires_at = heartbeat_at.saturating_add(lease_ttl_secs.max(1));
            (
                WorkState::Leased {
                    lease: Lease {
                        lease_id,
                        holder,
                        fence: FenceToken::FIRST,
                        acquired_at,
                        heartbeat_at,
                        expires_at,
                    },
                },
                FenceToken::FIRST,
                1,
            )
        }
        Some(ExecutionState::Waiting) => (
            WorkState::Suspended {
                reason: SuspendReason::AwaitingHuman,
                since: updated_at,
                resume_after: None,
            },
            FenceToken::ZERO,
            0,
        ),
        Some(ExecutionState::Finished) => (
            WorkState::Completed {
                completed_at: updated_at,
                outcome_digest: ContentDigest::of_bytes(session.title.as_bytes()),
            },
            FenceToken::ZERO,
            0,
        ),
        None => (
            WorkState::Pending {
                ready_at: updated_at,
            },
            FenceToken::ZERO,
            0,
        ),
    };

    let item = WorkItem {
        id: work_id,
        state,
        current_fence,
        attempts,
        max_attempts: 3,
        created_at,
        updated_at,
        last_checkpoint_seq: 0,
        has_handler: true,
    };
    item.validate()?;
    Ok(item)
}

/// Maps a Focus stack item and optional linked task [`Status`] into a [`WorkItem`] suitable for
/// terminal pruning via [`reconcile()`] (`ReconcileAction::PruneTerminalFromFocus`).
///
/// # Errors
///
/// Returns [`DurableError`] if identifier construction or [`WorkItem`] validation fails.
pub fn focus_item_to_work_item(
    frame_id: &str,
    linked_task_status: Option<Status>,
    frame_completed: bool,
    frame_archived: bool,
    created_at: u64,
    updated_at: u64,
) -> Result<WorkItem, DurableError> {
    let work_id = focus_frame_work_id(frame_id)?;
    let updated = updated_at.max(created_at);
    let state = if linked_task_status == Some(Status::Canceled) || frame_archived {
        WorkState::Canceled {
            canceled_at: updated,
            reason: "canceled".to_owned(),
        }
    } else if linked_task_status == Some(Status::Done) || frame_completed {
        WorkState::Completed {
            completed_at: updated,
            outcome_digest: ContentDigest::of_bytes(frame_id.as_bytes()),
        }
    } else {
        WorkState::Pending { ready_at: updated }
    };
    let item = WorkItem {
        id: work_id,
        state,
        current_fence: FenceToken::ZERO,
        attempts: 0,
        max_attempts: 3,
        created_at,
        updated_at: updated,
        last_checkpoint_seq: 0,
        has_handler: true,
    };
    item.validate()?;
    Ok(item)
}

impl Execution {
    /// Returns the canonical [`WorkId`] corresponding to this unified [`Execution`] entry.
    ///
    /// # Errors
    ///
    /// Returns [`IdError`] if the underlying identifier fails validation.
    pub fn work_id(&self) -> Result<WorkId, IdError> {
        if let Some(task) = self.task {
            return task_work_id(task);
        }
        if let Some(session) = self.session.as_deref() {
            return session_work_id(session);
        }
        WorkId::new(sanitize_id_segment(&self.id, ID_MAX_LEN))
    }
}

/// Active lease claim held by a running worker instance, paired with its strictly monotonic
/// [`FenceToken`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FencedTaskClaim {
    /// OpenSecond task identifier.
    pub task: TaskId,
    /// Canonical durable work identifier (`"task:<id>"`).
    pub work_id: WorkId,
    /// Holder identifier (worker unit name).
    pub holder: HolderId,
    /// Unique lease identifier for this claim attempt.
    pub lease_id: LeaseId,
    /// Monotonic fencing token granted for this claim.
    pub fence: FenceToken,
    /// Exclusive lease expiry timestamp (Unix seconds).
    pub expires_at: u64,
}

/// Default [`ReconcilePolicy`] used to reclaim expired worker leases in [`TaskClaimRegistry`].
#[must_use]
pub fn worker_reclaim_policy() -> ReconcilePolicy {
    ReconcilePolicy {
        claim_sla_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
        suspend_sla_secs: u64::MAX,
        retry_policy: RetryPolicy {
            max_attempts: u32::MAX,
            base_delay_secs: 1,
            max_delay_secs: 1,
            backoff_multiplier: 1,
        },
        ..ReconcilePolicy::default()
    }
}

/// In-memory durable claim registry tracking monotonic [`FenceToken`] leases per [`TaskId`].
///
/// Enforces exclusive task ownership and rejects stale/zombie writers presenting superseded
/// fences with [`LeaseError::StaleFence`].
#[derive(Clone, Debug)]
pub struct TaskClaimRegistry {
    items: BTreeMap<TaskId, WorkItem>,
    lease_config: LeaseConfig,
}

impl Default for TaskClaimRegistry {
    fn default() -> Self {
        Self {
            items: BTreeMap::new(),
            lease_config: LeaseConfig {
                ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
                max_ttl_secs: MAX_WORKER_LEASE_TTL_SECS,
            },
        }
    }
}

impl TaskClaimRegistry {
    /// Constructs a [`TaskClaimRegistry`] with `lease_config`.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::InvalidTtl`] if `lease_config` fails validation.
    pub fn new(lease_config: LeaseConfig) -> Result<Self, LeaseError> {
        lease_config.validate()?;
        Ok(Self {
            items: BTreeMap::new(),
            lease_config,
        })
    }

    /// Replaces the lease configuration used for new claims and renewals.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::InvalidTtl`] if `config` fails validation.
    pub fn set_lease_config(&mut self, config: LeaseConfig) -> Result<(), LeaseError> {
        config.validate()?;
        self.lease_config = config;
        Ok(())
    }

    /// Returns the current monotonic [`FenceToken`] recorded for `task`, if any.
    #[must_use]
    pub fn current_fence(&self, task: TaskId) -> Option<FenceToken> {
        self.items.get(&task).map(|item| item.current_fence)
    }

    /// Returns the active (non-expired) [`Lease`] on `task` at `now`, if leased.
    #[must_use]
    pub fn active_lease(&self, task: TaskId, now: Timestamp) -> Option<&Lease> {
        self.items
            .get(&task)
            .and_then(|item| item.active_lease(timestamp_secs(now)))
    }

    /// Returns the underlying [`WorkItem`] for `task`, if tracked.
    #[must_use]
    pub fn work_item(&self, task: TaskId) -> Option<&WorkItem> {
        self.items.get(&task)
    }

    /// Acquires an exclusive fenced lease on `task` for worker `unit` at `now`.
    ///
    /// If an expired lease is currently held on `task`, it is first reclaimed through
    /// [`reconcile()`] + [`apply_plan`] so the new claim advances `FenceToken` strictly by `+1` and
    /// rejects the displaced holder.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if `task` already holds an unexpired lease
    /// ([`LeaseError::AlreadyLeased`]) or identifier/lease validation fails.
    pub fn claim(
        &mut self,
        task: TaskId,
        unit: &str,
        now: Timestamp,
    ) -> Result<FencedTaskClaim, DurableError> {
        let now_secs = timestamp_secs(now);
        let work_id = self.prepare_claimable(task, now_secs)?;

        let item = self
            .items
            .get_mut(&task)
            .ok_or(DurableError::WorkNotFound(work_id))?;
        let effective_now = now_secs.max(item.updated_at);
        if let WorkState::Pending { ready_at } = &mut item.state
            && *ready_at > effective_now
        {
            *ready_at = effective_now;
        }
        let holder = worker_holder_id(unit)?;
        let next_fence = item.current_fence.next()?;
        let lease_id = worker_lease_id(task, unit, next_fence)?;
        let lease = acquire_lease(
            item,
            holder.clone(),
            lease_id.clone(),
            &self.lease_config,
            effective_now,
        )?;
        Ok(FencedTaskClaim {
            task,
            work_id: item.id.clone(),
            holder,
            lease_id,
            fence: lease.fence,
            expires_at: lease.expires_at,
        })
    }

    /// Releases any currently active lease on `task` and immediately issues a new claim with
    /// `FenceToken + 1`, invalidating the superseded holder.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if releasing or re-claiming fails.
    pub fn supersede_claim(
        &mut self,
        task: TaskId,
        unit: &str,
        now: Timestamp,
    ) -> Result<FencedTaskClaim, DurableError> {
        let now_secs = timestamp_secs(now);
        if let Some(item) = self.items.get_mut(&task)
            && let WorkState::Leased { lease } = &item.state
            && !lease.is_expired(now_secs)
        {
            let prev_holder = lease.holder.clone();
            let prev_fence = lease.fence;
            let effective_now = now_secs.max(item.updated_at);
            release_lease(item, &prev_holder, prev_fence, effective_now, effective_now)?;
        }
        self.claim(task, unit, now)
    }

    /// Acquires an exclusive fenced lease on `task` seeded strictly from SQLite's authoritative
    /// `db_fence` (`thread_work.fence_token`), so the resulting claim carries `fence == db_fence`.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if `db_fence == 0`, `task` already holds an unexpired lease, or
    /// validation fails.
    pub fn claim_with_fence(
        &mut self,
        task: TaskId,
        unit: &str,
        db_fence: u64,
        now: Timestamp,
    ) -> Result<FencedTaskClaim, DurableError> {
        if db_fence == 0 {
            return Err(DurableError::Lease(LeaseError::Fence(
                FenceError::ZeroToken,
            )));
        }
        let now_secs = timestamp_secs(now);
        let work_id = self.prepare_claimable(task, now_secs)?;
        let item = self
            .items
            .get_mut(&task)
            .ok_or(DurableError::WorkNotFound(work_id))?;
        let effective_now = now_secs.max(item.updated_at);
        if let WorkState::Pending { ready_at } = &mut item.state
            && *ready_at > effective_now
        {
            *ready_at = effective_now;
        }
        let seed_fence = FenceToken::new(db_fence.saturating_sub(1));
        if seed_fence < item.current_fence {
            return Err(DurableError::Lease(LeaseError::StaleFence {
                presented: FenceToken::new(db_fence),
                current: item.current_fence,
            }));
        }
        item.current_fence = seed_fence;
        let holder = worker_holder_id(unit)?;
        let next_fence = item.current_fence.next()?;
        let lease_id = worker_lease_id(task, unit, next_fence)?;
        let lease = acquire_lease(
            item,
            holder.clone(),
            lease_id.clone(),
            &self.lease_config,
            effective_now,
        )?;
        Ok(FencedTaskClaim {
            task,
            work_id: item.id.clone(),
            holder,
            lease_id,
            fence: lease.fence,
            expires_at: lease.expires_at,
        })
    }

    /// Releases any active lease on `task` and immediately issues a new claim carrying the
    /// authoritative SQLite `db_fence` (`thread_work.fence_token`).
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if releasing or re-claiming fails.
    pub fn supersede_claim_with_fence(
        &mut self,
        task: TaskId,
        unit: &str,
        db_fence: u64,
        now: Timestamp,
    ) -> Result<FencedTaskClaim, DurableError> {
        let now_secs = timestamp_secs(now);
        if let Some(item) = self.items.get_mut(&task)
            && let WorkState::Leased { lease } = &item.state
            && !lease.is_expired(now_secs)
        {
            let prev_holder = lease.holder.clone();
            let prev_fence = lease.fence;
            let effective_now = now_secs.max(item.updated_at);
            release_lease(item, &prev_holder, prev_fence, effective_now, effective_now)?;
        }
        self.claim_with_fence(task, unit, db_fence, now)
    }

    /// Verifies that `claim` is still the authoritative, non-expired lease holder at `now`.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::StaleFence`] if superseded, [`LeaseError::Expired`] if past
    /// `expires_at`, [`LeaseError::HolderMismatch`] if held by another unit, or
    /// [`LeaseError::NotLeased`] / [`TransitionError::TerminalState`].
    pub fn verify(&self, claim: &FencedTaskClaim, now: Timestamp) -> Result<(), LeaseError> {
        let now_secs = timestamp_secs(now);
        let Some(item) = self.items.get(&claim.task) else {
            return Err(LeaseError::NotLeased {
                work_id: claim.work_id.clone(),
                state: "unclaimed",
            });
        };
        if claim.fence < item.current_fence {
            return Err(LeaseError::StaleFence {
                presented: claim.fence,
                current: item.current_fence,
            });
        }
        item.validate()?;
        if item.is_terminal() {
            return Err(LeaseError::Transition(TransitionError::TerminalState {
                work_id: item.id.clone(),
                state: item.state.name(),
            }));
        }
        if claim.fence.is_zero() && item.current_fence.is_zero() {
            return Err(LeaseError::Fence(FenceError::ZeroToken));
        }
        if claim.fence != item.current_fence {
            return Err(LeaseError::StaleFence {
                presented: claim.fence,
                current: item.current_fence,
            });
        }
        let lease = match &item.state {
            WorkState::Leased { lease } => lease,
            other => {
                return Err(LeaseError::NotLeased {
                    work_id: item.id.clone(),
                    state: other.name(),
                });
            }
        };
        let min_time = lease.acquired_at.max(lease.heartbeat_at);
        if now_secs < min_time {
            return Err(LeaseError::ClockRegression {
                previous: min_time,
                now: now_secs,
            });
        }
        if lease.is_expired(now_secs) {
            return Err(LeaseError::Expired {
                work_id: item.id.clone(),
                lease_id: lease.lease_id.clone(),
                expires_at: lease.expires_at,
                now: now_secs,
            });
        }
        if lease.holder != claim.holder {
            return Err(LeaseError::HolderMismatch {
                presented: claim.holder.clone(),
                active: lease.holder.clone(),
            });
        }
        Ok(())
    }

    /// Renews an active [`FencedTaskClaim`] at `now`.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError`] if the fence is stale, lease expired, or holder mismatches.
    pub fn renew(&mut self, claim: &FencedTaskClaim, now: Timestamp) -> Result<Lease, LeaseError> {
        let now_secs = timestamp_secs(now);
        let item = self
            .items
            .get_mut(&claim.task)
            .ok_or_else(|| LeaseError::NotLeased {
                work_id: claim.work_id.clone(),
                state: "unclaimed",
            })?;
        renew_lease(
            item,
            &claim.holder,
            claim.fence,
            &self.lease_config,
            now_secs,
        )
    }

    /// Marks the leased work completed under `claim` with an outcome digest.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError::StaleFence`] if `claim` was superseded, or other [`LeaseError`] on
    /// expiry/mismatch.
    pub fn complete(
        &mut self,
        claim: &FencedTaskClaim,
        outcome: &[u8],
        now: Timestamp,
    ) -> Result<(), LeaseError> {
        let now_secs = timestamp_secs(now);
        let item = self
            .items
            .get_mut(&claim.task)
            .ok_or_else(|| LeaseError::NotLeased {
                work_id: claim.work_id.clone(),
                state: "unclaimed",
            })?;
        complete_work(
            item,
            &claim.holder,
            claim.fence,
            ContentDigest::of_bytes(outcome),
            now_secs,
        )
    }

    /// Records a failure under `claim`.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError`] if `claim` is stale/expired/mismatched or `reason` is blank.
    pub fn fail(
        &mut self,
        claim: &FencedTaskClaim,
        reason: &str,
        terminal: bool,
        now: Timestamp,
    ) -> Result<(), LeaseError> {
        let now_secs = timestamp_secs(now);
        let item = self
            .items
            .get_mut(&claim.task)
            .ok_or_else(|| LeaseError::NotLeased {
                work_id: claim.work_id.clone(),
                state: "unclaimed",
            })?;
        fail_work(item, &claim.holder, claim.fence, reason, terminal, now_secs)
    }

    /// Voluntarily releases `claim` back to `Pending`.
    ///
    /// # Errors
    ///
    /// Returns [`LeaseError`] if `claim` is stale/expired/mismatched.
    pub fn release(&mut self, claim: &FencedTaskClaim, now: Timestamp) -> Result<(), LeaseError> {
        let now_secs = timestamp_secs(now);
        let item = self
            .items
            .get_mut(&claim.task)
            .ok_or_else(|| LeaseError::NotLeased {
                work_id: claim.work_id.clone(),
                state: "unclaimed",
            })?;
        release_lease(item, &claim.holder, claim.fence, now_secs, now_secs)
    }

    /// Reclaims all expired leases at `now` using [`reconcile()`] + [`apply_plan`], returning the
    /// `(TaskId, expired_fence)` pairs that were reclaimed.
    ///
    /// # Errors
    ///
    /// Returns [`DurableError`] if reconciliation or plan application fails.
    pub fn reclaim_expired(
        &mut self,
        now: Timestamp,
        policy: &ReconcilePolicy,
    ) -> Result<Vec<(TaskId, FenceToken)>, DurableError> {
        let now_secs = timestamp_secs(now);
        let mut snap = DurableSnapshot::new();
        let mut by_work = BTreeMap::new();
        for (&task, item) in &self.items {
            by_work.insert(item.id.clone(), task);
            snap.insert_work(item.clone())?;
        }
        let plan = reconcile(&snap, policy, now_secs)?;
        apply_plan(&mut snap, &plan, now_secs)?;

        let mut reclaimed = Vec::new();
        for action in &plan.actions {
            if let ReconcileAction::ReclaimExpiredLease {
                work_id,
                expired_fence,
                ..
            } = action
                && let Some(&task) = by_work.get(work_id)
            {
                reclaimed.push((task, *expired_fence));
            }
        }
        for (work_id, item) in snap.items {
            if let Some(&task) = by_work.get(&work_id) {
                self.items.insert(task, item);
            }
        }
        Ok(reclaimed)
    }

    fn prepare_claimable(&mut self, task: TaskId, now_secs: u64) -> Result<WorkId, DurableError> {
        let work_id = task_work_id(task)?;
        let Some(existing) = self.items.get(&task).cloned() else {
            let item = WorkItem::new(work_id.clone(), u32::MAX, now_secs, true)?;
            self.items.insert(task, item);
            return Ok(work_id);
        };

        match &existing.state {
            WorkState::Pending { .. } => {}
            WorkState::Leased { lease } => {
                if !lease.is_expired(now_secs) {
                    return Err(DurableError::Lease(LeaseError::AlreadyLeased {
                        work_id: existing.id,
                        holder: lease.holder.clone(),
                        expires_at: lease.expires_at,
                    }));
                }
                let mut snap = DurableSnapshot::new();
                snap.insert_work(existing)?;
                let policy = worker_reclaim_policy();
                let plan = reconcile(&snap, &policy, now_secs)?;
                apply_plan(&mut snap, &plan, now_secs)?;
                if let Some(reclaimed) = snap.items.remove(&work_id) {
                    self.items.insert(task, reclaimed);
                }
            }
            WorkState::Suspended { .. } => {
                if let Some(item) = self.items.get_mut(&task) {
                    let effective_now = now_secs.max(item.updated_at);
                    resume_work(item, effective_now)?;
                }
            }
            WorkState::Failed {
                terminal: false, ..
            } => {
                if let Some(item) = self.items.get_mut(&task) {
                    let effective_now = now_secs.max(item.updated_at);
                    requeue_failed(item, effective_now, effective_now)?;
                }
            }
            WorkState::Completed { .. }
            | WorkState::Canceled { .. }
            | WorkState::Failed { terminal: true, .. } => {
                let effective_now = now_secs.max(existing.updated_at);
                let reopened = WorkItem {
                    id: work_id.clone(),
                    state: WorkState::Pending {
                        ready_at: effective_now,
                    },
                    current_fence: existing.current_fence,
                    attempts: 0,
                    max_attempts: u32::MAX,
                    created_at: existing.created_at,
                    updated_at: effective_now,
                    last_checkpoint_seq: existing.last_checkpoint_seq,
                    has_handler: true,
                };
                reopened.validate()?;
                self.items.insert(task, reopened);
            }
        }
        Ok(work_id)
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;
    use crate::task::live::{LiveRun, RunKind};
    use crate::task::tests::task as base_task;

    fn ts(secs: i64) -> Timestamp {
        Timestamp::from_second(secs).unwrap()
    }

    #[test]
    fn ids_and_stall_keys_preserve_canonical_format() {
        let tid = TaskId::new(5595);
        let wid = task_work_id(tid).unwrap();
        assert_eq!(wid.as_str(), "task:5595");
        assert_eq!(parse_task_work_id(&wid), Some(tid));

        assert_eq!(
            focus_frame_work_id("task-5595").unwrap().as_str(),
            "task:5595"
        );
        assert_eq!(
            focus_frame_work_id("hotfix/cache..v1").unwrap().as_str(),
            "focus:hotfix/cache--v1"
        );
        assert_eq!(
            stall_idempotency_key(tid, None).unwrap().as_str(),
            "stalled:5595:0"
        );
        assert_eq!(
            stall_idempotency_key(tid, Some(RunId::new(42)))
                .unwrap()
                .as_str(),
            "stalled:5595:42"
        );
    }

    #[test]
    fn claim_registry_rejects_stale_fence_after_expiry_and_supersession() {
        let mut reg = TaskClaimRegistry::new(LeaseConfig::new(30, 300).unwrap()).unwrap();
        let tid = TaskId::new(42);
        let t0 = ts(1_000);

        let c1 = reg.claim(tid, "worker-a", t0).unwrap();
        assert_eq!(c1.fence, FenceToken::FIRST);
        assert_eq!(c1.expires_at, 1_030);

        // Concurrent claim before expiry is rejected.
        assert!(matches!(
            reg.claim(tid, "worker-b", ts(1_010)),
            Err(DurableError::Lease(LeaseError::AlreadyLeased { .. }))
        ));

        // Expiry at t=1035 -> reclaim via opensecond_durable::reconcile.
        let reclaimed = reg
            .reclaim_expired(ts(1_035), &worker_reclaim_policy())
            .unwrap();
        assert_eq!(reclaimed, vec![(tid, FenceToken::FIRST)]);

        // Worker B acquires fence = 2.
        let c2 = reg.claim(tid, "worker-b", ts(1_036)).unwrap();
        assert_eq!(c2.fence, FenceToken::new(2));

        // Zombie Worker A presenting fence = 1 is rejected with StaleFence on every mutation.
        assert_eq!(
            reg.verify(&c1, ts(1_037)),
            Err(LeaseError::StaleFence {
                presented: FenceToken::FIRST,
                current: FenceToken::new(2),
            })
        );
        assert_eq!(
            reg.renew(&c1, ts(1_037)),
            Err(LeaseError::StaleFence {
                presented: FenceToken::FIRST,
                current: FenceToken::new(2),
            })
        );
        assert_eq!(
            reg.complete(&c1, b"zombie", ts(1_037)),
            Err(LeaseError::StaleFence {
                presented: FenceToken::FIRST,
                current: FenceToken::new(2),
            })
        );

        // Explicit supersession advances fence to 3 and invalidates c2.
        let c3 = reg.supersede_claim(tid, "worker-c", ts(1_040)).unwrap();
        assert_eq!(c3.fence, FenceToken::new(3));
        assert_eq!(
            reg.complete(&c2, b"stale-b", ts(1_041)),
            Err(LeaseError::StaleFence {
                presented: FenceToken::new(2),
                current: FenceToken::new(3),
            })
        );
        reg.complete(&c3, b"winner", ts(1_042)).unwrap();
        assert!(reg.work_item(tid).unwrap().is_terminal());
    }

    #[test]
    fn claim_with_fence_seeds_registry_from_authoritative_db_fence() {
        let mut reg = TaskClaimRegistry::new(LeaseConfig::new(30, 300).unwrap()).unwrap();
        let tid = TaskId::new(77);
        let c1 = reg.claim_with_fence(tid, "worker-a", 7, ts(1_000)).unwrap();
        assert_eq!(c1.fence.get(), 7);
        assert_eq!(reg.current_fence(tid), Some(FenceToken::new(7)));

        // Re-claiming at an older DB fence is rejected as stale.
        assert!(matches!(
            reg.supersede_claim_with_fence(tid, "worker-b", 6, ts(1_005)),
            Err(DurableError::Lease(LeaseError::StaleFence { .. }))
        ));
        // Re-claiming at a higher DB fence supersedes and carries the exact DB fence.
        let c2 = reg
            .supersede_claim_with_fence(tid, "worker-b", 9, ts(1_006))
            .unwrap();
        assert_eq!(c2.fence.get(), 9);
        assert_eq!(reg.current_fence(tid), Some(FenceToken::new(9)));
        assert!(matches!(
            reg.verify(&c1, ts(1_007)),
            Err(LeaseError::StaleFence { .. })
        ));
    }

    #[test]
    fn task_to_work_item_maps_missing_handler_and_reconciles() {
        let now = ts(2_000);
        let policy = ReconcilePolicy {
            claim_sla_secs: 1_800,
            suspend_sla_secs: u64::MAX,
            ..ReconcilePolicy::default()
        };

        // Working task with no brief and no run -> MissingHandler.
        let mut working_no_brief = base_task(10);
        working_no_brief.status = Status::Working;
        working_no_brief.created = ts(1_000);
        working_no_brief.updated = ts(1_000);
        let stalled_live = Live {
            since: Some(ts(1_000)),
            ..Live::bare(LiveState::Stalled)
        };
        let item = task_to_work_item(
            &TaskDurableView {
                task: &working_no_brief,
                live: &stalled_live,
                last_run: None,
                active_lease: None,
                lease_ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
            },
            now,
        )
        .unwrap();
        assert!(!item.has_handler);

        // Todo task approved/answered by owner with body: None -> MissingHandler.
        let mut approved_no_brief = base_task(11);
        approved_no_brief.status = Status::Todo;
        approved_no_brief.next = Some("Go ahead".to_owned());
        approved_no_brief.created = ts(1_500);
        approved_no_brief.updated = ts(1_600);
        let todo_live = Live::bare(LiveState::Todo);
        let item_todo = task_to_work_item(
            &TaskDurableView {
                task: &approved_no_brief,
                live: &todo_live,
                last_run: None,
                active_lease: None,
                lease_ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
            },
            now,
        )
        .unwrap();
        assert!(!item_todo.has_handler);

        let mut snap = DurableSnapshot::new();
        snap.insert_work(item).unwrap();
        snap.insert_work(item_todo).unwrap();

        let plan = reconcile(&snap, &policy, timestamp_secs(now)).unwrap();
        let stalls: Vec<(WorkId, StallKind)> = plan
            .actions
            .iter()
            .filter_map(|a| match a {
                ReconcileAction::SurfaceStall { work_id, kind, .. } => {
                    Some((work_id.clone(), *kind))
                }
                _ => None,
            })
            .collect();
        assert!(stalls.contains(&(
            task_work_id(TaskId::new(10)).unwrap(),
            StallKind::MissingHandler
        )));
        assert!(stalls.contains(&(
            task_work_id(TaskId::new(11)).unwrap(),
            StallKind::MissingHandler
        )));
    }

    #[test]
    fn task_to_work_item_maps_between_and_running_without_false_stalls() {
        let now = ts(2_000);
        let policy = ReconcilePolicy {
            claim_sla_secs: 1_800,
            suspend_sla_secs: u64::MAX,
            ..ReconcilePolicy::default()
        };

        let mut between_task = base_task(12);
        between_task.status = Status::Working;
        between_task.body = Some("Run build".to_owned());
        between_task.created = ts(500);
        between_task.updated = ts(1_900);
        let between_live = Live {
            since: Some(ts(500)),
            ..Live::bare(LiveState::Between)
        };
        let last_run = Run {
            id: RunId::new(7),
            task: Some(TaskId::new(12)),
            machine: "build".to_owned(),
            thread: "r-7".to_owned(),
            kind: RunKind::Thread,
            asked: None,
            requested: Some(ts(400)),
            started: Some(ts(400)),
            ended: Some(ts(500)),
            outcome: Some("completed".to_owned()),
            last: None,
            status_line: None,
            inferred: false,
            applied: true,
        };
        let item_between = task_to_work_item(
            &TaskDurableView {
                task: &between_task,
                live: &between_live,
                last_run: Some(&last_run),
                active_lease: None,
                lease_ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
            },
            now,
        )
        .unwrap();
        assert!(matches!(item_between.state, WorkState::Suspended { .. }));

        let mut running_task = base_task(13);
        running_task.status = Status::Working;
        running_task.body = Some("Do it".to_owned());
        running_task.created = ts(1_800);
        running_task.updated = ts(1_950);
        let running_live = Live {
            since: Some(ts(1_950)),
            run: Some(LiveRun {
                machine: "worker".to_owned(),
                place: "this machine".to_owned(),
                thread: "worker-13-1".to_owned(),
                worker: true,
                requested: None,
                started: Some(ts(1_950)),
                session: Some("w-13".to_owned()),
                title: None,
            }),
            ..Live::bare(LiveState::Running)
        };
        let item_running = task_to_work_item(
            &TaskDurableView {
                task: &running_task,
                live: &running_live,
                last_run: None,
                active_lease: None,
                lease_ttl_secs: DEFAULT_WORKER_LEASE_TTL_SECS,
            },
            now,
        )
        .unwrap();
        assert!(matches!(item_running.state, WorkState::Leased { .. }));

        let mut snap = DurableSnapshot::new();
        snap.insert_work(item_between).unwrap();
        snap.insert_work(item_running).unwrap();
        let plan = reconcile(&snap, &policy, timestamp_secs(now)).unwrap();
        assert!(plan.stall_actions().next().is_none());

        let _ = SignedDuration::ZERO;
    }
}
