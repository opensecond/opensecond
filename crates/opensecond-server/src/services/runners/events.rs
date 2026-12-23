//! Ingesting runner lifecycle events, task linking, failover history, and quota hits.

use jiff::Timestamp;
use opensecond_api as api;
use opensecond_api::wire::session_meta;
use opensecond_core::RoomId;
use opensecond_core::failover::FailoverEvent;
use opensecond_core::providers::DriverKind;
use opensecond_core::providers::continuation::ContinuationOutcome;
use opensecond_core::runner::{LAST_LENGTH, QUESTION_LENGTH, asked, clip, status_line};
use opensecond_core::task::session as task_session;
use opensecond_core::task::{Owner, TaskId};
use opensecond_core::thread::{CodingThread, ThreadStatus};
use opensecond_db::DbError;
use serde_json::Value;

use super::RunnerService;
use super::parse::{name_in, task_in, text, truthy};
use super::types::{SessionError, SessionId, TELL_AGAIN, TELL_TRIES};
use crate::services::runner_api::by;
use crate::services::tasks::{SessionTask, TaskError};
use crate::services::threads::FollowedEnd;

struct EventMeta<'a> {
    machine: &'a str,
    id: &'a str,
    title: &'a str,
    kind: &'a str,
    at: Timestamp,
    first_seen: bool,
    session: &'a Value,
    event: &'a Value,
    turn: Option<&'a Value>,
}

fn apply_event_to_thread(
    thread: &mut CodingThread,
    title: &str,
    kind: &str,
    at: Timestamp,
    session: &Value,
    event: &Value,
    turn: Option<&Value>,
) {
    title.clone_into(&mut thread.title);
    thread.project = text(session, "project").unwrap_or_default();
    thread.status = ThreadStatus::from(text(session, "status").unwrap_or_default().as_str());
    thread.updated_at = at;
    thread.parent = None;
    thread.account = text(session, "account");
    thread.cwd = text(session, "cwd");
    thread.branch = text(session, "branch");
    if truthy(session.pointer(&format!("/meta/{}", session_meta::DIRECT))) {
        thread.direct = true;
        thread.model = text(session, "model");
        thread.effort = text(session, "effort");
    }
    match (kind, turn) {
        ("turn_queued", Some(turn)) => {
            let from = text(turn, "by").unwrap_or_default();
            if let Some(prompt) = text(turn, "prompt").filter(|prompt| !prompt.is_empty())
                && !matches!(from.as_str(), by::SELF | by::RUNNER)
            {
                let ask = asked(&prompt);
                thread.ask.get_or_insert_with(|| ask.clone());
                thread.last_ask = Some(ask);
            }
        }
        ("turn_started", _) => {
            thread.doing = Some("Starting".to_owned());
            thread.since = turn
                .and_then(|turn| text(turn, "started"))
                .or_else(|| text(event, "at"))
                .and_then(|at| at.parse().ok());
            thread.question = None;
        }
        ("activity", _) => {
            if let Some(doing) = text(event, "doing") {
                thread.doing = Some(doing);
            }
        }
        ("turn_finished", Some(turn)) => {
            thread.doing = None;
            thread.since = None;
            if text(turn, "outcome").as_deref() != Some("cancelled") {
                thread.last = Some(clip(&text(turn, "last").unwrap_or_default(), LAST_LENGTH));
            }
        }
        ("question", _) => {
            if let Some(question) = text(event, "text").filter(|question| !question.is_empty()) {
                thread.question = Some(clip(&question, QUESTION_LENGTH));
            }
        }
        _ => {}
    }
    if let Some(line) = thread.last.as_deref().and_then(status_line) {
        thread.status_line = Some(line);
    }
}

impl RunnerService {
    /// Takes `machine`'s event: the session's thread gets its new look (what it is doing, what
    /// it was asked, its latest answer, its question), and a note or an account move goes to
    /// the activity log.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] when it isn't a runner event of `machine`'s (no session id, or
    /// another runner's name); [`SessionError::Database`].
    pub async fn event(&self, machine: &str, event: &Value) -> Result<(), SessionError> {
        let named = text(event, "machine").unwrap_or_default();
        let session = event.get("session").unwrap_or(&Value::Null);
        let Some(id) = text(session, "id").filter(|id| !id.is_empty()) else {
            return Err(SessionError::Refused(format!(
                "not a runner event ({named})"
            )));
        };
        if named != machine || !self.is_runner(machine) {
            return Err(SessionError::Refused(format!(
                "not a runner event ({named})"
            )));
        }
        self.heard(machine);
        let session_kind = text(session, "kind")
            .or_else(|| text(session.get("meta").unwrap_or(&Value::Null), "kind"));
        if session_kind.as_deref() == Some("room") {
            return Ok(());
        }
        let now = self.parts.clock.now();
        let title = text(session, "title").unwrap_or_default();
        let kind = text(event, "kind").unwrap_or_default();
        let was = self.parts.store.get(machine, &id).await?;
        let at = text(event, "at")
            .and_then(|at| at.parse::<Timestamp>().ok())
            .unwrap_or(now);
        let mut thread = was.clone().unwrap_or_else(|| {
            CodingThread::new(machine, id.clone(), "", ThreadStatus::Queued, at)
        });
        let turn = event.get("turn").filter(|turn| turn.is_object());
        apply_event_to_thread(&mut thread, &title, &kind, at, session, event, turn);
        let end = self
            .parts
            .threads
            .record(&thread)
            .await
            .map_err(|error| match error {
                crate::services::threads::ThreadError::Database(error) => {
                    SessionError::Database(error)
                }
                other => SessionError::Malformed(other.to_string()),
            })?;
        let meta = EventMeta {
            machine,
            id: &id,
            title: &title,
            kind: &kind,
            at,
            first_seen: was.is_none(),
            session,
            event,
            turn,
        };
        let working_on = self.sync_event_task_and_room(&meta, &thread).await;
        if let Some(end) = end {
            self.tell_end(&end, &working_on).await;
        }
        if kind == "turn_started"
            && turn.and_then(|turn| text(turn, "by")).as_deref() == Some(by::ASSISTANT)
            && let Ok(session) = SessionId::parse(&id)
        {
            self.follow_turn(machine, &session).await;
        }
        self.handle_event_kind_notice(&meta, &working_on).await
    }

    async fn sync_event_task_and_room(
        &self,
        meta: &EventMeta<'_>,
        thread: &CodingThread,
    ) -> Vec<TaskId> {
        let mut working_on = Vec::new();
        if self.parts.tasks.keeps_plans() {
            match self
                .session_work(
                    meta.machine,
                    meta.id,
                    meta.session,
                    thread,
                    meta.first_seen,
                    meta.kind,
                    meta.turn,
                )
                .await
            {
                Ok(tasks) => {
                    if let Some(&task) = tasks.first() {
                        self.keep_turn(
                            meta.machine,
                            meta.id,
                            thread,
                            task,
                            meta.first_seen,
                            meta.kind,
                            meta.turn,
                        )
                        .await;
                        if meta.kind == "activity" && thread.doing.is_some() {
                            self.parts.tasks.emit_task_live_snapshot(task).await;
                        }
                        self.mirror_session_turn(
                            meta.machine,
                            meta.id,
                            thread,
                            task,
                            meta.kind,
                            meta.event,
                            meta.turn,
                            meta.at,
                        )
                        .await;
                    }
                    working_on = tasks;
                }
                Err(error) => tracing::warn!(
                    machine = %meta.machine,
                    session = %meta.id,
                    %error,
                    "a runner session's task could not be found or made"
                ),
            }
        } else if let Ok(linked) = self.parts.tasks.session_tasks(meta.id).await
            && let Some(&task) = linked.first()
        {
            self.keep_turn(
                meta.machine,
                meta.id,
                thread,
                task,
                false,
                meta.kind,
                meta.turn,
            )
            .await;
            if meta.kind == "activity" && thread.doing.is_some() {
                self.parts.tasks.emit_task_live_snapshot(task).await;
            }
            if self.threads.get().is_some() {
                self.mirror_session_turn(
                    meta.machine,
                    meta.id,
                    thread,
                    task,
                    meta.kind,
                    meta.event,
                    meta.turn,
                    meta.at,
                )
                .await;
            }
            working_on = linked;
        }
        self.ensure_event_thread_room(meta, thread, &working_on)
            .await;
        working_on
    }

    async fn ensure_event_thread_room(
        &self,
        meta: &EventMeta<'_>,
        thread: &CodingThread,
        working_on: &[TaskId],
    ) {
        if let Some(&task) = working_on.first() {
            match self.parts.tasks.ensure_thread_room(task).await {
                Ok(Some(room)) => {
                    if let Err(error) = self
                        .parts
                        .threads
                        .set_thread_room(meta.machine, meta.id, room.id)
                        .await
                    {
                        tracing::warn!(
                            machine = %meta.machine,
                            session = %meta.id,
                            task = task.get(),
                            %error,
                            "could not link runner session to task thread room"
                        );
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    tracing::warn!(
                        machine = %meta.machine,
                        session = %meta.id,
                        task = task.get(),
                        %error,
                        "could not ensure task thread room for runner session"
                    );
                }
            }
        } else if matches!(
            self.parts
                .threads
                .thread_room_of(meta.id, Some(meta.machine))
                .await,
            Ok(None)
        ) && let Err(error) = self
            .parts
            .threads
            .ensure_thread_room(meta.machine, meta.id, &thread.title, meta.at)
            .await
        {
            tracing::warn!(
                machine = %meta.machine,
                session = %meta.id,
                %error,
                "could not ensure thread room for direct runner session"
            );
        }
    }

    async fn handle_event_kind_notice(
        &self,
        meta: &EventMeta<'_>,
        working_on: &[TaskId],
    ) -> Result<(), SessionError> {
        match meta.kind {
            "note" => {
                if let Some(note) = text(meta.event, "text").filter(|note| !note.is_empty()) {
                    self.note(format!("Runner session \"{}\": {note}", meta.title))
                        .await;
                }
            }
            "account" => {
                self.record_account_failover(
                    meta.machine,
                    meta.id,
                    working_on,
                    meta.at,
                    meta.event,
                )
                .await;
                let line = self.moved_line(meta.machine, meta.event).await?;
                self.note(format!("Runner session \"{}\": {line}", meta.title))
                    .await;
            }
            "quota_hit" => {
                self.record_runner_quota_hit(meta.machine, meta.id, meta.title, meta.event)
                    .await;
            }
            _ => {}
        }
        Ok(())
    }

    /// The tasks the session `id` on `machine` works for, as this event finds it (on a server
    /// that keeps plans).
    #[expect(
        clippy::too_many_arguments,
        reason = "what one event says of its session"
    )]
    async fn session_work(
        &self,
        machine: &str,
        id: &str,
        session: &Value,
        thread: &CodingThread,
        first_seen: bool,
        kind: &str,
        turn: Option<&Value>,
    ) -> Result<Vec<TaskId>, TaskError> {
        let tasks = &self.parts.tasks;
        let mut linked = tasks.session_tasks(id).await?;
        let named = task_in(session);
        if !linked.is_empty() {
            if let Some(at) = named.and_then(|named| linked.iter().position(|task| *task == named))
            {
                linked[..=at].rotate_right(1);
            }
            return Ok(linked);
        }
        if let Some(task) = named {
            return Ok(vec![task]);
        }
        let parent = session
            .pointer(&format!("/meta/{}", session_meta::PARENT))
            .and_then(Value::as_str)
            .filter(|parent| !parent.is_empty() && *parent != id);
        let messaged = thread.direct && matches!(kind, "turn_queued" | "turn_started");
        if parent.is_none() && !messaged {
            return Ok(Vec::new());
        }
        let created = text(session, "created").and_then(|at| at.parse::<Timestamp>().ok());
        if !tasks.is_new_session(created, first_seen).await? {
            return Ok(Vec::new());
        }
        let place = self.place(machine);
        let title = messaged.then(|| {
            let prompt = turn
                .and_then(|turn| text(turn, "prompt"))
                .map(|prompt| asked(&prompt))
                .or_else(|| thread.ask.clone())
                .unwrap_or_default();
            task_session::title_from(&prompt)
                .or_else(|| task_session::title_from(&thread.title))
                .unwrap_or_else(|| task_session::session_title("", &place))
        });
        let this = self.clone();
        let (machine, id, parent) = (machine.to_owned(), id.to_owned(), parent.map(str::to_owned));
        tokio::spawn(async move {
            this.link_or_make(&machine, &id, parent.as_deref(), title, &place)
                .await
        })
        .await
        .unwrap_or_else(|error| Err(TaskError::refused(error.to_string())))
    }

    async fn link_or_make(
        &self,
        machine: &str,
        id: &str,
        parent: Option<&str>,
        title: Option<String>,
        place: &str,
    ) -> Result<Vec<TaskId>, TaskError> {
        let _one = self.tasking.lock().await;
        let tasks = &self.parts.tasks;
        let linked = tasks.session_tasks(id).await?;
        if !linked.is_empty() {
            return Ok(linked);
        }
        if let Some(parent) = parent {
            let theirs = tasks.session_tasks(parent).await?;
            let linked = tasks.link_session(&theirs, id, machine).await?;
            if !linked.is_empty() {
                return Ok(linked);
            }
        }
        let Some(title) = title else {
            return Ok(Vec::new());
        };
        let made = tasks
            .make_session_task(SessionTask {
                title,
                owner: Owner::Person,
                why: task_session::opened_from(place),
                session: Some(id.to_owned()),
            })
            .await?;
        tasks.link_session(&[made.id], id, machine).await?;
        tracing::info!(task = %made.key(), %machine, session = %id, "a task was made for a session");
        Ok(vec![made.id])
    }

    /// Records a runner's structured `"account"` failover event into `PoolService`.
    async fn record_account_failover(
        &self,
        machine: &str,
        session_id: &str,
        working_on: &[TaskId],
        at: Timestamp,
        event: &Value,
    ) {
        let Some(pools) = self.pools.get() else {
            return;
        };
        let driver = text(event, "driver")
            .filter(|s| !s.is_empty())
            .map_or(DriverKind::Claude, |d| DriverKind::from(d.as_str()));
        let continuation_family = text(event, "continuationFamily")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| match &driver {
                DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
                DriverKind::Codex => "codex:~/.codex".to_owned(),
                DriverKind::OpenCode => "opencode:local".to_owned(),
                other => other.as_str().to_owned(),
            });
        let pool_id = text(event, "poolId")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("{machine}-{}", driver.as_str()));
        let from_instance = text(event, "from")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "unknown".to_owned());
        let to_instance = text(event, "to").filter(|s| !s.is_empty());
        let outcome = text(event, "outcome")
            .and_then(|o| ContinuationOutcome::parse(&o))
            .unwrap_or_else(|| {
                if to_instance.is_some() {
                    ContinuationOutcome::Relinked
                } else {
                    ContinuationOutcome::Exhausted
                }
            });
        let reason = text(event, "why")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "account failover".to_owned());
        let detail = text(event, "detail").filter(|s| !s.is_empty());
        let resume_at = text(event, "resumeAt")
            .filter(|s| !s.is_empty())
            .and_then(|s| s.parse::<Timestamp>().ok());
        let mut room_id = text(event, "roomId")
            .and_then(|r| r.parse::<i64>().ok())
            .or_else(|| event.get("roomId").and_then(Value::as_i64))
            .map(RoomId::new);
        if room_id.is_none()
            && let Some(task) = working_on.first()
            && let Some(rt) = self.threads.get()
            && let Ok(Some(room)) = rt.rooms.of_task(*task).await
        {
            room_id = Some(room.id);
        }
        let failover = FailoverEvent {
            id: 0,
            at,
            pool_id,
            continuation_family,
            driver,
            device: machine.to_owned(),
            room_id,
            session_id: Some(session_id.to_owned()),
            from_instance,
            to_instance,
            reason,
            outcome,
            detail,
            resume_at,
        };
        if let Err(error) = pools.record_failover(failover).await {
            tracing::warn!(%machine, %session_id, %error, "could not record runner failover event");
        }
    }

    /// Records a structured `"quota_hit"` event reported by a thin runner into `ComputeService`.
    async fn record_runner_quota_hit(
        &self,
        machine: &str,
        session_id: &str,
        title: &str,
        event: &Value,
    ) {
        let target = event.get("target");
        let device = target
            .and_then(|t| text(t, "device"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| machine.to_owned());
        let instance_id = target
            .and_then(|t| text(t, "instanceId"))
            .or_else(|| text(event, "from"))
            .unwrap_or_default();
        let hit = event
            .get("quotaHit")
            .and_then(|raw| serde_json::from_value::<api::compute::QuotaHitDto>(raw.clone()).ok())
            .map_or_else(
                || opensecond_core::compute::QuotaHit {
                    kind: text(event, "why").unwrap_or_else(|| "rate_limit".to_owned()),
                    retry_after_ms: None,
                    reset_at_ms: None,
                    message: text(event, "why").unwrap_or_default(),
                },
                |dto| crate::services::compute::convert::quota_hit_from_api(&dto),
            );
        if !instance_id.is_empty()
            && let Some(compute) = self.compute.get()
            && let Err(error) = compute
                .record_quota_hit(
                    &device,
                    &instance_id,
                    &hit,
                    opensecond_core::compute::DEFAULT_MAX_COOLDOWN_MS,
                )
                .await
        {
            tracing::warn!(%machine, %session_id, %error, "could not record runner quota hit");
        }
        let target_label = if instance_id.is_empty() {
            "active target"
        } else {
            instance_id.as_str()
        };
        self.note(format!(
            "Runner session \"{title}\": hit quota limit on {target_label}"
        ))
        .await;
    }

    /// An account move's line: to which account and why, or that none was left.
    async fn moved_line(&self, machine: &str, event: &Value) -> Result<String, DbError> {
        let accounts = self.parts.usage.all().await?;
        let name = |id: Option<String>| {
            id.filter(|id| !id.is_empty())
                .map_or_else(|| "?".to_owned(), |id| name_in(&accounts, machine, &id))
        };
        let why = text(event, "why").unwrap_or_default();
        let from = name(text(event, "from"));
        Ok(
            if let Some(to) = text(event, "to").filter(|to| !to.is_empty()) {
                format!(
                    "Moved to another account ({}): {from} {why}",
                    name(Some(to))
                )
            } else {
                let when = text(event, "resumeAt")
                    .filter(|at| !at.is_empty())
                    .map_or_else(|| "in an hour".to_owned(), |at| format!("at {at}"));
                format!(
                    "{from} {why}, and every other account is out too: it carries on by itself {when}"
                )
            },
        )
    }

    async fn tell_end(&self, end: &FollowedEnd, tasks: &[TaskId]) {
        let mut tries = 1;
        loop {
            match self.parts.tasks.tell_session_end(end, tasks).await {
                Ok(told) => {
                    tracing::info!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        status = %end.thread.status,
                        why = %end.followed.why,
                        told,
                        tries,
                        "a followed session came to an end"
                    );
                    return;
                }
                Err(error) if tries < TELL_TRIES => {
                    tracing::warn!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        %error,
                        tries,
                        "a followed session's end could not be told yet"
                    );
                    tries += 1;
                    tokio::time::sleep(TELL_AGAIN).await;
                }
                Err(error) => {
                    tracing::error!(
                        machine = %end.thread.machine,
                        thread = %end.thread.id,
                        %error,
                        tries,
                        "a followed session's end could not be told"
                    );
                    return;
                }
            }
        }
    }

    pub(super) async fn note(&self, text: String) {
        if let Err(error) = self.parts.activity.note(text).await {
            tracing::warn!(%error, "an activity line could not be written");
        }
    }
}
