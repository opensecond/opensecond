//! Kernel adapter bridging `opensecond-plugin-hands`'s browser surface to `SettingStore`,
//! `ActivityLog`, and `PushService`.

use std::path::Path;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_core::Clock;
use opensecond_core::push::Alert;
use opensecond_db::{SettingKey, SettingStore};
use opensecond_plugin_hands::browser::desk::{StepGate, TaskDesk};
use opensecond_plugin_hands::browser::engine::BrowserEngine;
use opensecond_plugin_hands::browser::files::Places;
use opensecond_plugin_hands::browser::surface::{BrowserLog, Kit};
pub use opensecond_plugin_hands::browser::{
    Act, BrowserArgs, BrowserInput, BrowserParts, BrowserRefused, BrowserService, Control,
    NoLiveView, cdp, desk, engine, files, surface, whatsapp,
};
use opensecond_plugin_hands::chrome::ChromeService;
use opensecond_plugin_hands::host::{HandsNotifier, HandsSettingsStorage, HandsStorageError};
use serde_json::Value;

use crate::services::activity::ActivityLog;
use crate::services::push::PushService;

/// Kernel JSON settings adapter over `SettingStore`.
#[derive(Clone, Debug)]
pub struct KernelHandsSettings(SettingStore);

impl KernelHandsSettings {
    /// Wraps `settings`.
    #[must_use]
    pub const fn new(settings: SettingStore) -> Self {
        Self(settings)
    }
}

impl HandsSettingsStorage for KernelHandsSettings {
    fn get_json<'a>(
        &'a self,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<Value>, HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .get(&key)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn set_json<'a>(
        &'a self,
        key: &'a str,
        value: Value,
    ) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .set(&key, &value)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn remove_json<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<(), HandsStorageError>> {
        let key: SettingKey<Value> = SettingKey::named(key.to_owned());
        Box::pin(async move {
            self.0
                .remove(&key)
                .await
                .map(|_| ())
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }
}

/// Kernel activity log and push alert adapter over `ActivityLog` and `PushService`.
#[derive(Clone, Debug)]
pub struct KernelHandsNotifier {
    activity: ActivityLog,
    push: Option<PushService>,
}

impl KernelHandsNotifier {
    /// Wraps `activity` and optional `push`.
    #[must_use]
    pub fn new(activity: ActivityLog, push: Option<PushService>) -> Self {
        Self { activity, push }
    }
}

impl HandsNotifier for KernelHandsNotifier {
    fn log_activity(&self, line: String) -> BoxFuture<'_, Result<(), HandsStorageError>> {
        Box::pin(async move {
            self.activity
                .note(line)
                .await
                .map_err(|err| HandsStorageError(err.to_string()))
        })
    }

    fn push_alert(&self, alert: Alert) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some(push) = &self.push {
                push.push(&alert).await;
            }
        })
    }
}

/// Builds a kernel-backed [`Kit`] for browser, Chrome, and Mac hands surfaces.
#[must_use]
pub fn build_kit(
    desk: Arc<dyn TaskDesk>,
    gate: Arc<dyn StepGate>,
    push: Option<PushService>,
    activity: ActivityLog,
    clock: Arc<dyn Clock>,
    data_dir: &Path,
) -> Kit {
    Kit {
        desk,
        gate,
        notifier: Arc::new(KernelHandsNotifier::new(activity, push)),
        clock,
        logs: BrowserLog::new(data_dir),
    }
}

/// Builds a kernel-backed [`BrowserService`].
#[must_use]
pub fn build_browser_service(
    engine: Arc<dyn BrowserEngine>,
    kit: Kit,
    settings: SettingStore,
    places: Places,
    live_view: Option<String>,
    chrome: ChromeService,
) -> BrowserService {
    BrowserService::new(BrowserParts {
        engine,
        kit,
        settings: Arc::new(KernelHandsSettings::new(settings)),
        places,
        live_view,
        chrome,
    })
}

/// The tasks, as the browser and the Mac tools reach them: the server's own.
#[derive(Clone, Debug)]
pub struct GuardDesk(pub crate::services::guard::Guard);

impl GuardDesk {
    /// Whether a Go ahead card is open on the task now.
    async fn gate_shown(&self, task: opensecond_core::task::TaskId) -> bool {
        match self.0.gate_wait(task).await {
            Ok(Some(wait)) => self
                .0
                .card_open(task, Some(&wait.question))
                .await
                .unwrap_or(false),
            Ok(None) => false,
            Err(error) => {
                tracing::warn!(%error, "a task's pending Go ahead wasn't read");
                false
            }
        }
    }
}

fn warn_on<E: std::fmt::Display>(what: &'static str, result: Result<impl Sized, E>) {
    if let Err(error) = result {
        tracing::warn!(%error, "{what}");
    }
}

impl TaskDesk for GuardDesk {
    fn exists(&self, task: i64) -> BoxFuture<'_, bool> {
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            match self.0.task(TaskId::new(task)).await {
                Ok(found) => found.is_some(),
                Err(error) => {
                    tracing::warn!(%error, "a task wasn't read");
                    false
                }
            }
        })
    }

    fn note(&self, task: i64, by: desk::NoteBy, line: String) -> BoxFuture<'_, ()> {
        use opensecond_core::task::{TaskId, Who};
        Box::pin(async move {
            let who = match by {
                desk::NoteBy::Assistant => Who::Assistant,
                desk::NoteBy::Worker => Who::Worker,
            };
            warn_on(
                "a browser line wasn't noted on its task",
                self.0
                    .tasks()
                    .note(TaskId::new(task), who, &line, false)
                    .await,
            );
        })
    }

    fn set_action(&self, task: i64, action: Option<String>) -> BoxFuture<'_, ()> {
        use opensecond_core::task::{Status, TaskChange, TaskId, Who};
        Box::pin(async move {
            let id = TaskId::new(task);
            let tasks = self.0.tasks();
            match action {
                // A Go ahead card stays on top: the other line goes under it, in the history.
                Some(line) if self.gate_shown(id).await => warn_on(
                    "a Needs you line wasn't noted",
                    tasks
                        .note(
                            id,
                            Who::Assistant,
                            &format!("Also for the owner: {line}"),
                            false,
                        )
                        .await,
                ),
                Some(line) => {
                    let change = TaskChange {
                        action: Some(Some(line)),
                        status: Some(Status::Waiting),
                        ..TaskChange::default()
                    };
                    warn_on(
                        "a task's Needs you line wasn't set",
                        tasks.update(id, change, Who::Assistant, None).await,
                    );
                }
                None => {
                    if !self.gate_shown(id).await {
                        warn_on(
                            "a task's Needs you line wasn't cleared",
                            tasks
                                .update(
                                    id,
                                    TaskChange {
                                        action: Some(None),
                                        ..TaskChange::default()
                                    },
                                    Who::Assistant,
                                    None,
                                )
                                .await,
                        );
                    }
                }
            }
        })
    }

    fn clear_action(&self, task: i64, prefix: String) -> BoxFuture<'_, ()> {
        use opensecond_core::task::{Owner, Status, TaskChange, TaskId, Who};
        Box::pin(async move {
            let id = TaskId::new(task);
            let Ok(Some(t)) = self.0.task(id).await else {
                return;
            };
            // A card's ask is taken down only by its answer: this clears a hand-off's line.
            if t.decision.is_some() || !t.action.as_deref().is_some_and(|a| a.starts_with(&prefix))
            {
                return;
            }
            let status = if t.status != Status::Waiting {
                None
            } else if t.owner == Owner::Assistant {
                Some(Status::Working)
            } else {
                Some(Status::Todo)
            };
            let change = TaskChange {
                action: Some(None),
                status,
                ..TaskChange::default()
            };
            warn_on(
                "a task's Needs you line wasn't cleared",
                self.0
                    .tasks()
                    .update(id, change, Who::Assistant, None)
                    .await,
            );
        })
    }

    fn ask(&self, task: i64, card: desk::Card) -> BoxFuture<'_, ()> {
        use opensecond_core::task::ask::OptionIn;
        use opensecond_core::task::{TaskId, Who};
        Box::pin(async move {
            let input = crate::services::tasks::AskInput {
                question: card.question,
                options: card.options.into_iter().map(OptionIn::Plain).collect(),
                action: Some(card.action).filter(|a| !a.is_empty()),
                kind: Some(card.kind.to_owned()),
                brief: Some(card.brief).filter(|b| !b.is_empty()),
                ..crate::services::tasks::AskInput::default()
            };
            warn_on(
                "the owner wasn't asked on the task",
                self.0
                    .tasks()
                    .ask(TaskId::new(task), input, Who::Assistant)
                    .await,
            );
        })
    }

    fn chose_since(&self, task: i64, at: jiff::Timestamp) -> BoxFuture<'_, Option<String>> {
        use opensecond_core::guard::go_ahead::is_choice;
        use opensecond_core::task::{TaskId, Who};
        Box::pin(async move {
            let history = match self.0.tasks().history_of(TaskId::new(task)).await {
                Ok(history) => history,
                Err(error) => {
                    tracing::warn!(%error, "a task's history wasn't read");
                    return None;
                }
            };
            history
                .into_iter()
                .find(|h| h.who == Who::Person && h.at > at && is_choice(&h.text))
                .and_then(|h| h.text.strip_prefix("Chose: ").map(str::to_owned))
        })
    }

    fn attach(&self, task: i64, path: String, _title: String) -> BoxFuture<'_, ()> {
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            warn_on(
                "a browser file wasn't attached to its task",
                self.0.tasks().attach(TaskId::new(task), &[path]).await,
            );
        })
    }

    fn wake(&self, kind: &'static str, text: String, task: Option<i64>) -> BoxFuture<'_, ()> {
        use opensecond_core::RoomId;
        use opensecond_core::event::NewEvent;
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            let room = match task {
                Some(id) => self.0.room_of(TaskId::new(id)).await,
                None => RoomId::MAIN,
            };
            let now = self.0.now();
            warn_on(
                "the assistant wasn't told",
                self.0
                    .events()
                    .add(NewEvent::new(room, kind, text), now)
                    .await,
            );
        })
    }

    fn wake_task(&self, task: i64, text: String) -> BoxFuture<'_, bool> {
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            match self.0.tasks().wake_worker(TaskId::new(task), &text).await {
                Ok(woke) => woke,
                Err(error) => {
                    tracing::warn!(%error, task, "a task's worker was not woken");
                    false
                }
            }
        })
    }
}

/// The final-step gate of the browser and the Mac tools:
/// [`crate::services::guard::Guard::step_gate`], [`crate::services::guard::Guard::plan_job`]
/// and the job's grant.
#[derive(Clone, Debug)]
pub struct GuardGate(pub crate::services::guard::Guard);

impl StepGate for GuardGate {
    fn step(&self, step: desk::Step) -> BoxFuture<'_, desk::Gated> {
        use crate::services::guard::go_ahead::{GateCard, GateResult};
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            let card = GateCard {
                question: step.question,
                action: step.action,
                brief: step.brief,
            };
            let composed = step.composed.unwrap_or_default();
            match self
                .0
                .step_gate(
                    TaskId::new(step.task),
                    &step.what,
                    &step.page,
                    &card,
                    &composed,
                )
                .await
            {
                Ok(GateResult::By(by)) => desk::Gated::Through(by),
                Ok(GateResult::Text(text)) => desk::Gated::Wait(text),
                Err(error) => desk::Gated::Wait(format!(
                    "The owner's OK couldn't be checked ({error}): \"{}\" was not done. Try it \
                     again in a moment.",
                    step.what
                )),
            }
        })
    }

    fn plan(&self, task: i64, job: String, steps: Vec<String>) -> BoxFuture<'_, String> {
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            self.0
                .plan_job(TaskId::new(task), &job, &steps)
                .await
                .unwrap_or_else(|error| format!("Not planned: {error}"))
        })
    }

    fn job_grant(&self, task: i64) -> BoxFuture<'_, Option<String>> {
        use opensecond_core::task::TaskId;
        Box::pin(async move {
            self.0
                .job_grant(TaskId::new(task))
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "a job's grant wasn't read");
                    None
                })
        })
    }
}
