//! The [`Assistant`] that answers each room on its model ([`EmberModels`]): a Claude model on
//! the agent CLI, a Gemini one on the ACP agent. The choice is read at every turn, so a change
//! needs no restart.
//!
//! A room of a configured agent (or a disabled one) stays on the agent CLI, whose setup it is.
//! A turn the chosen model can't take before doing anything (it couldn't start, its sign-in
//! expired, its plan's limit was reached) is answered by the room's fallback (the default, or
//! the other provider), and the room is told once, with why, until that provider answers again;
//! one it fails after acting fails as any turn does.

use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;
use opensecond_core::room_target::ResolvedTarget;
use opensecond_db::DbError;

use super::{AcpAssistant, AcpError};
use crate::services::claude::{ClaudeAssistant, RoomChoice};
use crate::services::ember_model::{EmberModels, ModelChoice, Provider, TurnModelError};
use crate::services::room_target::RoomTargetService;
use crate::services::runner_turns::RunnerAssistant;
use crate::services::talk::{Assistant, AssistantError, LiveSink, Turn};

/// The assistant that answers each room on its model.
#[derive(Debug)]
pub struct EngineSwitch {
    cli: Arc<ClaudeAssistant>,
    acp: Option<Arc<AcpAssistant>>,
    models: EmberModels,
    runner_turns: OnceLock<(Arc<RunnerAssistant>, RoomTargetService)>,
    room_context: OnceLock<crate::services::room_context::RoomContextService>,
}

impl EngineSwitch {
    /// Answers on `cli`, or `acp` for a Gemini model, as `models` say for each room.
    #[must_use]
    pub const fn new(
        cli: Arc<ClaudeAssistant>,
        acp: Option<Arc<AcpAssistant>>,
        models: EmberModels,
    ) -> Self {
        Self {
            cli,
            acp,
            models,
            runner_turns: OnceLock::new(),
            room_context: OnceLock::new(),
        }
    }

    async fn answer(&self, turn: Turn, live: LiveSink) -> Result<Option<String>, AssistantError> {
        let room = turn.room;
        // Another Agent's lane in the room (ADR 0045) runs on the CLI engine, as that Agent:
        // the room's pinned machine and model pick are its own Agent's.
        if !matches!(
            turn.lane,
            opensecond_core::execution::ExecutionLaneKey::DirectDm { .. }
                | opensecond_core::execution::ExecutionLaneKey::BackgroundEvents { .. }
        ) {
            live.set_executed_target(crate::services::talk::ExecutedTarget::Local);
            return Assistant::respond(&*self.cli, turn, live).await;
        }
        // Keep background Event: turns on the local engine so they stay off a hut's interactive
        // session (which only persists one session per room in `kept.huts`).
        if matches!(
            turn.lane,
            opensecond_core::execution::ExecutionLaneKey::DirectDm { .. }
        ) && let Some((runner_turns, targets)) = self.runner_turns.get()
            && !targets.take_server_once(room)
            && matches!(
                targets
                    .resolve_for(room)
                    .await
                    .map_err(AssistantError::new)?,
                ResolvedTarget::Hut { .. }
            )
        {
            return Assistant::respond(runner_turns.as_ref(), turn, live).await;
        }
        live.set_executed_target(crate::services::talk::ExecutedTarget::Local);
        let turn_model = match self
            .models
            .of_turn(room, Some(turn.lane.agent()), turn.is_event)
            .await
        {
            Ok(model) => model,
            Err(TurnModelError::ProviderLocked(why)) => {
                return Err(AssistantError::new(AcpError::Refused {
                    method: "session/prompt",
                    message: why,
                }));
            }
            Err(TurnModelError::Database(err)) => return Err(AssistantError::new(err)),
        };
        let Some(turn_model) = turn_model else {
            return Assistant::respond(&*self.cli, turn, live).await;
        };
        let chosen = turn_model.choice;
        let strict_provider = turn_model.strict_provider;
        // A configured agent's room or lead runs on its own setup, on the agent CLI, whatever the
        // ember's model: nothing is down.
        if chosen.provider != Provider::Claude
            && (!turn.lane.agent().is_main()
                || turn.is_guest
                || self
                    .cli
                    .default_prompt(room)
                    .await
                    .map_err(AssistantError::new)?
                    .is_none())
        {
            return Assistant::respond(&*self.cli, turn, live).await;
        }
        // Claude with every account at its limit: another provider answers, if allowed and one can.
        if !strict_provider
            && chosen.provider == Provider::Claude
            && let Some(why) = self.models.why_down(Provider::Claude)
            && let Some(other) = self.fallback(room, &chosen, &why).await?
        {
            return self.on(other, turn, live).await;
        }
        if chosen.provider == Provider::Gemini {
            match self.on_acp(&turn, &live, &chosen).await? {
                Ok(reply) => return Ok(reply),
                Err(why) => {
                    self.models.mark_down(Provider::Gemini, why.clone());
                    if strict_provider {
                        if self.models.tell_down(Provider::Gemini, room) {
                            let label = self.models.label(&chosen);
                            let text = format!(
                                "{label} isn't available now: {why}. Provider lock prevented falling back to another AI provider."
                            );
                            self.models
                                .note(room, text)
                                .await
                                .map_err(AssistantError::new)?;
                        }
                        return Err(AssistantError::new(AcpError::Refused {
                            method: "session/prompt",
                            message: why,
                        }));
                    }
                    let other = self.fallback(room, &chosen, &why).await?;
                    let other = other.unwrap_or_else(|| ModelChoice {
                        provider: Provider::Claude,
                        model: self.cli.configured_model().unwrap_or_default().to_owned(),
                        account: None,
                    });
                    return self.on(other, turn, live).await;
                }
            }
        }
        self.on(chosen, turn, live).await
    }

    /// Answers `turn` on `choice` (Claude's agent CLI; a Gemini choice here is the fallback's
    /// and goes to the ACP agent, failing as any turn).
    async fn on(
        &self,
        choice: ModelChoice,
        turn: Turn,
        live: LiveSink,
    ) -> Result<Option<String>, AssistantError> {
        if choice.provider == Provider::Gemini {
            return match self.on_acp(&turn, &live, &choice).await? {
                Ok(reply) => Ok(reply),
                Err(why) => Err(AssistantError::new(AcpError::Refused {
                    method: "session/prompt",
                    message: why,
                })),
            };
        }
        let model = Some(choice.model).filter(|model| !model.is_empty());
        let account = choice.account;
        self.cli
            .choose_for_lane(turn.lane.clone(), RoomChoice { model, account });
        Assistant::respond(&*self.cli, turn, live).await
    }

    /// The ACP agent's answer to `turn` on `choice`: `Ok(Err(why))` when it couldn't take the
    /// turn before doing anything (or the room isn't the default agent's), so another answers.
    async fn on_acp(
        &self,
        turn: &Turn,
        live: &LiveSink,
        choice: &ModelChoice,
    ) -> Result<Result<Option<String>, String>, AssistantError> {
        let Some(acp) = &self.acp else {
            return Ok(Err("Gemini isn't set up on this server".to_owned()));
        };
        if !turn.lane.agent().is_main() || turn.is_guest {
            return Ok(Err("this room's agent runs on its own setup".to_owned()));
        }
        // The static prefix (ADR 0045): the same for every room and every turn, so a card,
        // rule, profile or room change never restarts the session.
        let Some(prefix) = self
            .cli
            .default_prefix(turn.room)
            .await
            .map_err(AssistantError::new)?
        else {
            return Ok(Err("this room's agent runs on its own setup".to_owned()));
        };
        let envelope = self.cli.envelope();
        match acp
            .respond(turn, live, &prefix, &envelope, Some(&choice.model))
            .await
        {
            Ok(reply) => {
                self.models.mark_up(Provider::Gemini);
                Ok(Ok(reply))
            }
            Err(failed) if !failed.acted => {
                tracing::warn!(room = %turn.room, error = %failed.error, "the ACP agent didn't take the turn");
                Ok(Err(why(&failed.error)))
            }
            Err(failed) => Err(AssistantError::new(failed)),
        }
    }

    /// The model that answers in `room` in place of `chosen`, which can't (`why`); the room is
    /// told, once an outage.
    async fn fallback(
        &self,
        room: RoomId,
        chosen: &ModelChoice,
        why: &str,
    ) -> Result<Option<ModelChoice>, AssistantError> {
        let other = self
            .models
            .fallback_for(chosen)
            .await
            .map_err(AssistantError::new)?;
        if self.models.tell_down(chosen.provider, room) {
            let label = self.models.label(chosen);
            let text = match &other {
                Some(other) => format!(
                    "{label} isn't available now: {why}. {} answers here meanwhile; to keep this \
                     room on it, choose it from the model in the room's header.",
                    self.models.label(other)
                ),
                None => format!("{label} isn't available now: {why}."),
            };
            self.models
                .note(room, text)
                .await
                .map_err(AssistantError::new)?;
        }
        Ok(other)
    }
}

/// Why the ACP agent couldn't take a turn, in one plain line.
fn why(error: &AcpError) -> String {
    match error {
        AcpError::Spawn(_) => "it couldn't start on this server".to_owned(),
        AcpError::Ended => "it stopped answering".to_owned(),
        AcpError::Database(_) => "its session couldn't be kept".to_owned(),
        AcpError::Model(refusal) if refusal.is_auth() => "its sign-in expired".to_owned(),
        AcpError::Model(refusal) => refusal.to_string(),
        AcpError::Refused { message, .. } => {
            let lower = message.to_lowercase();
            if [
                "log in",
                "logged in",
                "sign in",
                "signed in",
                "auth",
                "credential",
                "token",
            ]
            .iter()
            .any(|word| lower.contains(word))
            {
                "its sign-in expired".to_owned()
            } else if ["quota", "limit", "exhausted", "429", "capacity"]
                .iter()
                .any(|word| lower.contains(word))
            {
                "its plan's limit was reached".to_owned()
            } else {
                let short: String = message.chars().take(80).collect();
                format!("it refused the turn ({short})")
            }
        }
    }
}

impl Assistant for EngineSwitch {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(self.answer(turn, live))
    }

    fn test_limit(&self, room: RoomId) {
        self.cli.test_limit(room);
    }

    fn close_all(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            if let Some((runner_turns, _)) = self.runner_turns.get() {
                Assistant::close_all(runner_turns.as_ref()).await;
            }
            if let Some(acp) = &self.acp {
                acp.close_all().await;
            }
            Assistant::close_all(&*self.cli).await;
        })
    }

    fn close_idle(&self) {
        if let Some((runner_turns, _)) = self.runner_turns.get() {
            Assistant::close_idle(runner_turns.as_ref());
        }
        if let Some(acp) = &self.acp {
            acp.close_idle();
        }
        Assistant::close_idle(&*self.cli);
    }

    fn can_think(&self) -> BoxFuture<'_, bool> {
        Box::pin(async move {
            let gemini = self.acp.is_some()
                && matches!(
                    self.models.default().await,
                    Ok(Some(ModelChoice {
                        provider: Provider::Gemini,
                        ..
                    }))
                );
            gemini || Assistant::can_think(&*self.cli).await
        })
    }

    fn accounts(&self) -> Vec<(String, Option<opensecond_core::failover::Limit>)> {
        Assistant::accounts(&*self.cli)
    }

    fn remove_account(&self, id: &str) -> bool {
        Assistant::remove_account(&*self.cli, id)
    }

    fn open_room_accounts(&self) -> Vec<(RoomId, String)> {
        Assistant::open_room_accounts(&*self.cli)
    }

    fn use_pools(&self, pools: crate::services::pools::PoolService) {
        self.cli.use_pools(pools);
    }

    fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        self.cli.use_compute(compute);
    }

    fn reset_room_session(&self, room: RoomId) {
        self.cli.reset_room_session(room);
        if let Some(acp) = &self.acp {
            acp.reset_room_session(room);
        }
    }

    fn reset_agent_lane_session(&self, room: RoomId, agent: &opensecond_core::agents::AgentId) {
        self.cli.reset_agent_lane_session(room, agent);
        if let Some(acp) = &self.acp {
            acp.reset_agent_lane_session(room, agent);
        }
    }

    fn use_runner_turns(&self, runner_turns: Arc<RunnerAssistant>, targets: RoomTargetService) {
        if let Some(ctx) = self.room_context.get() {
            runner_turns.use_room_context(ctx.clone());
        }
        drop(self.runner_turns.set((runner_turns, targets)));
    }

    fn room_prompt(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
        Box::pin(self.cli.inline_prompt(room))
    }

    fn room_prompt_for<'a>(
        &'a self,
        room: RoomId,
        agent: &'a opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        Box::pin(self.cli.inline_prompt_for(room, agent, is_guest))
    }

    fn room_prompt_fingerprint<'a>(
        &'a self,
        _room: RoomId,
        agent: &'a opensecond_core::agents::AgentId,
        is_guest: bool,
    ) -> BoxFuture<'a, Result<Option<String>, DbError>> {
        Box::pin(self.cli.prompt_fingerprint_for(agent, is_guest))
    }

    fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        self.cli.use_nodes(nodes.clone());
        if let Some(acp) = &self.acp {
            acp.use_nodes(nodes);
        }
    }

    fn use_room_context(&self, context: crate::services::room_context::RoomContextService) {
        drop(self.room_context.set(context.clone()));
        self.cli.use_room_context(context.clone());
        if let Some(acp) = &self.acp {
            acp.use_room_context(context.clone());
        }
        if let Some((runner_turns, _)) = self.runner_turns.get() {
            runner_turns.use_room_context(context);
        }
    }

    fn use_activity(&self, activity: crate::services::activity::ActivityLog) {
        self.cli.use_activity(activity);
    }

    fn background_tasks(&self) -> Vec<opensecond_api::background::BackgroundTask> {
        self.cli.background_tasks()
    }
}
