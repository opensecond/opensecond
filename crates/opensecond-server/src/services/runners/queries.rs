//! Runner session queries, row mapping, pickers, account refresh, and health ticks.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::PoisonError;
use std::time::Duration;

use opensecond_api as api;
use opensecond_core::RoomId;
use opensecond_core::account::AccountUse;
use opensecond_core::task::TaskId;
use opensecond_core::thread::{CodingThread, ThreadStatus};
use opensecond_db::DbError;
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use super::RunnerService;
use super::parse::{account_of, form, name_in, object, parse_engines, room_of};
use super::types::{
    DEFAULT_RUNNER, Filter, LIST_LENGTH, STATE_MINE, STATE_SESSIONS, SessionError, SessionId,
};
use crate::convert::{room_to_api, timestamp_to_api};
use crate::services::runner_api::{RunnerError, Verb};

impl RunnerService {
    /// Every thread on the runners' machines.
    pub(super) async fn runner_threads(&self) -> Result<Vec<CodingThread>, DbError> {
        let mut all = Vec::new();
        for machine in self.machines() {
            all.extend(self.parts.store.on_machine(&machine).await?);
        }
        Ok(all)
    }

    /// The session `id`'s thread, on whichever runner it is.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn session(&self, id: &str) -> Result<Option<CodingThread>, DbError> {
        for machine in self.machines() {
            if let Some(thread) = self.parts.store.get(&machine, id).await? {
                return Ok(Some(thread));
            }
        }
        Ok(None)
    }

    /// The runner the session `id` is on: the one that reported it, else the first runner.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`] with [`RunnerError::Unknown`] when no runner is configured.
    pub async fn machine_of(&self, id: &SessionId) -> Result<String, SessionError> {
        if let Some(thread) = self.session(id.as_str()).await? {
            return Ok(thread.machine);
        }
        self.machines()
            .into_iter()
            .next()
            .ok_or_else(|| RunnerError::Unknown(DEFAULT_RUNNER.to_owned()).into())
    }

    /// The name of the account `id` on `machine`: its runner's name for it, else another
    /// runner's, else the id.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn account_name(
        &self,
        machine: &str,
        id: Option<&str>,
    ) -> Result<Option<String>, DbError> {
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return Ok(None);
        };
        let accounts = self.parts.usage.all().await?;
        Ok(Some(name_in(&accounts, machine, id)))
    }

    /// The sessions list: the runners' sessions `filter` keeps, newest first, [`LIST_LENGTH`] at
    /// most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn sessions(&self, filter: Filter) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let plans = self.parts.tasks.keeps_plans();
        let linked: Option<Vec<String>> = match filter.task.filter(|task| *task != 0) {
            Some(_) if !plans => return Ok(Vec::new()),
            Some(task) => Some(self.parts.tasks.linked_sessions(TaskId::new(task)).await?),
            None => None,
        };
        let mut threads: Vec<CodingThread> = self
            .runner_threads()
            .await?
            .into_iter()
            .filter(|thread| {
                filter
                    .room
                    .is_none_or(|room| room == RoomId::MAIN || room_of(thread) == room)
                    && (!filter.direct || thread.direct)
                    && linked.as_ref().is_none_or(|ids| ids.contains(&thread.id))
            })
            .collect();
        threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
        threads.truncate(LIST_LENGTH);
        let accounts = self.parts.usage.all().await?;
        let tasks = if plans || self.threads.get().is_some() {
            let ids: Vec<String> = threads.iter().map(|thread| thread.id.clone()).collect();
            self.parts.tasks.sessions_tasks(&ids).await?
        } else {
            BTreeMap::new()
        };
        let thread_rooms = self.thread_rooms_map(&tasks).await?;
        Ok(threads
            .iter()
            .map(|thread| {
                let list = tasks.get(&thread.id);
                let thread_room = list.and_then(|ids| {
                    ids.iter()
                        .find_map(|task_id| thread_rooms.get(task_id).copied())
                });
                self.row(thread, &accounts, list, thread_room)
            })
            .collect())
    }

    async fn thread_rooms_map(
        &self,
        tasks: &BTreeMap<String, Vec<TaskId>>,
    ) -> Result<BTreeMap<TaskId, RoomId>, DbError> {
        let Some(rt) = self.threads.get() else {
            return Ok(BTreeMap::new());
        };
        let task_ids: Vec<TaskId> = tasks
            .values()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if task_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        Ok(rt
            .rooms
            .of_tasks(&task_ids)
            .await?
            .into_iter()
            .map(|(task, room)| (task, room.id))
            .collect())
    }

    /// The state's `sessions`: every room's, the running and queued ones first, then the
    /// newest others, [`STATE_SESSIONS`] at least.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn state_sessions(&self) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let all = self.sessions(Filter::default()).await?;
        let busy =
            |row: &api::work::RunnerSession| matches!(row.status.as_str(), "running" | "queued");
        let running = all.iter().filter(|row| busy(row)).count();
        let (first, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(busy);
        Ok(first
            .into_iter()
            .chain(rest)
            .take(STATE_SESSIONS.max(running))
            .collect())
    }

    /// The state's `mySessions`: the person's own, every room's, [`STATE_MINE`] at most.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn my_sessions(&self) -> Result<Vec<api::work::RunnerSession>, DbError> {
        let mut mine = self
            .sessions(Filter {
                direct: true,
                ..Filter::default()
            })
            .await?;
        mine.truncate(STATE_MINE);
        Ok(mine)
    }

    /// Reads both `state_sessions` and `my_sessions` while loading `runner_threads()` and
    /// `usage.all()` only once.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn state_and_my_sessions(
        &self,
    ) -> Result<(Vec<api::work::RunnerSession>, Vec<api::work::RunnerSession>), DbError> {
        let mut all_threads = self.runner_threads().await?;
        all_threads.sort_by_key(|thread| std::cmp::Reverse(thread.updated_at));
        let mut state_threads: Vec<CodingThread> =
            all_threads.iter().take(LIST_LENGTH).cloned().collect();
        let mut mine_threads: Vec<CodingThread> = all_threads
            .into_iter()
            .filter(|thread| thread.direct)
            .take(STATE_MINE)
            .collect();
        let plans = self.parts.tasks.keeps_plans();
        let accounts = self.parts.usage.all().await?;
        let tasks = if plans || self.threads.get().is_some() {
            let ids: Vec<String> = state_threads
                .iter()
                .chain(mine_threads.iter())
                .map(|thread| thread.id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            self.parts.tasks.sessions_tasks(&ids).await?
        } else {
            BTreeMap::new()
        };
        let thread_rooms = self.thread_rooms_map(&tasks).await?;
        let map_row = |thread: &CodingThread| {
            let list = tasks.get(&thread.id);
            let thread_room = list.and_then(|ids| {
                ids.iter()
                    .find_map(|task_id| thread_rooms.get(task_id).copied())
            });
            self.row(thread, &accounts, list, thread_room)
        };
        let all_state: Vec<api::work::RunnerSession> =
            state_threads.drain(..).map(|t| map_row(&t)).collect();
        let busy =
            |row: &api::work::RunnerSession| matches!(row.status.as_str(), "running" | "queued");
        let running = all_state.iter().filter(|row| busy(row)).count();
        let (first, rest): (Vec<_>, Vec<_>) = all_state.into_iter().partition(busy);
        let state_sessions = first
            .into_iter()
            .chain(rest)
            .take(STATE_SESSIONS.max(running))
            .collect();
        let my_sessions = mine_threads.drain(..).map(|t| map_row(&t)).collect();
        Ok((state_sessions, my_sessions))
    }

    pub(super) fn row(
        &self,
        thread: &CodingThread,
        accounts: &[AccountUse],
        tasks: Option<&Vec<TaskId>>,
        thread_room: Option<RoomId>,
    ) -> api::work::RunnerSession {
        let running = thread.status == ThreadStatus::Running;
        api::work::RunnerSession {
            id: thread.id.clone().into(),
            machine: thread.machine.clone().into(),
            title: thread.title.clone(),
            project: thread.project.clone(),
            status: thread.status.as_str().to_owned(),
            updated_at: timestamp_to_api(thread.updated_at),
            place: self.place(&thread.machine),
            doing: thread.doing.clone(),
            account: thread.account.clone(),
            account_name: thread
                .account
                .as_deref()
                .filter(|id| !id.is_empty())
                .map(|id| name_in(accounts, &thread.machine, id)),
            ask: thread.ask.clone(),
            last: thread.last.clone(),
            direct: thread.direct,
            model: thread.model.clone(),
            cwd: thread.cwd.clone(),
            branch: thread.branch.clone(),
            status_line: thread.status_line.clone(),
            since: thread.since.filter(|_| running).map(timestamp_to_api),
            effort: thread.effort.clone(),
            question: thread.question.clone(),
            tasks: tasks
                .into_iter()
                .flatten()
                .map(|task| api::ids::TaskId::new(task.get()))
                .collect(),
            room: room_to_api(room_of(thread)),
            thread_room: thread_room.map(room_to_api),
        }
    }

    /// The folders on `machine` for the new-session sheet: where to start (no `path`, with the
    /// projects' folders there), or `path`'s folders.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn folders(
        &self,
        machine: &str,
        path: Option<&str>,
    ) -> Result<Map<String, Value>, SessionError> {
        let at = path.filter(|path| !path.is_empty());
        let query = at.map_or_default(|path| format!("?{}", form(&[("path", path)])));
        let mut answer = object(
            self.parts
                .api
                .call(machine, Verb::Get, &format!("/folders{query}"), None)
                .await?,
        );
        if at.is_none() {
            answer.insert("projects".to_owned(), Value::Array(Vec::new()));
        }
        Ok(answer)
    }

    /// The branches of the repository `cwd` is in, on `machine`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn branches(
        &self,
        machine: &str,
        cwd: &str,
    ) -> Result<Map<String, Value>, SessionError> {
        let query = form(&[("cwd", cwd)]);
        Ok(object(
            self.parts
                .api
                .call(machine, Verb::Get, &format!("/branches?{query}"), None)
                .await?,
        ))
    }

    /// `machine`'s accounts as its runner lists them now, kept (logins left out).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Database`].
    pub async fn refresh_accounts(&self, machine: &str) -> Result<(), SessionError> {
        let answer = self
            .parts
            .api
            .call(machine, Verb::Get, "/accounts", None)
            .await?;
        let accounts: Vec<AccountUse> = answer
            .get("accounts")
            .and_then(Value::as_array)
            .map_or_default(|list| {
                list.iter()
                    .filter_map(|item| account_of(machine, item))
                    .collect()
            });
        let parsed_engines = parse_engines(&answer, &accounts);
        self.engines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(machine.to_owned(), parsed_engines);
        self.parts
            .usage
            .replace(machine, &accounts, self.parts.clock.now())
            .await?;
        Ok(())
    }

    /// Looks at every runner once: its health, and when it answers, its accounts.
    pub async fn tick(&self) {
        for machine in self.machines() {
            self.tick_one(&machine).await;
        }
    }

    /// Looks at `machine`'s runner once: its health, and when it answers, its accounts.
    pub async fn tick_one(&self, machine: &str) {
        let error = self.parts.api.health(machine).await.err();
        let changed = {
            let mut looks = self.looks.lock().unwrap_or_else(PoisonError::into_inner);
            let look = looks.entry(machine.to_owned()).or_default();
            let error_changed = look.error != error;
            look.error.clone_from(&error);
            let mut at_changed = false;
            if error.is_none() {
                let now = self.parts.clock.now();
                at_changed = look.at != Some(now);
                look.at = Some(now);
            }
            error_changed || at_changed
        };
        if changed && let Some(versioner) = self.versioner.get() {
            versioner.bump_global();
        }
        if error.is_none()
            && let Err(error) = self.refresh_accounts(machine).await
        {
            tracing::debug!(%machine, %error, "a runner's accounts could not be read");
        }
    }

    /// Looks at every runner every `every` until `stop`. It runs with no runner known too: a
    /// runner paired later is looked at from the next tick.
    pub async fn keep_looking(self, every: Duration, stop: CancellationToken) {
        let mut ticks = tokio::time::interval(every);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = stop.cancelled() => return,
                _ = ticks.tick() => {}
            }
            self.tick().await;
        }
    }
}
