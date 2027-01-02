//! Account pool management, room selection, background task tracking, and idle eviction.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{MutexGuard, PoisonError};

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::SpaceId;
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::failover::{AccountPool, FailoverEvent};
use opensecond_core::providers::models;
use opensecond_core::session_lifecycle::{is_pinned_lane, should_evict_idle};
use opensecond_db::DbError;

use super::ClaudeAssistant;
use super::agent_room;
use super::stream::{self, Said};
use super::types::{IDLE, RoomChoice, Rooms, Session};
use crate::convert::timestamp_to_api;
use crate::services::agent_provider::ProviderEnv;

/// Maximum in-memory background jobs kept, newest last.
const JOBS_KEPT: usize = 20;
/// Maximum finished background jobs shown in state snapshots.
const JOBS_SHOWN: usize = 8;

/// Effective compute settings resolved for one Claude CLI turn.
#[derive(Clone, Debug, Default)]
pub(super) struct ResolvedTurnCompute {
    pub(super) model: Option<String>,
    pub(super) effort: Option<String>,
    pub(super) mode: Option<opensecond_core::providers::RuntimeMode>,
    pub(super) account: Option<String>,
    pub(super) automatic_account: bool,
    pub(super) requires_codex_runner: bool,
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

impl ClaudeAssistant {
    /// Closes any open in-memory CLI session belonging to `room` (its own lane and any other
    /// agent lane scoped to it) so its next turn starts fresh.
    pub fn reset_room_session(&self, room: RoomId) {
        self.state()
            .open
            .retain(|lane, _| lane.room() != Some(room));
    }

    /// Closes any open in-memory CLI session belonging to `(room, agent)` and clears persisted
    /// lane session keys when `agent` is removed from `room`.
    pub fn reset_agent_lane_session(&self, room: RoomId, agent: &opensecond_core::agents::AgentId) {
        self.state()
            .open
            .retain(|lane, _| !(lane.room() == Some(room) && lane.agent() == agent));
        let channel_key = super::types::lane_kept_key(&ExecutionLaneKey::Channel {
            scope_id: room,
            agent_id: agent.clone(),
        });
        let thread_key = super::types::lane_kept_key(&ExecutionLaneKey::ThreadWork {
            thread_id: room,
            agent_id: agent.clone(),
        });
        let event_key = super::types::lane_kept_key(&ExecutionLaneKey::BackgroundEvents {
            room_id: room,
            agent_id: agent.clone(),
        });
        let settings = self.settings.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                drop(settings.remove(&channel_key).await);
                drop(settings.remove(&thread_key).await);
                drop(settings.remove(&event_key).await);
            });
        }
    }

    pub(super) fn with_pool<R>(&self, f: impl FnOnce(&AccountPool) -> R) -> R {
        let cb = if let Some(pools) = self.pools.get() {
            match pools
                .live_pools()
                .try_with_pool(crate::services::pools::SERVER_CLAUDE_POOL_ID, f)
            {
                Ok(out) => return out,
                Err(unused) => unused,
            }
        } else {
            f
        };
        let state = self.state();
        cb(&state.fallback_pool)
    }

    pub(super) fn with_pool_mut<R>(&self, f: impl FnOnce(&mut AccountPool) -> R) -> R {
        let cb = if let Some(pools) = self.pools.get() {
            match pools
                .live_pools()
                .try_with_pool_mut(crate::services::pools::SERVER_CLAUDE_POOL_ID, f)
            {
                Ok(out) => return out,
                Err(unused) => unused,
            }
        } else {
            f
        };
        let mut state = self.state();
        cb(&mut state.fallback_pool)
    }

    pub(super) fn account_config_dir(&self, id: &str) -> Option<PathBuf> {
        self.config
            .accounts
            .iter()
            .find(|known| known.id == id)
            .and_then(|known| {
                known.config_dir.clone().or_else(|| {
                    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".claude"))
                })
            })
    }

    pub(super) fn account_dirs_in(&self, allowed: Option<&[String]>) -> Vec<PathBuf> {
        self.config
            .accounts
            .iter()
            .filter(|known| allowed.is_none_or(|ids| ids.iter().any(|id| id == &known.id)))
            .filter_map(|known| known.config_dir.clone())
            .collect()
    }

    /// Returns the server-local Claude account IDs permitted in `room`'s Space, or `None` when
    /// `ComputeService` is not attached (standalone unit tests). Fails closed on lookup error.
    pub(super) async fn allowed_accounts_for_room(
        &self,
        room: RoomId,
    ) -> Option<(SpaceId, Vec<String>)> {
        let compute = self.compute.get()?;
        match compute
            .permitted_server_claude_accounts_for_room(room)
            .await
        {
            Ok(allowed) => Some(allowed),
            Err(error) => {
                tracing::warn!(%room, %error, "failed reading permitted Space accounts; failing closed");
                Some((SpaceId::PERSONAL, Vec::new()))
            }
        }
    }

    pub(super) fn relink_enabled(&self) -> bool {
        self.pools.get().is_none_or(|pools| {
            pools
                .live_pools()
                .relink_on_failover(crate::services::pools::SERVER_CLAUDE_POOL_ID)
        })
    }

    pub(super) async fn record_failover_event(&self, event: FailoverEvent) {
        if let Some(pools) = self.pools.get()
            && let Err(error) = pools.record_failover(event).await
        {
            tracing::warn!(%error, "could not record Claude failover event");
        }
    }

    /// The provider a session starting now runs on.
    pub(super) async fn session_provider(&self) -> Result<Option<ProviderEnv>, DbError> {
        match &self.providers {
            Some(store) => store.env(&self.config.accounts).await,
            None => Ok(None),
        }
    }

    /// Resolves the launch setup strictly by `agent` (never by `room`).
    pub(super) async fn lane_agent(
        &self,
        agent: &opensecond_core::agents::AgentId,
        room: RoomId,
        is_guest: bool,
    ) -> Result<agent_room::AgentLaunchSpec, DbError> {
        match &self.agents {
            Some(agents) => {
                agents
                    .for_agent(agent, room, is_guest, opensecond_api::mcp::SERVER_NAME)
                    .await
            }
            None => Ok(agent_room::AgentLaunchSpec::Main),
        }
    }

    /// Reads `room` and `agent`'s Team Lead compute resolution (model, preferred account,
    /// reasoning effort, and clamped access mode) from
    /// [`ComputeService`](crate::services::compute::ComputeService), honoring any explicit
    /// override on `chosen` and falling back to persisted `agent_brains` directly when full
    /// Space compute routing yields no decision.
    pub(super) async fn room_compute(
        &self,
        room: RoomId,
        agent: &opensecond_core::agents::AgentId,
        is_event: bool,
        chosen: &RoomChoice,
        allowed: Option<&[String]>,
    ) -> ResolvedTurnCompute {
        let mut out = ResolvedTurnCompute {
            model: chosen.model.as_deref().and_then(non_empty),
            effort: None,
            mode: None,
            account: chosen
                .account
                .as_deref()
                .filter(|id| self.can_take_in(id, allowed))
                .map(str::to_owned),
            automatic_account: false,
            requires_codex_runner: false,
        };
        let Some(compute) = self.compute.get() else {
            return out;
        };
        let resolved = match compute
            .resolve_chat(crate::services::compute::roles::ChatAsk {
                room,
                agent: Some(agent),
                event: is_event,
            })
            .await
        {
            Ok(Some(resolved)) => Some(resolved),
            Ok(None) => None,
            Err(error) => {
                tracing::debug!(%room, %agent, %error, "room compute resolution fell back to agent brain / defaults");
                None
            }
        };
        if let Some(resolved) = resolved {
            let candidate = &resolved.decision.selected;
            let is_claude_driver = matches!(
                candidate.driver,
                ComputeDriverKind::Claude | ComputeDriverKind::Http
            );
            if is_claude_driver {
                out.automatic_account = resolved.automatic_account;
                if out.account.is_none() {
                    if let Some(preferred) = resolved.preferred_account.as_deref() {
                        if self.can_take_in(preferred, allowed) {
                            out.account = Some(preferred.to_owned());
                        }
                    } else if !resolved.automatic_account
                        && self.can_take_in(&candidate.instance_id, allowed)
                    {
                        out.account = Some(candidate.instance_id.clone());
                    }
                }
                if resolved.has_brain_target {
                    if !resolved.has_explicit_brain_policy
                        && resolved.policy_id.as_deref()
                            == Some(crate::services::compute::PERSONAL_CHAT_POLICY_ID)
                        && let Some(brain_model) =
                            resolved.brain_claude_model.as_deref().and_then(non_empty)
                    {
                        out.model = Some(brain_model);
                    } else if let Some(model) = non_empty(&candidate.model) {
                        out.model = Some(model);
                    }
                } else if out.model.is_none()
                    && resolved
                        .policy_id
                        .as_deref()
                        .is_some_and(|id| id != crate::services::compute::PERSONAL_CHAT_POLICY_ID)
                    && let Some(model) = non_empty(&candidate.model)
                {
                    out.model = Some(model);
                }
                out.effort = resolved.options.get(models::REASONING).cloned();
            } else if room == RoomId::MAIN
                && !is_event
                && candidate.driver == ComputeDriverKind::Codex
            {
                // Never send an interactive Main prompt to a different account/provider.
                out.requires_codex_runner = true;
            } else {
                tracing::warn!(
                    %room,
                    %agent,
                    driver = ?candidate.driver,
                    model = %candidate.model,
                    "agent brain resolved to a non-Claude driver while running on server-side ClaudeAssistant; keeping Claude CLI fallback model"
                );
            }
            out.mode = self.clamp_room_mode(resolved.mode).await;
            return out;
        }
        match compute.resolve_brain_claude_fallback(agent, is_event).await {
            Ok(Some(fallback)) => {
                if fallback.model.is_some() {
                    out.model = fallback.model;
                }
                if fallback.effort.is_some() {
                    out.effort = fallback.effort;
                }
                out.mode = self.clamp_room_mode(fallback.mode).await;
            }
            Ok(None) => {}
            Err(err) => {
                tracing::debug!(%room, %agent, error = %err, "agent brain fallback could not be read");
            }
        }
        out
    }

    async fn clamp_room_mode(
        &self,
        mode: Option<opensecond_core::providers::RuntimeMode>,
    ) -> Option<opensecond_core::providers::RuntimeMode> {
        let asked = mode?;
        let ceiling = crate::services::providers::mode_policy(&self.settings)
            .await
            .rooms;
        Some(asked.min(ceiling))
    }

    /// What `room`'s session said of its background tasks.
    pub(super) async fn background(&self, room: RoomId, said: Said) {
        match said {
            Said::TaskStarted { id } => {
                let now = self.clock.now();
                self.state().started.insert(id, now);
            }
            Said::BackgroundTasks { tasks } => {
                let now = self.clock.now();
                let api_room = opensecond_api::ids::RoomId::new(room.get());
                let mut state = self.state();
                state
                    .background_tasks
                    .retain(|job| !job.is_running() || job.room != Some(api_room));
                for (id, description, kind) in tasks {
                    let started_at = state.started.get(&id).copied().unwrap_or(now);
                    state
                        .background_tasks
                        .push(opensecond_api::background::BackgroundTask {
                            id,
                            description,
                            kind,
                            status: opensecond_api::background::WorkStatus::Running,
                            started_at: Some(timestamp_to_api(started_at)),
                            ended_at: None,
                            summary: None,
                            room: Some(api_room),
                        });
                }
                let excess = state.background_tasks.len().saturating_sub(JOBS_KEPT);
                state.background_tasks.drain(..excess);
            }
            Said::TaskEnded {
                id,
                status,
                summary,
            } => {
                let line = {
                    let mut state = self.state();
                    state.started.remove(&id);
                    let Some(index) = state.background_tasks.iter().position(|job| job.id == id)
                    else {
                        return;
                    };
                    let mut job = state.background_tasks.remove(index);
                    job.status = opensecond_api::background::WorkStatus::from(status.as_str());
                    job.ended_at = Some(timestamp_to_api(self.clock.now()));
                    job.summary = Some(summary.chars().take(500).collect());
                    let said = match status.as_str() {
                        "completed" => "Finished",
                        "failed" => "Failed",
                        _ => "Stopped",
                    };
                    let line = format!("{said}: {}", job.description);
                    state.background_tasks.push(job);
                    let excess = state.background_tasks.len().saturating_sub(JOBS_KEPT);
                    state.background_tasks.drain(..excess);
                    line
                };
                if let Some(activity) = self.activity.get()
                    && let Err(error) = activity.note(line).await
                {
                    tracing::warn!(%error, "a background task's end wasn't logged");
                }
            }
            _ => {}
        }
    }

    /// Running and recently finished background jobs reported by active CLI sessions.
    #[must_use]
    pub fn background_tasks(&self) -> Vec<opensecond_api::background::BackgroundTask> {
        let jobs = self.state().background_tasks.clone();
        let (running, ended): (Vec<_>, Vec<_>) = jobs
            .into_iter()
            .partition(opensecond_api::background::BackgroundTask::is_running);
        running
            .into_iter()
            .chain(ended.into_iter().rev().take(JOBS_SHOWN))
            .collect()
    }

    pub(super) fn state(&self) -> MutexGuard<'_, Rooms> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `room`'s next turns on `choice` (the model, and the account it prefers); a
    /// session open on another model is started again on it, the conversation going on.
    pub fn choose_for(&self, room: RoomId, choice: RoomChoice) {
        let mut state = self.state();
        if choice == RoomChoice::default() {
            state.chosen.remove(&room);
        } else {
            state.chosen.insert(room, choice);
        }
    }

    /// Runs `lane`'s next turns on `choice` (isolated from other agents sharing the room).
    pub fn choose_for_lane(&self, lane: ExecutionLaneKey, choice: RoomChoice) {
        let mut state = self.state();
        if choice == RoomChoice::default() {
            state.chosen_lanes.remove(&lane);
        } else {
            state.chosen_lanes.insert(lane, choice);
        }
    }

    /// Best automatic Claude account based on `UsageStore` headroom, restricted to `allowed`
    /// (when provided) and keeping `keep` sticky while it still has >= 10% headroom so live
    /// sessions do not churn unnecessarily.
    pub(super) async fn best_auto_account(
        &self,
        exclude: &[&str],
        keep: Option<&str>,
        allowed: Option<&[String]>,
    ) -> Option<String> {
        let usage = self.usage.as_ref()?;
        let now = self.clock.now();
        let eligible_ids: Vec<String> = self.with_pool(|pool| {
            pool.ids()
                .iter()
                .filter(|id| {
                    !exclude.contains(&id.as_str())
                        && allowed.is_none_or(|ids| ids.iter().any(|a| a == *id))
                        && pool.can_work(id, now)
                })
                .cloned()
                .collect()
        });
        if eligible_ids.len() <= 1 {
            return eligible_ids.into_iter().next();
        }
        let rows = usage.all().await.ok()?;
        let mut freshest: HashMap<String, opensecond_core::account::AccountUse> = HashMap::new();
        for row in rows {
            if row.provider != opensecond_core::account::PROVIDER_CLAUDE
                || row.scope != opensecond_core::account::SCOPE_ANY
                || row.opt_in
                || !row.logged_in
                || !row.enabled
                || row.limited(now)
                || !eligible_ids.contains(&row.id)
            {
                continue;
            }
            match freshest.get(&row.id) {
                Some(had) if had.checked >= row.checked => {}
                _ => {
                    freshest.insert(row.id.clone(), row);
                }
            }
        }
        let has_numbers = freshest
            .values()
            .any(|row| row.used5h.is_some() || row.used7d.is_some());
        if !has_numbers {
            return None;
        }
        if let Some(kept) = keep
            && eligible_ids.iter().any(|id| id == kept)
            && let Some(row) = freshest.get(kept)
            && row.room(now) >= 10.0
        {
            return Some(kept.to_owned());
        }
        freshest
            .into_values()
            .max_by(|a, b| {
                a.room(now).total_cmp(&b.room(now)).then_with(|| {
                    let pos = |id: &str| {
                        eligible_ids
                            .iter()
                            .position(|x| x == id)
                            .unwrap_or(usize::MAX)
                    };
                    pos(&b.id).cmp(&pos(&a.id))
                })
            })
            .map(|best| best.id)
    }

    /// `lane`'s open session, when it runs on `model` (one on another is closed so the turn
    /// starts it again on the new one, the conversation going on).
    pub(super) fn take_open(
        &self,
        lane: &ExecutionLaneKey,
        model: Option<&str>,
    ) -> Option<Session> {
        let open = self.state().open.remove(lane)?;
        if open.model.as_deref() == model {
            return Some(open);
        }
        tracing::info!(
            %lane,
            from = open.model.as_deref().unwrap_or("default"),
            to = model.unwrap_or("default"),
            "the room's model changed: restarting its session on it"
        );
        None
    }

    /// What `lane`'s turns run on, consulting per-lane choices first and falling back to the
    /// room-level choice only for `DirectDm` lanes.
    pub(super) fn chosen_for_lane(&self, lane: &ExecutionLaneKey) -> RoomChoice {
        let state = self.state();
        if let Some(choice) = state.chosen_lanes.get(lane) {
            return choice.clone();
        }
        match lane {
            ExecutionLaneKey::DirectDm { room_id, .. } => {
                state.chosen.get(room_id).cloned().unwrap_or_default()
            }
            _ => RoomChoice::default(),
        }
    }

    /// Whether account `id` is one of the runtime's, permitted in `allowed` (when given), and
    /// can take work now.
    pub(super) fn can_take_in(&self, id: &str, allowed: Option<&[String]>) -> bool {
        if let Some(ids) = allowed
            && !ids.iter().any(|allowed_id| allowed_id == id)
        {
            return false;
        }
        let now = self.clock.now();
        self.with_pool(|pool| {
            pool.ids().iter().any(|known| known == id) && pool.limit(id, now).is_none()
        })
    }

    /// The model the sessions run on when none is chosen for a room.
    #[must_use]
    pub fn configured_model(&self) -> Option<&str> {
        self.config.model.as_deref()
    }

    /// The accounts' ids, in the order they are tried.
    #[must_use]
    pub fn account_ids(&self) -> Vec<String> {
        self.with_pool(|pool| pool.ids().to_vec())
    }

    /// Which account `id` is out until, if it is (for the app and the tests).
    #[must_use]
    pub fn out_until(&self, id: &str) -> Option<Timestamp> {
        let now = self.clock.now();
        self.with_pool(|pool| pool.limit(id, now).map(|limit| limit.until))
    }

    /// Rooms whose session is open now (between turns).
    #[must_use]
    pub fn open_rooms(&self) -> Vec<RoomId> {
        let mut rooms: Vec<RoomId> = self
            .state()
            .open
            .keys()
            .filter_map(|lane| match lane {
                ExecutionLaneKey::DirectDm { room_id, .. } => Some(*room_id),
                _ => None,
            })
            .collect();
        rooms.sort_unstable();
        rooms
    }

    /// Closes every session open between turns, and resolves once each CLI has exited (each
    /// gets [`super::STOP_GRACE`] after `SIGTERM`, all at once). The server awaits it when it
    /// stops, after its turns ended.
    pub async fn close_all(&self) {
        let sessions: Vec<Session> = self.state().open.drain().map(|(_, open)| open).collect();
        let exits: Vec<_> = sessions
            .iter()
            .map(|session| session.pipes.exited.clone())
            .collect();
        if !sessions.is_empty() {
            tracing::info!(sessions = sessions.len(), "closing the agent sessions");
        }
        drop(sessions);
        for exited in exits {
            exited.cancelled().await;
        }
    }

    pub(super) fn take_test_limit(&self, room: RoomId) -> bool {
        let mut state = self.state();
        let before = state.test_limit.len();
        state.test_limit.retain(|asked| *asked != room);
        state.test_limit.len() < before
    }

    /// Closes the sessions of rooms (not Main, not `room`) idle for [`IDLE`].
    pub(super) fn close_idle_but(&self, lane: Option<&ExecutionLaneKey>) {
        let now = self.clock.now();
        let mut state = self.state();
        state.open.retain(|open, session| {
            let keep = Some(open) == lane
                || !should_evict_idle(open, now.duration_since(session.used_at), IDLE);
            if !keep {
                tracing::info!(room = %open, "closed a room's idle agent session");
            }
            keep
        });
    }

    /// Closes the session idle longest (never Main's, never `room`'s, never one in a turn)
    /// while the open ones, those in a turn included, would be more than
    /// [`super::ClaudeConfig::max_sessions`] with `room`'s. When every other one is Main's or in
    /// a turn, `room`'s starts anyway.
    pub(super) fn make_room(&self, room: &ExecutionLaneKey) {
        let mut state = self.state();
        let Rooms { open, busy, .. } = &mut *state;
        loop {
            let others = open
                .keys()
                .chain(busy.iter())
                .filter(|other| *other != room)
                .collect::<HashSet<_>>()
                .len();
            if others < self.config.max_sessions.max(1) {
                return;
            }
            let oldest = open
                .iter()
                .filter(|(idle, _)| !is_pinned_lane(idle) && *idle != room && !busy.contains(*idle))
                .min_by_key(|(_, session)| session.used_at)
                .map(|(idle, _)| idle.clone());
            let Some(oldest) = oldest else {
                tracing::debug!(%room, others, "every other agent session is Main's or in a turn");
                return;
            };
            open.remove(&oldest);
            tracing::info!(room = %oldest, "closed a room's agent session to make room");
        }
    }

    /// Sends the stops asked for `room`'s background tasks while its turn held the session.
    pub(super) fn send_stops(&self, room: RoomId, session: &mut Session) {
        let stops: Vec<String> = {
            let mut state = self.state();
            let (mine, others) = std::mem::take(&mut state.stops)
                .into_iter()
                .partition(|(at, _)| *at == room);
            state.stops = others;
            mine.into_iter().map(|(_, task)| task).collect()
        };
        for task in stops {
            let id = session.request_id("stop");
            if !session.pipes.send(stream::stop_task(&id, &task)) {
                tracing::debug!(%room, "the session ended before its task could be stopped");
            }
        }
    }

    /// Looks up the room owning a running CLI background job `id`.
    pub(super) fn room_of_task(&self, id: &str) -> Option<RoomId> {
        self.state()
            .background_tasks
            .iter()
            .find(|job| job.id == id && job.is_running())
            .and_then(|job| job.room)
            .map(|room| RoomId::new(room.get()))
    }
}
