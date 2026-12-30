//! Asks: the one decision a task needs from the person, their answer from the app, and their
//! reply on a task's page.

use jiff::SignedDuration;
use opensecond_api as api;
use opensecond_api::chat::MessageBlock;
use opensecond_core::RoomId;
use opensecond_core::guard::key_mask::mask as mask_secrets;
use opensecond_core::message::{Author, HistoryQuery, NewMessage};
use opensecond_core::task::ask::{
    Card, OptionIn, action_from, answer_line, cancels, choices_of, plain_text,
};
use opensecond_core::task::{
    AskId, Owner, Status, TaskChange, TaskId, TaskRefusal, Who, date_only,
};
use opensecond_db::LineKind;

use super::{TaskError, TaskService, chat_message_from_stored, urgency_to_api};
use opensecond_server_foundation::convert::{
    message_to_api, room_to_api, task_to_api, timestamp_to_api,
};

fn mask_choice(choice: &api::choices::Choice) -> api::choices::Choice {
    api::choices::Choice {
        label: mask_secrets(&choice.label, &[], None),
        title: choice.title.as_deref().map(|s| mask_secrets(s, &[], None)),
        summary: choice
            .summary
            .as_deref()
            .map(|s| mask_secrets(s, &[], None)),
        badge: choice.badge.as_deref().map(|s| mask_secrets(s, &[], None)),
        then: choice.then.as_deref().map(|s| mask_secrets(s, &[], None)),
        more: choice.more.as_deref().map(|s| mask_secrets(s, &[], None)),
        fields: choice.fields.as_ref().map(|fields| {
            fields
                .iter()
                .map(|field| api::choices::ChoiceField {
                    key: mask_secrets(&field.key, &[], None),
                    value: mask_secrets(&field.value, &[], None),
                })
                .collect()
        }),
        why: choice.why.as_deref().map(|s| mask_secrets(s, &[], None)),
        media: choice.media.clone(),
    }
}

fn decision_block_from_ask(
    task_id: TaskId,
    room_id: RoomId,
    ask_id: AskId,
    action: &str,
    decision: &api::tasks::Decision,
) -> api::chat::DecisionCardBlock {
    api::chat::DecisionCardBlock {
        ask_id: Some(message_to_api(opensecond_core::MessageId::new(
            ask_id.get(),
        ))),
        task_id: Some(task_to_api(task_id)),
        thread_id: Some(room_to_api(room_id)),
        session_id: None,
        action: Some(mask_secrets(action, &[], None)),
        question: mask_secrets(&decision.question, &[], None),
        options: decision
            .options
            .iter()
            .map(|o| mask_secrets(o, &[], None))
            .collect(),
        choices: decision
            .choices
            .as_ref()
            .map(|items| items.iter().map(mask_choice).collect()),
        notes: decision
            .notes
            .as_ref()
            .map(|items| items.iter().map(|n| mask_secrets(n, &[], None)).collect()),
        context: decision
            .context
            .as_deref()
            .map(|c| mask_secrets(c, &[], None)),
        brief: decision.brief.as_ref().map(|items| {
            items
                .iter()
                .map(|item| mask_secrets(item, &[], None))
                .collect()
        }),
        recommend: decision.recommend,
        draft: decision
            .draft
            .as_deref()
            .map(|d| mask_secrets(d, &[], None)),
        chat: decision.chat.clone(),
        kind: decision.kind.clone(),
        multi_select: false,
        urgency: decision.urgency.clone(),
        asked: decision.asked.clone(),
        checked: decision.checked.clone(),
        state: Some(api::chat::DecisionCardState::Open),
        answered_choice: None,
        answered_at: None,
    }
}

/// Outcome returned by [`TaskService::done_with_actor`].
#[derive(Clone, Debug)]
pub enum TaskDoneOutcome {
    /// Item passed `DoD` or authorized 0-check manual close and moved to `Done`.
    Closed {
        /// Updated task view.
        issue: api::tasks::Issue,
        /// Whether completion was verified or manual.
        closure_kind: opensecond_core::work_item::ClosureKind,
    },
    /// Required checks or children remain unmet; item landed in `in_review`.
    DemotedToInReview {
        /// Updated task view.
        issue: api::tasks::Issue,
        /// Whether the item was already in `in_review`.
        already_in_review: bool,
        /// Pending required check ids.
        pending_check_ids: Vec<i64>,
        /// Failed required check ids.
        failed_check_ids: Vec<i64>,
        /// Open required child thread ids.
        open_child_ids: Vec<i64>,
    },
}

/// An ask, as the assistant or a worker puts it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AskInput {
    /// The question: the advice and what the cards don't say.
    pub question: String,
    /// The answers.
    pub options: Vec<OptionIn>,
    /// What the person should do, one short line (none: made from the question).
    pub action: Option<String>,
    /// Why now, a line.
    pub context: Option<String>,
    /// `approve`, `choose` or `do`.
    pub kind: Option<String>,
    /// A few bullets of what the person needs to know.
    pub brief: Option<Vec<String>>,
    /// What each plain answer does.
    pub notes: Option<Vec<String>>,
    /// The pick: an index into the options.
    pub recommend: Option<usize>,
    /// A message for the person to send, word for word.
    pub draft: Option<String>,
    /// Where the draft goes.
    pub chat: Option<String>,
    /// The ask the person already has, re-checked: it keeps its asked time.
    pub same: bool,
    /// The day to decide by.
    pub decide_by: Option<String>,
}

/// A file the person attached to a reply, as the upload route answered it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MessageFile {
    /// Its kind (`image`, `file`, ...).
    pub kind: Option<String>,
    /// Where it is kept.
    pub path: Option<String>,
}

fn card(c: &Card) -> api::choices::Choice {
    api::choices::Choice {
        label: c.label.clone(),
        title: c.title.clone(),
        summary: c.summary.clone(),
        badge: c.badge.clone(),
        then: c.then.clone(),
        more: c.more.clone(),
        fields: c.fields.as_ref().map(|fields| {
            fields
                .iter()
                .map(|(k, v)| api::choices::ChoiceField {
                    key: k.clone(),
                    value: v.clone(),
                })
                .collect()
        }),
        why: c.why.clone(),
        media: c.media.as_ref().map(|media| {
            media
                .iter()
                .map(|m| api::ids::ArtifactId::new(m.get()))
                .collect()
        }),
    }
}

/// The answer to a reply on a task's page that went to the assistant.
fn to_assistant() -> api::task_message::TaskMessageReply {
    api::task_message::TaskMessageReply {
        ok: true,
        to: api::task_message::MessageTo::Assistant,
        session: None,
        queued: None,
    }
}

fn is_unchanged_recheck(
    task: &opensecond_core::task::Task,
    was: &api::tasks::Decision,
    next: &api::tasks::Decision,
    next_action: &str,
) -> bool {
    task.status == Status::Waiting
        && task.action.as_deref() == Some(next_action)
        && was.question == next.question
        && was.options == next.options
        && was.draft == next.draft
        && was.kind == next.kind
        && was.brief == next.brief
        && was.notes == next.notes
        && was.recommend == next.recommend
        && was.context == next.context
        && was.choices == next.choices
        && was.chat == next.chat
}

fn decision_of(task: &opensecond_core::task::Task) -> Option<api::tasks::Decision> {
    task.decision
        .as_deref()
        .and_then(|d| serde_json::from_str(d).ok())
}

impl TaskService {
    /// Puts the decision a task needs in front of the person: it waits, with its question, its
    /// answers (plain ones, or cards to compare), what each does, the pick, an action (made
    /// from the question when none is given) and a day to decide by (the one it had, else a
    /// week out when it has no deadline to go by). A re-check (`same`) keeps when it was first
    /// asked, and the cards it had when it sends the same labels alone.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for answers the rules refuse, a bad day or no such task.
    pub async fn ask(
        &self,
        id: TaskId,
        input: AskInput,
        by: Who,
    ) -> Result<api::tasks::Issue, TaskError> {
        Ok(self.ask_with_id(id, input, by).await?.0)
    }

    /// [`Self::ask`], with the ask's id: the person's answers name it. Unchanged `same: true`
    /// re-checks update `checked` in place keeping the current `AskId`; any change to the ask's
    /// user-visible fields allocates a new `AskId` so answers to a replacement card cannot apply
    /// to an earlier ask.
    ///
    /// # Errors
    ///
    /// As [`Self::ask`].
    #[expect(
        clippy::too_many_lines,
        reason = "validates ask options, urgency classification, persistence, mirroring, and push routing"
    )]
    pub async fn ask_with_id(
        &self,
        id: TaskId,
        input: AskInput,
        by: Who,
    ) -> Result<(api::tasks::Issue, AskId), TaskError> {
        let choices = choices_of(&input.options, input.notes.clone(), input.recommend)?;
        let task = self.task(id).await?;
        let was = decision_of(&task);
        let prev_ask = self.last_ask(id).await.ok().flatten();
        let now = self.now();
        let asked = match (&was, input.same) {
            (Some(was), true) => was
                .asked
                .clone()
                .unwrap_or_else(|| timestamp_to_api(task.updated)),
            _ => timestamp_to_api(now),
        };
        let asked_ts = asked.as_str().parse::<jiff::Timestamp>().unwrap_or(now);
        let mut cards: Option<Vec<api::choices::Choice>> = choices
            .cards
            .as_ref()
            .map(|cards| cards.iter().map(card).collect());
        let mut context = input.context.clone();
        let mut recommend = choices.recommend;
        if let Some(was) = &was
            && input.same
            && cards.is_none()
            && was.choices.is_some()
            && was.options == choices.options
        {
            cards.clone_from(&was.choices);
            context = context.or_else(|| was.context.clone());
            recommend = recommend.or_else(|| was.recommend.and_then(|r| usize::try_from(r).ok()));
        }
        let decide_by = match input.decide_by.as_deref().filter(|d| !d.trim().is_empty()) {
            Some(text) => Some(date_only(text, &self.zone).map_err(TaskError::Refused)?),
            None => match task.decide_by {
                Some(day) => Some(day),
                None if self.deadline_of(&task).await?.is_none() => Some(
                    (now + SignedDuration::from_hours(24 * 6))
                        .to_zoned_datetime(self.zone.clone())
                        .date(),
                ),
                None => None,
            },
        };
        let decide_by_days = decide_by.map(|day| {
            let today = now.to_zoned_datetime(self.zone.clone()).date();
            i64::from((day - today).get_days())
        });
        let urgency_tier = opensecond_core::needs_you::classify_ask_urgency(
            opensecond_core::needs_you::AskUrgencyInput {
                kind: input.kind.as_deref(),
                priority: task.priority,
                hard_deadline: task.hard,
                decide_by_days,
                blocks_active_work: task.owner == Owner::Assistant,
                paused: false,
                waiting_age: Some(now.duration_since(asked_ts)),
            },
        );
        let same_prompt = input.same
            && task.status == Status::Waiting
            && was
                .as_ref()
                .is_some_and(|w| w.question == input.question && w.options == choices.options);
        let brief = input.brief.clone().or_else(|| {
            same_prompt
                .then(|| was.as_ref().and_then(|w| w.brief.clone()))
                .flatten()
        });
        let notes = choices.notes.clone().or_else(|| {
            same_prompt
                .then(|| was.as_ref().and_then(|w| w.notes.clone()))
                .flatten()
        });
        let kind = input
            .kind
            .as_deref()
            .map(api::tasks::AskKind::from)
            .or_else(|| {
                same_prompt
                    .then(|| was.as_ref().and_then(|w| w.kind.clone()))
                    .flatten()
            });
        let draft = input
            .draft
            .as_deref()
            .filter(|d| !d.trim().is_empty())
            .map(plain_text)
            .or_else(|| {
                same_prompt
                    .then(|| was.as_ref().and_then(|w| w.draft.clone()))
                    .flatten()
            });
        let chat = input.chat.clone().or_else(|| {
            same_prompt
                .then(|| was.as_ref().and_then(|w| w.chat.clone()))
                .flatten()
        });
        let decision = api::tasks::Decision {
            question: input.question.clone(),
            options: choices.options.clone(),
            draft,
            kind,
            brief: brief.clone(),
            notes,
            recommend: recommend.and_then(|r| i32::try_from(r).ok()),
            context,
            asked: Some(asked),
            checked: Some(timestamp_to_api(now)),
            choices: cards,
            chat,
            urgency: Some(urgency_to_api(urgency_tier)),
        };
        let action = input
            .action
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .map_or_else(
                || action_from(&input.question, &choices.options),
                str::to_owned,
            );
        let json = serde_json::to_string(&decision)
            .map_err(|error| TaskError::refused(format!("the ask could not be kept: {error}")))?;
        let unchanged_recheck = input.same
            && was
                .as_ref()
                .is_some_and(|w| is_unchanged_recheck(&task, w, &decision, &action));
        let (ask, created_new_ask) = if unchanged_recheck
            && let Some(expected_ask) = prev_ask
            && let Some((_, existing_ask)) = self
                .tasks
                .recheck_ask(
                    id,
                    expected_ask,
                    json.clone(),
                    action.clone(),
                    decide_by,
                    now,
                )
                .await?
        {
            (existing_ask, false)
        } else {
            let (_, created) = self
                .tasks
                .ask(
                    id,
                    json,
                    action.clone(),
                    decide_by,
                    &input.question,
                    by,
                    now,
                )
                .await?;
            (created, true)
        };
        let mut named = input.question.clone();
        for line in brief.iter().flatten() {
            named.push('\n');
            named.push_str(line);
        }
        self.scan(id, &named, true, None).await?;
        if created_new_ask {
            self.mirror_ask_to_thread(id, ask, &action, &decision).await;
            if let Some(old_ask) = prev_ask
                && old_ask != ask
            {
                self.broadcast_ask_block_update(id, old_ask).await;
            }
            if !input.same {
                self.maybe_rollup(id, api::node::RollupTrigger::Ask, &input.question)
                    .await;
            }
        } else {
            self.broadcast_ask_block_update(id, ask).await;
        }
        let issue = self.issue(id).await?.ok_or(TaskRefusal::NoTask(id))?;
        if created_new_ask
            && !input.same
            && issue.agent.is_none()
            && let Some(push) = self.push.get()
        {
            let agent_name = opensecond_server_foundation::ember_name::custom_name(&self.settings)
                .await
                .ok()
                .flatten()
                .unwrap_or_else(|| "Assistant".to_owned());
            match opensecond_core::needs_you::initial_notification_plan(
                urgency_tier,
                &agent_name,
                input.kind.as_deref(),
            ) {
                opensecond_core::needs_you::NotificationPlan::BadgeOnly => {}
                opensecond_core::needs_you::NotificationPlan::QuietPush {
                    priority,
                    sound,
                    summary,
                    ..
                }
                | opensecond_core::needs_you::NotificationPlan::UrgentPush {
                    priority,
                    sound,
                    summary,
                    ..
                } => {
                    let room = self.alert_room(id).await.unwrap_or(RoomId::MAIN);
                    push.notify_needs_you(room, &summary, &action, priority, sound)
                        .await;
                }
            }
        }
        self.emit_task_live_snapshot(id).await;
        self.emit_plugin_task_event(
            id,
            opensecond_plugin_sdk::TaskLifecycleKind::Asked,
            None,
            Some(input.question.clone()),
        )
        .await;
        Ok((issue, ask))
    }

    /// The task's latest ask; none when it was never asked anything.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn last_ask(&self, id: TaskId) -> Result<Option<AskId>, TaskError> {
        Ok(self.tasks.last_ask(id).await?)
    }

    /// The person's answers to the ask `ask` of the task, oldest first: each answer names the
    /// ask that was the task's latest when it was given.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn answers_to(
        &self,
        id: TaskId,
        ask: AskId,
    ) -> Result<Vec<opensecond_db::HistoryLine>, TaskError> {
        Ok(self.tasks.answers_to(id, ask).await?)
    }

    /// Takes the task's open ask down without an answer (a program settled it some other way):
    /// the task goes back to work as an answer would carry it on (the assistant's to working,
    /// the person's to to do), which clears its decision, action and day, and its history says
    /// `Ask withdrawn`, with `note` when one is given (a key or token in it masked). Whether
    /// there was an open ask.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn withdraw_ask(&self, id: TaskId, note: Option<&str>) -> Result<bool, TaskError> {
        let task = self.task(id).await?;
        if task.status != Status::Waiting || task.decision.is_none() {
            return Ok(false);
        }
        let status = if task.owner == Owner::Assistant {
            Status::Working
        } else {
            Status::Todo
        };
        let line = note
            .map(str::trim)
            .filter(|note| !note.is_empty())
            .map_or_else(
                || "Ask withdrawn".to_owned(),
                |note| format!("Ask withdrawn: {}", mask_secrets(note, &[], None)),
            );
        self.update(id, TaskChange::status(status), Who::Assistant, Some(&line))
            .await?;
        if let Ok(Some(ask_id)) = self.last_ask(id).await {
            self.broadcast_ask_block_update(id, ask_id).await;
        }
        Ok(true)
    }

    /// The room an alert about the task opens: its own thread's, else the room it was made in,
    /// else its project's, else Main.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn alert_room(&self, id: TaskId) -> Result<RoomId, TaskError> {
        if let Some(thread) = self.rooms.live_thread_of(id).await? {
            return Ok(thread.id);
        }
        if let Some(made_in) = self.tasks.room_of(id).await? {
            return Ok(made_in);
        }
        match self.task(id).await?.pid {
            Some(project) => Ok(self.project_room(project).await?),
            None => Ok(RoomId::MAIN),
        }
    }

    /// Whether the task's ask approves something to go out (`kind: approve`): only a signed-in
    /// device may answer it, whatever the auth mode.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn asks_approval(&self, id: TaskId) -> Result<bool, TaskError> {
        let task = self.task(id).await?;
        Ok(decision_of(&task).is_some_and(|d| d.kind == Some(api::tasks::AskKind::Approve)))
    }

    /// The person's answer `line` to the task's latest ask goes to its history, naming that ask
    /// (a key or token in it masked, as in every history line).
    async fn note_answer(&self, id: TaskId, line: &str) -> Result<(), TaskError> {
        let line = &opensecond_core::guard::key_mask::mask(line, &[], None);
        if !self.tasks.answer(id, Who::Person, line, self.now()).await? {
            return Err(TaskRefusal::NoTask(id).into());
        }
        Ok(())
    }

    /// A task's deadline as it counts: its own, else its project's.
    async fn deadline_of(
        &self,
        task: &opensecond_core::task::Task,
    ) -> Result<Option<opensecond_core::task::Deadline>, TaskError> {
        if let Some(own) = task.own_deadline() {
            return Ok(Some(own));
        }
        let Some(pid) = task.pid else { return Ok(None) };
        Ok(self.projects.get(pid).await?.and_then(|p| p.deadline()))
    }

    async fn finish_decide_events(
        &self,
        id: TaskId,
        last_ask: Option<AskId>,
        said: Option<String>,
    ) {
        if let Some(ask_id) = last_ask {
            self.broadcast_ask_block_update(id, ask_id).await;
        }
        self.emit_task_live_snapshot(id).await;
        if let Some(said) = said {
            self.emit_plugin_task_event(
                id,
                opensecond_plugin_sdk::TaskLifecycleKind::Answered,
                None,
                Some(said),
            )
            .await;
        }
    }

    /// The person's answer to an ask (`taskDecide`): `Leave it`, `Not now` and `No` put the
    /// task away; otherwise it carries on: the person's own task goes back to their list and
    /// the assistant is told, the assistant's task that a worker does is queued for its worker
    /// with the answer.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn decide(&self, id: TaskId, choice: &str) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        let decision = decision_of(&task);
        let question = decision.as_ref().map_or_default(|d| d.question.clone());
        let said = if question.is_empty() {
            format!(
                "The person says they did it (\"{}\"): {choice}.",
                task.action.as_deref().unwrap_or(&task.title)
            )
        } else {
            let options = decision.as_ref().map_or_default(|d| d.options.clone());
            let cards: Option<Vec<Card>> =
                decision
                    .as_ref()
                    .and_then(|d| d.choices.as_ref())
                    .map(|cs| {
                        cs.iter()
                            .map(|c| Card {
                                label: c.label.clone(),
                                title: c.title.clone(),
                                ..Card::default()
                            })
                            .collect()
                    });
            format!(
                "The person answered \"{question}\": {}.",
                answer_line(&options, cards.as_deref(), choice)
            )
        };
        let line = if question.is_empty() {
            format!("{choice}: {}", task.action.as_deref().unwrap_or("did it"))
        } else {
            format!("Chose: {choice}")
        };
        self.note_answer(id, &line).await?;
        let last_ask = self.last_ask(id).await.ok().flatten();
        if self.answer_taken(id, choice).await {
            self.finish_decide_events(id, last_ask, None).await;
            return Ok(());
        }
        if cancels(choice) {
            self.update(id, TaskChange::status(Status::Canceled), Who::Person, None)
                .await?;
            self.finish_decide_events(id, last_ask, Some(said)).await;
            return Ok(());
        }
        if task.owner != Owner::Assistant || task.tracked {
            let status = if task.owner == Owner::Assistant {
                Status::Working
            } else {
                Status::Todo
            };
            self.update(id, TaskChange::status(status), Who::Person, None)
                .await?;
            self.tell_about(
                &task,
                "plan",
                format!(
                    "{} \"{}\": {said} Carry it on (update the task).",
                    task.key(),
                    task.title
                ),
                "was answered by the owner",
                None,
            )
            .await?;
            self.finish_decide_events(id, last_ask, Some(said)).await;
            return Ok(());
        }
        self.tasks.queue_next(id, &said, true, self.now()).await?;
        self.finish_decide_events(id, last_ask, Some(said)).await;
        Ok(())
    }

    /// The person's reply on a task's page: it is the task's, never Main's. It goes where an
    /// answer goes and clears the ask: to the task's worker (its next run carries on with it;
    /// queued while one runs), else to the assistant, told to answer on the task.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] for an empty reply or no such task.
    pub async fn message(
        &self,
        id: TaskId,
        text: &str,
        files: &[MessageFile],
    ) -> Result<api::task_message::TaskMessageReply, TaskError> {
        let task = self.task(id).await?;
        let text = text.trim();
        if text.is_empty() && files.is_empty() {
            return Err(TaskError::refused("nothing to send"));
        }
        let question = if task.status == Status::Waiting {
            decision_of(&task).map_or_default(|d| d.question)
        } else {
            String::new()
        };
        let pics = attachment_summary(text, files);
        self.note_as(
            id,
            Who::Person,
            &format!("{text}{pics}"),
            LineKind::Message,
            false,
        )
        .await?;
        if self.reply_taken(id, text).await {
            return Ok(to_assistant());
        }
        let on = if question.is_empty() {
            task.key()
        } else {
            format!("your question (\"{question}\")")
        };
        let mut said = format!(
            "The person wrote on {on}: {}",
            if text.is_empty() {
                "(see the attached)"
            } else {
                text
            }
        );
        let paths: Vec<&str> = files.iter().filter_map(|f| f.path.as_deref()).collect();
        if !paths.is_empty() {
            said = format!("{said}\nTheir files: {}", paths.join(", "));
        }
        if task.owner == Owner::Assistant
            && !task.tracked
            && task.body.as_deref().is_some_and(|b| !b.trim().is_empty())
        {
            let running = task.worker.is_some();
            self.tasks
                .queue_next(id, &said, !running, self.now())
                .await?;
            return Ok(api::task_message::TaskMessageReply {
                ok: true,
                to: api::task_message::MessageTo::Worker,
                session: None,
                queued: Some(running),
            });
        }
        let status = if task.owner == Owner::Assistant {
            Status::Working
        } else {
            Status::Todo
        };
        self.update(
            id,
            TaskChange {
                status: Some(status),
                action: Some(None),
                ..TaskChange::default()
            },
            Who::Person,
            None,
        )
        .await?;
        let handle = self
            .rooms
            .of_task(id)
            .await
            .ok()
            .flatten()
            .map_or_else(|| task.key(), |r| format!("thread-{}", r.id.get()));
        self.tell_about(
            &task,
            "owner",
            format!(
                "Thread \"{}\" ({handle}): {said}\nReply directly in this Thread using \
                 thread_reply (or thread_ask if it needs a decision from the owner) and carry the \
                 work forward.",
                task.title
            ),
            "has a new reply from the owner",
            None,
        )
        .await?;
        self.emit_plugin_task_event(
            id,
            opensecond_plugin_sdk::TaskLifecycleKind::Answered,
            None,
            Some(said),
        )
        .await;
        Ok(to_assistant())
    }

    /// The person wrote `text` in task `id`'s own Scope, which its room's turn pipeline
    /// answers (ADR 0045): the task's history notes it, and an ask it was waiting on is
    /// answered (it carries on: working for the assistant's, to do for the person's).
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn said_in_scope(&self, id: TaskId, text: &str) -> Result<(), TaskError> {
        let task = self.task(id).await?;
        let text = text.trim();
        let line = if text.is_empty() {
            "(see the attached)"
        } else {
            text
        };
        self.note_as(id, Who::Person, line, LineKind::Message, false)
            .await?;
        if self.reply_taken(id, text).await || task.status != Status::Waiting {
            return Ok(());
        }
        let status = if task.owner == Owner::Assistant {
            Status::Working
        } else {
            Status::Todo
        };
        self.update(
            id,
            TaskChange {
                status: Some(status),
                action: Some(None),
                ..TaskChange::default()
            },
            Who::Person,
            None,
        )
        .await?;
        if let Ok(Some(ask_id)) = self.last_ask(id).await {
            self.broadcast_ask_block_update(id, ask_id).await;
        }
        self.emit_plugin_task_event(
            id,
            opensecond_plugin_sdk::TaskLifecycleKind::Answered,
            None,
            Some(line.to_owned()),
        )
        .await;
        Ok(())
    }

    /// The bounded Scope of task `id`, made now if it has none.
    ///
    /// # Errors
    ///
    /// [`TaskError::Refused`] when there is no such task.
    pub async fn scope_of(&self, id: TaskId) -> Result<RoomId, TaskError> {
        self.tasks
            .ensure_thread(id, self.now())
            .await?
            .ok_or_else(|| TaskError::refused("no such task"))
    }

    /// Queues a browser wake message (`text`) onto `id` and resumes its worker when idle.
    /// Returns `true` when `id` is an open worker-backed task and took the message.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`] when reading or updating the task fails.
    pub async fn wake_worker(&self, id: TaskId, text: &str) -> Result<bool, TaskError> {
        let Some(task) = self.tasks.get(id).await? else {
            return Ok(false);
        };
        if task.owner != Owner::Assistant
            || task.tracked
            || matches!(task.status, Status::Done | Status::Canceled)
            || task.body.as_deref().is_none_or(|b| b.trim().is_empty())
        {
            return Ok(false);
        }
        let running = task.worker.is_some() || self.workers.is_starting(id);
        self.tasks
            .queue_next(id, text, !running, self.now())
            .await?;
        self.emit_task_live_snapshot(id).await;
        if !running && let Err(error) = self.workers.resume(id).await {
            tracing::debug!(%error, task = id.get(), "worker resume deferred to tick");
        }
        Ok(true)
    }

    /// Outcome of a guarded completion request routed through `WorkItemStore::resolve_done`.
    ///
    /// A worker's or the assistant's task is finished and needs nothing from the person: the
    /// summary goes to its history and `DoD` decides whether it closes (`Done`) or demotes to
    /// `in_review`.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn done(
        &self,
        id: TaskId,
        summary: &str,
        by: Who,
    ) -> Result<api::tasks::Issue, TaskError> {
        let (actor, manual_close) = if by == Who::Person {
            (
                opensecond_core::work_item::WorkActor::human_owner("owner"),
                true,
            )
        } else {
            (opensecond_core::work_item::WorkActor::system(), false)
        };
        match self
            .done_with_actor(id, summary, by, actor, manual_close)
            .await?
        {
            TaskDoneOutcome::Closed { issue, .. }
            | TaskDoneOutcome::DemotedToInReview { issue, .. } => Ok(issue),
        }
    }

    /// Runs a guarded completion request for `actor` (`manual_close` is honored only when zero
    /// required checks/children exist and `actor` is verified from `work_item_assignments` as the
    /// lead or is the human owner).
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn done_with_actor(
        &self,
        id: TaskId,
        summary: &str,
        by: Who,
        actor: opensecond_core::work_item::WorkActor,
        manual_close: bool,
    ) -> Result<TaskDoneOutcome, TaskError> {
        let trimmed = summary.trim();
        if !trimmed.is_empty() {
            self.note(id, by, summary, true).await?;
        }
        let room_id = self.scope_of(id).await?;
        let now = self.now();
        let resolution = self
            .work_items
            .resolve_done(
                opensecond_db::ResolveDoneInput {
                    thread_id: room_id,
                    actor: opensecond_core::work_item::WorkActor {
                        // Never trust a caller-supplied `is_lead` flag.
                        is_lead: false,
                        ..actor
                    },
                    manual_close,
                    reason: (!trimmed.is_empty()).then(|| trimmed.to_owned()),
                    idempotency_key: None,
                },
                now,
            )
            .await
            .map_err(|e| TaskError::refused(e.to_string()))?;

        match resolution {
            opensecond_db::ResolveDoneOutcome::Closed { closure_kind, .. } => {
                // Reconcile plan_steps idempotently now that `work_status`/`status` is already `Done`.
                let _ = self
                    .tasks
                    .update(id, TaskChange::status(Status::Done), by, None, now)
                    .await?;
                if !trimmed.is_empty() {
                    self.mirror_done_to_thread(id, summary).await;
                }
                let issue = self
                    .issue(id)
                    .await?
                    .ok_or_else(|| TaskError::from(TaskRefusal::NoTask(id)))?;
                self.emit_task_live_snapshot(id).await;
                self.emit_plugin_task_event(
                    id,
                    opensecond_plugin_sdk::TaskLifecycleKind::Done,
                    None,
                    Some(summary.to_owned()),
                )
                .await;
                Ok(TaskDoneOutcome::Closed {
                    issue,
                    closure_kind,
                })
            }
            opensecond_db::ResolveDoneOutcome::DemotedToInReview {
                already_in_review,
                pending_check_ids,
                failed_check_ids,
                open_child_ids,
                ..
            } => {
                let issue = self
                    .issue(id)
                    .await?
                    .ok_or_else(|| TaskError::from(TaskRefusal::NoTask(id)))?;
                self.emit_task_live_snapshot(id).await;
                Ok(TaskDoneOutcome::DemotedToInReview {
                    issue,
                    already_in_review,
                    pending_check_ids,
                    failed_check_ids,
                    open_child_ids,
                })
            }
        }
    }

    async fn mirror_done_to_thread(&self, id: TaskId, summary: &str) {
        let Ok(Some(room)) = self.rooms.of_task(id).await else {
            return;
        };
        let masked = mask_secrets(summary, &[], None);
        let text = masked.trim();
        if text.is_empty() {
            return;
        }
        let already = self
            .messages
            .page(room.id, HistoryQuery::default())
            .await
            .ok()
            .and_then(|page| {
                page.into_iter()
                    .rfind(|m| m.author == Author::Assistant)
                    .map(|m| m.text.trim() == text)
            })
            .unwrap_or(false);
        if already {
            return;
        }
        let now = self.now();
        let agent_id = self
            .assignee_agent_id(id)
            .await
            .unwrap_or(opensecond_core::agents::AgentId::MAIN);
        match self
            .messages
            .append_attributed(
                NewMessage {
                    room: room.id,
                    author: Author::Assistant,
                    text: text.to_owned(),
                    reply_to: None,
                },
                Some(&agent_id),
                0,
                None,
                now,
            )
            .await
        {
            Ok(msg) => {
                if let Some(live) = self.room_live.get() {
                    let chat_msg = chat_message_from_stored(&msg, now, Vec::new());
                    live.push_message(room.id, None, chat_msg);
                }
            }
            Err(error) => {
                tracing::warn!(%error, task = id.get(), "done summary could not be mirrored to thread");
            }
        }
    }

    async fn mirror_ask_to_thread(
        &self,
        id: TaskId,
        ask: AskId,
        action: &str,
        decision: &api::tasks::Decision,
    ) {
        let Ok(Some(room)) = self.rooms.of_task(id).await else {
            return;
        };
        let msg = match self
            .messages
            .get(opensecond_core::MessageId::new(ask.get()))
            .await
        {
            Ok(Some(msg)) => msg,
            Ok(None) => return,
            Err(error) => {
                tracing::warn!(%error, task = id.get(), "ask message could not be loaded for decision card");
                return;
            }
        };
        let now = self.now();
        let block = MessageBlock::Decision(Box::new(decision_block_from_ask(
            id, room.id, ask, action, decision,
        )));
        if let Err(error) = opensecond_server_chat::message_blocks::keep(
            &self.blocks,
            msg.id,
            std::slice::from_ref(&block),
            now,
        )
        .await
        {
            tracing::warn!(%error, task = id.get(), "ask decision block could not be saved");
        }
        if let Some(live) = self.room_live.get() {
            let chat_msg = chat_message_from_stored(&msg, now, vec![block]);
            live.push_message(room.id, None, chat_msg);
        }
    }

    /// Re-hydrates an existing ask message's `DecisionCardBlock` from the authoritative task ask
    /// record and broadcasts it on `LiveHub` so connected clients update the bubble in place.
    async fn broadcast_ask_block_update(&self, id: TaskId, ask: AskId) {
        let Some(live) = self.room_live.get() else {
            return;
        };
        let Ok(Some(room)) = self.rooms.of_task(id).await else {
            return;
        };
        let Ok(Some(msg)) = self
            .messages
            .get(opensecond_core::MessageId::new(ask.get()))
            .await
        else {
            return;
        };
        let now = self.now();
        let mut lines = vec![chat_message_from_stored(&msg, now, Vec::new())];
        if opensecond_server_chat::message_blocks::fill(&self.blocks, &mut lines)
            .await
            .is_err()
        {
            return;
        }
        if opensecond_server_chat::message_blocks::hydrate_decisions(&self.tasks, &mut lines)
            .await
            .is_err()
        {
            return;
        }
        if let Some(chat_msg) = lines.pop()
            && chat_msg
                .blocks
                .iter()
                .any(|b| matches!(b, MessageBlock::Decision(_)))
        {
            live.push_message(room.id, None, chat_msg);
        }
    }

    /// The task in full, as the tools answer it: its fields and its history.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn task_json(&self, id: TaskId) -> Result<serde_json::Value, TaskError> {
        let detail = self.detail(id).await?.ok_or(TaskRefusal::NoTask(id))?;
        let mut value =
            serde_json::to_value(&detail).map_err(|error| TaskError::refused(error.to_string()))?;
        if let serde_json::Value::Object(object) = &mut value {
            object.remove("sessions");
            object.remove("ultraRun");
        }
        Ok(value)
    }
}

/// How long an ask waits on the person after the assistant last made sure it holds, before it
/// checks again.
const RECHECK_AFTER: SignedDuration = SignedDuration::from_hours(12);

impl TaskService {
    /// The tick's work: paused projects whose day has come are back (Main hears it), an ask
    /// that waited 12 hours since it was last checked is handed to the assistant to check
    /// again, quietly, once per check, runs whose end was missed are closed
    /// ([`Self::sweep_runs`]), stalled tasks wake their assistant, once per stall
    /// ([`Self::wake_stalled`]), and the time sessions started getting tasks made for them is
    /// written if it isn't yet ([`Self::sessions_tasked_since`]). Returns how many projects and
    /// asks.
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn tick(&self) -> Result<(usize, usize), TaskError> {
        let now = self.now();
        let today = now.to_zoned_datetime(self.zone.clone()).date();
        let resumed = self.projects.resume_due(today, now).await?;
        for p in &resumed {
            self.tell(
                "plan",
                format!(
                    "Project \"{}\" is back from its pause (its date came): its room is in the switcher again.",
                    p.name
                ),
                Some(format!("resumed:{}:{today}", p.id.get())),
            )
            .await?;
        }
        let mut rechecked = 0;
        for task in self.tasks.asking().await? {
            let Some(decision) = decision_of(&task) else {
                continue;
            };
            let checked = decision
                .checked
                .as_ref()
                .and_then(|c| c.as_str().parse::<jiff::Timestamp>().ok())
                .unwrap_or(task.updated);
            if now.duration_since(checked) < RECHECK_AFTER {
                continue;
            }
            let asked = decision.asked.as_ref().map_or_else(
                || timestamp_to_api(task.updated).as_str().to_owned(),
                |a| a.as_str().to_owned(),
            );
            let told = self.tell_about(
                &task,
                "recheck",
                format!(
                    "{} \"{}\" has waited on the person since {asked} (action: \"{}\"). Check it quietly against what is true now: its history, its threads, the machine, their chats. Already done, outdated or moot: close it (task_update to done or working, with a note on why). Still needed: task_ask again with same=true and fresh facts. Say nothing in the chat about it unless something there is urgent.",
                    task.key(),
                    task.title,
                    task.action.as_deref().unwrap_or("null")
                ),
                &format!(
                    "has waited on the owner since {asked}: it goes on when they answer \
                     (task_cancel it, saying why, if it is no longer needed)"
                ),
                Some(format!("recheck:{}:{}", task.id.get(), timestamp_to_api(checked).as_str())),
            )
            .await?;
            rechecked += usize::from(told);
        }
        self.sweep_runs().await?;
        self.wake_stalled().await?;
        // Written at start-up: sessions opened before it are left as they are.
        self.sessions_tasked_since().await?;
        Ok((resumed.len(), rechecked))
    }

    /// Runs [`Self::tick`] at once (start-up) and then every `every`, until `stop`.
    pub async fn keep_ticking(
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
            if let Err(error) = self.tick().await {
                tracing::warn!(%error, "the tasks' tick failed");
            }
        }
    }

    /// A worker's session started on a task (the workers' area calls this): it is a run of the
    /// task, and the task shows it running.
    ///
    /// # Errors
    ///
    /// [`TaskError`].
    pub async fn worker_started(
        &self,
        id: TaskId,
        unit: &str,
        brief: &str,
    ) -> Result<(), TaskError> {
        self.task(id).await?;
        self.runs
            .open(
                opensecond_core::task::live::NewRun {
                    task: id,
                    machine: opensecond_core::task::live::RunKind::Worker
                        .as_str()
                        .to_owned(),
                    thread: unit.to_owned(),
                    kind: opensecond_core::task::live::RunKind::Worker,
                    asked: Some(brief.to_owned()),
                    started: true,
                },
                self.now(),
            )
            .await?;
        self.tasks
            .set_worker(id, Some(unit.to_owned()), Some(unit.to_owned()))
            .await?;
        Ok(())
    }

    /// A worker's session ended: its run closes (stopped while its task is still marked
    /// working, completed otherwise) with the task's last line, and a task whose plan is still
    /// empty is marked ([`Self::turn_ended`]).
    ///
    /// # Errors
    ///
    /// [`TaskError::Db`].
    pub async fn worker_ended(&self, unit: &str) -> Result<(), TaskError> {
        let Some(run) = self.runs.open_worker(unit).await? else {
            return Ok(());
        };
        let task = match run.task {
            Some(id) => self.tasks.get(id).await?,
            None => None,
        };
        let outcome = if task.as_ref().is_some_and(|t| t.status == Status::Working) {
            "stopped"
        } else {
            "completed"
        };
        self.runs
            .close(
                run.id,
                outcome,
                task.as_ref().and_then(|t| t.last.as_deref()),
                self.now(),
            )
            .await?;
        if let Some(task) = task {
            self.tasks.set_worker(task.id, None, None).await?;
            self.turn_ended(task.id).await?;
        }
        Ok(())
    }
}

fn attachment_summary(text: &str, files: &[MessageFile]) -> String {
    let sep = if text.is_empty() { "" } else { " " };
    match files {
        [] => String::new(),
        [one] => {
            let kind = if one.kind.as_deref() == Some("image") {
                "photo"
            } else {
                "file"
            };
            format!("{sep}(1 {kind} attached)")
        }
        many => format!("{sep}({} files attached)", many.len()),
    }
}
