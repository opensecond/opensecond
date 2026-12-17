//! Onboarding domain service: state evaluation, idempotent seeding, instant/guided turns,
//! first-task card attachment, `show_onboarding_card` rendering, and `onboarding_changed` events.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, RwLock};

use opensecond_api::chat::MessageBlock;
use opensecond_api::ids::TaskId as ApiTaskId;
use opensecond_api::onboarding::{
    ONBOARDING_CHANGED_EVENT, OnboardingChangedEvent, OnboardingOpenStepResponse,
    OnboardingSeedResponse, OnboardingStage, OnboardingStateResponse, OnboardingStepAction,
    OnboardingStepId, OnboardingStepStatus,
};
use opensecond_core::{Clock, RoomId};
use opensecond_plugin_sdk::{
    GuidedTurnRequest, KernelEventPublisher, OnboardingHost, PluginContext, PluginError,
    PluginHealth, WorkspaceReadinessReader, WorkspaceReadinessSnapshot, timestamp_to_api,
};
use tokio::sync::Mutex;

use crate::cards::{
    agents_intro_block, build_step_turn, connect_apps_block, first_steps_block,
    hosting_choices_block, how_tasks_work_block, initial_greeting_text, initial_suggested_replies,
    memory_intro_block, phone_pair_qr_block,
};
use crate::evaluate::evaluate;
use crate::store::{OnboardingStore, StepOverride, StoredOnboardingState};

/// Card selector accepted by `show_onboarding_card`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OnboardingCardKind {
    FirstSteps,
    Step(OnboardingStepId),
    HowTasksWork,
}

impl OnboardingCardKind {
    #[must_use]
    pub(crate) fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim();
        match normalized {
            "first_steps" => Some(Self::FirstSteps),
            "how_tasks_work" => Some(Self::HowTasksWork),
            other => OnboardingStepId::from_str_id(other).map(Self::Step),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StateFingerprint {
    stage: OnboardingStage,
    done_count: u32,
    required_done_count: u32,
    dismissed: bool,
    completed: bool,
    next_step_id: Option<OnboardingStepId>,
    statuses: BTreeMap<OnboardingStepId, OnboardingStepStatus>,
}

impl StateFingerprint {
    fn from_state(state: &OnboardingStateResponse) -> Self {
        let statuses = state.steps.iter().map(|s| (s.id, s.status)).collect();
        Self {
            stage: state.stage,
            done_count: state.done_count,
            required_done_count: state.required_done_count,
            dismissed: state.dismissed,
            completed: state.completed,
            next_step_id: state.next_step_id,
            statuses,
        }
    }

    fn changed_steps(&self, next: &Self) -> Vec<OnboardingStepId> {
        OnboardingStepId::ALL
            .into_iter()
            .filter(|id| self.statuses.get(id) != next.statuses.get(id))
            .collect()
    }
}

const SEED_UNKNOWN: u8 = 0;
const SEED_FALSE: u8 = 1;
const SEED_TRUE: u8 = 2;

#[derive(Debug)]
struct ServiceInner {
    store: OnboardingStore,
    readiness: Arc<dyn WorkspaceReadinessReader>,
    host: Arc<dyn OnboardingHost>,
    events: KernelEventPublisher,
    clock: Arc<dyn Clock>,
    write_lock: Mutex<()>,
    last_emitted: Mutex<Option<StateFingerprint>>,
    seeded_cache: AtomicU8,
}

/// Core onboarding service lazily bound during `OpenSecondPlugin::init` so HTTP route metadata
/// is available for static `OpenAPI` generation before runtime initialization.
#[derive(Clone, Debug, Default)]
pub(crate) struct OnboardingService {
    inner: Arc<RwLock<Option<Arc<ServiceInner>>>>,
}

impl OnboardingService {
    pub(crate) fn init(&self, ctx: &PluginContext) -> Result<(), PluginError> {
        let store = OnboardingStore::new(ctx.plugin_store()?.clone());
        let readiness = ctx.workspace_readiness_reader_arc()?;
        let host = ctx.onboarding_host_arc()?;
        let events = ctx.event_publisher()?.clone();
        let clock = ctx.clock_arc();
        let inner = Arc::new(ServiceInner {
            store,
            readiness,
            host,
            events,
            clock,
            write_lock: Mutex::new(()),
            last_emitted: Mutex::new(None),
            seeded_cache: AtomicU8::new(SEED_UNKNOWN),
        });
        *self
            .inner
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(inner);
        Ok(())
    }

    pub(crate) fn health(&self) -> PluginHealth {
        if self
            .inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
        {
            PluginHealth::healthy()
        } else {
            PluginHealth::degraded("onboarding plugin not initialized")
        }
    }

    fn require_inner(&self) -> Result<Arc<ServiceInner>, PluginError> {
        self.inner
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
            .ok_or_else(|| PluginError::Internal("onboarding plugin not initialized".to_owned()))
    }

    pub(crate) async fn is_seeded(&self) -> Result<bool, PluginError> {
        let inner = self.require_inner()?;
        match inner.seeded_cache.load(Ordering::Acquire) {
            SEED_FALSE => return Ok(false),
            SEED_TRUE => return Ok(true),
            _ => {}
        }
        let stored = inner.store.load().await?;
        let seeded = stored.first_chat_seeded_at.is_some();
        inner.seeded_cache.store(
            if seeded { SEED_TRUE } else { SEED_FALSE },
            Ordering::Release,
        );
        Ok(seeded)
    }

    pub(crate) async fn state(&self) -> Result<OnboardingStateResponse, PluginError> {
        let inner = self.require_inner()?;
        let (_snap, state) = inner.evaluate_and_sync_completion(false).await?;
        Ok(state)
    }

    pub(crate) async fn seed(&self) -> Result<OnboardingSeedResponse, PluginError> {
        let inner = self.require_inner()?;
        let _guard = inner.write_lock.lock().await;
        let snap = inner.readiness.snapshot().await?;
        let mut stored = inner.store.load().await?;
        let can_seed = stored.first_chat_seeded_at.is_none() && snap.main_room_message_count == 0;
        let mut state = inner.sync_completion(&snap, &mut stored).await?;

        if !can_seed {
            inner.record_baseline_if_empty(&state).await;
            return Ok(OnboardingSeedResponse {
                seeded: false,
                message: None,
                state,
            });
        }

        stored.first_chat_seeded_at = Some(timestamp_to_api(inner.clock.now()));
        inner.store.save(&stored, inner.clock.now()).await?;
        inner.seeded_cache.store(SEED_TRUE, Ordering::Release);
        state = evaluate(&snap, &stored);

        let block = first_steps_block(&state);
        let turn = inner
            .host
            .append_guided_turn(GuidedTurnRequest {
                room: RoomId::MAIN,
                user_text: None,
                assistant_text: initial_greeting_text(),
                blocks: vec![block],
                suggested_replies: initial_suggested_replies(),
            })
            .await?;

        inner.emit_if_changed(&state).await;
        Ok(OnboardingSeedResponse {
            seeded: true,
            message: Some(turn.assistant_message),
            state,
        })
    }

    pub(crate) async fn open_step(
        &self,
        step_id: OnboardingStepId,
    ) -> Result<OnboardingOpenStepResponse, PluginError> {
        let inner = self.require_inner()?;
        let snap = inner.readiness.snapshot().await?;
        let (_stored, state) = inner.load_synced_state(&snap).await?;
        let minted = if step_id == OnboardingStepId::PhoneApp {
            Some(
                inner
                    .host
                    .mint_pairing_link()
                    .await
                    .map_err(|err| err.to_string()),
            )
        } else {
            None
        };
        let built = build_step_turn(step_id, &snap, &state, minted);
        let turn = inner
            .host
            .append_guided_turn(GuidedTurnRequest {
                room: RoomId::MAIN,
                user_text: Some(built.user_text),
                assistant_text: built.assistant_text,
                blocks: built.blocks.clone(),
                suggested_replies: built.suggested_replies.clone(),
            })
            .await?;

        Ok(OnboardingOpenStepResponse {
            step_id,
            mode: built.mode,
            user_message: turn.user_message,
            assistant_message: turn.assistant_message,
            blocks: built.blocks,
            suggested_replies: built.suggested_replies,
            state,
        })
    }

    pub(crate) async fn apply_step_action(
        &self,
        step_id: OnboardingStepId,
        action: OnboardingStepAction,
    ) -> Result<OnboardingStateResponse, PluginError> {
        if action == OnboardingStepAction::Ack && !step_id.can_ack() {
            return Err(PluginError::ToolInvalid(format!(
                "step '{}' cannot be acknowledged directly; complete the live requirement or skip",
                step_id.as_str()
            )));
        }

        let inner = self.require_inner()?;
        let _guard = inner.write_lock.lock().await;
        let snap = inner.readiness.snapshot().await?;
        let mut stored = inner.store.load().await?;
        let before = evaluate(&snap, &stored);
        inner.record_baseline_if_empty(&before).await;

        match action {
            OnboardingStepAction::Ack => {
                stored.step_overrides.insert(step_id, StepOverride::Ack);
            }
            OnboardingStepAction::Skip => {
                stored.step_overrides.insert(step_id, StepOverride::Skip);
            }
            OnboardingStepAction::Reset => {
                stored.step_overrides.remove(&step_id);
            }
        }
        let next = inner.persist_and_evaluate(&snap, &mut stored).await?;
        inner.emit_if_changed(&next).await;
        Ok(next)
    }

    pub(crate) async fn dismiss(&self) -> Result<OnboardingStateResponse, PluginError> {
        let inner = self.require_inner()?;
        let _guard = inner.write_lock.lock().await;
        let snap = inner.readiness.snapshot().await?;
        let mut stored = inner.store.load().await?;
        let before = evaluate(&snap, &stored);
        inner.record_baseline_if_empty(&before).await;

        if stored.dismissed_at.is_none() {
            stored.dismissed_at = Some(timestamp_to_api(inner.clock.now()));
        }
        let next = inner.persist_and_evaluate(&snap, &mut stored).await?;
        inner.emit_if_changed(&next).await;
        Ok(next)
    }

    pub(crate) async fn notify_readiness_changed(
        &self,
    ) -> Result<OnboardingStateResponse, PluginError> {
        let inner = self.require_inner()?;
        let (_snap, state) = inner.evaluate_and_sync_completion(true).await?;
        Ok(state)
    }

    pub(crate) async fn on_task_created(
        &self,
        task_id: ApiTaskId,
        task_title: Option<String>,
    ) -> Result<(), PluginError> {
        let inner = self.require_inner()?;
        let should_attach_card = {
            let _guard = inner.write_lock.lock().await;
            let snap = inner.readiness.snapshot().await?;
            let mut stored = inner.store.load().await?;
            let is_seeded = stored.first_chat_seeded_at.is_some();
            inner.seeded_cache.store(
                if is_seeded { SEED_TRUE } else { SEED_FALSE },
                Ordering::Release,
            );
            let can_attach = is_seeded
                && stored.how_tasks_work_shown_at.is_none()
                && stored.dismissed_at.is_none()
                && snap.tasks_count <= 1;
            if can_attach {
                stored.how_tasks_work_shown_at = Some(timestamp_to_api(inner.clock.now()));
                let _ = inner.persist_and_evaluate(&snap, &mut stored).await?;
            }
            can_attach
        };

        if should_attach_card {
            let block = how_tasks_work_block(Some(task_id), task_title);
            let fallback = "Here is a quick guide to how tasks work in OpenSecond.".to_owned();
            if let Err(err) = inner
                .host
                .attach_block_or_post(RoomId::MAIN, fallback, block)
                .await
            {
                tracing::warn!(%err, "failed to attach onboarding how_tasks_work card");
            }
        }
        drop(inner.evaluate_and_sync_completion(true).await);
        Ok(())
    }

    pub(crate) async fn show_card(
        &self,
        room: RoomId,
        card: OnboardingCardKind,
    ) -> Result<MessageBlock, PluginError> {
        let inner = self.require_inner()?;
        let snap = inner.readiness.snapshot().await?;
        let (_stored, state) = inner.load_synced_state(&snap).await?;
        let block = inner.build_card_block(card, &snap, &state).await;
        let fallback = card_fallback_summary(card).to_owned();
        inner
            .host
            .attach_block_or_post(room, fallback, block.clone())
            .await?;
        Ok(block)
    }
}

impl ServiceInner {
    async fn build_card_block(
        &self,
        card: OnboardingCardKind,
        snap: &WorkspaceReadinessSnapshot,
        state: &OnboardingStateResponse,
    ) -> MessageBlock {
        match card {
            OnboardingCardKind::FirstSteps
            | OnboardingCardKind::Step(
                OnboardingStepId::ConnectAi | OnboardingStepId::Spaces | OnboardingStepId::Goals,
            ) => first_steps_block(state),
            OnboardingCardKind::HowTasksWork
            | OnboardingCardKind::Step(OnboardingStepId::FirstTask) => {
                how_tasks_work_block(None, None)
            }
            OnboardingCardKind::Step(OnboardingStepId::ConnectApps) => connect_apps_block(snap),
            OnboardingCardKind::Step(OnboardingStepId::MeetAgents) => {
                agents_intro_block(snap, step_is_done(state, OnboardingStepId::MeetAgents))
            }
            OnboardingCardKind::Step(OnboardingStepId::Memory) => {
                memory_intro_block(snap, step_is_done(state, OnboardingStepId::Memory))
            }
            OnboardingCardKind::Step(OnboardingStepId::HostingDevices) => {
                hosting_choices_block(snap)
            }
            OnboardingCardKind::Step(OnboardingStepId::PhoneApp) => {
                let minted = self
                    .host
                    .mint_pairing_link()
                    .await
                    .map_err(|err| err.to_string());
                phone_pair_qr_block(snap, minted)
            }
        }
    }

    async fn evaluate_and_sync_completion(
        &self,
        emit_on_change: bool,
    ) -> Result<(WorkspaceReadinessSnapshot, OnboardingStateResponse), PluginError> {
        let _guard = self.write_lock.lock().await;
        let snap = self.readiness.snapshot().await?;
        let (_stored, state) = self.load_synced_state(&snap).await?;
        if emit_on_change {
            self.emit_if_changed(&state).await;
        } else {
            self.record_baseline_if_empty(&state).await;
        }
        Ok((snap, state))
    }

    async fn load_synced_state(
        &self,
        snap: &WorkspaceReadinessSnapshot,
    ) -> Result<(StoredOnboardingState, OnboardingStateResponse), PluginError> {
        let mut stored = self.store.load().await?;
        let state = self.sync_completion(snap, &mut stored).await?;
        Ok((stored, state))
    }

    async fn sync_completion(
        &self,
        snap: &WorkspaceReadinessSnapshot,
        stored: &mut StoredOnboardingState,
    ) -> Result<OnboardingStateResponse, PluginError> {
        let evaluated = evaluate(snap, stored);
        if evaluated.completed && stored.completed_at.is_none() {
            stored.completed_at = Some(timestamp_to_api(self.clock.now()));
            self.store.save(stored, self.clock.now()).await?;
            return Ok(evaluate(snap, stored));
        }
        Ok(evaluated)
    }

    async fn persist_and_evaluate(
        &self,
        snap: &WorkspaceReadinessSnapshot,
        stored: &mut StoredOnboardingState,
    ) -> Result<OnboardingStateResponse, PluginError> {
        let preliminary = evaluate(snap, stored);
        if preliminary.completed && stored.completed_at.is_none() {
            stored.completed_at = Some(timestamp_to_api(self.clock.now()));
        }
        self.store.save(stored, self.clock.now()).await?;
        Ok(evaluate(snap, stored))
    }

    async fn record_baseline_if_empty(&self, state: &OnboardingStateResponse) {
        let mut guard = self.last_emitted.lock().await;
        if guard.is_none() {
            *guard = Some(StateFingerprint::from_state(state));
        }
    }

    async fn emit_if_changed(&self, state: &OnboardingStateResponse) {
        let next = StateFingerprint::from_state(state);
        let changed_steps = {
            let mut guard = self.last_emitted.lock().await;
            if let Some(prev) = guard.as_ref() {
                if *prev == next {
                    return;
                }
                let diff = prev.changed_steps(&next);
                *guard = Some(next);
                diff
            } else {
                *guard = Some(next);
                Vec::new()
            }
        };

        let event = OnboardingChangedEvent {
            stage: state.stage,
            done_count: state.done_count,
            total_count: state.total_count,
            required_done_count: state.required_done_count,
            required_total_count: state.required_total_count,
            next_step_id: state.next_step_id,
            dismissed: state.dismissed,
            completed: state.completed,
            changed_steps,
            emitted_at: timestamp_to_api(self.clock.now()),
        };
        if let Ok(payload) = serde_json::to_value(event)
            && let Err(err) = self.events.publish(ONBOARDING_CHANGED_EVENT, payload)
        {
            tracing::warn!(%err, "failed to publish onboarding_changed event");
        }
    }
}

fn step_is_done(state: &OnboardingStateResponse, id: OnboardingStepId) -> bool {
    state
        .steps
        .iter()
        .find(|s| s.id == id)
        .is_some_and(|s| s.status == OnboardingStepStatus::Done)
}

fn card_fallback_summary(card: OnboardingCardKind) -> &'static str {
    match card {
        OnboardingCardKind::FirstSteps
        | OnboardingCardKind::Step(
            OnboardingStepId::ConnectAi | OnboardingStepId::Spaces | OnboardingStepId::Goals,
        ) => "Here is your live First Steps checklist.",
        OnboardingCardKind::HowTasksWork
        | OnboardingCardKind::Step(OnboardingStepId::FirstTask) => {
            "Here is how tasks work in OpenSecond."
        }
        OnboardingCardKind::Step(OnboardingStepId::ConnectApps) => {
            "Here are the apps and MCP integrations you can connect."
        }
        OnboardingCardKind::Step(OnboardingStepId::MeetAgents) => {
            "Here is how specialized agents work in OpenSecond."
        }
        OnboardingCardKind::Step(OnboardingStepId::Memory) => {
            "Here is how OpenSecond memory keeps facts and rules."
        }
        OnboardingCardKind::Step(OnboardingStepId::HostingDevices) => {
            "Here are your current hosting modes and paired devices."
        }
        OnboardingCardKind::Step(OnboardingStepId::PhoneApp) => {
            "Here is your pairing code and link for OpenSecond Mobile."
        }
    }
}
