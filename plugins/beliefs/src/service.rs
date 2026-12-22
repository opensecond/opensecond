//! The stateful Beliefs service behind the hooks and routes: it feeds tasks' lifecycle,
//! programs' events and perceived chat into the belief state, keeps the state, and takes down
//! asks the state says are settled, with a receipt.
//!
//! Every change runs under one lock and is kept before any ask is withdrawn; the lock is let go
//! first, since a withdrawal comes back to the plugin as a task event.

use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};

use opensecond_core::task::{Status, TaskId};
use opensecond_plugin_sdk::{
    GroundingSource, PluginContext, PluginError, PluginHealth, SignalEvent, TaskLifecycleEvent,
    TaskLifecycleKind, TurnCompletedEvent, TurnOutcome, WaitingAsk,
};
use tokio::sync::Mutex;

use crate::beliefs::{Beliefs, Settled, Source, Watch};
use crate::refs::{Ref, RefKind, refs_in};
use crate::store::{BeliefsStore, Receipt};

/// What a sweep came to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SweepReport {
    /// Asks waiting on the person.
    pub(crate) waiting: usize,
    /// Of those, the ones watched (naming something still outstanding).
    pub(crate) watched: usize,
    /// Asks found settled.
    pub(crate) settled: Vec<Settled>,
    /// Asks taken down.
    pub(crate) withdrawn: usize,
}

#[derive(Debug)]
struct Inner {
    ctx: OnceLock<PluginContext>,
    store: OnceLock<BeliefsStore>,
    state: Mutex<Beliefs>,
    grounding: Option<Arc<dyn GroundingSource>>,
}

/// Shared, cheaply cloneable Beliefs service.
#[derive(Clone, Debug)]
pub(crate) struct BeliefsService {
    inner: Arc<Inner>,
}

fn words(status: Status) -> &'static str {
    match status {
        Status::Done => "done",
        Status::Canceled => "canceled",
        _ => "open",
    }
}

/// What the ask itself says (its question, action and brief); the task's title is context,
/// not something the ask waits on.
fn ask_text(ask: &WaitingAsk) -> String {
    let mut text = ask.question.clone();
    if let Some(action) = &ask.action {
        text.push('\n');
        text.push_str(action);
    }
    for line in &ask.brief {
        text.push('\n');
        text.push_str(line);
    }
    text
}

fn ask_label(ask: &WaitingAsk) -> String {
    let label = ask
        .action
        .as_deref()
        .filter(|a| !a.trim().is_empty())
        .unwrap_or(&ask.question);
    let label = label.trim();
    if label.is_empty() {
        ask.title.clone()
    } else {
        label.to_owned()
    }
}

impl BeliefsService {
    pub(crate) fn new(grounding: Option<Arc<dyn GroundingSource>>) -> Self {
        Self {
            inner: Arc::new(Inner {
                ctx: OnceLock::new(),
                store: OnceLock::new(),
                state: Mutex::new(Beliefs::default()),
                grounding,
            }),
        }
    }

    fn ctx(&self) -> Result<&PluginContext, PluginError> {
        self.inner
            .ctx
            .get()
            .ok_or_else(|| PluginError::Internal("beliefs plugin not initialized".to_owned()))
    }

    fn store(&self) -> Result<&BeliefsStore, PluginError> {
        self.inner
            .store
            .get()
            .ok_or_else(|| PluginError::Internal("beliefs plugin not initialized".to_owned()))
    }

    fn now(&self) -> Result<i64, PluginError> {
        Ok(self.ctx()?.clock().now().as_second())
    }

    /// Loads the kept state, then sweeps the asks already waiting.
    pub(crate) async fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = BeliefsStore::new(ctx.plugin_store()?.clone());
        if let Some(snapshot) = store.load().await? {
            *self.inner.state.lock().await = Beliefs::from_snapshot(snapshot);
        }
        drop(self.inner.store.set(store));
        drop(self.inner.ctx.set(ctx.clone()));
        if let Err(err) = self.sweep(false).await {
            tracing::warn!(error = %err, "beliefs: the first sweep of waiting asks failed");
        }
        Ok(())
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if self.inner.ctx.get().is_some() {
            PluginHealth::healthy()
        } else {
            PluginHealth::degraded("beliefs plugin is awaiting kernel initialization")
        }
    }

    /// Watches `ask` (already waiting), with what is known of the tasks it names; the asks the
    /// tasks closed since settle.
    async fn watch(
        &self,
        state: &mut Beliefs,
        ask: &WaitingAsk,
    ) -> Result<(Watch, Vec<Settled>), PluginError> {
        let resolver = self.ctx()?.ask_resolver()?;
        let asked_at = ask.asked_at.as_second();
        let text = ask_text(ask);
        let mut closed_before = BTreeSet::new();
        let mut closed_after = Vec::new();
        for r in refs_in(&text, Some(ask.task_id)) {
            if r.kind != RefKind::Task {
                continue;
            }
            let Ok(n) = r.value.parse::<i64>() else {
                continue;
            };
            if n < 1 {
                continue;
            }
            if let Some(closed) = resolver.closed(TaskId::new(n)).await? {
                if closed.at.as_second() <= asked_at {
                    closed_before.insert(r);
                } else {
                    closed_after.push((r, closed));
                }
            }
        }
        let watch = state
            .watch_ask(
                ask.task_id,
                &text,
                &ask_label(ask),
                asked_at,
                &closed_before,
            )
            .map_err(|e| PluginError::HookFailed(e.to_string()))?;
        let mut settled = Vec::new();
        for (r, closed) in closed_after {
            settled.extend(
                state
                    .observe(
                        &r,
                        "state",
                        words(closed.status),
                        closed.at.as_second(),
                        Source::System,
                        None,
                    )
                    .map_err(|e| PluginError::HookFailed(e.to_string()))?,
            );
        }
        Ok((watch, settled))
    }

    /// Watches every ask waiting now (ones already watched stay as they are), stops watching
    /// ones no longer waiting, and settles what is settled. A dry run changes nothing.
    pub(crate) async fn sweep(&self, dry_run: bool) -> Result<SweepReport, PluginError> {
        let waiting = self.ctx()?.ask_resolver()?.waiting_asks().await?;
        let mut report = SweepReport {
            waiting: waiting.len(),
            ..SweepReport::default()
        };
        let settled = {
            let mut guard = self.inner.state.lock().await;
            let mut scratch;
            let state: &mut Beliefs = if dry_run {
                scratch = Beliefs::from_snapshot(guard.snapshot());
                &mut scratch
            } else {
                &mut guard
            };
            let still: BTreeSet<i64> = waiting.iter().map(|a| a.task_id.get()).collect();
            let gone: Vec<i64> = state
                .asks()
                .iter()
                .filter(|(task, ask)| ask.open && !still.contains(task))
                .map(|(task, _)| *task)
                .collect();
            for task in gone {
                state.end_ask(TaskId::new(task));
            }
            let mut settled = Vec::new();
            for ask in &waiting {
                let (watch, now_settled) = self.watch(state, ask).await?;
                if matches!(watch, Watch::Watching(_)) {
                    report.watched += 1;
                }
                settled.extend(now_settled);
            }
            if !dry_run {
                self.store()?.save(&state.snapshot(), self.now()?).await?;
            }
            settled
        };
        if !dry_run {
            report.withdrawn = self.act(&settled).await?;
        }
        report.settled = settled;
        Ok(report)
    }

    /// Takes down each settled ask when every premise fell to a structured fact and closing is
    /// on; either way it gets a receipt (`withdrawn`, `already_closed`, `settled` with closing
    /// off, `may_be_stale` when a chat claim knocked a premise over). How many were taken down.
    async fn act(&self, settled: &[Settled]) -> Result<usize, PluginError> {
        if settled.is_empty() {
            return Ok(0);
        }
        let store = self.store()?;
        let close = store.close_stale_asks().await;
        let resolver = self.ctx()?.ask_resolver()?;
        let mut withdrawn = 0;
        for s in settled {
            let note = s.note();
            let outcome = if !s.structured {
                "may_be_stale"
            } else if !close {
                "settled"
            } else if resolver.withdraw_ask(s.task, note.clone()).await? {
                withdrawn += 1;
                self.inner.state.lock().await.end_ask(s.task);
                "withdrawn"
            } else {
                "already_closed"
            };
            store
                .add_receipt(&Receipt {
                    event_id: s.event_id.clone(),
                    task_id: s.task.get(),
                    outcome: outcome.to_owned(),
                    label: s.label.clone(),
                    note,
                    at_secs: self.now()?,
                })
                .await?;
        }
        Ok(withdrawn)
    }

    /// Runs `change` on the state under the lock, keeps the state, then acts on what settled.
    async fn change<F>(&self, change: F) -> Result<(), PluginError>
    where
        F: FnOnce(&mut Beliefs) -> Result<Vec<Settled>, crate::beliefs::BeliefError>,
    {
        let settled = {
            let mut state = self.inner.state.lock().await;
            let settled = change(&mut state).map_err(|e| PluginError::HookFailed(e.to_string()))?;
            self.store()?.save(&state.snapshot(), self.now()?).await?;
            settled
        };
        self.act(&settled).await.map(drop)
    }

    /// A task changed: an ask starts or stops waiting, a task closes or opens again.
    pub(crate) async fn on_task_event(
        &self,
        event: &TaskLifecycleEvent,
    ) -> Result<(), PluginError> {
        let task = event.task_id;
        let at = event.occurred_at.as_second();
        let r = Ref::new(RefKind::Task, task.get().to_string());
        match event.kind {
            TaskLifecycleKind::Asked => {
                let waiting = self.ctx()?.ask_resolver()?.waiting_asks().await?;
                let Some(ask) = waiting.iter().find(|a| a.task_id == task) else {
                    return Ok(());
                };
                let settled = {
                    let mut state = self.inner.state.lock().await;
                    let (_, settled) = self.watch(&mut state, ask).await?;
                    self.store()?.save(&state.snapshot(), self.now()?).await?;
                    settled
                };
                self.act(&settled).await.map(drop)
            }
            TaskLifecycleKind::Answered => {
                self.change(|state| {
                    state.end_ask(task);
                    Ok(Vec::new())
                })
                .await
            }
            TaskLifecycleKind::Done => {
                self.change(|state| {
                    state.end_ask(task);
                    state.observe(&r, "state", "done", at, Source::System, None)
                })
                .await
            }
            TaskLifecycleKind::StatusChanged => {
                let now = event.status;
                let was = event.previous_status;
                self.change(|state| {
                    if now != Some(Status::Waiting) {
                        state.end_ask(task);
                    }
                    let closed =
                        |s: Option<Status>| matches!(s, Some(Status::Done | Status::Canceled));
                    if closed(now) || closed(was) {
                        let word = now.map_or("open", words);
                        state.observe(&r, "state", word, at, Source::System, None)
                    } else {
                        Ok(Vec::new())
                    }
                })
                .await
            }
            TaskLifecycleKind::Created
            | TaskLifecycleKind::Updated
            | TaskLifecycleKind::PlanSet
            | TaskLifecycleKind::PlanStepUpdated => Ok(()),
        }
    }

    /// A program's or routine's event: pull requests merged or closed, releases out, builds
    /// uploaded. Signals from other people (messaging) are not structured facts.
    pub(crate) async fn on_signal_event(&self, event: &SignalEvent) -> Result<(), PluginError> {
        if !(event.source.starts_with("wake:") || event.source == "routine") {
            return Ok(());
        }
        let facts = crate::signals::facts(&event.kind, &event.summary);
        if facts.is_empty() {
            return Ok(());
        }
        let at = event.timestamp.as_second();
        self.change(|state| {
            let mut settled = Vec::new();
            for fact in &facts {
                settled.extend(match fact {
                    crate::signals::Fact::Pull(r, word) => {
                        state.observe(r, "state", word, at, Source::Tool, None)?
                    }
                    crate::signals::Fact::Released(r) => {
                        state.release_published(r, at, Source::Tool)?
                    }
                    crate::signals::Fact::Uploaded(r) => {
                        state.observe(r, "upload", "uploaded", at, Source::Tool, None)?
                    }
                });
            }
            Ok(settled)
        })
        .await
    }

    /// A turn settled: what the perceiver read from its message is grounded and believed.
    pub(crate) async fn after_turn(&self, event: &TurnCompletedEvent) -> Result<(), PluginError> {
        if matches!(event.outcome, TurnOutcome::Stopped | TurnOutcome::Failed) {
            return Ok(());
        }
        let Some(source) = self.inner.grounding.as_ref() else {
            return Ok(());
        };
        if !source.is_ready() {
            return Ok(());
        }
        let Some(packet) = source
            .wait_for(event.prompt_message_id, source.wait_budget())
            .await
        else {
            return Ok(());
        };
        self.change(|state| state.ground_chat(&packet).map(|(_, settled)| settled))
            .await
    }

    pub(crate) async fn receipts(&self, limit: u64) -> Result<Vec<Receipt>, PluginError> {
        self.store()?.receipts(limit).await
    }

    pub(crate) async fn close_stale_asks(&self) -> Result<bool, PluginError> {
        Ok(self.store()?.close_stale_asks().await)
    }

    pub(crate) async fn set_close_stale_asks(&self, on: bool) -> Result<(), PluginError> {
        self.store()?.set_close_stale_asks(on).await
    }

    /// The watched asks, and how many chat beliefs are held and believed.
    pub(crate) async fn summary(
        &self,
    ) -> Result<(Vec<(i64, String, Vec<String>)>, usize, usize), PluginError> {
        let now = self.now()?;
        let state = self.inner.state.lock().await;
        let asks = state
            .asks()
            .iter()
            .filter(|(_, a)| a.open)
            .map(|(task, a)| {
                let waits: Vec<String> = a
                    .refs
                    .iter()
                    .filter_map(|k| Ref::from_key(k))
                    .map(|r| r.label())
                    .collect();
                (*task, a.label.clone(), waits)
            })
            .collect();
        let (active, held) = state
            .chat_beliefs(now)
            .map_err(|e| PluginError::Internal(e.to_string()))?;
        Ok((asks, active.len(), held.len()))
    }
}
