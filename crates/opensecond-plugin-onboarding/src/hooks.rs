//! Microkernel lifecycle hooks: compact 2-line `BeforeTurnContextHook` (0 bytes once dismissed or
//! completed) and one-shot `OnTaskEventHook` for `how_tasks_work`.

use std::borrow::Cow;

use futures_util::future::BoxFuture;
use opensecond_api::ids::TaskId as ApiTaskId;
use opensecond_core::RoomId;
use opensecond_plugin_sdk::{
    BeforeTurnContextHook, ContextFrame, OnTaskEventHook, PluginError, TaskLifecycleEvent,
    TaskLifecycleKind, TurnContextInput,
};

use crate::ONBOARDING_PLUGIN_ID;
use crate::service::OnboardingService;

const ONBOARDING_FRAME_ID: &str = "onboarding-first-steps";
const ONBOARDING_FRAME_PRIORITY: u16 = 45;

#[derive(Clone, Debug)]
pub(crate) struct OnboardingHooks {
    service: OnboardingService,
}

impl OnboardingHooks {
    pub(crate) const fn new(service: OnboardingService) -> Self {
        Self { service }
    }
}

impl BeforeTurnContextHook for OnboardingHooks {
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>> {
        Box::pin(async move {
            if input.room != RoomId::MAIN {
                return Ok(Vec::new());
            }
            if !self.service.is_seeded().await? {
                return Ok(Vec::new());
            }
            let state = self.service.state().await?;
            if state.dismissed || state.completed {
                return Ok(Vec::new());
            }
            let next = state.next_step_id.map_or_else(
                || "all required steps settled".to_owned(),
                |id| format!("{} (`{}`)", id.title(), id.as_str()),
            );
            let content = format!(
                "Onboarding: {}/{} First Steps done; next: {next}.\n\
                 When the owner asks about setup, call show_onboarding_card(step_id) for the live card.",
                state.done_count, state.total_count
            );
            let estimated_tokens = u32::try_from(content.len().div_ceil(4)).unwrap_or(u32::MAX);
            Ok(vec![ContextFrame {
                id: ONBOARDING_FRAME_ID.to_owned(),
                source_plugin: Cow::Borrowed(ONBOARDING_PLUGIN_ID),
                priority: ONBOARDING_FRAME_PRIORITY,
                estimated_tokens: estimated_tokens.max(1),
                content,
                ttl_turns: 1,
            }])
        })
    }
}

impl OnTaskEventHook for OnboardingHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            if event.kind == TaskLifecycleKind::Created {
                self.service
                    .on_task_created(ApiTaskId::new(event.task_id.get()), event.title.clone())
                    .await?;
            } else {
                drop(self.service.notify_readiness_changed().await);
            }
            Ok(())
        })
    }
}
