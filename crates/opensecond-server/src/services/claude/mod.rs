//! The agent runtime: a long-lived session of an agent CLI (Claude Code, speaking stream-json)
//! per room, behind the [`Assistant`] trait.
//!
//! Each room's session is started with its first turn and kept for the next ones: the CLI's
//! input stays open, and each turn is one user message written to it, read back until its
//! `result`. The session's id is kept (a setting per room), so after a restart, or when the
//! session was closed to make room, the next start resumes the same conversation
//! (`--resume`). Every session gets the server's MCP endpoint (`--mcp-config`) with its
//! room's agent token, so its tools act in its room; the token is passed in the CLI's
//! environment ([`MCP_TOKEN_VAR`]), never on its command line.
//!
//! - **Interrupt.** A turn whose [`Turn::interrupt`] is cancelled (the stop button, pausing)
//!   sends the CLI's `interrupt` control request; the turn's result still comes, and the turn
//!   ends without a reply.
//! - **Failover.** Sessions run on the configured accounts (each a CLI config directory, set as
//!   `CLAUDE_CONFIG_DIR`). When a turn's account runs out (a rejected rate-limit notice, an
//!   error result saying so, or the `testLimit` setting's pretend limit), the account is marked
//!   out ([`AccountPool`]), the session closes and starts again on the next account that can
//!   take work, resuming the same conversation, and the turn carries on: the same message again
//!   if nothing was done yet, else a note to carry on. With no account left, the answer reaches
//!   the chat as it came.
//! - **Sessions open at once** are capped ([`ClaudeConfig::max_sessions`]), those in a turn
//!   included: starting one more closes the room session idle longest (never Main's, never
//!   one in a turn). A room's session idle for [`IDLE`] is closed at the server's next tick
//!   ([`Assistant::close_idle`]) or the next turn anywhere (never Main's); it resumes with its
//!   next turn.
//! - **The model provider.** A session on a configured account runs on that account's login.
//!   With no account configured, it runs on the provider the owner saved from the apps
//!   (`services::agent_provider`): Anthropic's key, or an Anthropic-compatible endpoint with
//!   its token and models, in the CLI's environment only, the server's own `ANTHROPIC_*` kept
//!   out; with none saved, on the CLI's own login. The provider is read at every turn: a
//!   session started on another (or none) is closed and resumed on the new one. On another
//!   endpoint than Anthropic's, an error is a failed turn, never an account out of usage.
//! - **Not logged in.** A turn whose result says the CLI isn't logged in
//!   ([`opensecond_core::failover::says_not_logged_in`]) closes its session and puts
//!   [`CANT_THINK`] in the chat in place of the CLI's words: for the owner's own message every
//!   time, for a turn nobody asked for only the first time. The CLI is kept as signed out
//!   ([`Heard::SignedOut`](crate::services::agent_provider::Heard::SignedOut)), so nothing
//!   unattended starts ([`Assistant::can_think`]) until a provider is saved or removed, or a
//!   later turn answers ([`Heard::Answered`](crate::services::agent_provider::Heard::Answered)).
//! - **A session that dies** (the CLI crashed or was updated) fails its turn; the next turn
//!   starts it again on the same conversation. A kept session found dead at a turn's start
//!   (it ends before writing a line for the turn) is started again for that turn, once.
//! - **A conversation that can't be resumed** (the CLI says it has no conversation with the
//!   kept id: its transcript is in another account's config directory, or was cleaned up) is
//!   forgotten, logged once, and the turn starts a fresh session with the room's recent
//!   context, the same message again: the next turns never ask for the missing id.
//!
//! Nothing here is tied to one account or machine: the command, its extra arguments, the
//! model, the working directory, the accounts and an extra system prompt all come from the
//! configuration (`OPENSECOND_AGENT_*`).

mod activity;
mod agent_room;
mod cli;
pub mod judge;
mod launch;
mod pool;
mod read;
mod stream;
#[cfg(test)]
mod tests;
mod turn;
mod types;

use std::fmt;
use std::sync::{Arc, Mutex, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::failover::AccountPool;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, RoomStore, SettingStore};

pub use activity::first_sentence;
pub use agent_room::{AgentRooms, FIXED_CORE, SPECIALIST_CORE};
pub use cli::{CliPipes, CliSpawner, Launch, ProcessSpawner, STOP_GRACE, SpawnError};
pub use stream::{ClaudeStepUsage, MCP_TOKEN_VAR, Said, ToolOutcomeRecord, ToolUse};
pub use types::{AgentAccount, CANT_THINK, CARRY_ON, ClaudeConfig, ClaudeError, IDLE, RoomChoice};
pub(crate) use types::{KeptSession, kept_key};

use crate::services::agent_provider::ProviderStore;
use crate::services::session_envelope::{Ledger, SessionEnvelope};
use crate::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use types::Rooms;

/// The agent runtime: a CLI session per room.
pub struct ClaudeAssistant {
    pub(super) config: ClaudeConfig,
    pub(super) spawner: Arc<dyn CliSpawner>,
    pub(super) settings: SettingStore,
    pub(super) rooms: RoomStore,
    pub(super) tasks: Option<opensecond_db::TaskStore>,
    pub(super) clock: Arc<dyn Clock>,
    state: Mutex<Rooms>,
    /// Where the sessions' background tasks are kept (the state's `tasks`), once set.
    pub(super) jobs: Option<crate::services::plan::PlanService>,
    /// The owner's standing and trial rules, for each session's prompt, once set.
    pub(super) rules: Option<crate::services::learning::LearningService>,
    /// What the assistant always knows about the owner, for each session's prompt, once set.
    pub(super) profile: Option<crate::services::profile::ProfileService>,
    /// The configured agents, whose rooms' sessions are theirs, once set.
    pub(super) agents: Option<AgentRooms>,
    /// Where the model provider the sessions run on is saved, once set.
    pub(super) providers: Option<ProviderStore>,
    /// Node cards, sideways links, and context budget assembly, once set.
    pub(super) nodes: OnceLock<crate::services::nodes::NodeService>,
    /// Usage store for Auto headroom account ranking, once set.
    pub(super) usage: Option<opensecond_db::UsageStore>,
    /// Unified failover pool service (owns the live `"server-claude"` pool + history), once set.
    pub(super) pools: OnceLock<crate::services::pools::PoolService>,
    /// Authoritative compute routing service, once set.
    pub(super) compute: OnceLock<crate::services::compute::ComputeService>,
    /// Per-room conversation context window tracker, once set.
    pub(super) room_context: OnceLock<crate::services::room_context::RoomContextService>,
    /// Where each session's frozen prefix and what it has seen are kept (ADR 0045): the
    /// database once set, memory until then.
    pub(super) ledger: Ledger,
}

impl fmt::Debug for ClaudeAssistant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClaudeAssistant")
            .field("config", &self.config)
            .field("spawner", &self.spawner)
            .finish_non_exhaustive()
    }
}

impl ClaudeAssistant {
    /// The runtime for `config`, starting sessions with `spawner`, keeping their ids in
    /// `settings`, naming rooms from `rooms`.
    #[must_use]
    pub fn new(
        config: ClaudeConfig,
        spawner: Arc<dyn CliSpawner>,
        settings: SettingStore,
        rooms: RoomStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let fallback_pool =
            AccountPool::new(config.accounts.iter().map(|account| account.id.clone()));
        Self {
            config,
            spawner,
            settings,
            rooms,
            tasks: None,
            clock,
            state: Mutex::new(Rooms {
                fallback_pool,
                ..Rooms::default()
            }),
            jobs: None,
            rules: None,
            profile: None,
            agents: None,
            providers: None,
            nodes: OnceLock::new(),
            usage: None,
            pools: OnceLock::new(),
            compute: OnceLock::new(),
            room_context: OnceLock::new(),
            ledger: Ledger::default(),
        }
    }

    /// Keeps each session's frozen system prompt and what it has seen in `ledger` (the
    /// `prefix_ledger` table), so a resume after a restart sends the same bytes.
    #[must_use]
    pub fn with_ledger(mut self, ledger: opensecond_db::PrefixLedgerStore) -> Self {
        self.ledger = Ledger::Db(ledger);
        self
    }

    /// What reads the changing state a session is shown, and keeps the ledger: the
    /// envelope of every session of the default agent, on this engine or another.
    #[must_use]
    pub fn envelope(&self) -> SessionEnvelope {
        let envelope = SessionEnvelope::new(
            self.rooms.clone(),
            self.rules.clone(),
            self.profile.clone(),
            self.nodes.get().cloned(),
            self.ledger.clone(),
            Arc::clone(&self.clock),
        );
        match &self.tasks {
            Some(tasks) => envelope.with_tasks(tasks.clone()),
            None => envelope,
        }
    }

    /// Binds [`TaskStore`](opensecond_db::TaskStore) so session envelopes filter open task
    /// threads by active work status.
    #[must_use]
    pub fn with_tasks(mut self, tasks: opensecond_db::TaskStore) -> Self {
        self.tasks = Some(tasks);
        self
    }

    /// Binds [`RoomContextService`](crate::services::room_context::RoomContextService) to
    /// persist and broadcast real per-room context window usage.
    pub fn use_room_context(&self, context: crate::services::room_context::RoomContextService) {
        drop(self.room_context.set(context));
    }

    /// Binds [`NodeService`](crate::services::nodes::NodeService) for node cards, sideways links,
    /// and budgeted start/compaction context assembly.
    pub fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        drop(self.nodes.set(nodes));
    }

    /// Binds [`UsageStore`](opensecond_db::UsageStore) so automatic account selection prefers the
    /// account with the most headroom.
    #[must_use]
    pub fn with_usage(mut self, usage: opensecond_db::UsageStore) -> Self {
        self.usage = Some(usage);
        self
    }

    /// Binds [`PoolService`](crate::services::pools::PoolService) so Claude sessions share the
    /// live `"server-claude"` failover pool and record failover outcomes.
    pub fn use_pools(&self, pools: crate::services::pools::PoolService) {
        drop(self.pools.set(pools));
    }

    /// Binds [`ComputeService`](crate::services::compute::ComputeService) for room target,
    /// option, mode, and active-instance resolution.
    pub fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        drop(self.compute.set(compute));
    }

    /// Runs the sessions on the model provider saved in `store` while no account is
    /// configured (read at every turn, so one saved later is used from the next one).
    #[must_use]
    pub fn with_provider(mut self, store: ProviderStore) -> Self {
        self.providers = Some(store);
        self
    }

    /// Runs a configured agent's room as that agent's session: its persona and the fixed
    /// core, its MCP servers and accounts, only its tools; a disabled agent's room takes no
    /// turns. Without it every room is the default agent's.
    #[must_use]
    pub fn with_agents(mut self, agents: AgentRooms) -> Self {
        self.agents = Some(agents);
        self
    }

    /// Puts the owner's standing rules and the rules on trial (`learning`'s) in each session's
    /// prompt as it starts.
    #[must_use]
    pub fn with_rules(mut self, learning: crate::services::learning::LearningService) -> Self {
        self.rules = Some(learning);
        self
    }

    /// Puts the owner's profile, and a project room's slice of its facts, in each session's
    /// boot envelope, and sends it again as a delta when it changes.
    #[must_use]
    pub fn with_profile(mut self, profile: crate::services::profile::ProfileService) -> Self {
        self.profile = Some(profile);
        self
    }

    /// Keeps the sessions' background tasks (their background agents and commands) in
    /// `plan`'s jobs as the sessions report them: the running ones, and each one's end.
    #[must_use]
    pub fn with_jobs(mut self, plan: crate::services::plan::PlanService) -> Self {
        self.jobs = Some(plan);
        self
    }
}

impl crate::services::workers_view::AssistantTasks for ClaudeAssistant {
    fn stop<'a>(&'a self, id: &'a str) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            let Some(room) = self.room_of_task(id).await else {
                return false;
            };
            let mut state = self.state();
            if let Some(session) = state
                .open
                .iter_mut()
                .find(|(lane, _)| {
                    matches!(lane, ExecutionLaneKey::DirectDm { room_id, .. } if *room_id == room)
                })
                .map(|(_, s)| s)
            {
                let request = session.request_id("stop");
                return session.pipes.send(stream::stop_task(&request, id));
            }
            if state.busy.iter().any(
                |lane| matches!(lane, ExecutionLaneKey::DirectDm { room_id, .. } if *room_id == room),
            ) {
                state.stops.push((room, id.to_owned()));
                return true;
            }
            false
        })
    }
}

impl Assistant for ClaudeAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move {
            let agent = self
                .lane_agent(turn.lane.agent(), turn.room, turn.is_guest)
                .await;
            match agent {
                Ok(agent_room::AgentLaunchSpec::Disabled) => {
                    tracing::info!(room = %turn.room, agent = %turn.lane.agent(), "a disabled agent takes no turns");
                    Ok(None)
                }
                Ok(agent) => self
                    .turn(&turn, &live, &agent)
                    .await
                    .map_err(|error| match error {
                        ClaudeError::Stopped => AssistantError::cut_off(error),
                        error => AssistantError::new(error),
                    }),
                Err(error) => Err(AssistantError::new(error)),
            }
        })
    }

    fn test_limit(&self, room: RoomId) {
        let mut state = self.state();
        if !state.test_limit.contains(&room) {
            state.test_limit.push(room);
        }
    }

    fn close_all(&self) -> BoxFuture<'_, ()> {
        Box::pin(Self::close_all(self))
    }

    fn close_idle(&self) {
        self.close_idle_but(None);
    }

    fn accounts(&self) -> Vec<(String, Option<opensecond_core::failover::Limit>)> {
        let now = self.clock.now();
        self.with_pool(|pool| {
            pool.ids()
                .iter()
                .map(|id| (id.clone(), pool.limit(id, now).cloned()))
                .collect()
        })
    }

    fn remove_account(&self, id: &str) -> bool {
        self.with_pool_mut(|pool| pool.remove(id))
    }

    fn open_room_accounts(&self) -> Vec<(RoomId, String)> {
        let mut rooms: Vec<(RoomId, String)> = self
            .state()
            .open
            .iter()
            .filter_map(|(lane, sess)| match lane {
                ExecutionLaneKey::DirectDm { room_id, .. } => {
                    sess.account.clone().map(|account| (*room_id, account))
                }
                _ => None,
            })
            .collect();
        rooms.sort_by_key(|(room, _)| *room);
        rooms
    }

    fn use_pools(&self, pools: crate::services::pools::PoolService) {
        Self::use_pools(self, pools);
    }

    fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        Self::use_compute(self, compute);
    }

    fn reset_room_session(&self, room: RoomId) {
        Self::reset_room_session(self, room);
    }

    fn reset_agent_lane_session(&self, room: RoomId, agent: &opensecond_core::agents::AgentId) {
        Self::reset_agent_lane_session(self, room, agent);
    }

    /// The static prompt with the room's context inline ([`ClaudeAssistant::inline_prompt`]):
    /// a hut's session takes its system prompt once.
    fn room_prompt(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        Box::pin(self.inline_prompt(room))
    }

    fn room_prompt_for<'a>(
        &'a self,
        room: RoomId,
        agent: &'a opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        Box::pin(self.inline_prompt_for(room, agent, is_guest))
    }

    fn room_prompt_fingerprint<'a>(
        &'a self,
        _room: RoomId,
        agent: &'a opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        Box::pin(self.prompt_fingerprint_for(agent, is_guest))
    }

    fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        Self::use_nodes(self, nodes);
    }

    fn use_room_context(&self, context: crate::services::room_context::RoomContextService) {
        Self::use_room_context(self, context);
    }

    /// As the saved provider and the CLI's turns say
    /// ([`ProviderStore::thinks_with`]); with nowhere to read them, yes: only the CLI can tell.
    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let Some(store) = &self.providers else {
                return true;
            };
            match store.thinks_with(self.login()).await {
                Ok(thinks) => thinks.thinks(),
                Err(error) => {
                    tracing::warn!(%error, "what the agent thinks with wasn't read");
                    false
                }
            }
        })
    }
}
