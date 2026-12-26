//! Runner sessions: what the runners report of their sessions, the sessions list, a session's
//! transcript and live stream, the person's replies, stops and settings, their own new sessions
//! and the folder and branch pickers, and each runner's accounts and health.
//!
//! A runner's session is a coding thread (`threads`, ADR 0013) on the runner's machine: every
//! event the runner sends (`POST /api/runner/events`) carries the session and its turn as they
//! are now, so taking one twice changes nothing, and [`RunnerService::event`] records the
//! thread's new look through [`ThreadService::record`](crate::services::threads::ThreadService::record)
//! (a followed session's end is news for the assistant). The transcript, the live stream and the
//! pickers are the runner's own answers, passed through with what the server knows added. See
//! [`crate::services::runner_api`] for how runners are reached.

mod events;
mod leases;
mod mirror;
mod parse;
mod queries;
mod relay;
mod sessions;
#[cfg(test)]
mod tests;
mod types;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use opensecond_core::RoomId;
use opensecond_core::account::AccountUse;
use opensecond_core::task::TaskId;
use opensecond_core::thread::ThreadStatus;
use opensecond_db::DbError;
use subtle::ConstantTimeEq as _;

pub(crate) use mirror::chat_message_from_stored;
pub use parse::{engine_infos, is_acp_model, is_session_id};
pub(crate) use parse::{form, name_in, text, truthy};
pub(crate) use types::RunnerThreads;
pub use types::{
    DEFAULT_RUNNER, DirectSession, Filter, LIST_LENGTH, Opened, RunnerEngines, RunnerLook,
    RunnerParts, SEE_THE_FILES, STATE_MINE, STATE_SESSIONS, SessionError, SessionId, TICK_EVERY,
    WorkSession,
};

use crate::services::live_steps::RecordedTrace;
use crate::services::runner_api::RunnerApi;
use types::LiveRelay;

/// The runners' sessions, as the server sees and drives them.
#[derive(Clone, Debug)]
pub struct RunnerService {
    pub(super) parts: RunnerParts,
    pub(super) looks: Arc<Mutex<BTreeMap<String, RunnerLook>>>,
    pub(super) engines: Arc<Mutex<BTreeMap<String, RunnerEngines>>>,
    /// Held while a session with no task is linked to its parent's or gets one made for it,
    /// and while a session moves to another task: two events of one session taken at once (a
    /// runner sending again what the server was still taking) make one task, not two.
    pub(super) tasking: Arc<tokio::sync::Mutex<()>>,
    /// The tasks a session is being started for now (`thread_start` under way): its link
    /// lands only once the runner has opened it, and no worker takes the task meanwhile.
    pub(super) starting: Arc<Mutex<BTreeSet<i64>>>,
    pub(super) threads: Arc<OnceLock<RunnerThreads>>,
    pub(super) sync: Arc<OnceLock<crate::services::sync::SyncService>>,
    pub(super) pools: Arc<OnceLock<crate::services::pools::PoolService>>,
    pub(super) compute: Arc<OnceLock<crate::services::compute::ComputeService>>,
    pub(super) execution_tokens:
        Arc<OnceLock<crate::mcp::execution_tokens::ExecutionTokenRegistry>>,
    pub(super) mcp_base_url: Arc<OnceLock<String>>,
    pub(super) versioner: Arc<OnceLock<crate::services::state_version::StateVersioner>>,
    pub(super) mirrored_turns: Arc<Mutex<HashSet<(RoomId, String)>>>,
    pub(super) mirrored_prompts: Arc<Mutex<HashSet<(RoomId, String)>>>,
    pub(super) mirrored_questions: Arc<Mutex<HashSet<(RoomId, String)>>>,
    live_relays: Arc<Mutex<HashMap<(RoomId, String), LiveRelay>>>,
    pub(super) relay_traces: Arc<Mutex<HashMap<(RoomId, String), RecordedTrace>>>,
}

/// A session being started for a task ([`RunnerService::starting_for`]); dropped, the task is
/// no longer marked.
#[derive(Debug)]
pub struct Starting {
    starting: Arc<Mutex<BTreeSet<i64>>>,
    task: i64,
}

impl Drop for Starting {
    fn drop(&mut self) {
        self.starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.task);
    }
}

impl RunnerService {
    /// The service over `parts`.
    #[must_use]
    pub fn new(parts: RunnerParts) -> Self {
        Self {
            parts,
            looks: Arc::default(),
            engines: Arc::default(),
            tasking: Arc::default(),
            starting: Arc::default(),
            threads: Arc::default(),
            sync: Arc::default(),
            pools: Arc::default(),
            compute: Arc::default(),
            execution_tokens: Arc::default(),
            mcp_base_url: Arc::default(),
            versioner: Arc::default(),
            mirrored_turns: Arc::default(),
            mirrored_prompts: Arc::default(),
            mirrored_questions: Arc::default(),
            live_relays: Arc::default(),
            relay_traces: Arc::default(),
        }
    }

    /// Attaches the [`StateVersioner`](crate::services::state_version::StateVersioner) bumped on
    /// runner health/seen updates.
    pub fn use_versioner(&self, versioner: crate::services::state_version::StateVersioner) {
        drop(self.versioner.set(versioner));
    }

    /// Binds [`PoolService`](crate::services::pools::PoolService) so runner `account` failover
    /// events are recorded into structured failover history.
    pub fn use_pools(&self, pools: crate::services::pools::PoolService) {
        drop(self.pools.set(pools));
    }

    /// Binds [`ComputeService`](crate::services::compute::ComputeService) for authoritative
    /// default coding target resolution and `quota_hit` hysteresis ingestion.
    pub fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        drop(self.compute.set(compute));
    }

    /// Binds task-thread stores and live hub for mirroring runner turns into task threads.
    pub(crate) fn use_threads(&self, threads: RunnerThreads) {
        drop(self.threads.set(threads));
    }

    /// Binds [`SyncService`](crate::services::sync::SyncService) so clearing queued messages
    /// publishes updated `chat_message` (`queued: false`) frames to home SSE v5 streams.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.sync.set(sync));
    }

    /// Binds [`ExecutionTokenRegistry`](crate::mcp::execution_tokens::ExecutionTokenRegistry) so
    /// coding runner sessions receive durable per-session SHA-256 leases.
    pub fn use_execution_tokens(
        &self,
        tokens: crate::mcp::execution_tokens::ExecutionTokenRegistry,
    ) {
        drop(self.execution_tokens.set(tokens));
    }

    /// Binds the server's base URL (as runners reach it) for scoped `/mcp/runner` leases.
    pub fn use_mcp_base_url(&self, base_url: String) {
        drop(self.mcp_base_url.set(base_url));
    }

    /// Marks `task` as having a session started for it, until the mark is dropped.
    #[must_use]
    pub fn starting_for(&self, task: TaskId) -> Starting {
        self.starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(task.get());
        Starting {
            starting: Arc::clone(&self.starting),
            task: task.get(),
        }
    }

    /// Whether a session is currently being started for `task` (`thread_start` in flight).
    #[must_use]
    pub fn is_starting_for(&self, task: TaskId) -> bool {
        self.starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&task.get())
    }

    /// Whether a session works for `task`, so no worker should take it: one is being started
    /// for it, or one linked to it hasn't failed or been stopped (a linked session the server
    /// no longer sees counts as working).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn works_on(&self, task: TaskId) -> Result<bool, DbError> {
        if self
            .starting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&task.get())
        {
            return Ok(true);
        }
        let linked = self.parts.tasks.linked_sessions(task).await?;
        if linked.is_empty() {
            return Ok(false);
        }
        let threads = self.runner_threads().await?;
        Ok(linked.iter().any(|id| {
            threads
                .iter()
                .find(|thread| thread.id == *id)
                .is_none_or(|thread| {
                    !matches!(
                        thread.status,
                        ThreadStatus::Failed | ThreadStatus::Interrupted
                    )
                })
        }))
    }

    /// The runners.
    #[must_use]
    pub fn api(&self) -> &dyn RunnerApi {
        self.parts.api.as_ref()
    }

    /// A cloneable handle to the runner API transport.
    #[must_use]
    pub fn shared_api(&self) -> &Arc<dyn RunnerApi> {
        &self.parts.api
    }

    /// What engines `machine`'s runner last reported on `GET /accounts`.
    #[must_use]
    pub fn engines(&self, machine: &str) -> RunnerEngines {
        self.engines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(machine)
            .cloned()
            .unwrap_or_default()
    }

    /// Every runner account's cached state across all machines.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading the accounts table fails.
    pub async fn all_accounts(&self) -> Result<Vec<AccountUse>, DbError> {
        self.parts.usage.all().await
    }

    /// The known runners' names: the configured ones, then the paired ones.
    #[must_use]
    pub fn machines(&self) -> Vec<String> {
        self.parts.api.machines()
    }

    /// Whether `machine` is a known runner, configured or paired.
    #[must_use]
    pub fn is_runner(&self, machine: &str) -> bool {
        self.machines().iter().any(|known| known == machine)
    }

    /// `machine` in words.
    #[must_use]
    pub fn place(&self, machine: &str) -> String {
        self.parts.api.place(machine)
    }

    /// The runner whose token is `token`, if one is: the tokens are read once, and each is
    /// compared in constant time.
    pub async fn runner_of_token(&self, token: &str) -> Option<String> {
        let tokens = self.parts.api.tokens().await;
        self.machines().into_iter().find(|machine| {
            tokens
                .get(machine)
                .is_some_and(|known| bool::from(known.as_bytes().ct_eq(token.as_bytes())))
        })
    }

    /// What the server last saw of each runner.
    #[must_use]
    pub fn looks(&self) -> BTreeMap<String, RunnerLook> {
        self.looks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Notes that `machine` was heard from now.
    ///
    /// Updates `look.at` without bumping [`crate::services::state_version::StateVersioner`]'s
    /// global epoch once the runner is already present in `looks`, because `/api/state` renders
    /// only `look.error`.
    pub fn heard(&self, machine: &str) {
        let now = self.parts.clock.now();
        let inserted = {
            let mut looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
            let inserted = !looks.contains_key(machine);
            let look = looks.entry(machine.to_owned()).or_default();
            look.at = Some(now);
            inserted
        };
        if inserted && let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
    }

    /// Each runner's error at its last look (`None`: it answered), for the state's `machines`.
    #[must_use]
    pub fn errors(&self) -> BTreeMap<String, Option<String>> {
        let looks = self.looks();
        self.machines()
            .into_iter()
            .filter_map(|machine| {
                let look = looks.get(&machine)?;
                Some((machine, look.error.clone()))
            })
            .collect()
    }
}
