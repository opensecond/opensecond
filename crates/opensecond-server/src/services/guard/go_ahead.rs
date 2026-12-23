//! The owner's OK for the final steps of a job in the browser or on their Mac, on the one grant
//! model ([`super::grants`]). A final step goes through on:
//!
//! - the job's grant: the owner's request for the task, or one OK of theirs on it;
//! - for a message or a post, the text written on the page being one they OK'd (once, any
//!   channel);
//! - else the step's own Go ahead card (one for the whole job when it's planned with
//!   [`Guard::plan_job`]); their Go ahead is the job's grant from then on.
//!
//! Payments, purchases, passwords, codes and account security ask on the step every time, and
//! only the owner's tap on that card clears them. The step waiting on its card and the job's
//! plan are kept in the settings (`browserPending`, `browserPlans`, `browserByRequest`), so a
//! restart doesn't lose the owner's answer.
//!
//! A browser's or the Mac's final-step gate is an adapter over [`Guard::step_gate`]: its
//! answer's [`GateResult::By`] lets the click through (with the line the log says), its
//! [`GateResult::Text`] holds it and is what the agent is told.

use std::collections::BTreeMap;

use jiff::{SignedDuration, Timestamp};
use opensecond_core::RoomId;
use opensecond_core::guard::go_ahead::{self as rules, CARRY_HOURS, PLAN_HOURS};
use opensecond_core::guard::grants::{self as grant_rules, StepKind};
use opensecond_core::guard::{chat_ok as chat_rules, go};
use opensecond_core::message::Author;
use opensecond_core::task::ask::OptionIn;
use opensecond_core::task::{Status, TaskChange, TaskId, Who};
use opensecond_db::{DbError, SettingKey};
use serde::{Deserialize, Serialize};

use super::{Guard, GuardError};
use crate::services::tasks::AskInput;

/// The step waiting on its card.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    /// The step's label.
    pub what: String,
    /// When it was asked.
    pub at: String,
    /// The card's question.
    pub question: String,
    /// Money or account security.
    pub hard: bool,
    /// The page it is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The text it would send.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// The card's "Needs you" line, to put the card back as it was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    /// The card's lines.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub brief: Vec<String>,
}

/// A Go ahead card the owner's OK is still pending on: a final step's, or a planned job's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GateWait {
    /// What it waits on: the step's label, or the job.
    pub what: String,
    /// When it was first asked.
    pub at: Timestamp,
    /// The card's question.
    pub question: String,
    /// Its "Needs you" line.
    pub action: String,
    /// Its lines.
    pub brief: Vec<String>,
    /// What each answer does.
    pub notes: Option<Vec<String>>,
    /// The text a message's card OKs.
    pub draft: Option<String>,
}

/// What putting a gate card back did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CardKept {
    /// No gate OK is pending on the task.
    None,
    /// Its card shows, as asked.
    Shown,
    /// Its card shows; its "Needs you" line was put back on top.
    OnTop,
    /// It had no card showing: a fresh one was asked.
    Raised,
}

/// A planned job's final steps.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// The job.
    pub job: String,
    /// Its final steps.
    pub steps: Vec<String>,
    /// When it was asked.
    pub asked: String,
    /// The card's question.
    pub question: Option<String>,
    /// When the owner OK'd it.
    pub ok: Option<String>,
    /// How.
    pub how: Option<String>,
}

/// The steps logged in a job's window on its grant.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// When the window opened.
    pub from: String,
    /// The steps logged in it.
    pub steps: Vec<String>,
}

/// The owner's request a room's work carries.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Carried {
    /// When.
    pub at: String,
    /// The owner's message.
    pub msg: Option<i64>,
    /// The room it was said in.
    pub room: Option<i64>,
    /// The room that handed it over.
    pub from: i64,
}

const PENDING: SettingKey<BTreeMap<String, Pending>> = SettingKey::new("browserPending");
const PLANS: SettingKey<BTreeMap<String, Plan>> = SettingKey::new("browserPlans");
const BY_REQUEST: SettingKey<BTreeMap<String, Window>> = SettingKey::new("browserByRequest");
const CARRIED: SettingKey<BTreeMap<String, Carried>> = SettingKey::new("roomRequests");

/// What a final step's card asks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GateCard {
    /// The card's question.
    pub question: String,
    /// Its action line.
    pub action: String,
    /// Its brief.
    pub brief: Vec<String>,
}

/// A final step's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateResult {
    /// The owner OK'd it: it goes through, and this is the line the log says.
    By(String),
    /// It is held: what the agent is told (the owner was asked, or still is).
    Text(String),
}

/// The owner's request a task carries: when, their message, the room it was said in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// When.
    pub at: Timestamp,
    /// Their message.
    pub msg: Option<i64>,
    /// The room.
    pub room: RoomId,
}

fn list(steps: &[String]) -> String {
    rules::format_step_list(steps)
}

/// A planned job's Go ahead card: its question, action, lines and what each answer does.
fn plan_card(task: TaskId, job: &str, ok: &[String], at: Timestamp) -> GateWait {
    let card = rules::build_plan_card(&task.key(), job, ok);
    GateWait {
        what: card.what,
        at,
        question: card.question,
        action: card.action,
        brief: card.brief,
        notes: Some(card.notes),
        draft: None,
    }
}

impl Guard {
    async fn pending(&self, task: TaskId) -> Result<Option<Pending>, DbError> {
        Ok(self
            .inner
            .settings
            .get_or(&PENDING, BTreeMap::new())
            .await?
            .remove(&task.get().to_string()))
    }

    async fn put_pending(&self, task: TaskId, value: Option<Pending>) -> Result<(), DbError> {
        self.inner
            .settings
            .update(&PENDING, BTreeMap::new(), |all| match value {
                Some(v) => {
                    all.insert(task.get().to_string(), v);
                }
                None => {
                    all.remove(&task.get().to_string());
                }
            })
            .await
    }

    async fn put_plan(&self, task: TaskId, value: Option<Plan>) -> Result<(), DbError> {
        self.inner
            .settings
            .update(&PLANS, BTreeMap::new(), |all| match value {
                Some(v) => {
                    all.insert(task.get().to_string(), v);
                }
                None => {
                    all.remove(&task.get().to_string());
                }
            })
            .await
    }

    /// The task's Go ahead card, moot now (archived): a later step asks afresh.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn drop_pending(&self, task: TaskId) -> Result<(), DbError> {
        self.put_pending(task, None).await
    }

    /// The owner's lines on the task after `since`.
    async fn owner_lines(
        &self,
        task: TaskId,
        since: Timestamp,
    ) -> Result<Vec<(Timestamp, String)>, GuardError> {
        Ok(self
            .inner
            .tasks
            .history_of(task)
            .await?
            .into_iter()
            .filter(|h| h.who == Who::Person && h.at > since)
            .map(|h| (h.at, h.text))
            .collect())
    }

    /// Whether the card asking `question` is the task's open one.
    pub(super) async fn card_open(
        &self,
        task: TaskId,
        question: Option<&str>,
    ) -> Result<bool, DbError> {
        let Some(question) = question.filter(|q| !q.is_empty()) else {
            return Ok(false);
        };
        Ok(self.task(task).await?.is_some_and(|t| {
            t.status == Status::Waiting
                && t.decision
                    .as_deref()
                    .and_then(|d| serde_json::from_str::<opensecond_api::tasks::Decision>(d).ok())
                    .is_some_and(|d| d.question == question)
        }))
    }

    /// The job's plan with the owner's answer read in: OK'd (their Go ahead, or a yes on the
    /// task, after it was asked), dropped (any other answer), or still asked.
    async fn plan_of(&self, task: TaskId) -> Result<Option<Plan>, GuardError> {
        let all = self.inner.settings.get_or(&PLANS, BTreeMap::new()).await?;
        let Some(plan) = all.get(&task.get().to_string()).cloned() else {
            return Ok(None);
        };
        if plan.ok.is_some() {
            return Ok(Some(plan));
        }
        let asked = Guard::parse(&plan.asked).unwrap_or(Timestamp::UNIX_EPOCH);
        let answer = self
            .owner_lines(task, asked)
            .await?
            .into_iter()
            .find(|(_, text)| rules::is_choice(text) || go::is_yes(text));
        let Some((at, text)) = answer else {
            return Ok(Some(plan));
        };
        if rules::is_choice(&text) && !text.starts_with("Chose: Go ahead") {
            self.put_plan(task, None).await?;
            return Ok(None);
        }
        let how = if rules::is_choice(&text) {
            format!("their Go ahead at {}", self.hhmm(at))
        } else {
            format!("their yes on the task at {}", self.hhmm(at))
        };
        let done = Plan {
            ok: Some(Guard::iso(at)),
            how: Some(how),
            ..plan
        };
        self.put_plan(task, Some(done.clone())).await?;
        Ok(Some(done))
    }

    fn live(&self, plan: Option<&Plan>) -> bool {
        plan.and_then(|p| p.ok.as_deref())
            .and_then(Guard::parse)
            .is_some_and(|ok| {
                self.now().duration_since(ok) < SignedDuration::from_hours(PLAN_HOURS)
            })
    }

    /// The job's grant for these steps on the task, as the line the click says; each step new
    /// to the job's window is logged once on the task.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn by_request(
        &self,
        task: TaskId,
        steps: &[String],
        job: Option<&str>,
    ) -> Result<Option<String>, GuardError> {
        let Some(by) = self.job_grant(task).await? else {
            return Ok(None);
        };
        let now = self.now();
        let all = self
            .inner
            .settings
            .get_or(&BY_REQUEST, BTreeMap::new())
            .await?;
        let window = all
            .get(&task.get().to_string())
            .filter(|w| {
                Guard::parse(&w.from).is_some_and(|from| {
                    now.duration_since(from) < SignedDuration::from_hours(PLAN_HOURS)
                })
            })
            .cloned()
            .unwrap_or_else(|| Window {
                from: Guard::iso(now),
                steps: Vec::new(),
            });
        let added: Vec<String> = steps
            .iter()
            .filter(|x| !window.steps.iter().any(|s| rules::matches(s, x)))
            .cloned()
            .collect();
        if !added.is_empty() {
            let mut window = window;
            window.steps.extend(added.iter().cloned());
            let extra = window.steps.len().saturating_sub(40);
            window.steps.drain(..extra);
            self.inner
                .settings
                .update(&BY_REQUEST, BTreeMap::new(), |all| {
                    all.insert(task.get().to_string(), window);
                })
                .await?;
            let line = match job {
                Some(job) => format!(
                    "Browser job {by}: {job}. Final steps {}, no card",
                    list(&added)
                ),
                None => format!("Browser step {} {by}, no card", list(&added)),
            };
            self.inner
                .tasks
                .note(task, Who::Assistant, &line, false)
                .await?;
        }
        Ok(Some(by))
    }

    /// Asks the owner on the task, as the assistant: a Go ahead / Stop card.
    async fn ask_go_ahead(
        &self,
        task: TaskId,
        question: &str,
        action: &str,
        brief: Vec<String>,
        draft: Option<String>,
        notes: Option<Vec<String>>,
    ) -> Result<(), GuardError> {
        let input = AskInput {
            question: question.to_owned(),
            options: vec![
                OptionIn::Plain("Go ahead".to_owned()),
                OptionIn::Plain("Stop".to_owned()),
            ],
            action: Some(action.chars().take(90).collect()),
            kind: Some("approve".to_owned()),
            brief: Some(brief).filter(|b| !b.is_empty()),
            notes,
            draft,
            ..AskInput::default()
        };
        self.inner.tasks.ask(task, input, Who::Assistant).await?;
        Ok(())
    }

    /// A planned job: its final steps, asked once when the job has no OK yet. Hard steps stay
    /// out (they ask each time); messages and posts are decided at the click by their text.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    #[expect(
        clippy::too_many_lines,
        reason = "one rule, kept whole to read in one go"
    )]
    pub async fn plan_job(
        &self,
        task: TaskId,
        job: &str,
        steps: &[String],
    ) -> Result<String, GuardError> {
        if self.task(task).await?.is_none() {
            return Ok(format!("No such task {}.", task.key()));
        }
        let mut seen: Vec<String> = Vec::new();
        for step in steps {
            let step: String = step.trim().chars().take(60).collect();
            if !step.is_empty() && !seen.contains(&step) && seen.len() < 12 {
                seen.push(step);
            }
        }
        let held: Vec<String> = seen
            .iter()
            .filter(|x| grant_rules::hard(x, ""))
            .cloned()
            .collect();
        let said = |x: &str| grant_rules::kind(x, "") == StepKind::Said;
        let later: Vec<String> = seen
            .iter()
            .filter(|x| !grant_rules::hard(x, "") && said(x))
            .cloned()
            .collect();
        let ok: Vec<String> = seen
            .iter()
            .filter(|x| !grant_rules::hard(x, "") && !said(x))
            .cloned()
            .collect();
        let still = if held.is_empty() {
            String::new()
        } else {
            format!(
                " {} still ask{} the owner on the step each time (payments, purchases, passwords, codes and account security never ride on an OK).",
                list(&held),
                if held.len() == 1 { "s" } else { "" }
            )
        };
        if ok.is_empty() && later.is_empty() {
            return Ok(format!("Nothing planned:{still}"));
        }
        let pre = if later.is_empty() {
            String::new()
        } else {
            format!(
                "{}: a message as the owner or a public post: the click goes through when the text on the page is one they OK'd, else it asks them once for that text. ",
                list(&later)
            )
        };
        if ok.is_empty() {
            return Ok(format!("{pre}{still}").trim().to_owned());
        }
        if let Some(mine) = self.by_request(task, &ok, Some(job)).await? {
            let whose = if mine.starts_with("approved by your request") {
                "the owner's own request"
            } else {
                "their OK on this job"
            };
            return Ok(format!(
                "OK'd by {whose} ({mine}): click {} when you reach them; they go through with no card while the task is open. {pre}{}",
                list(&ok),
                still.trim()
            )
            .trim()
            .to_owned());
        }
        let was = self.plan_of(task).await?;
        if self.live(was.as_ref())
            && let Some(was) = &was
            && ok
                .iter()
                .all(|x| was.steps.iter().any(|w| rules::matches(w, x)))
        {
            return Ok(format!(
                "{pre}Already OK'd ({}): {} go through on {}.{still}",
                was.how.as_deref().unwrap_or(""),
                list(&ok),
                task.key()
            ));
        }
        if let Some(how) = self.task_ok(task).await? {
            self.grant_job(task, &how, None).await?;
            let now = Guard::iso(self.now());
            self.put_plan(
                task,
                Some(Plan {
                    job: job.to_owned(),
                    steps: ok.clone(),
                    asked: now.clone(),
                    question: None,
                    ok: Some(now),
                    how: Some(how.clone()),
                }),
            )
            .await?;
            self.inner
                .tasks
                .note(
                    task,
                    Who::Assistant,
                    &format!("Browser job OK'd ({how}): {job}. Final steps {}", list(&ok)),
                    false,
                )
                .await?;
            return Ok(format!(
                "{pre}OK'd already ({how}): click {} when you reach them; they go through with no card while the task is open.{still}",
                list(&ok)
            ));
        }
        let card = plan_card(task, job, &ok, self.now());
        let question = card.question.clone();
        self.ask_go_ahead(
            task,
            &card.question,
            &card.action,
            card.brief,
            None,
            card.notes,
        )
        .await?;
        self.put_plan(
            task,
            Some(Plan {
                job: job.to_owned(),
                steps: ok,
                asked: Guard::iso(self.now()),
                question: Some(question),
                ok: None,
                how: None,
            }),
        )
        .await?;
        Ok(format!(
            "{pre}Asked the owner once for the whole job (Go ahead / Stop, under Needs you; their yes in the chat answers it too). Stop for now; you'll hear when they answer. After their Go ahead, every step of {}'s job goes through without asking again.{still}",
            task.key()
        ))
    }

    /// A final step about to be clicked: [`GateResult::By`] when the owner OK'd it, else what
    /// the agent is told (their card asked, or still open). `page`: the page's title and
    /// address; `composed`: for a message or a post, the text written in the box the button
    /// sends.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    #[expect(
        clippy::too_many_lines,
        reason = "one rule, kept whole to read in one go"
    )]
    pub async fn step_gate(
        &self,
        task: TaskId,
        what: &str,
        page: &str,
        card: &GateCard,
        composed: &[String],
    ) -> Result<GateResult, GuardError> {
        match self.agent_step(task, what, page, composed).await? {
            super::agents::AgentCheck::Owner => {}
            super::agents::AgentCheck::Through(by) => return Ok(GateResult::By(by)),
            super::agents::AgentCheck::Held(text) => return Ok(GateResult::Text(text)),
        }
        let kind = grant_rules::kind(what, page);
        let hard = kind == StepKind::Hard;
        let pending = self.pending(task).await?;
        let mine = pending.as_ref().filter(|p| p.what == what).cloned();
        if let Some(p) = &mine {
            let since = Guard::parse(&p.at).unwrap_or(Timestamp::UNIX_EPOCH);
            let answered = self
                .owner_lines(task, since)
                .await?
                .iter()
                .any(|(_, text)| {
                    text.starts_with("Chose: Go ahead")
                        || (!p.hard
                            && !rules::is_choice(text)
                            && if kind == StepKind::Said {
                                go::is_go(text)
                            } else {
                                go::is_yes(text)
                            })
                });
            if answered {
                self.put_pending(task, None).await?;
                if let Some(text) = &p.text {
                    self.sent_text(task, text, &format!("\"{what}\"")).await?;
                }
                return Ok(GateResult::By("their Go ahead".to_owned()));
            }
        }
        let text = composed
            .iter()
            .map(|x| opensecond_core::messaging::text::js_trim(x))
            .find(|x| !x.is_empty())
            .map(str::to_owned);
        let mut drop = false;
        let mut through = None;
        if kind == StepKind::Said {
            if let Some(ok) = self.message_ok(task, what, composed).await? {
                drop = true;
                through = Some(ok.0);
            }
        } else if kind == StepKind::Ordinary && self.open_task(task).await? {
            let plan = self.plan_of(task).await?;
            let cover = if self.live(plan.as_ref()) {
                plan.as_ref()
                    .and_then(|p| p.steps.iter().find(|x| rules::matches(x, what)))
                    .map(|_| {
                        format!(
                            "in the job they OK'd: {}",
                            plan.as_ref()
                                .and_then(|p| p.how.clone())
                                .unwrap_or_default()
                        )
                    })
            } else {
                None
            };
            let granted = self.by_request(task, &[what.to_owned()], None).await?;
            let by = match (&granted, cover) {
                (Some(g), _) => Some(g.clone()),
                (None, Some(c)) => Some(c),
                (None, None) => self.task_ok(task).await?,
            };
            if let Some(by) = by {
                if granted.is_none() {
                    self.grant_job(task, &by, None).await?;
                }
                drop = true;
                through = Some(by);
            }
        }
        if drop && let Some(p) = &mine {
            self.close_card(task, &p.question).await?;
            self.put_pending(task, None).await?;
        }
        if let Some(by) = through {
            return Ok(GateResult::By(by));
        }
        if !hard {
            let plan = self.plan_of(task).await?;
            if let Some(plan) = plan
                && plan.ok.is_none()
                && kind == StepKind::Ordinary
                && self.card_open(task, plan.question.as_deref()).await?
            {
                return Ok(GateResult::Text(format!(
                    "Paused: \"{what}\" waits for the owner's OK on the job you planned (asked {}). Stop for now; you'll hear when they answer.",
                    plan.asked
                )));
            }
        }
        if let Some(p) = &mine
            && self.card_open(task, Some(&p.question)).await?
        {
            return Ok(GateResult::Text(format!(
                "Still waiting for the owner's Go ahead on \"{what}\" (asked {}; its card is under Needs you on {}). Stop for now; you'll hear when they answer.",
                Guard::parse(&p.at).map_or_else(|| p.at.clone(), |at| self.hhmm(at)),
                task.key()
            )));
        }
        let mut brief = card.brief.clone();
        if kind == StepKind::Said && text.is_some() {
            brief.push("Your Go ahead OKs this exact text, once, in any channel".to_owned());
            brief.truncate(4);
        }
        let draft = if kind == StepKind::Said {
            text.clone()
        } else {
            None
        };
        self.ask_go_ahead(
            task,
            &card.question,
            &card.action,
            brief.clone(),
            draft,
            None,
        )
        .await?;
        if hard || kind == StepKind::Said {
            self.step_card(task, &card.question, kind).await?;
        }
        self.put_pending(
            task,
            Some(Pending {
                what: what.to_owned(),
                at: Guard::iso(self.now()),
                question: card.question.clone(),
                hard,
                page: Some(page.to_owned()).filter(|p| !p.is_empty()),
                text: if kind == StepKind::Said {
                    text.clone()
                } else {
                    None
                },
                action: Some(card.action.chars().take(90).collect()),
                brief,
            }),
        )
        .await?;
        Ok(GateResult::Text(match kind {
            StepKind::Hard => format!(
                "Paused: \"{what}\" is a final step with money or account security in it (payments, purchases, passwords, codes, 2FA, account changes), so the owner OKs it themselves each time; they were asked (under Needs you). When they say Go ahead, do it again. Stop for now."
            ),
            StepKind::Said => format!(
                "Paused: \"{what}\" says something as the owner{}, so they were asked once for it (under Needs you). When they say Go ahead, do it again; don't change a word. Stop for now.{}",
                if text.is_some() {
                    " and that text hasn't been OK'd"
                } else {
                    ""
                },
                if text.is_some() {
                    ""
                } else {
                    " Next time, have the exact text OK'd first (task_ask with the draft): then the send goes through with no card."
                }
            ),
            StepKind::Ordinary => format!(
                "Paused: \"{what}\" is a final step, so the owner was asked first (it's under Needs you). When they say Go ahead, do it again. Stop for now. Their one Go ahead covers the rest of this job, in the browser and on their Mac."
            ),
        }))
    }

    /// The owner's message a turn in `room` at `at` answers: their latest there, within the
    /// chat's window before, with no answer of the assistant's there since.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn asked_by(&self, room: RoomId, at: Timestamp) -> Result<Option<Request>, DbError> {
        let lines = self
            .inner
            .messages
            .said_since(room, at - chat_rules::WINDOW, 200)
            .await?;
        let Some(last) = lines
            .iter()
            .rev()
            .find(|m| m.author == Author::User && m.created_at <= at)
        else {
            return Ok(None);
        };
        let answered = lines
            .iter()
            .any(|m| m.author == Author::Assistant && m.id > last.id && m.created_at <= at);
        Ok((!answered).then(|| Request {
            at: last.created_at,
            msg: Some(last.id.get()),
            room,
        }))
    }

    /// The owner's request in `room` now: the message being answered, else their latest there
    /// within [`CARRY_HOURS`], or one another room handed over with its work, whichever is
    /// later.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn request_in(&self, room: RoomId) -> Result<Option<Request>, DbError> {
        let now = self.now();
        if let Some(asked) = self.asked_by(room, now).await? {
            return Ok(Some(asked));
        }
        let since = now - SignedDuration::from_hours(CARRY_HOURS);
        let last = self
            .inner
            .messages
            .said_since(room, since, 500)
            .await?
            .into_iter()
            .rev()
            .find(|m| m.author == Author::User);
        let hand = self
            .inner
            .settings
            .get_or(&CARRIED, BTreeMap::new())
            .await?
            .remove(&room.get().to_string())
            .and_then(|c| Guard::parse(&c.at).map(|at| (at, c)))
            .filter(|(at, _)| *at >= since && *at <= now);
        if let Some(m) = last
            && hand.as_ref().is_none_or(|(at, _)| m.created_at >= *at)
        {
            return Ok(Some(Request {
                at: m.created_at,
                msg: Some(m.id.get()),
                room,
            }));
        }
        Ok(hand.map(|(at, c)| Request {
            at,
            msg: c.msg,
            room: c.room.map_or(room, RoomId::new),
        }))
    }

    /// Work handed from room `from` to room `to` carries the owner's request with it, so the
    /// tasks made there are theirs too.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn carry_request(&self, from: RoomId, to: RoomId) -> Result<bool, DbError> {
        let Some(r) = self.request_in(from).await? else {
            return Ok(false);
        };
        let carried = Carried {
            at: Guard::iso(r.at),
            msg: r.msg,
            room: Some(r.room.get()),
            from: from.get(),
        };
        self.inner
            .settings
            .update(&CARRIED, BTreeMap::new(), |all| {
                let key = to.get().to_string();
                let newer = all
                    .get(&key)
                    .and_then(|was| Guard::parse(&was.at))
                    .is_none_or(|was| was < r.at);
                if newer {
                    all.insert(key, carried);
                }
            })
            .await?;
        Ok(true)
    }

    /// A task the assistant just made in `room`: the owner's request when it comes from their
    /// message there, now or earlier ([`Self::request_in`]), logged on the task.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn mark_requested(&self, task: TaskId, room: RoomId) -> Result<bool, GuardError> {
        let Some(r) = self.request_in(room).await? else {
            return Ok(false);
        };
        let json =
            serde_json::json!({ "at": Guard::iso(r.at), "msg": r.msg, "room": r.room.get() });
        self.inner
            .workers
            .set_requested(task, &json.to_string())
            .await?;
        let place = self.room_name(r.room).await;
        let handed = if r.room == room {
            String::new()
        } else {
            format!(", handed to {}", self.room_name(room).await)
        };
        self.inner
            .tasks
            .note(
                task,
                Who::Assistant,
                &format!(
                    "Requested by the owner: their message at {} in {place}{handed}. Their request is their OK: it's done end to end, no asking (not payments, passwords, codes or account security; a message or post as them needs its text OK'd once)",
                    self.hhmm(r.at)
                ),
                false,
            )
            .await?;
        Ok(true)
    }

    /// The rooms where the owner's go answers task `task`'s Go ahead card: Main, and the task's
    /// own (its thread's, the room it was made in, its project's).
    async fn card_rooms(&self, task: TaskId) -> Vec<RoomId> {
        let mut rooms = vec![RoomId::MAIN, self.room_of(task).await];
        match self.inner.tasks.alert_room(task).await {
            Ok(room) => rooms.push(room),
            Err(error) => tracing::warn!(%error, "a task's room wasn't read"),
        }
        match self.inner.tasks.room_of(task).await {
            Ok(Some(room)) => rooms.push(room),
            Ok(None) => {}
            Err(error) => tracing::warn!(%error, "the room a task was made in wasn't read"),
        }
        rooms
    }

    /// The Go ahead cards open now that a yes in the chat may answer: the task, when it was
    /// asked, and whether only a clear go answers it (a message's card). Never a hard step's.
    async fn open_cards(&self) -> Result<Vec<(TaskId, Timestamp, bool)>, GuardError> {
        let now = self.now();
        let mut cards = Vec::new();
        for (key, p) in self
            .inner
            .settings
            .get_or(&PENDING, BTreeMap::new())
            .await?
        {
            let Ok(id) = key.parse::<i64>() else { continue };
            let task = TaskId::new(id);
            if !p.hard && self.card_open(task, Some(&p.question)).await? {
                cards.push((task, Guard::parse(&p.at).unwrap_or(now), p.text.is_some()));
            }
        }
        for (key, p) in self.inner.settings.get_or(&PLANS, BTreeMap::new()).await? {
            let Ok(id) = key.parse::<i64>() else { continue };
            let task = TaskId::new(id);
            if p.ok.is_none() && self.card_open(task, p.question.as_deref()).await? {
                cards.push((task, Guard::parse(&p.asked).unwrap_or(now), false));
            }
        }
        Ok(cards)
    }

    /// The owner's new message in `room`: a clear yes there answers the Go ahead cards it's
    /// about, as their tap would. Only cards whose task is answered there (Main, or the task's
    /// own room). The cards it answers: those named in the yes or in the question it answers;
    /// else those the assistant named in the chat since the owner's message before; else the
    /// cards asked since then: on a clear go, all of them; on a plainer yes, the one card, and
    /// only within the chat's window. Never a hard step's card; a message's card only on a
    /// clear go.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn heard(&self, room: RoomId) -> Result<Vec<TaskId>, GuardError> {
        let now = self.now();
        let recent = self
            .lines(room, now - chat_rules::WINDOW - chat_rules::WINDOW)
            .await?;
        let Some(m) = recent.iter().rev().find(|m| m.mine).cloned() else {
            return Ok(Vec::new());
        };
        if !go::is_yes(&m.text) {
            return Ok(Vec::new());
        }
        let clear = go::is_go(&m.text);
        let mut mine: Vec<(TaskId, Timestamp)> = Vec::new();
        for (task, asked, needs_go) in self.open_cards().await? {
            if (!needs_go || clear) && self.card_rooms(task).await.contains(&room) {
                mine.push((task, asked));
            }
        }
        if mine.is_empty() {
            return Ok(Vec::new());
        }
        let mut named = Vec::new();
        for (task, _) in &mine {
            if self
                .task_chat_ok(*task, &[room])
                .await?
                .is_some_and(|ok| ok.id == m.id)
            {
                named.push(*task);
            }
        }
        if named.is_empty() {
            named = mine
                .iter()
                .filter(|(task, _)| chat_rules::talked_about(&recent, m.id, &task.key()))
                .map(|(task, _)| *task)
                .collect();
        }
        if !named.is_empty() {
            return Ok(named);
        }
        // Whether the owner spoke since a card was asked: read back to the oldest card.
        let oldest = mine.iter().map(|(_, asked)| *asked).min().unwrap_or(now);
        let lines = if oldest < now - chat_rules::WINDOW - chat_rules::WINDOW {
            self.lines(room, oldest).await?
        } else {
            recent
        };
        let before = lines
            .iter()
            .rev()
            .find(|l| l.mine && l.id < m.id)
            .map(|l| l.at);
        let next: Vec<TaskId> = mine
            .iter()
            .filter(|(_, asked)| {
                *asked <= m.at
                    && before.is_none_or(|b| *asked > b)
                    && (clear || m.at.duration_since(*asked) <= chat_rules::WINDOW)
            })
            .map(|(task, _)| *task)
            .collect();
        Ok(if clear || next.len() == 1 {
            next
        } else {
            Vec::new()
        })
    }

    /// The owner's new message in `room`, heard: each Go ahead card their clear yes answers
    /// ([`Self::heard`]) is answered Go ahead on its task, as their tap would, with a line
    /// saying where they said it. The tasks answered.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn answer_heard(&self, room: RoomId) -> Result<Vec<TaskId>, GuardError> {
        let answered = self.heard(room).await?;
        if answered.is_empty() {
            return Ok(answered);
        }
        let said = self
            .lines(room, self.now() - chat_rules::WINDOW)
            .await?
            .into_iter()
            .rev()
            .find(|l| l.mine)
            .map_or_default(|l| l.text.chars().take(120).collect::<String>());
        let place = self.room_name(room).await;
        for task in &answered {
            self.inner
                .tasks
                .note(
                    *task,
                    Who::Assistant,
                    &format!("The owner's go in {place} («{said}») answers the Go ahead card"),
                    false,
                )
                .await?;
            self.inner.tasks.decide(*task, "Go ahead").await?;
        }
        Ok(answered)
    }

    /// The Go ahead card the owner's OK is still pending on for the task: its step's (not yet
    /// answered), else its planned job's (not yet OK'd).
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn gate_wait(&self, task: TaskId) -> Result<Option<GateWait>, GuardError> {
        if let Some(p) = self.pending(task).await? {
            let at = Guard::parse(&p.at).unwrap_or(Timestamp::UNIX_EPOCH);
            let answered = self
                .owner_lines(task, at)
                .await?
                .iter()
                .any(|(_, text)| rules::is_choice(text) || (!p.hard && go::is_yes(text)));
            if !answered {
                return Ok(Some(GateWait {
                    action: p
                        .action
                        .clone()
                        .unwrap_or_else(|| format!("OK \"{}\"", p.what).chars().take(90).collect()),
                    what: p.what,
                    at,
                    question: p.question,
                    brief: p.brief,
                    notes: None,
                    draft: p.text,
                }));
            }
        }
        if let Some(plan) = self.plan_of(task).await?
            && plan.ok.is_none()
            && let Some(question) = plan.question.clone()
        {
            let at = Guard::parse(&plan.asked).unwrap_or(Timestamp::UNIX_EPOCH);
            return Ok(Some(GateWait {
                question,
                ..plan_card(task, &plan.job, &plan.steps, at)
            }));
        }
        Ok(None)
    }

    /// The task's pending Go ahead (its step's and its job's not yet OK'd), forgotten.
    async fn drop_gate(&self, task: TaskId) -> Result<(), GuardError> {
        self.put_pending(task, None).await?;
        let plans = self.inner.settings.get_or(&PLANS, BTreeMap::new()).await?;
        if plans
            .get(&task.get().to_string())
            .is_some_and(|p| p.ok.is_none())
        {
            self.put_plan(task, None).await?;
        }
        Ok(())
    }

    /// Keeps the task's pending Go ahead card in front of the owner, whatever else changed on
    /// the task: when its card no longer shows (another change took it down), a fresh one is
    /// asked; when it shows under another "Needs you" line (one set by hand), its own line is
    /// put back on top. A closed task's pending Go ahead is forgotten.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn keep_card(&self, task: TaskId) -> Result<CardKept, GuardError> {
        let Some(t) = self.task(task).await? else {
            return Ok(CardKept::None);
        };
        if t.status == Status::Done || t.status == Status::Canceled {
            self.drop_gate(task).await?;
            return Ok(CardKept::None);
        }
        let Some(wait) = self.gate_wait(task).await? else {
            return Ok(CardKept::None);
        };
        if self.card_open(task, Some(&wait.question)).await? {
            if t.action.as_deref() == Some(wait.action.as_str()) {
                return Ok(CardKept::Shown);
            }
            let change = TaskChange {
                action: Some(Some(wait.action.clone())),
                ..TaskChange::default()
            };
            self.inner
                .tasks
                .update(task, change, Who::Assistant, None)
                .await?;
            return Ok(CardKept::OnTop);
        }
        self.raise(task, &wait).await?;
        Ok(CardKept::Raised)
    }

    /// Asks the pending Go ahead card again, as a fresh card.
    async fn raise(&self, task: TaskId, wait: &GateWait) -> Result<(), GuardError> {
        self.ask_go_ahead(
            task,
            &wait.question,
            &wait.action,
            wait.brief.clone(),
            wait.draft.clone(),
            wait.notes.clone(),
        )
        .await?;
        self.inner
            .tasks
            .note(
                task,
                Who::Assistant,
                &format!(
                    "Go ahead card on \"{}\" asked again (first asked {})",
                    wait.what,
                    self.hhmm(wait.at)
                ),
                false,
            )
            .await?;
        Ok(())
    }

    /// `browser_gate`'s re-raise: the task's pending Go ahead asked again as a fresh card (for
    /// one the owner can't see), as the agent is told.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn reraise(&self, task: TaskId) -> Result<String, GuardError> {
        if !self.open_task(task).await? {
            return Ok(format!("No open task {}.", task.key()));
        }
        let Some(wait) = self.gate_wait(task).await? else {
            return Ok(format!(
                "No Go ahead is pending on {}: the next final step asks the owner itself.",
                task.key()
            ));
        };
        self.raise(task, &wait).await?;
        Ok(format!(
            "Asked the owner again for \"{}\" on {}: a fresh Go ahead card is under Needs you (their yes in the chat answers it too). Stop for now; you'll hear when they answer.",
            wait.what,
            task.key()
        ))
    }

    /// `browser_gate`'s clear: the task's pending Go ahead is forgotten and its card taken
    /// down; the next final step asks afresh. As the agent is told.
    ///
    /// # Errors
    ///
    /// [`GuardError`].
    pub async fn clear_gate(&self, task: TaskId) -> Result<String, GuardError> {
        let Some(wait) = self.gate_wait(task).await? else {
            self.drop_gate(task).await?;
            return Ok(format!("No Go ahead is pending on {}.", task.key()));
        };
        let open = self.card_open(task, Some(&wait.question)).await?;
        self.drop_gate(task).await?;
        if open {
            self.inner
                .tasks
                .withdraw_ask(
                    task,
                    Some(&format!("Go ahead on \"{}\" cleared", wait.what)),
                )
                .await?;
        }
        Ok(format!(
            "Cleared the pending Go ahead on \"{}\" ({}): the next final step asks the owner afresh.",
            wait.what,
            task.key()
        ))
    }
}
