//! The person's changes from the app (ticks, parks, archive, quick add, a task's or a project's
//! fields, a posted X reply), a program's job, findings filed in bulk and subtasks kept in step.

use opensecond_api as api;
use opensecond_core::task::board::{ProjectChange, ProjectStatus};
use opensecond_core::task::finding::{FindingIn, same_title};
use opensecond_core::task::rollup::Family;
use opensecond_core::task::{
    ArtifactId, GoalId, Landed, Owner, ProjectId, Size, Status, Task, TaskChange, TaskId, Who,
    date_only, day,
};
use opensecond_db::NewTask;
use serde_json::Value;

use super::{TaskError, TaskService, shape};

/// Formats a model id as people read it (e.g. `claude-opus-5-5[1m]` -> `Claude Opus 5.5`).
fn model_label(model: &str) -> String {
    let id = model.split('[').next().unwrap_or(model);
    let words: Vec<&str> = id.split('-').collect();
    let title = |word: &str| {
        let mut chars = word.chars();
        chars.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(chars).collect()
        })
    };
    match words.as_slice() {
        ["claude", family, major, minor] => {
            format!("Claude {} {major}.{minor}", title(family))
        }
        ["gemini", "pro", "orchestrator", flavour] => format!("Gemini {}", title(flavour)),
        ["gemini", "pro", "orchestrator"] => "Gemini Orchestrator".to_owned(),
        _ => words
            .iter()
            .map(|word| title(word))
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// The history line of a task the person archived.
const ARCHIVED: &str = "Archived by the owner";
/// The history line of a task the person took out of the archive.
const UNARCHIVED: &str = "Unarchived by the owner";

fn archived_with(parent: TaskId) -> String {
    format!("Archived with {}", parent.key())
}

/// One subtask to keep in step, by id or by title under the parent (made when missing).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgressItem {
    /// The subtask.
    pub id: Option<TaskId>,
    /// Its title.
    pub title: Option<String>,
    /// Its status.
    pub status: Option<Status>,
    /// Its count so far.
    pub progress: Option<i64>,
    /// What its count goes to.
    pub total: Option<i64>,
    /// What it counts.
    pub unit: Option<String>,
}

/// Findings to file under a scan.
pub type FindingsItem = FindingIn;

/// Options for [`TaskService::quick_add_with`].
#[derive(Clone, Debug)]
pub struct QuickAdd {
    /// Task title.
    pub title: String,
    /// Task owner (`Person` or `Assistant`).
    pub owner: Owner,
    /// Optional goal id.
    pub goal: Option<i64>,
    /// Optional project id.
    pub project: Option<i64>,
    /// Optional task brief.
    pub body: Option<String>,
    /// Optional size estimate.
    pub size: Option<Size>,
    /// Optional deadline (`YYYY-MM-DD`).
    pub deadline: Option<String>,
    /// Enable ultra mode.
    pub ultra: bool,
    /// Its Space (none: its Channel's, its parent's, else the Personal Space).
    pub space: Option<i64>,
    /// The Channel it is made in.
    pub channel: Option<i64>,
    /// The task it goes under.
    pub parent: Option<i64>,
}

impl Default for QuickAdd {
    fn default() -> Self {
        Self {
            title: String::new(),
            owner: Owner::Person,
            goal: None,
            project: None,
            body: None,
            size: None,
            deadline: None,
            ultra: false,
            space: None,
            channel: None,
            parent: None,
        }
    }
}

enum DecideByNote {
    Unchanged,
    Cleared,
    Set,
}

impl TaskService {
    /// The person's tick on a step: done (the assistant hears it, to line up what's next), or
    /// back to to do.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn todo_done(&self, id: TaskId, done: bool) -> Result<(), TaskError> {
        let room_id = self.scope_of(id).await?;
        let now = self.now();
        let item = self
            .work_items
            .get(room_id)
            .await
            .map_err(|e| TaskError::refused(e.to_string()))?;
        let is_personal = item
            .as_ref()
            .is_some_and(|i| i.work_kind == opensecond_core::work_item::WorkKind::PersonalTodo);
        let stage = item.as_ref().map(|i| i.stage);
        if done {
            if stage != Some(opensecond_core::work_item::WorkStatus::Done) {
                self.work_items
                    .transition_stage(
                        opensecond_db::TransitionStageInput {
                            thread_id: room_id,
                            to: opensecond_core::work_item::WorkStatus::Done,
                            actor: opensecond_core::work_item::WorkActor::human_owner("owner"),
                            reason: None,
                            manual_close: true,
                            idempotency_key: None,
                        },
                        now,
                    )
                    .await
                    .map_err(|e| TaskError::refused(e.to_string()))?;
            }
            let task = self
                .tasks
                .update(id, TaskChange::status(Status::Done), Who::Person, None, now)
                .await?;
            if task.status == Status::Done {
                self.tell_about(
                    &task,
                    "plan",
                    format!(
                        "The person did {}: {}. Line up what's next for that goal if it helps.",
                        task.key(),
                        task.title
                    ),
                    "was marked done by the owner",
                    None,
                )
                .await?;
            }
        } else if !is_personal && stage == Some(opensecond_core::work_item::WorkStatus::Done) {
            self.work_items
                .revert_before_ship(
                    opensecond_db::RevertBeforeShipInput {
                        thread_id: room_id,
                        actor: opensecond_core::work_item::WorkActor::human_owner("owner"),
                        reason: Some("Unchecked by owner".to_owned()),
                        reverted_pr_uri: None,
                        idempotency_key: None,
                    },
                    now,
                )
                .await
                .map_err(|e| TaskError::refused(e.to_string()))?;
        } else {
            let _ = self
                .update(id, TaskChange::status(Status::Todo), Who::Person, None)
                .await?;
        }
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    /// The person parks a step until `until` (none: back now).
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn todo_park(&self, id: TaskId, until: Option<String>) -> Result<(), TaskError> {
        let task = self
            .update(
                id,
                TaskChange {
                    parked_until: Some(until.clone()),
                    ..TaskChange::default()
                },
                Who::Person,
                None,
            )
            .await?;
        let when = until
            .as_deref()
            .filter(|u| !u.is_empty())
            .map_or_default(|u| format!(" until {}", u.chars().take(10).collect::<String>()));
        self.activity
            .note(format!("The person parked {}{when}", task.title))
            .await?;
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    /// The person's Archive: put away for good (canceled, shown as Archived), with its open
    /// subtasks at any depth; their workers stop, and the assistant hears it once.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a done task or no such task.
    pub async fn archive(&self, id: TaskId) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        if task.status == Status::Canceled {
            return Ok(());
        }
        if task.status == Status::Done {
            return Err(TaskError::refused(format!(
                "{} is done already",
                task.key()
            )));
        }
        let family = self.tasks.family().await?;
        let kids: Vec<TaskId> = family
            .descendants(id)
            .into_iter()
            .filter(|kid| {
                family
                    .get(*kid)
                    .is_some_and(|row| !row.finding && row.status.is_open())
            })
            .collect();
        let away = TaskChange {
            status: Some(Status::Canceled),
            today: Some(false),
            ..TaskChange::default()
        };
        self.update(id, away.clone(), Who::Person, Some(ARCHIVED))
            .await?;
        let with = archived_with(id);
        for kid in &kids {
            self.update(*kid, away.clone(), Who::Person, Some(&with))
                .await?;
        }
        let mut stopped = Vec::new();
        for at in std::iter::once(id).chain(kids.iter().copied()) {
            if self
                .tasks
                .get(at)
                .await?
                .is_some_and(|t| t.worker.is_some())
            {
                self.stop_worker(at).await?;
                stopped.push(format!("{}'s worker", at.key()));
            }
        }
        let subs = subtasks_line(&kids, "and its open subtask");
        let stopped = if stopped.is_empty() {
            String::new()
        } else {
            format!("stopped already: {}. ", stopped.join(", "))
        };
        self.tell_about(
            &task,
            "owner",
            format!(
                "The person archived {} \"{}\"{subs} from the app: put away for good, not done. Don't raise it again or count it; {stopped}Stop any thread, watch or check-in still tied to it. If they unarchive it, you'll hear.",
                task.key(),
                task.title
            ),
            "was archived by the owner: put away for good, not done; don't carry it on",
            Some(format!("archived:{}:{}", id.get(), self.iso())),
        )
        .await?;
        self.activity
            .note(format!(
                "The person archived {}: {}{subs}",
                task.key(),
                task.title
            ))
            .await?;
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    /// Takes a task out of the archive, back to to do, with the subtasks the archive took with
    /// it (not ones closed before it).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for no such task.
    pub async fn unarchive(&self, id: TaskId) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        if task.status != Status::Canceled {
            return Ok(());
        }
        self.update(
            id,
            TaskChange::status(Status::Todo),
            Who::Person,
            Some(UNARCHIVED),
        )
        .await?;
        let with = archived_with(id);
        let family = self.tasks.family().await?;
        let mut back = Vec::new();
        for kid in family.descendants(id) {
            let Some(row) = self.tasks.get(kid).await? else {
                continue;
            };
            if row.status == Status::Canceled && row.last.as_deref() == Some(with.as_str()) {
                self.update(
                    kid,
                    TaskChange::status(Status::Todo),
                    Who::Person,
                    Some(UNARCHIVED),
                )
                .await?;
                back.push(kid);
            }
        }
        let subs = subtasks_line(&back, "with");
        self.tell_about(
            &task,
            "owner",
            format!(
                "The person unarchived {} \"{}\"{subs}: it's back in to do. Pick it up again as it was (a brief: its worker; else what it needs next).",
                task.key(),
                task.title
            ),
            "is back in to do: the owner took it out of the archive",
            Some(format!("unarchived:{}:{}", id.get(), self.iso())),
        )
        .await?;
        self.activity
            .note(format!(
                "The person unarchived {}: {}{subs}",
                task.key(),
                task.title
            ))
            .await?;
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    /// The person renames the task `id` to `title` (trimmed; 1 to
    /// [`api::task_rename::TITLE_MAX`] characters), through the same change as the assistant's
    /// `task_update`; its history says `Renamed: <old> → <new>` (nothing when it is the same).
    /// The task as the lists show it.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a blank or too long title; [`TaskError::Db`]. `None` for no
    /// such task.
    pub async fn rename(
        &self,
        id: TaskId,
        title: &str,
    ) -> Result<Option<api::tasks::Issue>, TaskError> {
        let title = title.trim();
        if title.is_empty() {
            return Err(TaskError::refused("a task's title can't be blank"));
        }
        if title.chars().count() > api::task_rename::TITLE_MAX {
            return Err(TaskError::refused(format!(
                "a task's title is at most {} characters",
                api::task_rename::TITLE_MAX
            )));
        }
        let Some(task) = self.tasks.get(id).await? else {
            return Ok(None);
        };
        if task.title != title {
            self.update(
                id,
                TaskChange {
                    title: Some(title.to_owned()),
                    ..TaskChange::default()
                },
                Who::Person,
                None,
            )
            .await?;
            let line = format!("Renamed: {} → {title}", task.title);
            let line = opensecond_core::guard::key_mask::mask(&line, &[], None);
            self.tasks.note(id, Who::Person, &line, self.now()).await?;
        }
        self.issue(id).await
    }

    /// The person's quick add: a task of their own, with its goal and project.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn quick_add(
        &self,
        title: &str,
        goal: Option<i64>,
        project: Option<i64>,
    ) -> Result<(), TaskError> {
        self.quick_add_with(QuickAdd {
            title: title.to_owned(),
            owner: Owner::Person,
            goal,
            project,
            ..QuickAdd::default()
        })
        .await?;
        Ok(())
    }

    /// Creates a task from the app with optional owner, brief, size, deadline, and ultra mode,
    /// starting the worker immediately when assistant-assigned with a brief.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn quick_add_with(&self, input: QuickAdd) -> Result<Task, TaskError> {
        let due = day(input.deadline.as_deref()).map_err(TaskError::Refused)?;
        let body = input
            .body
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_owned);
        let place = self.place(input.space, input.channel).await?;
        let mut made = self
            .create(
                NewTask {
                    title: input.title.trim().to_owned(),
                    body,
                    owner: Some(input.owner),
                    goal: input.goal.map(GoalId::new),
                    pid: input.project.map(ProjectId::new),
                    due,
                    size: input.size,
                    space: place.space,
                    room: place.channel,
                    parent: input.parent.filter(|p| *p > 0).map(TaskId::new),
                    ..NewTask::default()
                },
                Who::Person,
            )
            .await?;
        if input.ultra {
            made = self
                .update(
                    made.id,
                    TaskChange {
                        ultra: Some(true),
                        ..TaskChange::default()
                    },
                    Who::Person,
                    None,
                )
                .await?;
        }
        if made.owner == Owner::Assistant
            && made.body.as_deref().is_some_and(|b| !b.trim().is_empty())
        {
            let _ = self.workers.kickoff(made.id).await;
        }
        self.emit_task_live_snapshot(made.id).await;
        Ok(made)
    }

    /// The person sets a task's deadline, size, project, decide-by day, description, ultra
    /// mode or model from the app (`taskSet`); the assistant hears what it works from.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a bad day or a change the rules refuse.
    pub async fn task_set(&self, set: &api::settings::TaskChange) -> Result<(), TaskError> {
        let id = TaskId::new(set.id.get());
        let mut change = TaskChange::default();
        if let Some(deadline) = patched(&set.deadline) {
            change.due =
                Some(day(deadline.map(api::time::Day::as_str)).map_err(TaskError::Refused)?);
        }
        if let Some(hard) = set.hard {
            change.hard = Some(hard);
        }
        if let Some(size) = patched(&set.size) {
            change.size = Some(size.and_then(|s| Size::parse(s)));
        }
        if let Some(project) = patched(&set.project) {
            change.pid = Some(project.map(|p| ProjectId::new(p.get())));
        }
        let decide_by = patched(&set.decide_by).map(|d| d.map(api::time::Day::as_str));
        if let Some(decide_by) = decide_by {
            change.decide_by = Some(match decide_by.filter(|d| !d.is_empty()) {
                Some(text) => Some(date_only(text, &self.zone).map_err(TaskError::Refused)?),
                None => None,
            });
        }
        let body = set.body.as_deref().map(str::trim);
        if let Some(body) = body {
            change.body = Some((!body.is_empty()).then(|| body.to_owned()));
        }
        if let Some(ultra) = set.ultra {
            change.ultra = Some(ultra);
        }
        let model = set.model.as_deref().map(str::trim);
        if let Some(model) = model {
            change.model = Some((!model.is_empty()).then(|| model.to_owned()));
        }
        if let Some(owner) = set.owner.as_deref().and_then(Owner::parse) {
            change.owner = Some(owner);
        }
        self.place_change(
            &mut change,
            set.space_id,
            super::places::ChannelMove::of(patched(&set.channel_id).map(|c| c.map(|c| c.get()))),
        )
        .await?;
        let task = self.update(id, change, Who::Person, None).await?;
        let decide_by_note = match decide_by {
            None => DecideByNote::Unchanged,
            Some(Some(d)) if !d.is_empty() => DecideByNote::Set,
            Some(_) => DecideByNote::Cleared,
        };
        self.record_task_set_notes(&task, model, decide_by_note, set.ultra, body)
            .await?;
        if task.owner == Owner::Assistant
            && task.status == Status::Todo
            && !task.tracked
            && !task.finding
            && task.parked_until.is_none()
            && task.body.as_deref().is_some_and(|b| !b.trim().is_empty())
            && (set.body.is_some() || set.owner.is_some())
        {
            let _ = self.workers.kickoff(task.id).await;
        }
        self.emit_task_live_snapshot(id).await;
        Ok(())
    }

    async fn record_task_set_notes(
        &self,
        task: &Task,
        model: Option<&str>,
        decide_by: DecideByNote,
        ultra: Option<bool>,
        body: Option<&str>,
    ) -> Result<(), TaskError> {
        let id = task.id;
        if let Some(model) = model {
            let line = if model.is_empty() {
                "Runs on the tasks' default model".to_owned()
            } else {
                format!("Runs on {}", model_label(model))
            };
            self.note(id, Who::Person, &line, false).await?;
        }
        match decide_by {
            DecideByNote::Unchanged => {}
            DecideByNote::Set => {
                let line = format!(
                    "Decide by {}",
                    task.decide_by
                        .map_or_else(|| "null".to_owned(), |d| d.to_string())
                );
                self.note(id, Who::Person, &line, false).await?;
            }
            DecideByNote::Cleared => {
                self.note(id, Who::Person, "No decide-by date", false)
                    .await?;
            }
        }
        if let Some(ultra) = ultra {
            self.ultra_set(task, ultra).await?;
        }
        if let Some(body) = body {
            self.note(id, Who::Person, "Changed the description", false)
                .await?;
            let said = if body.is_empty() {
                format!(
                    "The person cleared the description of {} \"{}\"",
                    task.key(),
                    task.title
                )
            } else {
                format!(
                    "The person wrote the description of {} \"{}\": {}",
                    task.key(),
                    task.title,
                    body.chars().take(1500).collect::<String>()
                )
            };
            self.tell_about(
                task,
                "plan",
                said,
                "has a new description from the owner",
                None,
            )
            .await?;
        }
        Ok(())
    }

    /// The person turned ultra mode on or off for `task`: its history says so, and whoever it
    /// is for hears it.
    async fn ultra_set(&self, task: &Task, ultra: bool) -> Result<(), TaskError> {
        let line = if ultra {
            "Turned ultra mode on"
        } else {
            "Turned ultra mode off"
        };
        self.note(task.id, Who::Person, line, false).await?;
        self.tell_about(
            task,
            "plan",
            format!(
                "The person turned ultra mode {} for {} \"{}\"{}.",
                if ultra { "on" } else { "off" },
                task.key(),
                task.title,
                if ultra {
                    ": its next run splits the work across sub-agents"
                } else {
                    ""
                }
            ),
            "had ultra mode changed by the owner",
            None,
        )
        .await?;
        Ok(())
    }

    /// Makes or changes a project; the assistant hears the person's changes (`projectSet`).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a new project with no name or no such project.
    pub async fn set_project(
        &self,
        id: Option<ProjectId>,
        change: ProjectChange,
    ) -> Result<ProjectId, TaskError> {
        Ok(self.projects.set(id, change, self.now()).await?)
    }

    /// The person sets a project's priority, deadline, status or pause from the app.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a bad day or no such project.
    pub async fn project_set(&self, set: &api::settings::ProjectChange) -> Result<(), TaskError> {
        let id = ProjectId::new(set.id.get());
        let days = |text: Option<Option<&api::time::Day>>| -> Result<Option<Option<jiff::civil::Date>>, TaskError> {
            text.map(|d| day(d.map(api::time::Day::as_str)).map_err(TaskError::Refused))
                .transpose()
        };
        let change = ProjectChange {
            priority: set.priority.map(i32::from),
            deadline: days(patched(&set.deadline))?,
            hard: set.hard,
            status: set
                .status
                .as_ref()
                .and_then(|s| ProjectStatus::parse(s.as_str())),
            paused_until: days(set.paused_until.as_ref().map(Some))?,
            ..ProjectChange::default()
        };
        self.set_project(Some(id), change).await?;
        let p = self
            .projects
            .get(id)
            .await?
            .ok_or_else(|| TaskError::refused(format!("no project {id}")))?;
        let priority = ["none", "urgent", "high", "medium", "low"]
            .get(usize::try_from(p.priority).unwrap_or(usize::MAX))
            .copied()
            .unwrap_or("undefined");
        let deadline = p.deadline.map_or_else(
            || ", no deadline".to_owned(),
            |d| format!(", deadline {d} ({})", if p.hard { "hard" } else { "soft" }),
        );
        let until = p.paused_until.map_or_default(|d| format!(" until {d}"));
        self.tell(
            "plan",
            format!(
                "The person set project \"{}\": priority {priority}{deadline}, {}{until}.",
                p.name,
                p.status.as_str()
            ),
            None,
        )
        .await
    }

    /// The person posted reply `option` of an X post's suggestions: kept on it, written to its
    /// task's history, and the task done.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    #[expect(
        clippy::too_many_lines,
        reason = "records posted reply artifact, verified evidence, and optional zero-check closure"
    )]
    pub async fn x_posted(&self, artifact: ArtifactId, option: usize) -> Result<(), TaskError> {
        let Some(found) = self.artifacts.get(artifact).await? else {
            return Ok(());
        };
        if found.kind != opensecond_db::X_REPLY {
            return Ok(());
        }
        let Some(mut x) = found
            .data
            .as_deref()
            .and_then(|d| serde_json::from_str::<api::x_reply::XReply>(d).ok())
        else {
            return Ok(());
        };
        let Some(reply) = x.replies.get(option).cloned() else {
            return Ok(());
        };
        x.posted = Some(api::x_reply::XPosted {
            option: u32::try_from(option).unwrap_or(u32::MAX),
            text: reply.text.clone(),
            at: opensecond_server_foundation::convert::timestamp_to_api(self.now()),
        });
        let data =
            serde_json::to_string(&x).map_err(|error| TaskError::refused(error.to_string()))?;
        self.artifacts.set_data(artifact, &data).await?;
        self.note(
            found.task,
            Who::Person,
            &format!(
                "Posted reply {} to @{} on X: \"{}\" ({})",
                option + 1,
                x.author.as_deref().unwrap_or("?"),
                reply.text,
                x.post_url
            ),
            false,
        )
        .await?;
        if self.task(found.task).await?.status != Status::Done {
            let room_id = self.scope_of(found.task).await?;
            let now = self.now();
            let ev_outcome = self
                .work_items
                .record_evidence(
                    opensecond_db::RecordEvidenceInput {
                        thread_id: room_id,
                        kind: opensecond_core::work_item::EvidenceKind::Artifact,
                        external_uri: x.post_url.clone(),
                        external_id: Some(format!("x_reply:{artifact}")),
                        commit_sha: None,
                        state: opensecond_core::work_item::EvidenceState::Passed,
                        trust_level: opensecond_core::work_item::EvidenceTrustLevel::KernelObserved,
                        source_plugin: "kernel".to_owned(),
                        payload_json: serde_json::json!({
                            "artifactId": artifact.get(),
                            "option": option,
                        }),
                        observed_at: now,
                        idempotency_key: Some(format!("x_reply:{artifact}:{option}")),
                        auto_advance: true,
                    },
                    now,
                )
                .await
                .map_err(|e| TaskError::refused(e.to_string()))?;
            if ev_outcome.transitioned_to != Some(opensecond_core::work_item::WorkStatus::Done) {
                let checks = self
                    .work_items
                    .list_checks(room_id)
                    .await
                    .map_err(|e| TaskError::refused(e.to_string()))?;
                let has_required = checks.iter().any(|c| c.required);
                if !has_required
                    && let Err(err) = self
                        .work_items
                        .transition_stage(
                            opensecond_db::TransitionStageInput {
                                thread_id: room_id,
                                to: opensecond_core::work_item::WorkStatus::Done,
                                actor: opensecond_core::work_item::WorkActor::human_owner("owner"),
                                reason: Some("Posted X reply artifact".to_owned()),
                                manual_close: true,
                                idempotency_key: None,
                            },
                            now,
                        )
                        .await
                {
                    tracing::warn!(%err, %room_id, "failed to close zero-check X reply task");
                }
            }
            if self.task(found.task).await?.status == Status::Done {
                let _ = self
                    .tasks
                    .update(
                        found.task,
                        TaskChange::status(Status::Done),
                        Who::Person,
                        None,
                        now,
                    )
                    .await?;
            }
        }
        Ok(())
    }

    /// Keeps X posts' reply suggestions on a task (any of the finder's shapes: one post, a
    /// list, or `{ picks: [...] }`); sent again, a post's are replaced and what was posted
    /// stays. Returns how many posts were kept.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn attach_replies(&self, id: TaskId, values: &[Value]) -> Result<usize, TaskError> {
        let mut kept = 0;
        for value in values {
            let Some(mut x) = x_reply(value) else {
                continue;
            };
            if let Some(was) = self.artifacts.find(id, &x.post_url).await?
                && let Some(old) = was
                    .data
                    .as_deref()
                    .and_then(|d| serde_json::from_str::<api::x_reply::XReply>(d).ok())
            {
                x.posted = old.posted;
            }
            let data =
                serde_json::to_string(&x).map_err(|error| TaskError::refused(error.to_string()))?;
            self.artifacts
                .put_reply(id, &x.post_url, &data, self.now())
                .await?;
            kept += 1;
        }
        Ok(kept)
    }

    /// A program on the server's machine hands the assistant a job the person asked it for:
    /// a task of the assistant's with its brief, marked as the person's request (their ask
    /// there is their OK).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] without a title and a body.
    pub async fn from_program(
        &self,
        request: &api::tasks::NewTaskRequest,
    ) -> Result<api::tasks::NewTaskReply, TaskError> {
        let cut = |text: Option<&str>, n: usize| {
            text.unwrap_or_default()
                .trim()
                .chars()
                .take(n)
                .collect::<String>()
        };
        let title = cut(request.title.as_deref(), 200);
        let body = cut(request.body.as_deref(), 20_000);
        let from = cut(request.from.as_deref().or(Some("a program")), 80);
        if title.is_empty() || body.is_empty() {
            return Err(TaskError::refused(
                "a task needs a title and a body (the brief)",
            ));
        }
        let place = self
            .place(
                request.space_id,
                request.channel_id.map(api::ids::RoomId::get),
            )
            .await?;
        if let Some(parent) = request.parent_id
            && self.tasks.get(TaskId::new(parent.get())).await?.is_none()
        {
            return Err(TaskError::refused(format!(
                "no task {} to go under",
                TaskId::new(parent.get()).key()
            )));
        }
        let made = self
            .tasks
            .create(
                NewTask {
                    title,
                    body: Some(body),
                    owner: Some(Owner::Assistant),
                    requested: Some(self.requested()),
                    space: place.space,
                    room: place.channel,
                    parent: request.parent_id.map(|p| TaskId::new(p.get())),
                    ..NewTask::default()
                },
                Who::Person,
                self.now(),
            )
            .await?;
        self.note(
            made.id,
            Who::Assistant,
            &format!(
                "Requested by the person in {from}: their ask there is their OK (not payments, passwords, codes or account security; a message or post as them needs its text OK'd once)"
            ),
            false,
        )
        .await?;
        self.activity
            .note(format!("Task {}: {} (from {from})", made.key(), made.title))
            .await?;
        let _ = self.workers.kickoff(made.id).await;
        self.emit_task_live_snapshot(made.id).await;
        Ok(api::tasks::NewTaskReply {
            ok: true,
            id: shape::task_to_api(made.id),
            key: made.key(),
        })
    }

    /// Files a scan's or a review's findings under it: new ones made, known ones (same id, or
    /// same title there) updated; a duplicate is put away. Returns what changed, in words.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for a scan that is a finding, an id that isn't one of its
    /// findings, or a new finding without a title.
    pub async fn file_findings(
        &self,
        scan: TaskId,
        items: Vec<FindingIn>,
        by: Who,
    ) -> Result<Vec<String>, TaskError> {
        let task = self.task(scan).await?;
        if task.finding {
            return Err(TaskError::refused(format!(
                "{} is a finding: file findings under their scan task",
                task.key()
            )));
        }
        let mut known = self.tasks.findings(scan).await?;
        let mut said = Vec::new();
        for f in items {
            let title = f.title.as_deref().map(str::trim).filter(|t| !t.is_empty());
            let k = match f.id {
                Some(id) => known.iter().find(|k| k.id == id),
                None => known
                    .iter()
                    .find(|k| title.is_some_and(|title| same_title(&k.title, title))),
            }
            .cloned();
            let Some(k) = k else {
                let (made, note) = self.file_new_finding(scan, &f, title, by).await?;
                said.push(note);
                known.push(made);
                continue;
            };
            if let Some(of) = f.duplicate_of {
                if let Some(note) = self.mark_finding_duplicate(&k, &f, of, by).await? {
                    said.push(note);
                }
                continue;
            }
            if let Some(note) = self.update_existing_finding(&k, &f, title, by).await? {
                said.push(note);
            }
        }
        Ok(said)
    }

    async fn file_new_finding(
        &self,
        scan: TaskId,
        f: &FindingIn,
        title: Option<&str>,
        by: Who,
    ) -> Result<(Task, String), TaskError> {
        if let Some(id) = f.id {
            return Err(TaskError::refused(format!(
                "{} isn't a finding of {}",
                id.key(),
                scan.key()
            )));
        }
        let title = title.ok_or_else(|| TaskError::refused("a new finding needs a title"))?;
        let landed_val = f.landed.unwrap_or(Landed::Unchecked);
        let now = self.now();
        let mut made = self
            .tasks
            .create(
                NewTask {
                    title: title.to_owned(),
                    body: f.body.clone(),
                    parent: Some(scan),
                    finding: true,
                    landed: Some(Landed::Unchecked),
                    fixed_by: f.fixed_by,
                    ..NewTask::default()
                },
                by,
                now,
            )
            .await?;
        if landed_val != Landed::Unchecked {
            made = self
                .tasks
                .update(
                    made.id,
                    TaskChange {
                        landed: Some(landed_val),
                        status: Some(Status::Todo),
                        ..TaskChange::default()
                    },
                    by,
                    None,
                    now,
                )
                .await?;
        }
        let note = format!(
            "{} filed ({})",
            made.key(),
            made.landed.unwrap_or(Landed::Unchecked).words()
        );
        Ok((made, note))
    }

    async fn mark_finding_duplicate(
        &self,
        k: &Task,
        f: &FindingIn,
        of: TaskId,
        by: Who,
    ) -> Result<Option<String>, TaskError> {
        let other = self.tasks.get(of).await?;
        if of == k.id || !other.is_some_and(|o| o.finding) {
            return Err(TaskError::refused(format!(
                "duplicate_of: {} isn't another finding",
                of.key()
            )));
        }
        if k.status == Status::Canceled {
            return Ok(None);
        }
        let body = f
            .body
            .clone()
            .unwrap_or_else(|| format!("duplicate of {}", of.key()));
        self.update(
            k.id,
            TaskChange {
                landed: Some(Landed::Superseded),
                body: Some(Some(body)),
                status: Some(Status::Canceled),
                ..TaskChange::default()
            },
            by,
            Some(&format!("Put away: a duplicate of {}", of.key())),
        )
        .await?;
        Ok(Some(format!(
            "{} put away (a duplicate of {})",
            k.key(),
            of.key()
        )))
    }

    async fn update_existing_finding(
        &self,
        k: &Task,
        f: &FindingIn,
        title: Option<&str>,
        by: Who,
    ) -> Result<Option<String>, TaskError> {
        let mut change = TaskChange::default();
        if let Some(landed) = f.landed.filter(|l| Some(*l) != k.landed) {
            change.landed = Some(landed);
        }
        if f.fixed_by_given && f.fixed_by != k.fixed_by {
            change.fixed_by = Some(f.fixed_by);
        }
        if let Some(body) = f.body.as_deref().filter(|b| !b.trim().is_empty())
            && body.trim() != k.body.as_deref().unwrap_or_default().trim()
        {
            change.body = Some(Some(body.to_owned()));
        }
        if let (Some(title), Some(_)) = (title, f.id)
            && title != k.title
        {
            change.title = Some(title.to_owned());
        }
        if change.is_empty() {
            return Ok(None);
        }
        let landed = change.landed.is_some();
        let updated = self.update(k.id, change, by, None).await?;
        Ok(Some(format!(
            "{} {}",
            updated.key(),
            if landed {
                updated.landed.unwrap_or(Landed::Unchecked).words()
            } else {
                "updated"
            }
        )))
    }

    /// Keeps many subtasks of one parent in step at once: each found by id or by title (made
    /// when missing), changed only where it differs. Returns the keys changed, the parent's
    /// rollup and its status.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for an item with no id or title that matches.
    pub async fn progress(
        &self,
        parent: TaskId,
        items: Vec<ProgressItem>,
    ) -> Result<Value, TaskError> {
        let mut kids = self.tasks.subtasks(parent).await?;
        let mut resolved = Vec::with_capacity(items.len());
        // Pass 1: resolve and create all new subtasks before any update marks an existing sibling
        // done, preventing parent reconciliation from closing the parent mid-batch.
        for item in items {
            let title = item.title.as_deref().map(str::trim);
            let found = match item.id {
                Some(id) => kids.iter().find(|k| k.id == id),
                None => kids.iter().find(|k| {
                    title.is_some_and(|t| k.title.trim().to_lowercase() == t.to_lowercase())
                }),
            }
            .cloned();
            let k = match (found, title.filter(|t| !t.is_empty())) {
                (Some(k), _) => k,
                (None, Some(title)) => {
                    let made = self
                        .tasks
                        .create(
                            NewTask {
                                title: title.to_owned(),
                                parent: Some(parent),
                                ..NewTask::default()
                            },
                            Who::Assistant,
                            self.now(),
                        )
                        .await?;
                    kids.push(made.clone());
                    made
                }
                (None, None) => {
                    return Err(TaskError::refused(format!(
                        "no subtask {}under {}",
                        item.id.map_or_default(|id| format!("{} ", id.key())),
                        parent.key()
                    )));
                }
            };
            resolved.push((k.id, item));
        }

        // Pass 2: apply status/progress/total/unit diffs after the full batch exists.
        let mut changed = Vec::new();
        let mut worked = vec![parent];
        for (kid_id, item) in resolved {
            let Some(idx) = kids.iter().position(|k| k.id == kid_id) else {
                continue;
            };
            let change = {
                let k = &kids[idx];
                TaskChange {
                    status: item.status.filter(|s| *s != k.status),
                    progress: item.progress.filter(|p| Some(*p) != k.progress),
                    total: item.total.filter(|t| Some(*t) != k.total),
                    unit: item.unit.filter(|u| Some(u) != k.unit.as_ref()),
                    ..TaskChange::default()
                }
            };
            if !change.is_empty() {
                let updated = self.update(kid_id, change, Who::Assistant, None).await?;
                changed.push(updated.key());
                worked.push(kid_id);
                kids[idx] = updated;
            }
        }
        self.worked_on(&worked);
        let family: Family = self.tasks.family().await?;
        let rollup = family.rollup(parent).map(shape::rollup);
        let mut answer = serde_json::json!({ "changed": changed, "rollup": rollup });
        if let Some(p) = self.tasks.get(parent).await? {
            answer["parentStatus"] = Value::from(p.status.as_str());
        }
        Ok(answer)
    }
}

fn subtasks_line(kids: &[TaskId], lead: &str) -> String {
    if kids.is_empty() {
        return String::new();
    }
    let keys: Vec<String> = kids.iter().map(|k| k.key()).collect();
    if lead == "with" {
        format!(" with {}", keys.join(", "))
    } else {
        format!(
            " {lead}{} {}",
            if kids.len() == 1 { "" } else { "s" },
            keys.join(", ")
        )
    }
}

/// A post's suggestions read loosely, from any of the reply finder's shapes; none without a
/// post id or a reply.
fn x_reply(o: &Value) -> Option<api::x_reply::XReply> {
    let text = |v: Option<&Value>| match v? {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_owned()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let post = o.get("post");
    let field = |key: &str| o.get(key).or_else(|| post.and_then(|p| p.get(key)));
    let url = text(
        o.get("post_url")
            .or_else(|| o.get("url"))
            .or_else(|| post.and_then(|p| p.get("url"))),
    );
    let author = text(
        o.get("author")
            .or_else(|| o.get("handle"))
            .or_else(|| o.get("user"))
            .or_else(|| post.and_then(|p| p.get("author")))
            .or_else(|| post.and_then(|p| p.get("handle"))),
    )
    .map(|a| a.trim_start_matches('@').to_owned());
    let from_url = url.as_deref().and_then(|u| {
        let at = u
            .find("/status/")
            .map(|i| i + 8)
            .or_else(|| u.find("/statuses/").map(|i| i + 10))?;
        let digits: String = u[at..].chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty()).then_some(digits)
    });
    let id = text(
        o.get("post_id")
            .or_else(|| o.get("tweet_id"))
            .or_else(|| post.and_then(|p| p.get("id"))),
    )
    .or(from_url)?;
    if !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let list = ["reply_options", "replies", "options", "suggestions"]
        .iter()
        .find_map(|key| o.get(*key).and_then(Value::as_array))?;
    let replies: Vec<api::x_reply::XReplyOption> = list
        .iter()
        .filter_map(|r| match r {
            Value::String(s) => Some(api::x_reply::XReplyOption {
                text: s.trim().to_owned(),
                ..api::x_reply::XReplyOption::default()
            }),
            other => Some(api::x_reply::XReplyOption {
                text: text(other.get("text").or_else(|| other.get("reply")))?,
                why: text(
                    other
                        .get("why")
                        .or_else(|| other.get("reason"))
                        .or_else(|| other.get("rationale")),
                ),
                label: text(other.get("label")),
                style: text(other.get("style")),
                intent_url: text(other.get("intent_url")).filter(|u| {
                    u.starts_with("https://x.com/intent/")
                        || u.starts_with("https://twitter.com/intent/")
                }),
            }),
        })
        .filter(|r| !r.text.is_empty())
        .collect();
    if replies.is_empty() {
        return None;
    }
    Some(api::x_reply::XReply {
        post_url: url.unwrap_or_else(|| {
            format!(
                "https://x.com/{}/status/{id}",
                author.as_deref().unwrap_or("i")
            )
        }),
        post_id: id,
        author,
        author_name: text(o.get("author_name")),
        followers: o.get("followers").and_then(Value::as_u64),
        posted_at: text(o.get("posted_at")).map(api::time::Timestamp::from),
        post_text: text(
            o.get("post_text")
                .or_else(|| o.get("text"))
                .or_else(|| field("text")),
        ),
        replies,
        check: text(o.get("check")),
        metrics: None,
        room: None,
        posted: None,
    })
}

/// The posts of a reply finder's answer: a list, `{ picks }`, `{ posts }`, or one post.
#[must_use]
pub fn reply_posts(value: &Value) -> Vec<Value> {
    match value {
        Value::Array(list) => list.clone(),
        other => other
            .get("picks")
            .or_else(|| other.get("posts"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| vec![other.clone()]),
    }
}

/// A change request's field as the rules read it: left out is `None` (unchanged), `null` is
/// `Some(None)` (cleared), a value is `Some(Some(value))`.
#[expect(
    clippy::option_option,
    reason = "a partial change: left out is unchanged, null clears"
)]
fn patched<T>(patch: &api::patch::Patch<T>) -> Option<Option<&T>> {
    match patch {
        api::patch::Patch::Keep => None,
        api::patch::Patch::Clear => Some(None),
        api::patch::Patch::Set(value) => Some(Some(value)),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_posts_suggestions_are_read_loosely() {
        let x = x_reply(&json!({
            "url": "https://x.com/someone/status/123?s=20",
            "handle": "@someone",
            "replies": ["Nice", { "text": "Agreed", "why": "short", "intent_url": "https://example.com" }]
        }))
        .unwrap();
        assert_eq!(x.post_id, "123");
        assert_eq!(x.author.as_deref(), Some("someone"));
        assert_eq!(x.replies.len(), 2);
        assert_eq!(x.replies[1].intent_url, None, "only X's own compose page");
        assert!(x_reply(&json!({ "post_id": "abc", "replies": ["x"] })).is_none());
        assert!(x_reply(&json!({ "post_id": "1", "replies": [] })).is_none());
        assert_eq!(reply_posts(&json!({ "picks": [1, 2] })).len(), 2);
        assert_eq!(reply_posts(&json!({ "post_id": "1" })).len(), 1);
    }
}
