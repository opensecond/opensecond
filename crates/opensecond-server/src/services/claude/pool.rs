//! Account pool management, room selection, background task tracking, and idle eviction.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{MutexGuard, PoisonError};

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::execution::ExecutionLaneKey;
use opensecond_core::failover::{AccountPool, FailoverEvent};
use opensecond_core::providers::models;
use opensecond_db::DbError;

use super::ClaudeAssistant;
use super::agent_room;
use super::stream::{self, Said};
use super::types::{IDLE, RoomChoice, Rooms, Session};
use crate::convert::timestamp_to_api;
use crate::services::agent_provider::ProviderEnv;
use opensecond_api as api;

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
        let settings = self.settings.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                drop(settings.remove(&channel_key).await);
                drop(settings.remove(&thread_key).await);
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

    pub(super) fn all_account_dirs(&self) -> Vec<PathBuf> {
        self.config
            .accounts
            .iter()
            .filter_map(|known| known.config_dir.clone())
            .collect()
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

    /// Reads `room`'s Team Lead compute resolution (preferred account, reasoning effort, and
    /// clamped access mode) from [`ComputeService`](crate::services::compute::ComputeService),
    /// honoring any explicit room override on `chosen`.
    pub(super) async fn room_compute(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_event: bool,
        chosen: &RoomChoice,
    ) -> (
        Option<String>,
        Option<opensecond_core::providers::RuntimeMode>,
        Option<String>,
    ) {
        let mut preferred = chosen
            .account
            .as_deref()
            .filter(|id| self.can_take(id))
            .map(str::to_owned);
        let Some(compute) = self.compute.get() else {
            return (None, None, preferred);
        };
        let resolved = match compute
            .resolve_chat(crate::services::compute::roles::ChatAsk {
                room,
                agent,
                event: is_event,
            })
            .await
        {
            Ok(Some(resolved)) => resolved,
            Ok(None) => return (None, None, preferred),
            Err(error) => {
                tracing::debug!(%room, %error, "room compute resolution fell back to defaults");
                return (None, None, preferred);
            }
        };
        if preferred.is_none() {
            let candidate = &resolved.decision.selected;
            if matches!(
                candidate.driver,
                ComputeDriverKind::Claude | ComputeDriverKind::Http
            ) && self.can_take(&candidate.instance_id)
            {
                preferred = Some(candidate.instance_id.clone());
            }
        }
        let effort = resolved.options.get(models::REASONING).cloned();
        let mut mode = resolved.mode;
        if let Some(asked) = mode {
            let ceiling = crate::services::providers::mode_policy(&self.settings)
                .await
                .rooms;
            mode = Some(asked.min(ceiling));
        }
        (effort, mode, preferred)
    }

    /// What `room`'s session said of its background tasks.
    pub(super) async fn background(&self, room: RoomId, said: Said) {
        match said {
            Said::TaskStarted { id } => {
                let now = self.clock.now();
                self.state().started.insert(id, now);
            }
            Said::BackgroundTasks { tasks } => self.jobs_running(room, tasks).await,
            Said::TaskEnded {
                id,
                status,
                summary,
            } => self.job_ended(&id, &status, &summary).await,
            _ => {}
        }
    }

    /// `room`'s session has these background tasks running now.
    async fn jobs_running(&self, room: RoomId, tasks: Vec<(String, String, String)>) {
        let Some(plan) = &self.jobs else { return };
        let now = self.clock.now();
        let live = {
            let state = self.state();
            tasks
                .into_iter()
                .map(|(id, description, kind)| api::background::BackgroundTask {
                    started_at: Some(timestamp_to_api(
                        state.started.get(&id).copied().unwrap_or(now),
                    )),
                    id,
                    description,
                    kind,
                    status: api::background::WorkStatus::Running,
                    ended_at: None,
                    summary: None,
                    room: None,
                })
                .collect()
        };
        let api_room = api::ids::RoomId::new(room.get());
        if let Err(error) = plan.jobs_running(api_room, live).await {
            tracing::warn!(%room, %error, "the session's background tasks weren't kept");
        }
    }

    /// A background task ended.
    async fn job_ended(&self, id: &str, status: &str, summary: &str) {
        self.state().started.remove(id);
        let Some(plan) = &self.jobs else { return };
        if let Err(error) = plan.job_ended(id, status, summary).await {
            tracing::warn!(%error, "a background task's end wasn't kept");
        }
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

    /// Best automatic Claude account based on `UsageStore` headroom, keeping `keep` sticky while
    /// it still has >= 10% headroom so live sessions do not churn unnecessarily.
    pub(super) async fn best_auto_account(
        &self,
        exclude: &[&str],
        keep: Option<&str>,
    ) -> Option<String> {
        let usage = self.usage.as_ref()?;
        let now = self.clock.now();
        let eligible_ids: Vec<String> = self.with_pool(|pool| {
            pool.ids()
                .iter()
                .filter(|id| !exclude.contains(&id.as_str()) && pool.can_work(id, now))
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

    /// `room`'s open session, when it runs on the model chosen for the room (one on another
    /// is closed, so the turn starts it again on the new one, the conversation going on).
    pub(super) fn take_open(
        &self,
        lane: &ExecutionLaneKey,
        chosen: &RoomChoice,
    ) -> Option<Session> {
        let open = self.state().open.remove(lane)?;
        if open.model == chosen.model {
            return Some(open);
        }
        tracing::info!(%lane, "the room's model changed: restarting its session on it");
        None
    }

    /// What `room`'s turns run on, as chosen for it.
    pub(super) fn chosen(&self, room: RoomId) -> RoomChoice {
        self.state().chosen.get(&room).cloned().unwrap_or_default()
    }

    /// Whether account `id` is one of the runtime's and can take work now.
    fn can_take(&self, id: &str) -> bool {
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
        let idle = jiff::SignedDuration::try_from(IDLE).unwrap_or_default();
        let main = crate::services::agent_turns::direct_dm_lane(
            RoomId::MAIN,
            opensecond_core::agents::AgentId::MAIN,
        );
        let mut state = self.state();
        state.open.retain(|open, session| {
            let keep =
                *open == main || Some(open) == lane || now.duration_since(session.used_at) < idle;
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
        let main = crate::services::agent_turns::direct_dm_lane(
            RoomId::MAIN,
            opensecond_core::agents::AgentId::MAIN,
        );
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
                .filter(|(idle, _)| **idle != main && *idle != room && !busy.contains(*idle))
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

    /// The room whose session runs background task `id`, as the jobs say.
    pub(super) async fn room_of_task(&self, id: &str) -> Option<RoomId> {
        let plan = self.jobs.as_ref()?;
        let jobs = plan.jobs().await.ok()?;
        let job = jobs
            .into_iter()
            .find(|job| job.id == id && job.is_running())?;
        Some(
            job.room
                .map_or(RoomId::MAIN, |room| RoomId::new(room.get())),
        )
    }
}
