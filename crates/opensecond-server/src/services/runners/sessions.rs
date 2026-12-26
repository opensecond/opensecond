//! Starting, sending to, moving, stopping, and configuring runner sessions.

use opensecond_api as api;
use opensecond_api::chat::ChatFile;
use opensecond_api::wire::session_meta;
use opensecond_core::runner::asked;
use opensecond_core::task::session as task_session;
use opensecond_core::task::session::session_label;
use opensecond_core::task::{Owner, TaskId, Who};
use opensecond_core::thread::{CodingThread, ThreadStatus};
use serde_json::{Map, Value, json};

use super::RunnerService;
use super::parse::{direct_body, is_acp_model, object, task_error};
use super::types::{DirectSession, Opened, SEE_THE_FILES, SessionError, SessionId, WorkSession};
use crate::services::runner_api::{RunnerError, Verb, by};
use crate::services::tasks::{SessionMove, SessionMoveError, SessionTask, session_rule};

impl RunnerService {
    /// The person's reply in the session `id`: `text` (or, with files alone, a line saying so)
    /// and `files`, as its next turn. The runner's answer (`{ turn, queued }`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] with nothing to send; [`SessionError::Runner`];
    /// [`SessionError::Transfer`].
    pub async fn reply(
        &self,
        id: &SessionId,
        text: &str,
        files: &[ChatFile],
    ) -> Result<Map<String, Value>, SessionError> {
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return Err(SessionError::Refused("nothing to send".to_owned()));
        }
        let machine = self.machine_of(id).await?;
        let message = if text.is_empty() { SEE_THE_FILES } else { text };
        let answer = self
            .send_turn(&machine, id, message, by::PERSON, files)
            .await?;
        let title = self
            .parts
            .store
            .get(&machine, id.as_str())
            .await?
            .map_or_else(|| id.to_string(), |thread| thread.title);
        self.note(format!("Replied in runner session {title} from the app"))
            .await;
        Ok(answer)
    }

    /// The next turn of the session `id` on `machine`, sent `by` someone, with `files` put in
    /// its inbox first: the runner's answer (`{ turn, queued }`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Transfer`].
    pub async fn send_turn(
        &self,
        machine: &str,
        id: &SessionId,
        message: &str,
        from: &str,
        files: &[ChatFile],
    ) -> Result<Map<String, Value>, SessionError> {
        for file in files {
            if let Some(path) = &file.path {
                self.parts.transfer.push(machine, id, path, from).await?;
            }
        }
        let mut body = json!({ "prompt": message, "by": from });
        if !files.is_empty() {
            body["files"] = Value::Array(
                files
                    .iter()
                    .map(|file| json!({ "name": file.name, "url": file.url, "kind": file.kind }))
                    .collect(),
            );
        }
        let answer = self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{id}/send"),
                Some(body),
            )
            .await?;
        if from == by::ASSISTANT {
            self.follow_turn(machine, id).await;
        }
        Ok(object(answer))
    }

    /// Follows the session `id` on `machine` again for a turn the assistant sent it.
    pub(super) async fn follow_turn(&self, machine: &str, id: &SessionId) {
        match self.parts.threads.followed().await {
            Ok(followed) if followed.iter().any(|thread| thread.id == id.as_str()) => return,
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(%machine, session = %id, %error, "the followed sessions could not be read");
            }
        }
        let thread = match self.parts.store.get(machine, id.as_str()).await {
            Ok(thread) => thread,
            Err(error) => {
                tracing::warn!(%machine, session = %id, %error, "a session sent a turn could not be read to follow it");
                return;
            }
        };
        if thread.as_ref().is_some_and(|thread| thread.direct) {
            return;
        }
        let why = thread.map_or_else(|| id.to_string(), |thread| thread.title);
        if let Err(error) = self.parts.threads.follow(machine, id.as_str(), &why).await {
            tracing::warn!(%machine, session = %id, %error, "a session sent a turn could not be followed");
        }
    }

    /// Stops the session `id`'s running turn (`interrupt`), or it and its queued turns (`stop`).
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn halt(
        &self,
        id: &SessionId,
        stop: bool,
    ) -> Result<Map<String, Value>, SessionError> {
        let machine = self.machine_of(id).await?;
        let what = if stop { "stop" } else { "interrupt" };
        let answer = self
            .parts
            .api
            .call(
                &machine,
                Verb::Post,
                &format!("/sessions/{id}/{what}"),
                None,
            )
            .await?;
        let done = if stop { "Stopped" } else { "Interrupted" };
        self.note(format!("{done} runner session {id}")).await;
        Ok(object(answer))
    }

    /// Changes the session `id`'s settings (`model`, `effort`, `title`) as `body` asks.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`].
    pub async fn settings(&self, id: &SessionId, body: Value) -> Result<Value, SessionError> {
        let machine = self.machine_of(id).await?;
        Ok(self
            .parts
            .api
            .call(
                &machine,
                Verb::Post,
                &format!("/sessions/{id}/settings"),
                Some(body),
            )
            .await?)
    }

    /// The person's own session, from the app.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`], [`SessionError::Refused`], [`SessionError::Transfer`], or
    /// [`SessionError::Database`].
    pub async fn start_direct(
        &self,
        ask: DirectSession,
    ) -> Result<Map<String, Value>, SessionError> {
        if !self.is_runner(&ask.machine) {
            return Err(RunnerError::Unknown(ask.machine).into());
        }
        let message = ask.message.trim().to_owned();
        if message.is_empty() && ask.files.is_empty() {
            return Err(SessionError::Refused(
                "say something to start it with".to_owned(),
            ));
        }
        let mut body = direct_body(&ask);
        match self.model_on(&ask.machine, ask.model.as_deref()).await? {
            Some(model) => body.insert("model".to_owned(), Value::String(model)),
            None => body.remove("model"),
        };
        let title = ask
            .title
            .clone()
            .filter(|title| !title.is_empty())
            .or_else(|| {
                message
                    .is_empty()
                    .then(|| ask.files.first().map(|file| file.name.clone()))
                    .flatten()
            });
        let task = self.direct_task(&ask, &message).await?;
        if let Some(title) = title {
            body.insert("title".to_owned(), Value::String(title));
        }
        let mut meta = Map::new();
        meta.insert(session_meta::DIRECT.to_owned(), Value::Bool(true));
        if let Some(task) = task {
            meta.insert(session_meta::TASK.to_owned(), json!(task.get()));
        }
        let issued_lease = if self.parts.tasks.keeps_plans() || task.is_some() {
            self.issue_runner_mcp_lease(&ask.machine, task, &mut meta)
                .await
        } else {
            None
        };
        body.insert("meta".to_owned(), Value::Object(meta));
        body.insert("by".to_owned(), Value::String(by::PERSON.to_owned()));
        let handle = self.direct_thread_handle(task).await;
        let first = |message: &str| match handle.as_deref() {
            Some(handle) => format!("{message}\n\n{}", session_rule(handle)),
            None => message.to_owned(),
        };
        if ask.files.is_empty() {
            body.insert("prompt".to_owned(), Value::String(first(&message)));
        }
        let opened = match self.open(&ask.machine, body).await {
            Ok(opened) => opened,
            Err(error) => {
                self.revoke_runner_mcp_lease(issued_lease).await;
                if let Some(task) = task {
                    self.not_started(task, &error).await;
                }
                return Err(error);
            }
        };
        if let Some(id) = opened.get("id").and_then(Value::as_str) {
            self.finalize_runner_mcp_lease(&ask.machine, id, issued_lease)
                .await;
            if let Some(task) = task {
                self.parts
                    .tasks
                    .made_for_session(task, id)
                    .await
                    .map_err(task_error)?;
            }
        } else {
            self.revoke_runner_mcp_lease(issued_lease).await;
        }
        if ask.files.is_empty() {
            return Ok(opened);
        }
        let mut opened = opened;
        let id = opened
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| SessionId::parse(id).ok())
            .ok_or_else(|| {
                SessionError::Malformed("the runner opened no session it can be sent".to_owned())
            })?;
        let message = if message.is_empty() {
            SEE_THE_FILES
        } else {
            &message
        };
        let sent = self
            .send_turn(&ask.machine, &id, &first(message), by::PERSON, &ask.files)
            .await?;
        opened.insert(
            "turn".to_owned(),
            sent.get("turn").cloned().unwrap_or(Value::Null),
        );
        Ok(opened)
    }

    async fn direct_task(
        &self,
        ask: &DirectSession,
        message: &str,
    ) -> Result<Option<TaskId>, SessionError> {
        if !self.parts.tasks.keeps_plans() {
            return Ok(None);
        }
        let place = self.place(&ask.machine);
        let title = task_session::title_from(message)
            .or_else(|| ask.title.as_deref().and_then(task_session::title_from))
            .unwrap_or_else(|| task_session::session_title("", &place));
        let made = self
            .parts
            .tasks
            .make_session_task(SessionTask {
                title,
                owner: Owner::Person,
                why: task_session::opened_from(&place),
                session: None,
            })
            .await
            .map_err(task_error)?;
        Ok(Some(made.id))
    }

    /// Puts away `task`, made for a session the runner didn't open (`error`).
    pub(crate) async fn not_started(&self, task: TaskId, error: &SessionError) {
        if let Err(failed) = self
            .parts
            .tasks
            .session_not_started(task, &error.to_string())
            .await
        {
            tracing::warn!(task = %task.key(), error = %failed, "a session's task could not be put away");
        }
    }

    /// Moves the session `id` to the task `to`, as `by` asked, on a server that keeps plans.
    ///
    /// # Errors
    ///
    /// [`SessionMoveError::NotKept`], [`SessionMoveError::NoSession`], or
    /// [`TaskService::move_session`](crate::services::tasks::TaskService::move_session)'s.
    pub async fn move_session(
        &self,
        id: &SessionId,
        to: TaskId,
        by: Who,
    ) -> Result<Vec<TaskId>, SessionMoveError> {
        if !self.parts.tasks.keeps_plans() {
            return Err(SessionMoveError::NotKept);
        }
        let Some(thread) = self.session(id.as_str()).await? else {
            return Err(SessionMoveError::NoSession(id.to_string()));
        };
        let _one = self.tasking.lock().await;
        let from = self
            .parts
            .tasks
            .move_session(SessionMove {
                session: thread.id.clone(),
                machine: thread.machine.clone(),
                title: thread.title.clone(),
                to,
                by,
            })
            .await?;
        if !from.is_empty() {
            let keys: Vec<String> = from.iter().map(|task| task.key()).collect();
            self.note(format!(
                "Moved runner session {} from {} to {}",
                session_label(&thread.id, &thread.title),
                keys.join(", "),
                to.key()
            ))
            .await;
        }
        Ok(from)
    }

    async fn build_work_body(
        &self,
        ask: &WorkSession,
    ) -> Result<(Map<String, Value>, Map<String, Value>, Option<TaskId>), SessionError> {
        let mut body = Map::new();
        body.insert("title".to_owned(), Value::String(ask.title.clone()));
        body.insert("cwd".to_owned(), Value::String(ask.cwd.clone()));
        body.insert("prompt".to_owned(), Value::String(ask.message.clone()));
        body.insert("by".to_owned(), Value::String(by::RUNNER.to_owned()));
        body.insert(
            "project".to_owned(),
            ask.project.clone().map_or(Value::Null, Value::String),
        );
        if let Some(account) = &ask.account {
            body.insert("account".to_owned(), Value::String(account.clone()));
        }
        if let Some(model) = self.model_on(&ask.machine, ask.model.as_deref()).await? {
            body.insert("model".to_owned(), Value::String(model));
        }
        body.insert(
            "effort".to_owned(),
            Value::String(ask.effort.clone().unwrap_or_else(|| "high".to_owned())),
        );
        if let Some(worktree) = &ask.worktree {
            body.insert("worktree".to_owned(), worktree.clone());
        }
        if let Some(directive) = &ask.compute_directive
            && let Ok(val) = serde_json::to_value(directive)
        {
            body.insert("computeDirective".to_owned(), val);
        }
        let mut meta = ask.meta.clone();
        if let Some(parent) = ask.parent.as_ref().filter(|parent| !parent.is_empty()) {
            meta.insert(
                session_meta::PARENT.to_owned(),
                Value::String(parent.clone()),
            );
        }
        let task_id = meta.get(session_meta::TASK).and_then(parse_meta_task_id);
        Ok((body, meta, task_id))
    }

    async fn record_initial_work_thread(
        &self,
        ask: &WorkSession,
        id: &str,
        opened: &Map<String, Value>,
    ) {
        let field = |key: &str| opened.get(key).and_then(Value::as_str).map(str::to_owned);
        let now = self.parts.clock.now();
        let mut initial = CodingThread::new(
            &ask.machine,
            id.to_owned(),
            ask.title.clone(),
            ThreadStatus::Running,
            now,
        );
        initial.project = ask.project.clone().unwrap_or_default();
        initial.doing = Some("Starting".to_owned());
        initial.since = Some(now);
        let ask_preview = asked(&ask.message);
        if !ask_preview.is_empty() {
            initial.ask = Some(ask_preview.clone());
            initial.last_ask = Some(ask_preview);
        }
        initial.account = field("account").or_else(|| ask.account.clone());
        initial.cwd = field("cwd").or_else(|| Some(ask.cwd.clone()));
        initial.branch = field("branch");
        initial.model = field("model").or_else(|| ask.model.clone());
        initial.effort = ask.effort.clone();
        if let Err(error) = self.parts.threads.record(&initial).await {
            tracing::warn!(
                machine = %ask.machine,
                session = %id,
                %error,
                "could not record initial runner session state"
            );
        }
    }

    /// A session the assistant starts for a piece of work, followed for `why`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`]; [`SessionError::Database`].
    pub async fn start_work(&self, ask: WorkSession, why: &str) -> Result<Opened, SessionError> {
        let (mut body, mut meta, task_id) = self.build_work_body(&ask).await?;
        let issued_lease = self
            .issue_runner_mcp_lease(&ask.machine, task_id, &mut meta)
            .await;
        body.insert("meta".to_owned(), Value::Object(meta));
        let opened = match self.open(&ask.machine, body).await {
            Ok(opened) => opened,
            Err(error) => {
                self.revoke_runner_mcp_lease(issued_lease).await;
                return Err(error);
            }
        };
        let id = opened
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if id.is_empty() {
            self.revoke_runner_mcp_lease(issued_lease).await;
            return Err(SessionError::Malformed(
                "the runner opened no session".to_owned(),
            ));
        }
        self.finalize_runner_mcp_lease(&ask.machine, &id, issued_lease)
            .await;
        self.parts
            .threads
            .follow(&ask.machine, &id, why)
            .await
            .map_err(|error| SessionError::Malformed(error.to_string()))?;
        self.record_initial_work_thread(&ask, &id, &opened).await;
        let field = |key: &str| opened.get(key).and_then(Value::as_str).map(str::to_owned);
        Ok(Opened {
            turn: field("turn"),
            account: field("account"),
            cwd: field("cwd"),
            branch: field("branch"),
            model: field("model"),
            id,
        })
    }

    /// The model a session on `machine` opens on.
    ///
    /// # Errors
    ///
    /// [`SessionError::Refused`] for an ACP model asked of a runner with no ACP agent;
    /// [`SessionError::Database`].
    pub async fn model_on(
        &self,
        machine: &str,
        asked: Option<&str>,
    ) -> Result<Option<String>, SessionError> {
        let asked = asked.filter(|asked| !asked.is_empty());
        let default_model = match asked {
            Some(explicit) => Some(explicit.to_owned()),
            None => match self.compute.get() {
                Some(compute) => compute
                    .personal_coding_primary()
                    .await
                    .ok()
                    .flatten()
                    .map(|t| t.model)
                    .filter(|m| !m.is_empty()),
                None => None,
            },
        };
        let Some(model) = default_model else {
            return Ok(None);
        };
        if !is_acp_model(&model, &self.engines(machine).acp_models) || self.runs_acp(machine).await
        {
            return Ok(Some(model));
        }
        if asked.is_some() {
            return Err(SessionError::Refused(format!(
                "{model} runs on an ACP agent, and the runner on {machine} has none (or is too \
                 old to run one)"
            )));
        }
        tracing::info!(%machine, %model, "the tasks' default needs an ACP agent this runner hasn't: its own default instead");
        Ok(None)
    }

    /// Sends a turn to `session` on `machine`, optionally attaching a new authoritative
    /// `ComputeDirective`.
    ///
    /// # Errors
    ///
    /// [`SessionError::Runner`] if the runner call fails or rejects the directive.
    pub async fn send_turn_with_directive(
        &self,
        machine: &str,
        id: &str,
        prompt: &str,
        by: &str,
        directive: Option<&api::compute::ComputeDirectiveDto>,
    ) -> Result<Value, SessionError> {
        let mut body = Map::new();
        body.insert("prompt".to_owned(), Value::String(prompt.to_owned()));
        if !by.is_empty() {
            body.insert("by".to_owned(), Value::String(by.to_owned()));
        }
        if let Some(dir) = directive
            && let Ok(val) = serde_json::to_value(dir)
        {
            body.insert("computeDirective".to_owned(), val);
        }
        Ok(self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{id}/turns"),
                Some(Value::Object(body)),
            )
            .await?)
    }

    /// One request to `machine`'s runner, for guided engine setup.
    ///
    /// # Errors
    ///
    /// [`RunnerError`].
    pub async fn runner_call(
        &self,
        machine: &str,
        verb: Verb,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, RunnerError> {
        self.parts.api.call(machine, verb, path, body).await
    }

    /// Whether the runner on `machine` says it has an ACP agent (`GET /info`'s `engines`).
    pub(crate) async fn runs_acp(&self, machine: &str) -> bool {
        let Ok(info) = self.parts.api.call(machine, Verb::Get, "/info", None).await else {
            return false;
        };
        info.get("engines")
            .and_then(Value::as_array)
            .is_some_and(|engines| {
                engines.iter().any(|e| {
                    e.get("kind").and_then(Value::as_str) == Some("acp")
                        && e.get("available") == Some(&Value::Bool(true))
                })
            })
    }

    async fn open(
        &self,
        machine: &str,
        body: Map<String, Value>,
    ) -> Result<Map<String, Value>, SessionError> {
        let answer = self
            .parts
            .api
            .call(machine, Verb::Post, "/sessions", Some(Value::Object(body)))
            .await?;
        Ok(object(answer))
    }
}

fn parse_meta_task_id(value: &Value) -> Option<TaskId> {
    match value {
        Value::Number(n) => n.as_i64().filter(|id| *id > 0).map(TaskId::new),
        Value::String(raw) => {
            let s = raw.trim();
            let digits = s
                .strip_prefix(opensecond_core::task::wire::KEY_PREFIX)
                .unwrap_or(s);
            digits
                .parse::<i64>()
                .ok()
                .filter(|n| *n > 0)
                .map(TaskId::new)
        }
        _ => None,
    }
}
