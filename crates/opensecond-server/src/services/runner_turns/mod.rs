//! Running a room's turns on a pinned runner hut (ADR 0038).
//!
//! Instead of running the agent CLI on the server machine, [`RunnerAssistant`] opens or sends to
//! a `room` session on the chosen runner hut via [`RunnerApi`], streams `GET /sessions/{id}/live`
//! into the room's [`LiveSink`] and [`Activity`](crate::services::live_steps::Activity) (producing
//! masked, sanitized traces), enforces answer deduplication by runner turn id, recovers dropped
//! mid-turn streams upon reconnect, and stops sessions idle beyond [`IDLE`].

mod dispatch;
mod recovery;
mod stream;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, MessageStore, MessageTraceStore, SettingStore};

use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::ember_model::EmberModels;
use crate::services::live::LiveHub;
use crate::services::private::PrivatePaths;
use crate::services::room_target::RoomTargetService;
use crate::services::runner_api::{RunnerApi, RunnerError, Verb};
use crate::services::talk::{Assistant, AssistantError, LiveSink, Turn};

/// Room sessions on a hut close after this long without a turn (30 minutes).
pub const IDLE: Duration = Duration::from_mins(30);

/// What a room's kept hut session was last given: its account, effort and model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Applied {
    account: Option<String>,
    effort: Option<String>,
    model: Option<String>,
}

/// Dependencies for [`RunnerAssistant`].
#[derive(Clone, Debug)]
pub struct RunnerParts {
    /// Transport to configured and paired runners.
    pub api: Arc<dyn RunnerApi>,
    /// Room target resolver and flags (`serverOnce`, `handover`, `unattended`).
    pub targets: RoomTargetService,
    /// Model catalog & per-room selection.
    pub models: EmberModels,
    /// Scoped execution token registry issuing `/mcp/hut` bearer tokens.
    pub execution_tokens: ExecutionTokenRegistry,
    /// Uploads pushed into runner sessions.
    pub transfer: crate::services::transfer::TransferService,
    /// Persisted `agentSession:<room>` state.
    pub settings: SettingStore,
    /// Chat messages for posting mid-turn drops & reconnect recovery.
    pub messages: MessageStore,
    /// Persisted traces for recovered turns.
    pub traces: MessageTraceStore,
    /// Live hub for recovered turn cleanups.
    pub live: LiveHub,
    /// Private paths stripped from recovered step details.
    pub private: PrivatePaths,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
    /// Full URL of `/mcp/hut` as huts reach the server.
    pub mcp_url: String,
}

#[derive(Clone, Debug)]
struct ActiveSession {
    machine: String,
    session_id: String,
    used_at: Timestamp,
    dropped: Option<DroppedTurn>,
}

#[derive(Clone, Debug)]
struct DroppedTurn {
    session_id: String,
    turn_id: String,
    agent: opensecond_core::agents::AgentId,
}

/// Errors specific to hut turn execution.
#[derive(Debug, thiserror::Error)]
enum RunnerTurnError {
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Runner(#[from] RunnerError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("{0}")]
    Random(#[from] opensecond_core::RandomError),
}

/// Runs room turns on pinned runner huts.
pub struct RunnerAssistant {
    pub(super) parts: RunnerParts,
    pub(super) assistant: OnceLock<Weak<dyn Assistant>>,
    pub(super) nodes: OnceLock<crate::services::nodes::NodeService>,
    pub(super) compute: OnceLock<crate::services::compute::ComputeService>,
    pub(super) room_context: OnceLock<crate::services::room_context::RoomContextService>,
    pub(super) uploads: OnceLock<crate::services::uploads::UploadService>,
    active: Mutex<HashMap<RoomId, ActiveSession>>,
    pub(super) recovering: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for RunnerAssistant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunnerAssistant")
            .field("mcp_url", &self.parts.mcp_url)
            .finish_non_exhaustive()
    }
}

impl RunnerAssistant {
    /// Creates a new [`RunnerAssistant`].
    #[must_use]
    pub fn new(parts: RunnerParts) -> Self {
        Self {
            parts,
            assistant: OnceLock::new(),
            nodes: OnceLock::new(),
            compute: OnceLock::new(),
            room_context: OnceLock::new(),
            uploads: OnceLock::new(),
            active: Mutex::default(),
            recovering: tokio::sync::Mutex::new(()),
        }
    }

    /// Binds a weak reference to the top-level assistant (for reading default room prompts without
    /// creating a strong reference cycle).
    pub fn use_assistant(&self, assistant: Weak<dyn Assistant>) {
        drop(self.assistant.set(assistant));
    }

    /// Binds [`NodeService`](crate::services::nodes::NodeService) so target-change handovers carry
    /// the room's distilled node card alongside recent messages.
    pub fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        drop(self.nodes.set(nodes));
    }

    /// Binds [`ComputeService`](crate::services::compute::ComputeService) for Team Lead target
    /// and option resolution on pinned runner huts.
    pub fn use_compute(&self, compute: crate::services::compute::ComputeService) {
        drop(self.compute.set(compute));
    }

    /// Binds [`RoomContextService`](crate::services::room_context::RoomContextService) so
    /// runner-reported conversation context snapshots persist and broadcast live.
    pub fn use_room_context(&self, context: crate::services::room_context::RoomContextService) {
        drop(self.room_context.set(context));
    }

    /// Binds [`UploadService`](crate::services::uploads::UploadService) so recovered hut replies
    /// can auto-attach `Files:` lines.
    pub fn use_uploads(&self, uploads: crate::services::uploads::UploadService) {
        drop(self.uploads.set(uploads));
    }

    pub(super) async fn record_remote_context(
        &self,
        room: RoomId,
        usage: opensecond_api::room_context::RoomContextUsage,
    ) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service.record_remote(room, usage).await {
            tracing::warn!(%room, %error, "failed persisting hut room context usage");
        }
    }

    pub(super) async fn clear_room_context(&self, room: RoomId) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service.clear(room).await {
            tracing::warn!(%room, %error, "failed clearing stale hut room context");
        }
    }

    pub(super) async fn record_hut_turn_usage(
        &self,
        room: RoomId,
        session_id: &str,
        context: Option<&opensecond_api::room_context::RoomContextUsage>,
        fresh_session: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
        tool_outputs: &[u32],
    ) {
        let (Some(service), Some(ctx)) = (self.room_context.get(), context) else {
            return;
        };
        let cache_read_tokens = ctx.cache_read_tokens.unwrap_or(0);
        let cache_write_tokens = ctx.cache_write_tokens.unwrap_or(0);
        let input_tokens = ctx.input_tokens.unwrap_or_else(|| {
            ctx.used_tokens
                .saturating_sub(cache_read_tokens)
                .saturating_sub(cache_write_tokens)
        });
        if ctx.used_tokens == 0
            && input_tokens == 0
            && cache_read_tokens == 0
            && cache_write_tokens == 0
        {
            return;
        }
        let compacted =
            ctx.compacted_at.is_some() && ctx.compacted_at.as_ref() != prev_compacted_at;
        let turn = opensecond_core::room_context::TurnUsage {
            room,
            session_id: Some(session_id.to_owned()),
            at: self.parts.clock.now(),
            input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            cache_write_1h_tokens: 0,
            output_tokens: 0,
            api_calls: 1,
            context_tokens: ctx.used_tokens,
            model: ctx.model.clone(),
            compacted,
            fresh_session,
            tool_outputs: tool_outputs.to_vec(),
        };
        if let Err(error) = service.record_turn(turn).await {
            tracing::warn!(%room, %error, "failed keeping the hut turn's token counts");
        }
    }

    fn active(&self) -> MutexGuard<'_, HashMap<RoomId, ActiveSession>> {
        self.active.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Assistant for RunnerAssistant {
    fn respond(
        &self,
        turn: Turn,
        live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move { self.run_turn(turn, live).await.map_err(AssistantError::new) })
    }

    fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        Self::use_nodes(self, nodes);
    }

    fn use_room_context(&self, context: crate::services::room_context::RoomContextService) {
        Self::use_room_context(self, context);
    }

    fn close_idle(&self) {
        let now = self.parts.clock.now();
        let idle = jiff::SignedDuration::try_from(IDLE).unwrap_or_default();
        let stale: Vec<(RoomId, String, String)> = {
            let mut active = self.active();
            let rooms: Vec<RoomId> = active
                .iter()
                .filter(|(_, s)| s.dropped.is_none() && now.duration_since(s.used_at) >= idle)
                .map(|(r, _)| *r)
                .collect();
            rooms
                .into_iter()
                .filter_map(|r| active.remove(&r).map(|s| (r, s.machine, s.session_id)))
                .collect()
        };
        for (_, machine, session_id) in stale {
            let api = Arc::clone(&self.parts.api);
            tokio::spawn(async move {
                drop(
                    api.call(
                        &machine,
                        Verb::Post,
                        &format!("/sessions/{session_id}/stop"),
                        None,
                    )
                    .await,
                );
            });
        }
    }

    fn close_all(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let entries: Vec<(String, String)> = {
                let mut active = self.active();
                active
                    .drain()
                    .map(|(_, s)| (s.machine, s.session_id))
                    .collect()
            };
            for (machine, session_id) in entries {
                drop(
                    self.parts
                        .api
                        .call(
                            &machine,
                            Verb::Post,
                            &format!("/sessions/{session_id}/stop"),
                            None,
                        )
                        .await,
                );
            }
        })
    }
}
