//! Unified SHA-256 execution token registry backed by in-memory maps for ephemeral runtimes
//! (`ChatTurn`, `GuardedWorker`) and durable SQLite leases (`execution_token_leases`) for
//! restart-surviving runtimes (`CodingRunner`, `CloudVm`).
//!
//! Tokens resolve strictly by SHA-256 digest and endpoint kind, returning an authoritative
//! [`ExecutionIdentity`] carrying `actor_agent_id`, `space_id`, `scope_id`, `thread_id`,
//! `session_id`, `runtime_kind`, `policy`, `lane`, and `fence_token`. Reuse keys for interactive
//! chat turns include the full principal and scope tuple — never `RoomId` alone.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use opensecond_core::agents::AgentId;
use opensecond_core::execution::{
    EndpointKind, ExecutionIdentity, ExecutionLaneKey, ExecutionPolicy, IssuedTokenGrant,
    RuntimeKind,
};
use opensecond_core::task::TaskId;
use opensecond_core::{Clock, RandomError, RandomSource, RoomId, SecretHash, SpaceId, Token};
use opensecond_db::{
    DEFAULT_PRUNE_BATCH_SIZE, DbError, ExecutionTokenLeaseStore, LEASE_RETENTION_MS, RoomStore,
    TokenLeaseRecord,
};

/// Interval between periodic sweeps of revoked/expired execution token leases.
pub const LEASE_SWEEP_EVERY: std::time::Duration = std::time::Duration::from_hours(1);

/// Maximum bounded prune batches executed per sweep tick.
const MAX_SWEEP_BATCHES_PER_TICK: usize = 20;

/// Error returned when issuing or persisting an execution token grant fails.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExecutionTokenError {
    /// Generating token randomness failed.
    #[error(transparent)]
    Random(#[from] RandomError),
    /// Persisting or querying durable token leases failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Active grant resolved from a bearer token hash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisteredGrant {
    /// Immutable verified identity and endpoint metadata.
    pub grant: IssuedTokenGrant,
    /// Backing task identifier when bound to a task worker or task-linked runner session.
    pub task_id: Option<TaskId>,
    /// Machine id when bound to a remote hut or coding runner.
    pub machine: Option<String>,
}

/// Composite reuse key for interactive chat-turn tokens (never keyed by `RoomId` alone).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct ReusableKey {
    actor_agent_id: AgentId,
    space_id: SpaceId,
    scope_id: RoomId,
    thread_id: Option<RoomId>,
    fence_token: u64,
    endpoint: EndpointKind,
    machine: Option<String>,
    is_guest: bool,
}

impl ReusableKey {
    fn from_identity(
        identity: &ExecutionIdentity,
        endpoint: EndpointKind,
        machine: Option<&str>,
    ) -> Self {
        Self {
            actor_agent_id: identity.actor_agent_id.clone(),
            space_id: identity.space_id,
            scope_id: identity.scope_id,
            thread_id: identity.thread_id,
            fence_token: identity.fence_token,
            endpoint,
            machine: machine.map(str::to_owned),
            is_guest: identity.is_guest,
        }
    }
}

#[derive(Debug, Default)]
struct RegistryState {
    by_hash: HashMap<[u8; 32], RegisteredGrant>,
    reusable_chat: HashMap<ReusableKey, (Token, [u8; 32])>,
    reusable_by_hash: HashMap<[u8; 32], ReusableKey>,
    by_agent: HashMap<AgentId, HashSet<[u8; 32]>>,
    by_thread: HashMap<RoomId, HashSet<[u8; 32]>>,
    by_task: HashMap<TaskId, HashSet<[u8; 32]>>,
    by_scope: HashMap<RoomId, HashSet<[u8; 32]>>,
    by_machine: HashMap<String, HashSet<[u8; 32]>>,
    by_session: HashMap<String, HashSet<[u8; 32]>>,
}

impl RegistryState {
    fn insert(&mut self, hash: [u8; 32], entry: RegisteredGrant) {
        self.by_agent
            .entry(entry.grant.identity.actor_agent_id.clone())
            .or_default()
            .insert(hash);
        self.by_scope
            .entry(entry.grant.identity.scope_id)
            .or_default()
            .insert(hash);
        if let Some(tid) = entry.grant.identity.thread_id {
            self.by_thread.entry(tid).or_default().insert(hash);
        }
        if let Some(task_id) = entry.task_id {
            self.by_task.entry(task_id).or_default().insert(hash);
        }
        if let Some(machine) = &entry.machine {
            self.by_machine
                .entry(machine.clone())
                .or_default()
                .insert(hash);
        }
        if let Some(session_id) = &entry.grant.identity.session_id {
            self.by_session
                .entry(session_id.clone())
                .or_default()
                .insert(hash);
        }
        self.by_hash.insert(hash, entry);
    }

    fn remove_hash(&mut self, hash: [u8; 32]) {
        if let Some(key) = self.reusable_by_hash.remove(&hash) {
            self.reusable_chat.remove(&key);
        }
        let Some(entry) = self.by_hash.remove(&hash) else {
            return;
        };
        remove_index(
            &mut self.by_agent,
            &entry.grant.identity.actor_agent_id,
            hash,
        );
        remove_index(&mut self.by_scope, &entry.grant.identity.scope_id, hash);
        if let Some(tid) = entry.grant.identity.thread_id {
            remove_index(&mut self.by_thread, &tid, hash);
        }
        if let Some(task_id) = entry.task_id {
            remove_index(&mut self.by_task, &task_id, hash);
        }
        if let Some(machine) = &entry.machine {
            remove_index(&mut self.by_machine, machine, hash);
        }
        if let Some(session_id) = &entry.grant.identity.session_id {
            remove_index(&mut self.by_session, session_id, hash);
        }
    }

    fn remove_all(&mut self, hashes: Vec<[u8; 32]>) {
        for hash in hashes {
            self.remove_hash(hash);
        }
    }
}

fn remove_index<K: Eq + std::hash::Hash>(
    map: &mut HashMap<K, HashSet<[u8; 32]>>,
    key: &K,
    hash: [u8; 32],
) {
    if let Some(set) = map.get_mut(key) {
        set.remove(&hash);
        if set.is_empty() {
            map.remove(key);
        }
    }
}

/// Unified execution token registry. Cheap to clone; clones share state.
#[derive(Clone, Debug)]
pub struct ExecutionTokenRegistry {
    random: Arc<dyn RandomSource>,
    clock: Arc<dyn Clock>,
    leases: ExecutionTokenLeaseStore,
    rooms: RoomStore,
    inner: Arc<Mutex<RegistryState>>,
}

impl ExecutionTokenRegistry {
    /// Creates an empty registry backed by `leases` for durable `CodingRunner`/`CloudVm` grants.
    #[must_use]
    pub fn new(
        random: Arc<dyn RandomSource>,
        clock: Arc<dyn Clock>,
        leases: ExecutionTokenLeaseStore,
        rooms: RoomStore,
    ) -> Self {
        Self {
            random,
            clock,
            leases,
            rooms,
            inner: Arc::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, RegistryState> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now_ms(&self) -> i64 {
        self.clock.now().as_millisecond()
    }

    /// Re-hydrates active durable token leases from SQLite after a server restart.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading active leases or backing rooms fails.
    pub async fn hydrate_from_db(&self) -> Result<usize, DbError> {
        let now_ms = self.now_ms();
        let active = self.leases.list_active(now_ms).await?;
        let mut loaded = Vec::with_capacity(active.len());
        for rec in active {
            let task_id = match rec.thread_id {
                Some(tid) => self.rooms.get(tid).await?.and_then(|room| room.task),
                None => None,
            };
            let lane = match rec.thread_id {
                Some(thread_id) => ExecutionLaneKey::ThreadWork {
                    thread_id,
                    agent_id: rec.actor_agent_id.clone(),
                },
                None => ExecutionLaneKey::Channel {
                    scope_id: rec.scope_id,
                    agent_id: rec.actor_agent_id.clone(),
                },
            };
            let entry = RegisteredGrant {
                grant: IssuedTokenGrant {
                    identity: ExecutionIdentity {
                        actor_agent_id: rec.actor_agent_id,
                        space_id: rec.space_id,
                        scope_id: rec.scope_id,
                        thread_id: rec.thread_id,
                        run_id: rec.run_id,
                        session_id: rec.session_id,
                        runtime_kind: rec.runtime_kind,
                        policy: rec.policy,
                        lane,
                        fence_token: rec.fence_token,
                        delegation: None,
                        is_guest: rec.is_guest,
                    },
                    allowed_endpoint: rec.allowed_endpoint,
                    issued_at_ms: rec.issued_at_ms,
                    expires_at_ms: rec.expires_at_ms,
                },
                task_id,
                machine: None,
            };
            loaded.push((rec.token_hash, entry));
        }
        let count = loaded.len();
        let mut state = self.lock();
        for (hash, entry) in loaded {
            state.remove_hash(hash);
            state.insert(hash, entry);
        }
        Ok(count)
    }

    /// Issues a new bearer token bound strictly to `identity` and `endpoint`.
    ///
    /// Grants whose runtime kind is durable (`CodingRunner` or `CloudVm`) persist their SHA-256
    /// digest to SQLite BEFORE the plaintext token is returned.
    ///
    /// # Errors
    ///
    /// [`ExecutionTokenError::Random`] or [`ExecutionTokenError::Db`].
    pub async fn issue(
        &self,
        identity: ExecutionIdentity,
        endpoint: EndpointKind,
        task_id: Option<TaskId>,
        machine: Option<String>,
        expires_at_ms: Option<i64>,
    ) -> Result<Token, ExecutionTokenError> {
        let token = Token::generate(self.random.as_ref())?;
        let hash = *token.hash().as_bytes();
        let issued_at_ms = self.now_ms();
        if identity.runtime_kind.is_durable_lease() {
            let record = TokenLeaseRecord {
                token_hash: hash,
                actor_agent_id: identity.actor_agent_id.clone(),
                space_id: identity.space_id,
                scope_id: identity.scope_id,
                thread_id: identity.thread_id,
                run_id: identity.run_id,
                session_id: identity.session_id.clone(),
                runtime_kind: identity.runtime_kind,
                policy: identity.policy,
                allowed_endpoint: endpoint,
                fence_token: identity.fence_token,
                issued_at_ms,
                expires_at_ms,
                is_guest: identity.is_guest(),
            };
            self.leases.insert(&record).await?;
        }
        let entry = RegisteredGrant {
            grant: IssuedTokenGrant {
                identity,
                allowed_endpoint: endpoint,
                issued_at_ms,
                expires_at_ms,
            },
            task_id,
            machine,
        };
        self.lock().insert(hash, entry);
        Ok(token)
    }

    /// Issues an ephemeral in-memory token for non-durable runtimes (`ChatTurn`, `GuardedWorker`).
    ///
    /// # Errors
    ///
    /// [`RandomError`] when token randomness fails.
    pub fn issue_in_memory(
        &self,
        identity: ExecutionIdentity,
        endpoint: EndpointKind,
        task_id: Option<TaskId>,
        machine: Option<String>,
    ) -> Result<Token, RandomError> {
        let token = Token::generate(self.random.as_ref())?;
        let hash = *token.hash().as_bytes();
        let issued_at_ms = self.now_ms();
        let entry = RegisteredGrant {
            grant: IssuedTokenGrant {
                identity,
                allowed_endpoint: endpoint,
                issued_at_ms,
                expires_at_ms: None,
            },
            task_id,
            machine,
        };
        self.lock().insert(hash, entry);
        Ok(token)
    }

    /// Returns an existing chat/hut token matching the full `(actor_agent_id, space_id, scope_id,
    /// thread_id, fence_token, endpoint, machine, is_guest)` tuple, or mints a fresh one.
    ///
    /// # Errors
    ///
    /// [`RandomError`] when minting a new token fails.
    pub fn issue_or_reuse_chat(
        &self,
        identity: ExecutionIdentity,
        endpoint: EndpointKind,
        task_id: Option<TaskId>,
        machine: Option<String>,
    ) -> Result<Token, RandomError> {
        let key = ReusableKey::from_identity(&identity, endpoint, machine.as_deref());
        let mut state = self.lock();
        if let Some((existing, hash)) = state.reusable_chat.get(&key)
            && state.by_hash.contains_key(hash)
        {
            return Ok(existing.clone());
        }
        let token = Token::generate(self.random.as_ref())?;
        let hash = *token.hash().as_bytes();
        let issued_at_ms = self.now_ms();
        let entry = RegisteredGrant {
            grant: IssuedTokenGrant {
                identity,
                allowed_endpoint: endpoint,
                issued_at_ms,
                expires_at_ms: None,
            },
            task_id,
            machine,
        };
        state.insert(hash, entry);
        state
            .reusable_chat
            .insert(key.clone(), (token.clone(), hash));
        state.reusable_by_hash.insert(hash, key);
        Ok(token)
    }

    /// Binds a concrete session id (`r-...` or `w-...`) to an issued token both in memory and in
    /// SQLite for durable leases.
    ///
    /// # Errors
    ///
    /// [`DbError`] when persisting the session binding fails.
    pub async fn bind_session(&self, presented: &str, session_id: &str) -> Result<(), DbError> {
        let hash = *SecretHash::of(presented).as_bytes();
        let durable = {
            let mut state = self.lock();
            let Some(entry) = state.by_hash.get_mut(&hash) else {
                return Ok(());
            };
            let prev = entry
                .grant
                .identity
                .session_id
                .replace(session_id.to_owned());
            let durable = entry.grant.identity.runtime_kind.is_durable_lease();
            if let Some(old) = prev {
                remove_index(&mut state.by_session, &old, hash);
            }
            state
                .by_session
                .entry(session_id.to_owned())
                .or_default()
                .insert(hash);
            durable
        };
        if durable {
            self.leases.bind_session(hash, session_id).await?;
        }
        Ok(())
    }

    /// Resolves `presented` strictly for `endpoint`, rejecting expired or cross-endpoint tokens.
    #[must_use]
    pub fn resolve(&self, presented: &str, endpoint: EndpointKind) -> Option<RegisteredGrant> {
        let hash = *SecretHash::of(presented).as_bytes();
        let now_ms = self.now_ms();
        let state = self.lock();
        let entry = state.by_hash.get(&hash)?;
        if entry.grant.allowed_endpoint != endpoint {
            return None;
        }
        if entry.grant.expires_at_ms.is_some_and(|exp| exp <= now_ms) {
            return None;
        }
        Some(entry.clone())
    }

    /// Resolves `presented` across any agent endpoint (used by `POST /api/approvals/{id}/use`).
    #[must_use]
    pub fn resolve_any(&self, presented: &str) -> Option<RegisteredGrant> {
        let hash = *SecretHash::of(presented).as_bytes();
        let now_ms = self.now_ms();
        let state = self.lock();
        let entry = state.by_hash.get(&hash)?;
        if entry.grant.expires_at_ms.is_some_and(|exp| exp <= now_ms) {
            return None;
        }
        Some(entry.clone())
    }

    /// Whether any active scoped token grant is bound to `session_id`.
    #[must_use]
    pub fn has_active_session_lease(&self, session_id: &str) -> bool {
        let now_ms = self.now_ms();
        let state = self.lock();
        state.by_session.get(session_id).is_some_and(|hashes| {
            hashes.iter().any(|h| {
                state
                    .by_hash
                    .get(h)
                    .is_some_and(|g| g.grant.expires_at_ms.is_none_or(|exp| exp > now_ms))
            })
        })
    }

    /// Whether any active scoped token grant is bound to `thread_id`.
    #[must_use]
    pub fn has_active_thread_lease(&self, thread_id: RoomId) -> bool {
        let now_ms = self.now_ms();
        let state = self.lock();
        state.by_thread.get(&thread_id).is_some_and(|hashes| {
            hashes.iter().any(|h| {
                state
                    .by_hash
                    .get(h)
                    .is_some_and(|g| g.grant.expires_at_ms.is_none_or(|exp| exp > now_ms))
            })
        })
    }

    /// Immediately revokes one token by its plaintext value in memory and SQLite (if durable).
    pub async fn revoke_token(&self, presented: &str) {
        let hash = *SecretHash::of(presented).as_bytes();
        let durable = {
            let mut state = self.lock();
            let durable = state
                .by_hash
                .get(&hash)
                .is_some_and(|entry| entry.grant.identity.runtime_kind.is_durable_lease());
            state.remove_hash(hash);
            durable
        };
        if durable && let Err(error) = self.leases.revoke_by_hash(hash, self.now_ms()).await {
            tracing::warn!(%error, "failed to revoke durable execution token lease");
        }
    }

    /// Evicts expired in-memory tokens and prunes revoked/expired durable leases older than
    /// `retention_ms` in bounded batches.
    ///
    /// # Errors
    ///
    /// [`DbError`] when pruning SQLite fails.
    pub async fn sweep_stale_leases(&self, retention_ms: i64) -> Result<u64, DbError> {
        let now_ms = self.now_ms();
        {
            let mut state = self.lock();
            let expired: Vec<[u8; 32]> = state
                .by_hash
                .iter()
                .filter_map(|(hash, entry)| {
                    entry
                        .grant
                        .expires_at_ms
                        .is_some_and(|exp| exp <= now_ms)
                        .then_some(*hash)
                })
                .collect();
            state.remove_all(expired);
        }
        let cutoff_ms = now_ms.saturating_sub(retention_ms);
        let mut total = 0_u64;
        for _ in 0..MAX_SWEEP_BATCHES_PER_TICK {
            let deleted = self
                .leases
                .prune_stale(cutoff_ms, DEFAULT_PRUNE_BATCH_SIZE)
                .await?;
            total = total.saturating_add(deleted);
            if deleted < DEFAULT_PRUNE_BATCH_SIZE {
                break;
            }
        }
        Ok(total)
    }

    /// Runs [`Self::sweep_stale_leases`] on startup and every `every` until `stop` is cancelled.
    pub async fn keep_sweeping_leases(
        self,
        every: std::time::Duration,
        stop: tokio_util::sync::CancellationToken,
    ) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            match self.sweep_stale_leases(LEASE_RETENTION_MS).await {
                Ok(0) => {}
                Ok(pruned) => {
                    tracing::info!(pruned, "pruned stale execution token leases");
                }
                Err(error) => {
                    tracing::warn!(%error, "execution token lease TTL sweep failed");
                }
            }
        }
    }

    /// Immediately revokes every token belonging to `agent_id` inside `scope_id` in memory
    /// (including reusable chat-turn entries) and SQLite. Returns the count of in-memory grants
    /// removed.
    pub async fn revoke_agent_in_scope(&self, scope_id: RoomId, agent_id: &AgentId) -> usize {
        let count = {
            let mut state = self.lock();
            let victims = state.by_scope.get(&scope_id).map_or_else(Vec::new, |set| {
                set.iter()
                    .copied()
                    .filter(|h| {
                        state
                            .by_hash
                            .get(h)
                            .is_some_and(|g| g.grant.identity.actor_agent_id == *agent_id)
                    })
                    .collect()
            });
            let count = victims.len();
            state.remove_all(victims);
            count
        };
        if let Err(error) = self
            .leases
            .revoke_for_agent_in_scope(scope_id, agent_id, self.now_ms())
            .await
        {
            tracing::warn!(scope = %scope_id, agent = %agent_id, %error, "failed to revoke durable leases for removed member");
        }
        count
    }

    /// Immediately revokes every token belonging to `agent_id` in memory and SQLite.
    pub async fn revoke_agent(&self, agent_id: &AgentId) {
        self.revoke_agent_in_memory(agent_id);
        if let Err(error) = self.leases.revoke_by_agent(agent_id, self.now_ms()).await {
            tracing::warn!(agent = %agent_id, %error, "failed to revoke durable leases for agent");
        }
    }

    /// Revokes every in-memory token belonging to `agent_id`.
    pub fn revoke_agent_in_memory(&self, agent_id: &AgentId) {
        let mut state = self.lock();
        let victims = state
            .by_agent
            .get(agent_id)
            .map_or_else(Vec::new, |s| s.iter().copied().collect());
        state.remove_all(victims);
    }

    /// Revokes every token bound to `thread_id` with `fence_token <= max_fence`.
    pub async fn revoke_thread_fence(&self, thread_id: RoomId, max_fence: u64) {
        {
            let mut state = self.lock();
            let victims = state
                .by_thread
                .get(&thread_id)
                .map_or_else(Vec::new, |set| {
                    set.iter()
                        .copied()
                        .filter(|h| {
                            state
                                .by_hash
                                .get(h)
                                .is_some_and(|g| g.grant.identity.fence_token <= max_fence)
                        })
                        .collect()
                });
            state.remove_all(victims);
        }
        if let Err(error) = self
            .leases
            .revoke_by_thread_fence(thread_id, max_fence, self.now_ms())
            .await
        {
            tracing::warn!(thread = %thread_id, max_fence, %error, "failed to revoke durable thread-fence leases");
        }
    }

    /// Revokes every token bound to `thread_id`.
    pub async fn revoke_thread(&self, thread_id: RoomId) {
        self.revoke_thread_in_memory(thread_id);
        if let Err(error) = self.leases.revoke_by_thread(thread_id, self.now_ms()).await {
            tracing::warn!(thread = %thread_id, %error, "failed to revoke durable thread leases");
        }
    }

    /// Revokes every in-memory token bound to `thread_id`.
    pub fn revoke_thread_in_memory(&self, thread_id: RoomId) {
        let mut state = self.lock();
        let victims = state
            .by_thread
            .get(&thread_id)
            .map_or_else(Vec::new, |s| s.iter().copied().collect());
        state.remove_all(victims);
    }

    /// Revokes every in-memory token bound to `task_id` (and matching durable leases if linked).
    pub async fn revoke_task(&self, task_id: TaskId) {
        let hashes = self.revoke_task_in_memory(task_id);
        let now_ms = self.now_ms();
        for hash in hashes {
            if let Err(error) = self.leases.revoke_by_hash(hash, now_ms).await {
                tracing::warn!(task = task_id.get(), %error, "failed to revoke durable task lease");
            }
        }
    }

    /// Revokes every in-memory token bound to `task_id`, returning the removed SHA-256 hashes.
    #[must_use]
    pub fn revoke_task_in_memory(&self, task_id: TaskId) -> Vec<[u8; 32]> {
        let mut state = self.lock();
        let victims = state
            .by_task
            .get(&task_id)
            .map_or_else(Vec::new, |s| s.iter().copied().collect());
        state.remove_all(victims.clone());
        victims
    }

    /// Revokes every token scoped to `scope_id` in memory and SQLite.
    pub async fn revoke_scope(&self, scope_id: RoomId) {
        let victims = self.revoke_scope_in_memory(scope_id);
        let now_ms = self.now_ms();
        for hash in victims {
            if let Err(error) = self.leases.revoke_by_hash(hash, now_ms).await {
                tracing::warn!(scope = %scope_id, %error, "failed to revoke durable scope lease");
            }
        }
    }

    /// Revokes every in-memory token scoped to `scope_id`.
    #[must_use]
    pub fn revoke_scope_in_memory(&self, scope_id: RoomId) -> Vec<[u8; 32]> {
        let mut state = self.lock();
        let victims = state
            .by_scope
            .get(&scope_id)
            .map_or_else(Vec::new, |s| s.iter().copied().collect());
        state.remove_all(victims.clone());
        victims
    }

    /// Revokes every token bound to `machine` in memory and SQLite.
    pub async fn revoke_machine(&self, machine: &str) {
        let victims = self.revoke_machine_in_memory(machine);
        let now_ms = self.now_ms();
        for hash in victims {
            if let Err(error) = self.leases.revoke_by_hash(hash, now_ms).await {
                tracing::warn!(%machine, %error, "failed to revoke durable machine lease");
            }
        }
    }

    /// Revokes every in-memory token bound to `machine`.
    #[must_use]
    pub fn revoke_machine_in_memory(&self, machine: &str) -> Vec<[u8; 32]> {
        let mut state = self.lock();
        let victims = state
            .by_machine
            .get(machine)
            .map_or_else(Vec::new, |s| s.iter().copied().collect());
        state.remove_all(victims.clone());
        victims
    }

    /// Helper used during tests or direct lookups to build a chat identity cleanly.
    #[must_use]
    pub const fn chat_identity(
        actor_agent_id: AgentId,
        space_id: SpaceId,
        scope_id: RoomId,
        thread_id: Option<RoomId>,
        fence_token: u64,
        lane: ExecutionLaneKey,
    ) -> ExecutionIdentity {
        ExecutionIdentity {
            actor_agent_id,
            space_id,
            scope_id,
            thread_id,
            run_id: None,
            session_id: None,
            runtime_kind: RuntimeKind::ChatTurn,
            policy: ExecutionPolicy::Interactive,
            lane,
            fence_token,
            delegation: None,
            is_guest: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use jiff::Timestamp;
    use opensecond_core::OsRandom;
    use opensecond_db::{Database, DatabaseUrl};

    use super::*;

    #[derive(Debug)]
    struct TestClock(Timestamp);
    impl Clock for TestClock {
        fn now(&self) -> Timestamp {
            self.0
        }
    }

    async fn setup() -> (tempfile::TempDir, Database, ExecutionTokenRegistry) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tokens.db");
        let url = DatabaseUrl::from_path(&path).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let clock = Arc::new(TestClock(Timestamp::from_second(1_700_000_000).unwrap()));
        let reg =
            ExecutionTokenRegistry::new(Arc::new(OsRandom), clock, db.token_leases(), db.rooms());
        (dir, db, reg)
    }

    #[tokio::test]
    async fn endpoint_isolation_and_full_key_chat_reuse() {
        let (_dir, _db, reg) = setup().await;
        let alice = AgentId::parse("alice").unwrap();
        let id_main = ExecutionTokenRegistry::chat_identity(
            AgentId::MAIN,
            SpaceId::PERSONAL,
            RoomId::MAIN,
            None,
            1,
            ExecutionLaneKey::DirectDm {
                room_id: RoomId::MAIN,
                agent_id: AgentId::MAIN,
            },
        );
        let id_alice = ExecutionTokenRegistry::chat_identity(
            alice.clone(),
            SpaceId::PERSONAL,
            RoomId::MAIN,
            None,
            1,
            ExecutionLaneKey::Channel {
                scope_id: RoomId::MAIN,
                agent_id: alice.clone(),
            },
        );

        let tok_main_1 = reg
            .issue_or_reuse_chat(id_main.clone(), EndpointKind::Room, None, None)
            .unwrap();
        let tok_main_2 = reg
            .issue_or_reuse_chat(id_main, EndpointKind::Room, None, None)
            .unwrap();
        let tok_alice = reg
            .issue_or_reuse_chat(id_alice, EndpointKind::Room, None, None)
            .unwrap();

        assert_eq!(tok_main_1.as_str(), tok_main_2.as_str());
        assert_ne!(tok_main_1.as_str(), tok_alice.as_str());

        assert_eq!(
            reg.resolve(tok_alice.as_str(), EndpointKind::Room)
                .unwrap()
                .grant
                .identity
                .actor_agent_id,
            alice
        );
        assert!(
            reg.resolve(tok_alice.as_str(), EndpointKind::Runner)
                .is_none()
        );
        assert!(
            reg.resolve(tok_alice.as_str(), EndpointKind::Worker)
                .is_none()
        );
        assert!(reg.resolve(tok_alice.as_str(), EndpointKind::Hut).is_none());
        assert!(reg.resolve_any(tok_alice.as_str()).is_some());

        reg.revoke_agent(&alice).await;
        assert!(
            reg.resolve(tok_alice.as_str(), EndpointKind::Room)
                .is_none()
        );
        assert!(
            reg.resolve(tok_main_1.as_str(), EndpointKind::Room)
                .is_some()
        );
    }

    #[tokio::test]
    async fn durable_coding_runner_lease_survives_restart_hydration() {
        let (_dir, db, reg1) = setup().await;
        let now = Timestamp::from_second(1_700_000_000).unwrap();
        let thread = db.rooms().create("work", now).await.unwrap();
        let identity = ExecutionIdentity {
            actor_agent_id: AgentId::MAIN,
            space_id: SpaceId::PERSONAL,
            scope_id: thread.id,
            thread_id: Some(thread.id),
            run_id: None,
            session_id: None,
            runtime_kind: RuntimeKind::CodingRunner,
            policy: ExecutionPolicy::Coding,
            lane: ExecutionLaneKey::ThreadWork {
                thread_id: thread.id,
                agent_id: AgentId::MAIN,
            },
            fence_token: 3,
            delegation: None,
            is_guest: false,
        };
        let token = reg1
            .issue(
                identity,
                EndpointKind::Runner,
                None,
                Some("laptop".to_owned()),
                None,
            )
            .await
            .unwrap();
        reg1.bind_session(token.as_str(), "r-abc").await.unwrap();

        // Simulate server restart with a brand-new registry hydrated from SQLite.
        let clock = Arc::new(TestClock(now));
        let reg2 =
            ExecutionTokenRegistry::new(Arc::new(OsRandom), clock, db.token_leases(), db.rooms());
        assert_eq!(reg2.hydrate_from_db().await.unwrap(), 1);
        let resolved = reg2.resolve(token.as_str(), EndpointKind::Runner).unwrap();
        assert_eq!(resolved.grant.identity.actor_agent_id, AgentId::MAIN);
        assert_eq!(resolved.grant.identity.fence_token, 3);
        assert_eq!(resolved.grant.identity.session_id.as_deref(), Some("r-abc"));
        assert!(reg2.has_active_session_lease("r-abc"));
        assert!(reg2.has_active_thread_lease(thread.id));

        // Revoking thread fence <= 3 invalidates in memory and DB.
        reg2.revoke_thread_fence(thread.id, 3).await;
        assert!(reg2.resolve(token.as_str(), EndpointKind::Runner).is_none());
        assert_eq!(reg2.hydrate_from_db().await.unwrap(), 0);
    }

    #[tokio::test]
    async fn revoke_scope_and_machine_clear_only_matching_entries() {
        let (_dir, _db, reg) = setup().await;
        let room_a = RoomId::new(2);
        let room_b = RoomId::new(3);
        let make = |room: RoomId| {
            ExecutionTokenRegistry::chat_identity(
                AgentId::MAIN,
                SpaceId::PERSONAL,
                room,
                None,
                1,
                ExecutionLaneKey::Channel {
                    scope_id: room,
                    agent_id: AgentId::MAIN,
                },
            )
        };
        let a_box = reg
            .issue_or_reuse_chat(
                make(room_a),
                EndpointKind::Hut,
                None,
                Some("box".to_owned()),
            )
            .unwrap();
        let b_lap = reg
            .issue_or_reuse_chat(
                make(room_b),
                EndpointKind::Hut,
                None,
                Some("lap".to_owned()),
            )
            .unwrap();

        reg.revoke_scope(room_a).await;
        assert!(reg.resolve(a_box.as_str(), EndpointKind::Hut).is_none());
        assert!(reg.resolve(b_lap.as_str(), EndpointKind::Hut).is_some());

        reg.revoke_machine("lap").await;
        assert!(reg.resolve(b_lap.as_str(), EndpointKind::Hut).is_none());
    }

    #[tokio::test]
    async fn sweep_stale_leases_evicts_expired_memory_and_prunes_old_db_rows() {
        let (_dir, db, _) = setup().await;
        let day_ms: i64 = 24 * 60 * 60 * 1000;
        let now = Timestamp::from_second(1_700_000_000).unwrap();
        let now_ms = now.as_millisecond();
        let clock = Arc::new(TestClock(now));
        let reg = ExecutionTokenRegistry::new(
            Arc::new(OsRandom),
            Arc::clone(&clock) as Arc<dyn Clock>,
            db.token_leases(),
            db.rooms(),
        );
        let room = db.rooms().create("sweep", now).await.unwrap();
        let identity = |session: &str| ExecutionIdentity {
            actor_agent_id: AgentId::MAIN,
            space_id: SpaceId::PERSONAL,
            scope_id: room.id,
            thread_id: Some(room.id),
            run_id: None,
            session_id: Some(session.to_owned()),
            runtime_kind: RuntimeKind::CodingRunner,
            policy: ExecutionPolicy::Coding,
            lane: ExecutionLaneKey::ThreadWork {
                thread_id: room.id,
                agent_id: AgentId::MAIN,
            },
            fence_token: 1,
            delegation: None,
            is_guest: false,
        };

        // Active lease (no expiry)
        let active_tok = reg
            .issue(identity("r-active"), EndpointKind::Runner, None, None, None)
            .await
            .unwrap();
        // Recently expired (2 days ago -> evicted from memory, kept in DB)
        let recent_tok = reg
            .issue(
                identity("r-recent-exp"),
                EndpointKind::Runner,
                None,
                None,
                Some(now_ms - 2 * day_ms),
            )
            .await
            .unwrap();
        // Old expired (8 days ago -> evicted from memory and pruned from DB)
        let old_tok = reg
            .issue(
                identity("r-old-exp"),
                EndpointKind::Runner,
                None,
                None,
                Some(now_ms - 8 * day_ms),
            )
            .await
            .unwrap();

        let pruned = reg.sweep_stale_leases(LEASE_RETENTION_MS).await.unwrap();
        assert_eq!(pruned, 1);
        assert!(
            reg.resolve(active_tok.as_str(), EndpointKind::Runner)
                .is_some()
        );
        assert!(
            !reg.lock()
                .by_hash
                .contains_key(recent_tok.hash().as_bytes())
        );
        assert!(!reg.lock().by_hash.contains_key(old_tok.hash().as_bytes()));

        // Active + recently expired stay in SQLite; old expired is gone.
        let url = DatabaseUrl::from_path(db.path()).unwrap();
        let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
        let rows = sea_orm::ConnectionTrait::query_all_raw(
            &conn,
            sea_orm::Statement::from_string(
                sea_orm::DatabaseBackend::Sqlite,
                "SELECT session_id FROM execution_token_leases ORDER BY session_id ASC".to_owned(),
            ),
        )
        .await
        .unwrap();
        conn.close().await.unwrap();
        let sessions: Vec<String> = rows
            .into_iter()
            .map(|r| r.try_get("", "session_id").unwrap())
            .collect();
        assert_eq!(sessions, vec!["r-active", "r-recent-exp"]);
        assert_eq!(reg.sweep_stale_leases(LEASE_RETENTION_MS).await.unwrap(), 0);
        let _ = reg;
    }
}
