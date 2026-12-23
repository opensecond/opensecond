//! Running a room's turns on a pinned runner hut (ADR 0038).
//!
//! Instead of running the agent CLI on the server machine, [`HutAssistant`] opens or sends to
//! a `room` session on the chosen runner hut via [`RunnerApi`], streams `GET /sessions/{id}/live`
//! into the room's [`LiveSink`] and [`Activity`] (producing masked, sanitized traces), enforces
//! answer deduplication by runner turn id, recovers dropped mid-turn streams upon reconnect, and
//! stops sessions idle beyond [`IDLE`].

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};
use std::time::Duration;

use futures_util::StreamExt as _;
use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_api::mcp::SERVER_NAME;
use opensecond_api::runners::{McpEntry, Permission, SendToSession, SessionKind};
use opensecond_api::wire::mcp::{SESSION_HEADER, SESSION_HEADER_VALUE, TOKEN_HEADER_VALUE};
use opensecond_core::compute::DriverKind as ComputeDriverKind;
use opensecond_core::message::{Author, HistoryQuery, Message, NewMessage};
use opensecond_core::providers::models;
use opensecond_core::room_target::{ResolvedTarget, dropped_mid_turn_line, handover_prompt};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, MessageStore, MessageTraceStore, PrefStore, SettingStore};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::convert::room_to_api;
use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::claude::{KeptSession, kept_key};
use crate::services::ember_model::{EmberModels, Provider};
use crate::services::live::LiveHub;
use crate::services::live_steps::{Activity, RecordedTrace};
use crate::services::private::PrivatePaths;
use crate::services::room_target::RoomTargetService;
use crate::services::runner_api::{RunnerApi, RunnerError, Verb, by};
use crate::services::runners::SessionId;
use crate::services::talk::{Assistant, AssistantError, LiveSink, NO_REPLY, Turn};
use crate::services::traces::{apply_step_json, from_transcript_steps};

/// Room sessions on a hut close after this long without a turn (30 minutes).
pub const IDLE: Duration = Duration::from_mins(30);

/// What a room's kept hut session was last given: its account, effort and model.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Applied {
    account: Option<String>,
    effort: Option<String>,
    model: Option<String>,
}

/// Dependencies for [`HutAssistant`].
#[derive(Clone, Debug)]
pub struct HutParts {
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
enum HutError {
    #[error("{0}")]
    Msg(String),
    #[error(transparent)]
    Runner(#[from] RunnerError),
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("{0}")]
    Random(#[from] opensecond_core::RandomError),
}

/// Input for one task worker turn running on a pinned runner hut via `kind: "room"` + `/mcp/hut`.
#[derive(Clone, Debug)]
pub(crate) struct HutWorkerTurn {
    /// Task thread room id (used for `/mcp/hut` token, live hub updates, and MCP context).
    pub room: RoomId,
    /// Backing task id bound to this hut worker lease.
    pub task_id: opensecond_core::task::TaskId,
    /// Verified Agent principal executing this hut worker turn.
    pub actor_agent_id: opensecond_core::agents::AgentId,
    /// Authoritative DB fence token bound to this hut worker turn.
    pub fence_token: u64,
    /// Runner machine hosting the turn.
    pub machine: String,
    /// Working directory on the runner machine.
    pub cwd: String,
    /// Whether to create/use a worktree on the hut.
    pub worktree: bool,
    /// Prompt or follow-up message for the worker.
    pub prompt: String,
    /// Worker system prompt.
    pub system: Option<String>,
    /// Inherited or task-specific model id.
    pub model: Option<String>,
    /// Resolved Claude account id when running on a Claude model (none for Auto or ACP).
    pub account: Option<String>,
    /// Existing runner session id when resuming.
    pub existing_session: Option<String>,
    /// Cancellation token to interrupt the worker cleanly.
    pub stop: CancellationToken,
}

/// Output produced by [`HutAssistant::run_worker_turn`].
#[derive(Clone, Debug)]
pub(crate) struct HutWorkerResult {
    /// Runner session id assigned by the runner.
    pub session_id: String,
    /// Final assistant answer text.
    pub answer: String,
    /// Recorded masked tool/thinking trace for the turn, if any.
    pub trace: Option<RecordedTrace>,
    /// `true` when interrupted/cancelled before normal completion.
    pub cancelled: bool,
}

/// Runs room turns on pinned runner huts.
pub struct HutAssistant {
    parts: HutParts,
    assistant: OnceLock<Weak<dyn Assistant>>,
    nodes: OnceLock<crate::services::nodes::NodeService>,
    prefs: OnceLock<PrefStore>,
    compute: OnceLock<crate::services::compute::ComputeService>,
    room_context: OnceLock<crate::services::room_context::RoomContextService>,
    uploads: OnceLock<crate::services::uploads::UploadService>,
    active: Mutex<HashMap<RoomId, ActiveSession>>,
    recovering: tokio::sync::Mutex<()>,
}

impl std::fmt::Debug for HutAssistant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HutAssistant")
            .field("mcp_url", &self.parts.mcp_url)
            .finish_non_exhaustive()
    }
}

impl HutAssistant {
    /// Creates a new [`HutAssistant`].
    #[must_use]
    pub fn new(parts: HutParts) -> Self {
        Self {
            parts,
            assistant: OnceLock::new(),
            nodes: OnceLock::new(),
            prefs: OnceLock::new(),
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

    /// Binds [`PrefStore`] for reading room mode policies when dispatching hut turns.
    pub fn use_prefs(&self, prefs: PrefStore) {
        drop(self.prefs.set(prefs));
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

    async fn record_remote_context(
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

    async fn clear_room_context(&self, room: RoomId) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service.clear(room).await {
            tracing::warn!(%room, %error, "failed clearing stale hut room context");
        }
    }

    async fn record_hut_turn_usage(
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

    /// Checks any rooms that dropped mid-stream when `machine` disconnected and posts completed
    /// answers that were not yet delivered.
    pub async fn recover_dropped(&self, machine: &str) {
        let _guard = self.recovering.lock().await;
        let pending: Vec<(RoomId, DroppedTurn)> = {
            let mut active = self.active();
            let rooms: Vec<RoomId> = active
                .iter()
                .filter(|(_, s)| s.machine == machine && s.dropped.is_some())
                .map(|(r, _)| *r)
                .collect();
            rooms
                .into_iter()
                .filter_map(|r| {
                    let entry = active.get_mut(&r)?;
                    let drop_info = entry.dropped.take()?;
                    Some((r, drop_info))
                })
                .collect()
        };
        for (room, dropped) in pending {
            if let Err(error) = self
                .recover_one(
                    room,
                    machine,
                    &dropped.session_id,
                    &dropped.turn_id,
                    &dropped.agent,
                )
                .await
            {
                tracing::warn!(%room, %machine, session = %dropped.session_id, %error, "failed to recover dropped hut turn");
            }
        }
    }

    async fn recover_context(
        &self,
        room: RoomId,
        state: &Value,
    ) -> Option<opensecond_api::room_context::RoomContextUsage> {
        let ctx_val = state.get("context")?;
        let ctx = serde_json::from_value::<opensecond_api::room_context::RoomContextUsage>(
            ctx_val.clone(),
        )
        .ok()?;
        self.record_remote_context(room, ctx.clone()).await;
        Some(ctx)
    }

    async fn recover_one(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        agent_id: &opensecond_core::agents::AgentId,
    ) -> Result<(), HutError> {
        let state = self
            .parts
            .api
            .call(machine, Verb::Get, &format!("/sessions/{session_id}"), None)
            .await?;
        let recovered_ctx = self.recover_context(room, &state).await;
        let Some(turn_obj) = state
            .get("turns")
            .and_then(Value::as_array)
            .and_then(|turns| {
                turns
                    .iter()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(turn_id))
            })
        else {
            return Ok(());
        };
        let outcome = turn_obj
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if outcome.is_empty() {
            // Still running on the hut; put dropped marker back so the next reconnect checks again.
            if let Some(entry) = self.active().get_mut(&room) {
                entry.dropped = Some(DroppedTurn {
                    session_id: session_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    agent: agent_id.clone(),
                });
            }
            return Ok(());
        }
        if outcome != "completed" {
            return Ok(());
        }
        let mut kept = self
            .parts
            .settings
            .get(&kept_key(room))
            .await?
            .unwrap_or_default();
        if kept.last_turn.as_deref() == Some(turn_id) {
            return Ok(());
        }
        self.record_hut_turn_usage(room, session_id, recovered_ctx.as_ref(), false, None, &[])
            .await;
        let answer = turn_obj
            .get("last")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        if answer.trim().is_empty() || answer.trim() == NO_REPLY {
            kept.last_turn = Some(turn_id.to_owned());
            self.parts.settings.set(&kept_key(room), &kept).await?;
            return Ok(());
        }

        let trace = self.recover_trace(room, machine, session_id, turn_id).await;
        let (answer, attached) = if let Some(uploads) = self.uploads.get() {
            crate::services::reply_files::attach_reply_files(
                uploads,
                Some(&self.parts.transfer),
                crate::services::reply_files::FileSource::Hut {
                    machine,
                    session: Some(session_id),
                },
                answer,
                Vec::new(),
            )
            .await
        } else {
            (answer, Vec::new())
        };
        let file_ids: Vec<opensecond_core::FileId> = attached.iter().map(|f| f.file.id).collect();
        // Do not overwrite live state for recovered answers.
        self.parts.live.set(room, None);

        kept.last_turn = Some(turn_id.to_owned());
        self.parts.settings.set(&kept_key(room), &kept).await?;
        let msg = self
            .parts
            .messages
            .append_attributed_with_files(
                NewMessage {
                    room,
                    author: Author::Assistant,
                    text: answer,
                    reply_to: None,
                },
                &file_ids,
                Some(agent_id),
                1,
                None,
                self.parts.clock.now(),
            )
            .await?;
        if let Some(trace) = trace {
            crate::services::traces::keep(&self.parts.traces, msg.id, trace).await?;
        }
        Ok(())
    }

    async fn recover_trace(
        &self,
        _room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Option<RecordedTrace> {
        let transcript = self
            .parts
            .api
            .call(
                machine,
                Verb::Get,
                &format!("/sessions/{session_id}/transcript?limit=400"),
                None,
            )
            .await
            .ok()?;
        let events = transcript.get("events").and_then(Value::as_array)?;
        from_transcript_steps(events, turn_id, session_id, &self.parts.private)
    }

    #[expect(
        clippy::too_many_lines,
        reason = "coordinates hut session lookup, execution token binding, prompt dispatch, and recovery"
    )]
    async fn run_turn(&self, turn: Turn, live: LiveSink) -> Result<Option<String>, HutError> {
        let room = turn.room;
        let ResolvedTarget::Hut {
            pinned, hut_label, ..
        } = self.parts.targets.resolve_for(room).await?
        else {
            return Err(HutError::Msg("room is not targeting a hut".to_owned()));
        };
        let machine = pinned.machine;
        let mut kept: KeptSession = self
            .parts
            .settings
            .get(&kept_key(room))
            .await?
            .unwrap_or_default();
        if turn.fresh_session {
            self.active().remove(&room);
            if kept.huts.remove(&machine).is_some() {
                self.parts.settings.set(&kept_key(room), &kept).await?;
            }
            self.clear_room_context(room).await;
        }
        let existing_id = kept.huts.get(&machine).cloned();
        let prev_compacted_at = if let Some(service) = self.room_context.get() {
            service
                .get(room)
                .await
                .ok()
                .flatten()
                .and_then(|c| c.compacted_at)
        } else {
            None
        };
        let permission = self.turn_permission(&machine, turn.from_owner).await?;
        let identity = ExecutionTokenRegistry::chat_identity(
            turn.lane.agent().clone(),
            opensecond_core::SpaceId::PERSONAL,
            room,
            None,
            1,
            turn.lane.clone(),
        );
        let token = self.parts.execution_tokens.issue_or_reuse_chat(
            identity,
            opensecond_core::execution::EndpointKind::Hut,
            None,
            Some(machine.clone()),
        )?;
        let prompt = self
            .build_turn_prompt(room, &turn, existing_id.is_some())
            .await?;
        let by_str = if turn.from_owner {
            by::PERSON
        } else {
            by::ASSISTANT
        };

        let (session_id, turn_id, applied, started_fresh) = self
            .dispatch_turn(
                room,
                Some(turn.lane.agent()),
                turn.is_event,
                &machine,
                &pinned.cwd,
                pinned.worktree,
                existing_id.as_deref(),
                Applied {
                    account: kept.account.clone(),
                    effort: kept.effort.clone(),
                    model: kept.model.clone(),
                },
                &prompt,
                by_str,
                &turn.files,
                token.as_str(),
                permission,
            )
            .await?;

        kept.machine = Some(machine.clone());
        kept.account = applied.account;
        kept.effort = applied.effort;
        kept.model = applied.model;
        kept.huts.insert(machine.clone(), session_id.clone());
        live.set_executed_target(crate::services::talk::ExecutedTarget::Hut {
            machine: machine.clone(),
            session: Some(session_id.clone()),
        });
        self.parts.settings.set(&kept_key(room), &kept).await?;
        self.active().insert(
            room,
            ActiveSession {
                machine: machine.clone(),
                session_id: session_id.clone(),
                used_at: self.parts.clock.now(),
                dropped: None,
            },
        );

        let stream_result = self
            .follow_live(
                &turn,
                &live,
                &machine,
                &hut_label,
                &session_id,
                &turn_id,
                started_fresh,
                prev_compacted_at.as_ref(),
            )
            .await;
        self.finish_turn_stream(room, kept, turn_id, stream_result)
            .await
    }

    async fn turn_permission(
        &self,
        machine: &str,
        from_owner: bool,
    ) -> Result<Option<Permission>, HutError> {
        if from_owner {
            Ok(Some(Permission::Ask))
        } else if self.parts.targets.unattended_allowed(machine).await? {
            Ok(None)
        } else {
            Ok(Some(Permission::DontAsk))
        }
    }

    async fn build_turn_prompt(
        &self,
        room: RoomId,
        turn: &Turn,
        has_existing: bool,
    ) -> Result<String, HutError> {
        if !self.parts.targets.take_handover(room) || has_existing {
            return Ok(turn.prompt.clone());
        }
        let card_block = if let Some(nodes) = self.nodes.get() {
            match nodes.card(room).await {
                Ok(resp) => resp
                    .card
                    .map(|c| format!("Node card:\n{}", c.summary.trim())),
                Err(error) => {
                    tracing::warn!(%room, %error, "node card could not be read for handover");
                    None
                }
            }
        } else {
            None
        };
        let mut recent: Vec<(String, String)> = self
            .parts
            .messages
            .page(room, HistoryQuery::default())
            .await?
            .into_iter()
            .filter(|m| m.id != turn.said.id)
            .rev()
            .take(opensecond_core::tree::MAX_RECENT_MESSAGES)
            .map(speaker_line)
            .collect();
        recent.reverse();
        let history_block = handover_prompt(&recent);
        let prefix = match (card_block, history_block.is_empty()) {
            (Some(card), false) => format!("{card}\n\n{history_block}"),
            (Some(card), true) => card,
            (None, false) => history_block,
            (None, true) => String::new(),
        };
        if prefix.is_empty() {
            Ok(turn.prompt.clone())
        } else {
            Ok(format!("{prefix}\n\n{}", turn.prompt))
        }
    }

    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "dispatches to an existing or new runner room session, its account and effort \
                  brought up to date first"
    )]
    async fn dispatch_turn(
        &self,
        room: RoomId,
        agent: Option<&opensecond_core::agents::AgentId>,
        is_event: bool,
        machine: &str,
        cwd: &str,
        worktree: bool,
        existing_id: Option<&str>,
        previous: Applied,
        prompt: &str,
        by_str: &str,
        files: &[crate::services::uploads::Attachment],
        token: &str,
        permission: Option<Permission>,
    ) -> Result<(String, String, Applied, bool), HutError> {
        let (model, effort, account) = if let Some(compute) = self.compute.get() {
            match compute
                .resolve_chat(crate::services::compute::roles::ChatAsk {
                    room,
                    agent,
                    event: is_event,
                })
                .await
            {
                Ok(Some(resolved)) => {
                    let target = resolved.decision.selected;
                    let is_acp = target.driver == ComputeDriverKind::Acp;
                    let effort = (!is_acp)
                        .then(|| resolved.options.get(models::REASONING).cloned())
                        .flatten();
                    let account = (!is_acp).then_some(target.instance_id);
                    (Some(target.model), effort, account)
                }
                Err(crate::services::compute::ComputeError::Routing(err))
                    if compute
                        .agent_strict_provider(room, agent)
                        .await
                        .unwrap_or(false) =>
                {
                    return Err(HutError::Msg(err.to_string()));
                }
                Ok(None) | Err(_) => {
                    let choice = self.parts.models.of(room).await?.map(|(c, _)| c);
                    let model = choice.as_ref().map(|c| c.model.clone());
                    let is_claude = choice
                        .as_ref()
                        .is_none_or(|c| c.provider == Provider::Claude);
                    let account = if is_claude {
                        choice.and_then(|c| c.account)
                    } else {
                        None
                    };
                    (model, None, account)
                }
            }
        } else {
            let choice = self.parts.models.of(room).await?.map(|(c, _)| c);
            let model = choice.as_ref().map(|c| c.model.clone());
            let is_claude = choice
                .as_ref()
                .is_none_or(|c| c.provider == Provider::Claude);
            let account = if is_claude {
                choice.and_then(|c| c.account)
            } else {
                None
            };
            (model, None, account)
        };
        let _ = &self.prefs;
        let Some(id) = existing_id else {
            let system = self.room_system_prompt(room).await?;
            let (sid, tid) = self
                .open_and_send(
                    room,
                    machine,
                    cwd,
                    worktree,
                    prompt,
                    by_str,
                    files,
                    (model.as_deref(), effort.as_deref()),
                    account.as_deref(),
                    system.as_deref(),
                    token,
                    None,
                    permission,
                )
                .await?;
            return Ok((
                sid,
                tid,
                Applied {
                    account,
                    effort,
                    model,
                },
                true,
            ));
        };
        // A new pick (another model, or the ACP agent in place of Claude) moves the session the
        // room keeps: the runner switches its engine, and its next turn starts there.
        let mut applied_model = previous.model.clone();
        if let Some(target_model) = model.as_deref()
            && previous.model.as_deref() != Some(target_model)
        {
            match self
                .parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{id}/settings"),
                    Some(json!({ "model": target_model })),
                )
                .await
            {
                Ok(_) => applied_model = Some(target_model.to_owned()),
                Err(err) => tracing::warn!(
                    %machine,
                    session = %id,
                    model = %target_model,
                    %err,
                    "failed updating hut session model before turn"
                ),
            }
        }
        if let Some(target_account) = account.as_deref()
            && previous.account.as_deref() != Some(target_account)
            && let Err(err) = self
                .parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{id}/settings"),
                    Some(json!({ "account": target_account })),
                )
                .await
        {
            tracing::warn!(
                %machine,
                session = %id,
                account = %target_account,
                %err,
                "failed updating hut session account before turn"
            );
        }
        if let Some(target_effort) = effort.as_deref()
            && previous.effort.as_deref() != Some(target_effort)
            && let Err(err) = self
                .parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{id}/settings"),
                    Some(json!({ "effort": target_effort })),
                )
                .await
        {
            tracing::warn!(
                %machine,
                session = %id,
                effort = %target_effort,
                %err,
                "failed updating hut session effort before turn"
            );
        }
        match self
            .send_existing(
                machine,
                id,
                prompt,
                by_str,
                files,
                token,
                permission.clone(),
            )
            .await
        {
            Ok(tid) => Ok((
                id.to_owned(),
                tid,
                Applied {
                    account,
                    effort,
                    model: applied_model,
                },
                false,
            )),
            Err(RunnerError::Refused(_)) => {
                self.clear_room_context(room).await;
                let system = self.room_system_prompt(room).await?;
                let (sid, tid) = self
                    .open_and_send(
                        room,
                        machine,
                        cwd,
                        worktree,
                        prompt,
                        by_str,
                        files,
                        (model.as_deref(), effort.as_deref()),
                        account.as_deref(),
                        system.as_deref(),
                        token,
                        None,
                        permission,
                    )
                    .await?;
                Ok((
                    sid,
                    tid,
                    Applied {
                        account,
                        effort,
                        model,
                    },
                    true,
                ))
            }
            Err(err) => Err(err.into()),
        }
    }

    async fn finish_turn_stream(
        &self,
        room: RoomId,
        kept: KeptSession,
        turn_id: String,
        stream_result: Result<Option<String>, HutError>,
    ) -> Result<Option<String>, HutError> {
        match stream_result {
            Ok(Some(text)) => {
                if let Some(entry) = self.active().get_mut(&room) {
                    entry.used_at = self.parts.clock.now();
                    entry.dropped = None;
                }
                let mut latest_kept = self
                    .parts
                    .settings
                    .get(&kept_key(room))
                    .await?
                    .unwrap_or(kept);
                if latest_kept.last_turn.as_deref() == Some(&turn_id) {
                    return Ok(None);
                }
                latest_kept.last_turn = Some(turn_id);
                self.parts
                    .settings
                    .set(&kept_key(room), &latest_kept)
                    .await?;
                Ok(Some(text))
            }
            Ok(None) => {
                if let Some(entry) = self.active().get_mut(&room) {
                    entry.used_at = self.parts.clock.now();
                }
                Ok(None)
            }
            Err(err) => Err(err),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "sending a turn passes room context, files, token, and permission together"
    )]
    async fn send_existing(
        &self,
        machine: &str,
        session_id: &str,
        prompt: &str,
        by_who: &str,
        files: &[crate::services::uploads::Attachment],
        token: &str,
        permission: Option<Permission>,
    ) -> Result<String, RunnerError> {
        if !files.is_empty()
            && let Ok(sid) = SessionId::parse(session_id)
        {
            for att in files {
                if let Err(error) = self
                    .parts
                    .transfer
                    .push(machine, &sid, &att.path.to_string_lossy(), by_who)
                    .await
                {
                    tracing::warn!(%machine, session = %session_id, %error, "failed pushing attachment to hut session");
                }
            }
        }
        let payload = SendToSession {
            text: Some(prompt.to_owned()),
            files: Vec::new(),
            token: Some(token.to_owned()),
            permission,
        };
        let mut body = serde_json::to_value(&payload)
            .map_err(|e| RunnerError::Local(format!("serialize send body: {e}")))?;
        if let Some(obj) = body.as_object_mut() {
            obj.insert("prompt".to_owned(), Value::String(prompt.to_owned()));
            obj.insert("by".to_owned(), Value::String(by_who.to_owned()));
        }
        let resp = self
            .parts
            .api
            .call(
                machine,
                Verb::Post,
                &format!("/sessions/{session_id}/send"),
                Some(body),
            )
            .await?;
        resp.get("turn")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| RunnerError::Refused("runner did not return a turn id".to_owned()))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "opening a room session maps NewSession fields cleanly"
    )]
    async fn open_and_send(
        &self,
        room: RoomId,
        machine: &str,
        cwd: &str,
        worktree: bool,
        prompt: &str,
        by_who: &str,
        files: &[crate::services::uploads::Attachment],
        (model, effort): (Option<&str>, Option<&str>),
        account: Option<&str>,
        system: Option<&str>,
        token: &str,
        resume: Option<&str>,
        permission: Option<Permission>,
    ) -> Result<(String, String), HutError> {
        let mut headers = BTreeMap::new();
        headers.insert("Authorization".to_owned(), TOKEN_HEADER_VALUE.to_owned());
        headers.insert(SESSION_HEADER.to_owned(), SESSION_HEADER_VALUE.to_owned());
        let mcp = BTreeMap::from([(
            SERVER_NAME.to_owned(),
            McpEntry {
                kind: Some("http".to_owned()),
                url: self.parts.mcp_url.clone(),
                headers,
            },
        )]);
        let open_prompt = if files.is_empty() { prompt } else { "" };
        let mut obj = serde_json::Map::new();
        obj.insert(
            "kind".to_owned(),
            Value::String(SessionKind::Room.to_string()),
        );
        obj.insert("room".to_owned(), json!(room_to_api(room).get()));
        obj.insert("cwd".to_owned(), Value::String(cwd.to_owned()));
        if worktree {
            obj.insert("worktree".to_owned(), Value::Bool(true));
        }
        if !open_prompt.is_empty() {
            obj.insert("text".to_owned(), Value::String(open_prompt.to_owned()));
            obj.insert("prompt".to_owned(), Value::String(open_prompt.to_owned()));
            obj.insert("by".to_owned(), Value::String(by_who.to_owned()));
        }
        if let Some(m) = model {
            obj.insert("model".to_owned(), Value::String(m.to_owned()));
        }
        if let Some(e) = effort {
            obj.insert("effort".to_owned(), Value::String(e.to_owned()));
        }
        if let Some(a) = account.filter(|a| !a.trim().is_empty()) {
            obj.insert("account".to_owned(), Value::String(a.to_owned()));
        }
        if let Some(s) = system.filter(|s| !s.trim().is_empty()) {
            obj.insert("system".to_owned(), Value::String(s.to_owned()));
        }
        obj.insert(
            "mcp".to_owned(),
            serde_json::to_value(mcp).unwrap_or(Value::Null),
        );
        obj.insert("token".to_owned(), Value::String(token.to_owned()));
        if let Some(r) = resume {
            obj.insert("resume".to_owned(), Value::String(r.to_owned()));
        }
        if let Some(p) = &permission {
            obj.insert("permission".to_owned(), Value::String(p.to_string()));
        }

        let resp = self
            .parts
            .api
            .call(machine, Verb::Post, "/sessions", Some(Value::Object(obj)))
            .await?;
        let session_id = resp
            .get("id")
            .and_then(Value::as_str)
            .or_else(|| resp.pointer("/session/id").and_then(Value::as_str))
            .map(str::to_owned)
            .ok_or_else(|| HutError::Msg("runner did not return a session id".to_owned()))?;
        if let Some(tid) = resp.get("turn").and_then(Value::as_str)
            && !tid.is_empty()
            && files.is_empty()
        {
            return Ok((session_id, tid.to_owned()));
        }
        let tid = self
            .send_existing(
                machine,
                &session_id,
                prompt,
                by_who,
                files,
                token,
                permission,
            )
            .await?;
        Ok((session_id, tid))
    }

    async fn interrupt_remote(&self, machine: &str, session_id: &str) {
        drop(
            self.parts
                .api
                .call(
                    machine,
                    Verb::Post,
                    &format!("/sessions/{session_id}/interrupt"),
                    None,
                )
                .await,
        );
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "follows one hut turn's live SSE stream with session, compaction, and fresh state"
    )]
    async fn follow_live(
        &self,
        turn: &Turn,
        live: &LiveSink,
        machine: &str,
        hut_label: &str,
        session_id: &str,
        turn_id: &str,
        started_fresh: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
    ) -> Result<Option<String>, HutError> {
        let mut stream = match self
            .parts
            .api
            .stream(machine, &format!("/sessions/{session_id}/live?after=0"))
            .await
        {
            Ok(s) => s,
            Err(err) => {
                let agent = turn.lane.agent().clone();
                self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                    .await;
                tracing::warn!(%machine, session = %session_id, %err, "hut live stream failed to open mid-turn");
                return Ok(None);
            }
        };

        let mut activity = Activity::new(live.clone()).suppress_no_reply(turn.suppress_no_reply());
        activity.set_session(session_id);
        let mut buf: Vec<u8> = Vec::new();
        let mut delta_text = String::new();
        let mut last_text = String::new();
        let mut end_outcome: Option<String> = None;
        let mut interrupted = false;
        let mut last_context: Option<opensecond_api::room_context::RoomContextUsage> = None;
        let mut tool_outputs: Vec<u32> = Vec::new();

        loop {
            let chunk = tokio::select! {
                biased;
                () = turn.interrupt.cancelled(), if !interrupted => {
                    interrupted = true;
                    self.interrupt_remote(machine, session_id).await;
                    continue;
                }
                () = turn.stopping.cancelled(), if !interrupted => {
                    interrupted = true;
                    self.interrupt_remote(machine, session_id).await;
                    continue;
                }
                next = stream.next() => next,
            };

            let Some(item) = chunk else {
                break;
            };
            let Ok(bytes) = item else {
                let agent = turn.lane.agent().clone();
                self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                    .await;
                return Ok(None);
            };
            buf.extend_from_slice(&bytes);
            let mut context_updates = Vec::new();
            drain_sse_buf_with_tools(
                &mut buf,
                turn_id,
                &mut activity,
                &mut delta_text,
                &mut last_text,
                &mut end_outcome,
                &mut context_updates,
                &mut tool_outputs,
            );
            for ctx in context_updates {
                last_context = Some(ctx.clone());
                self.record_remote_context(turn.room, ctx).await;
            }
            if end_outcome.is_some() {
                break;
            }
        }

        if interrupted {
            return Ok(None);
        }

        let Some(outcome) = end_outcome else {
            let agent = turn.lane.agent().clone();
            self.record_drop(turn.room, machine, hut_label, session_id, turn_id, agent)
                .await;
            return Ok(None);
        };

        if outcome == "interrupted" || outcome == "cancelled" {
            return Ok(None);
        }

        let answer = self
            .finish_live_answer_with_usage(
                turn.room,
                machine,
                session_id,
                turn_id,
                last_text,
                delta_text,
                &outcome,
                last_context,
                started_fresh,
                prev_compacted_at,
                &tool_outputs,
            )
            .await?;
        activity.finish();
        Ok(Some(answer))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "reconciles live SSE tail with GET /sessions/{id} final state and context"
    )]
    async fn finish_live_answer(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        answer: String,
        delta_text: String,
        outcome: &str,
    ) -> Result<String, HutError> {
        self.finish_live_answer_with_usage(
            room,
            machine,
            session_id,
            turn_id,
            answer,
            delta_text,
            outcome,
            None,
            false,
            None,
            &[],
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "reconciles live SSE tail with GET /sessions/{id} final state, context, and turn usage"
    )]
    async fn finish_live_answer_with_usage(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
        mut answer: String,
        delta_text: String,
        outcome: &str,
        mut last_context: Option<opensecond_api::room_context::RoomContextUsage>,
        started_fresh: bool,
        prev_compacted_at: Option<&opensecond_api::time::Timestamp>,
        tool_outputs: &[u32],
    ) -> Result<String, HutError> {
        if let Ok(state) = self
            .parts
            .api
            .call(machine, Verb::Get, &format!("/sessions/{session_id}"), None)
            .await
        {
            if let Some(ctx_val) = state.get("context")
                && let Ok(ctx) = serde_json::from_value::<
                    opensecond_api::room_context::RoomContextUsage,
                >(ctx_val.clone())
            {
                last_context = Some(ctx.clone());
                self.record_remote_context(room, ctx).await;
            }
            if let Some(last) = state
                .get("turns")
                .and_then(Value::as_array)
                .and_then(|turns| {
                    turns
                        .iter()
                        .find(|t| t.get("id").and_then(Value::as_str) == Some(turn_id))
                })
                .and_then(|t| t.get("last"))
                .and_then(Value::as_str)
                && !last.is_empty()
            {
                answer = last.to_owned();
            }
        }
        if answer.trim().is_empty() && !delta_text.trim().is_empty() {
            answer = delta_text;
        }
        if outcome == "failed" && answer.trim().is_empty() {
            return Err(HutError::Msg("the hut session turn failed".to_owned()));
        }
        self.record_hut_turn_usage(
            room,
            session_id,
            last_context.as_ref(),
            started_fresh,
            prev_compacted_at,
            tool_outputs,
        )
        .await;
        Ok(answer)
    }

    async fn record_drop(
        &self,
        room: RoomId,
        machine: &str,
        hut_label: &str,
        session_id: &str,
        turn_id: &str,
        agent: opensecond_core::agents::AgentId,
    ) {
        {
            let mut active = self.active();
            if let Some(entry) = active.get_mut(&room) {
                entry.dropped = Some(DroppedTurn {
                    session_id: session_id.to_owned(),
                    turn_id: turn_id.to_owned(),
                    agent,
                });
            }
        }
        let line = dropped_mid_turn_line(hut_label);
        if let Err(error) = self
            .parts
            .messages
            .append(
                NewMessage {
                    room,
                    author: Author::Event,
                    text: line,
                    reply_to: None,
                },
                self.parts.clock.now(),
            )
            .await
        {
            tracing::warn!(%room, %machine, %error, "could not note mid-turn hut drop");
        }
    }

    async fn room_system_prompt(&self, room: RoomId) -> Result<Option<String>, DbError> {
        let Some(weak) = self.assistant.get() else {
            return Ok(None);
        };
        let Some(assistant) = weak.upgrade() else {
            return Ok(None);
        };
        assistant.room_prompt(room).await
    }

    /// Runs a task worker turn on a pinned runner hut using `kind: "room"` and `/mcp/hut`,
    /// streaming live steps into `req.room`'s [`LiveSink`] and honoring `req.stop`.
    ///
    /// # Errors
    ///
    /// Returns a readable refusal/error message if the turn cannot start or fails on the hut.
    pub(crate) async fn run_worker_turn(
        &self,
        req: HutWorkerTurn,
    ) -> Result<HutWorkerResult, String> {
        let permission = self
            .turn_permission(&req.machine, false)
            .await
            .map_err(|e| e.to_string())?;
        let identity = opensecond_core::execution::ExecutionIdentity {
            actor_agent_id: req.actor_agent_id.clone(),
            space_id: opensecond_core::SpaceId::PERSONAL,
            scope_id: req.room,
            thread_id: Some(req.room),
            run_id: None,
            session_id: req.existing_session.clone(),
            runtime_kind: opensecond_core::execution::RuntimeKind::GuardedWorker,
            policy: opensecond_core::execution::ExecutionPolicy::Guarded,
            lane: opensecond_core::execution::ExecutionLaneKey::ThreadWork {
                thread_id: req.room,
                agent_id: req.actor_agent_id.clone(),
            },
            fence_token: req.fence_token,
            delegation: None,
        };
        let token = self
            .parts
            .execution_tokens
            .issue_or_reuse_chat(
                identity,
                opensecond_core::execution::EndpointKind::Hut,
                Some(req.task_id),
                Some(req.machine.clone()),
            )
            .map_err(|e| e.to_string())?;
        let (session_id, turn_id) = match req.existing_session.as_deref() {
            Some(id) => {
                match self
                    .send_existing(
                        &req.machine,
                        id,
                        &req.prompt,
                        by::ASSISTANT,
                        &[],
                        token.as_str(),
                        permission.clone(),
                    )
                    .await
                {
                    Ok(tid) => (id.to_owned(), tid),
                    Err(RunnerError::Refused(_)) => self
                        .open_and_send(
                            req.room,
                            &req.machine,
                            &req.cwd,
                            req.worktree,
                            &req.prompt,
                            by::ASSISTANT,
                            &[],
                            (req.model.as_deref(), None),
                            req.account.as_deref(),
                            req.system.as_deref(),
                            token.as_str(),
                            None,
                            permission,
                        )
                        .await
                        .map_err(|e| e.to_string())?,
                    Err(error) => return Err(error.to_string()),
                }
            }
            None => self
                .open_and_send(
                    req.room,
                    &req.machine,
                    &req.cwd,
                    req.worktree,
                    &req.prompt,
                    by::ASSISTANT,
                    &[],
                    (req.model.as_deref(), None),
                    req.account.as_deref(),
                    req.system.as_deref(),
                    token.as_str(),
                    None,
                    permission,
                )
                .await
                .map_err(|e| e.to_string())?,
        };
        self.active().insert(
            req.room,
            ActiveSession {
                machine: req.machine.clone(),
                session_id: session_id.clone(),
                used_at: self.parts.clock.now(),
                dropped: None,
            },
        );
        self.follow_worker_live(&req, &session_id, &turn_id).await
    }

    async fn follow_worker_live(
        &self,
        req: &HutWorkerTurn,
        session_id: &str,
        turn_id: &str,
    ) -> Result<HutWorkerResult, String> {
        let sink = LiveSink::new(self.parts.live.clone(), req.room)
            .with_private(self.parts.private.clone());
        let mut activity = Activity::new(sink.clone());
        activity.set_session(session_id);
        let Ok(mut stream) = self
            .parts
            .api
            .stream(
                &req.machine,
                &format!("/sessions/{session_id}/live?after=0"),
            )
            .await
        else {
            self.parts.live.set(req.room, None);
            return self
                .recover_worker_turn(req.room, &req.machine, session_id, turn_id)
                .await;
        };

        let mut live = LiveFollowState::default();
        let mut interrupted = false;

        loop {
            let chunk = tokio::select! {
                biased;
                () = req.stop.cancelled(), if !interrupted => {
                    interrupted = true;
                    drop(
                        self.parts
                            .api
                            .call(&req.machine, Verb::Post, &format!("/sessions/{session_id}/interrupt"), None)
                            .await,
                    );
                    break;
                }
                next = stream.next() => next,
            };
            let Some(item) = chunk else {
                break;
            };
            let Ok(bytes) = item else {
                self.parts.live.set(req.room, None);
                return self
                    .recover_worker_turn(req.room, &req.machine, session_id, turn_id)
                    .await;
            };
            if self
                .process_live_chunk(req.room, &mut live, turn_id, &mut activity, &bytes)
                .await
            {
                break;
            }
        }

        if interrupted
            || matches!(
                live.end_outcome.as_deref(),
                Some("interrupted" | "cancelled")
            )
        {
            activity.finish();
            self.parts.live.set(req.room, None);
            return Ok(HutWorkerResult {
                session_id: session_id.to_owned(),
                answer: String::new(),
                trace: sink.take_trace(),
                cancelled: true,
            });
        }

        let Some(outcome) = live.end_outcome else {
            self.parts.live.set(req.room, None);
            return self
                .recover_worker_turn(req.room, &req.machine, session_id, turn_id)
                .await;
        };

        let answer = self
            .finish_live_answer(
                req.room,
                &req.machine,
                session_id,
                turn_id,
                live.last_text,
                live.delta_text,
                &outcome,
            )
            .await
            .map_err(|e| e.to_string())?;
        activity.finish();
        self.parts.live.set(req.room, None);
        Ok(HutWorkerResult {
            session_id: session_id.to_owned(),
            answer,
            trace: sink.take_trace(),
            cancelled: false,
        })
    }

    async fn process_live_chunk(
        &self,
        room: RoomId,
        state: &mut LiveFollowState,
        turn_id: &str,
        activity: &mut Activity,
        bytes: &[u8],
    ) -> bool {
        state.buf.extend_from_slice(bytes);
        let mut context_updates = Vec::new();
        drain_sse_buf(
            &mut state.buf,
            turn_id,
            activity,
            &mut state.delta_text,
            &mut state.last_text,
            &mut state.end_outcome,
            &mut context_updates,
        );
        for ctx in context_updates {
            self.record_remote_context(room, ctx).await;
        }
        state.end_outcome.is_some()
    }

    async fn recover_worker_turn(
        &self,
        room: RoomId,
        machine: &str,
        session_id: &str,
        turn_id: &str,
    ) -> Result<HutWorkerResult, String> {
        let state = self
            .parts
            .api
            .call(machine, Verb::Get, &format!("/sessions/{session_id}"), None)
            .await
            .map_err(|e| e.to_string())?;
        if let Some(ctx_val) = state.get("context")
            && let Ok(ctx) = serde_json::from_value::<opensecond_api::room_context::RoomContextUsage>(
                ctx_val.clone(),
            )
        {
            self.record_remote_context(room, ctx).await;
        }
        let Some(turn_obj) = state
            .get("turns")
            .and_then(Value::as_array)
            .and_then(|turns| {
                turns
                    .iter()
                    .find(|t| t.get("id").and_then(Value::as_str) == Some(turn_id))
            })
        else {
            return Err("hut worker turn dropped before reporting status".to_owned());
        };
        let outcome = turn_obj
            .get("outcome")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if outcome == "interrupted" || outcome == "cancelled" {
            return Ok(HutWorkerResult {
                session_id: session_id.to_owned(),
                answer: String::new(),
                trace: None,
                cancelled: true,
            });
        }
        if outcome != "completed" {
            return Err(format!("hut worker turn ended with outcome {outcome}"));
        }
        let answer = turn_obj
            .get("last")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let trace = self
            .recover_trace(RoomId::MAIN, machine, session_id, turn_id)
            .await;
        Ok(HutWorkerResult {
            session_id: session_id.to_owned(),
            answer,
            trace,
            cancelled: false,
        })
    }
}

impl Assistant for HutAssistant {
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

#[derive(Default)]
struct LiveFollowState {
    buf: Vec<u8>,
    delta_text: String,
    last_text: String,
    end_outcome: Option<String>,
}

fn drain_sse_buf(
    buf: &mut Vec<u8>,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
) {
    let mut ignored = Vec::new();
    drain_sse_buf_with_tools(
        buf,
        turn_id,
        activity,
        delta_text,
        last_text,
        end_outcome,
        context_updates,
        &mut ignored,
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "drains SSE frames into activity, reply buffers, context updates, and tool sizes"
)]
fn drain_sse_buf_with_tools(
    buf: &mut Vec<u8>,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
    tool_outputs: &mut Vec<u32>,
) {
    while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
        let line_bytes: Vec<u8> = buf.drain(..=pos).collect();
        let sse_line = String::from_utf8_lossy(&line_bytes);
        let Some(data) = sse_line.trim().strip_prefix("data:") else {
            continue;
        };
        let Ok(event) = serde_json::from_str::<Value>(data.trim()) else {
            continue;
        };
        apply_live_event(
            event_ref(&event),
            turn_id,
            activity,
            delta_text,
            last_text,
            end_outcome,
            context_updates,
            tool_outputs,
        );
        if end_outcome.is_some() {
            break;
        }
    }
}

const fn event_ref(v: &Value) -> &Value {
    v
}

#[expect(
    clippy::too_many_arguments,
    reason = "applies one SSE event onto activity, context updates, and tool output token sizes"
)]
fn apply_live_event(
    event: &Value,
    turn_id: &str,
    activity: &mut Activity,
    delta_text: &mut String,
    last_text: &mut String,
    end_outcome: &mut Option<String>,
    context_updates: &mut Vec<opensecond_api::room_context::RoomContextUsage>,
    tool_outputs: &mut Vec<u32>,
) {
    match event.get("type").and_then(Value::as_str) {
        Some("step") => {
            if let Some(step) = event.get("step") {
                if step
                    .get("turn")
                    .and_then(Value::as_str)
                    .is_none_or(|t| t == turn_id)
                    && step
                        .get("parent")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    && step.get("kind").and_then(Value::as_str) == Some("result")
                {
                    let chars = step
                        .get("text")
                        .and_then(Value::as_str)
                        .map_or(0, |t| t.chars().count());
                    tool_outputs.push(u32::try_from(chars.div_ceil(4).max(1)).unwrap_or(u32::MAX));
                }
                apply_step_json(step, turn_id, activity, last_text, end_outcome);
            }
        }
        Some("context") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if let Some(ctx_val) = event.get("context")
                && let Ok(ctx) = serde_json::from_value::<
                    opensecond_api::room_context::RoomContextUsage,
                >(ctx_val.clone())
            {
                context_updates.push(ctx);
            }
        }
        Some("delta") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if event.get("start").and_then(Value::as_bool) == Some(true) {
                delta_text.clear();
                activity.text_start();
            }
            if let Some(t) = event.get("text").and_then(Value::as_str)
                && !t.is_empty()
            {
                delta_text.push_str(t);
                activity.text_delta(t);
            }
        }
        Some("think") => {
            if let Some(ev_turn) = event.get("turn").and_then(Value::as_str)
                && ev_turn != turn_id
            {
                return;
            }
            if event.get("start").and_then(Value::as_bool) == Some(true) {
                activity.think_start();
            }
            let text = event
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !text.is_empty() {
                activity.think_delta(text);
            }
        }
        _ => {}
    }
}

fn speaker_line(msg: Message) -> (String, String) {
    let speaker = match msg.author {
        Author::User => "Owner",
        Author::Assistant => "Assistant",
        Author::Event => "Event",
    };
    (speaker.to_owned(), msg.text)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use axum::body::Bytes;
    use futures_util::stream;
    use opensecond_api::room_target::{PinnedTarget, RoomTarget, RoomTargetChange};
    use opensecond_core::agents::AgentId;
    use opensecond_core::{OsRandom, RandomSource};
    use opensecond_db::Database;
    use tokio_util::sync::CancellationToken;

    use super::*;
    use crate::services::activity::ActivityLog;
    use crate::services::coding_app::NoCodingApp;
    use crate::services::ember_model::{Catalog, CatalogModel, Provider};
    use crate::services::machines::MachineService;
    use crate::services::room_target::RoomTargetParts;
    use crate::services::runner_links::RunnerLinks;
    use crate::services::runners::{RunnerParts, RunnerService};
    use crate::services::tasks::{ArtifactFiles, NoWorkers, TaskParts, TaskService, Thumbnailer};
    use crate::services::threads::ThreadService;
    use crate::services::transfer::{Roots, TransferParts, TransferService};

    #[derive(Debug)]
    struct MutableClock(Mutex<Timestamp>);
    impl Clock for MutableClock {
        fn now(&self) -> Timestamp {
            *self.0.lock().unwrap()
        }
    }

    #[derive(Debug)]
    struct NoThumbs;
    impl Thumbnailer for NoThumbs {
        fn make<'a>(
            &'a self,
            _: &'a Path,
            _: &'a Path,
            _: bool,
        ) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Err("none".to_owned()) })
        }
    }

    #[derive(Debug)]
    struct FakeHutRunner {
        calls: Mutex<Vec<(String, String, Option<Value>)>>,
        drop_stream: AtomicBool,
        refuse_next_send: AtomicBool,
        turn_seq: AtomicUsize,
        last_answer: Mutex<String>,
        files: Mutex<BTreeMap<String, Vec<u8>>>,
    }

    impl FakeHutRunner {
        fn new(drop_stream: bool) -> Self {
            Self {
                calls: Mutex::default(),
                drop_stream: AtomicBool::new(drop_stream),
                refuse_next_send: AtomicBool::new(false),
                turn_seq: AtomicUsize::new(0),
                last_answer: Mutex::new("All fixed on workstation!".to_owned()),
                files: Mutex::default(),
            }
        }

        fn set_last_answer(&self, text: &str) {
            *self.last_answer.lock().unwrap() = text.to_owned();
        }

        fn add_file(&self, path: &str, bytes: &[u8]) {
            self.files
                .lock()
                .unwrap()
                .insert(path.to_owned(), bytes.to_vec());
        }
    }

    impl RunnerApi for FakeHutRunner {
        fn machines(&self) -> Vec<String> {
            vec!["workstation".to_owned()]
        }
        fn place(&self, _machine: &str) -> String {
            "workstation".to_owned()
        }
        fn address(&self, _machine: &str) -> Option<String> {
            Some("http://127.0.0.1:9999".to_owned())
        }
        fn tokens(&self) -> BoxFuture<'_, BTreeMap<String, String>> {
            Box::pin(async { BTreeMap::new() })
        }
        fn call<'a>(
            &'a self,
            _machine: &'a str,
            verb: Verb,
            path: &'a str,
            body: Option<Value>,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            let method = match verb {
                Verb::Get => "GET",
                Verb::Post => "POST",
                Verb::Put => "PUT",
                Verb::Delete => "DELETE",
            }
            .to_owned();
            let path = path.to_owned();
            self.calls
                .lock()
                .unwrap()
                .push((method.clone(), path.clone(), body.clone()));
            Box::pin(async move {
                match (method.as_str(), path.as_str()) {
                    ("GET", "/accounts") => Ok(json!({
                        "accounts": [{ "id": "a1", "name": "Primary", "enabled": true, "loggedIn": true }],
                        "engines": [{ "kind": "claude", "available": true }]
                    })),
                    ("POST", "/sessions") => {
                        let n = self.turn_seq.fetch_add(1, Ordering::Relaxed) + 1;
                        Ok(json!({ "id": "sess-demo-1", "turn": format!("sess-demo-1:{n}") }))
                    }
                    ("POST", "/sessions/sess-demo-1/send") => {
                        if self.refuse_next_send.swap(false, Ordering::Relaxed) {
                            return Err(RunnerError::Refused("session expired".to_owned()));
                        }
                        let n = self.turn_seq.fetch_add(1, Ordering::Relaxed) + 1;
                        Ok(
                            json!({ "ok": true, "turn": format!("sess-demo-1:{n}"), "queued": false }),
                        )
                    }
                    ("GET", "/sessions/sess-demo-1") => Ok(json!({
                        "id": "sess-demo-1",
                        "turns": [{
                            "id": "sess-demo-1:1",
                            "outcome": "completed",
                            "last": self.last_answer.lock().unwrap().clone(),
                        }]
                    })),
                    ("GET", p) if p.starts_with("/files?") => {
                        let wanted = p
                            .split_once('?')
                            .and_then(|(_, q)| {
                                form_urlencoded::parse(q.as_bytes())
                                    .find(|(k, _)| k == "path")
                                    .map(|(_, v)| v.into_owned())
                            })
                            .unwrap_or_default();
                        if let Some(bytes) = self.files.lock().unwrap().get(&wanted) {
                            Ok(json!({
                                "path": wanted,
                                "size": bytes.len(),
                                "mtime": "2026-02-01T00:00:00Z",
                            }))
                        } else {
                            Err(RunnerError::Refused("no such file".to_owned()))
                        }
                    }
                    ("GET", p) if p.starts_with("/sessions/sess-demo-1/transcript") => Ok(json!({
                        "events": [
                            { "seq": 1, "turn": "sess-demo-1:1", "kind": "tool", "id": "c-1", "name": "Read", "input": { "file_path": "src/lib.rs" } },
                            { "seq": 2, "turn": "sess-demo-1:1", "kind": "result", "id": "c-1", "error": false, "text": "ok" },
                            { "seq": 3, "turn": "sess-demo-1:1", "kind": "text", "text": "All fixed on workstation!" },
                            { "seq": 4, "turn": "sess-demo-1:1", "kind": "end", "outcome": "completed" }
                        ]
                    })),
                    _ => Ok(json!({ "ok": true })),
                }
            })
        }
        fn stream<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
        ) -> BoxFuture<'a, Result<crate::services::runner_api::ByteStream, RunnerError>> {
            let drop_mid = self.drop_stream.swap(false, Ordering::Relaxed);
            Box::pin(async move {
                if drop_mid {
                    let s = stream::iter(vec![
                        Ok(Bytes::from(
                            "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"tool\",\"id\":\"c-1\",\"name\":\"Read\",\"input\":{\"file_path\":\"src/lib.rs\"}}}\n\n",
                        )),
                        Err(RunnerError::Unreachable {
                            machine: "workstation".to_owned(),
                            cause: "closed".to_owned(),
                        }),
                    ]);
                    return Ok(Box::pin(s) as _);
                }
                let secret = ["sk-", "1234567890abcdefghijklmnop"].concat();
                let frames = vec![
                    Ok(Bytes::from(format!(
                        "data: {{\"type\":\"step\",\"step\":{{\"turn\":\"sess-demo-1:1\",\"kind\":\"tool\",\"id\":\"c-1\",\"name\":\"Bash\",\"input\":{{\"command\":\"echo {secret}\"}}}}}}\n\n"
                    ))),
                    Ok(Bytes::from(
                        "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"result\",\"id\":\"c-1\",\"error\":false,\"text\":\"done\"}}\n\n",
                    )),
                    Ok(Bytes::from(
                        "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"text\",\"text\":\"All fixed on workstation!\"}}\n\n",
                    )),
                    Ok(Bytes::from(
                        "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"end\",\"outcome\":\"completed\"}}\n\n",
                    )),
                ];
                Ok(Box::pin(stream::iter(frames)) as _)
            })
        }
        fn upload<'a>(
            &'a self,
            _machine: &'a str,
            _path: &'a str,
            _file: &'a Path,
        ) -> BoxFuture<'a, Result<Value, RunnerError>> {
            Box::pin(async { Ok(json!({})) })
        }
        fn download<'a>(
            &'a self,
            _machine: &'a str,
            path: &'a str,
            file: &'a Path,
            _limit: u64,
        ) -> BoxFuture<'a, Result<u64, RunnerError>> {
            let wanted = path
                .split_once('?')
                .and_then(|(_, q)| {
                    form_urlencoded::parse(q.as_bytes())
                        .find(|(k, _)| k == "path")
                        .map(|(_, v)| v.into_owned())
                })
                .unwrap_or_default();
            let bytes = self.files.lock().unwrap().get(&wanted).cloned();
            let to = file.to_path_buf();
            Box::pin(async move {
                let Some(bytes) = bytes else {
                    return Err(RunnerError::Refused("no such file".to_owned()));
                };
                std::fs::write(&to, &bytes).map_err(|e| RunnerError::Local(e.to_string()))?;
                Ok(bytes.len() as u64)
            })
        }
        fn health<'a>(&'a self, _machine: &'a str) -> BoxFuture<'a, Result<(), String>> {
            Box::pin(async { Ok(()) })
        }
    }

    fn setup_tasks(db: &Database, dyn_clock: Arc<dyn Clock>) -> (ActivityLog, TaskService) {
        let activity = ActivityLog::new(db.clone(), Arc::clone(&dyn_clock));
        let plan = crate::services::plan::PlanService::new(
            db.settings(),
            db.log(),
            Arc::clone(&dyn_clock),
        );
        let tasks = TaskService::new(TaskParts {
            db: db.clone(),
            clock: dyn_clock,
            zone: jiff::tz::TimeZone::UTC,
            plan,
            activity: activity.clone(),
            files: ArtifactFiles::new(
                None,
                Path::new("/tmp"),
                std::path::PathBuf::from("/tmp/thumbs"),
                Arc::new(NoThumbs),
            ),
            workers: Arc::new(NoWorkers),
            task_plans: false,
            stall_after: jiff::SignedDuration::from_hours(1),
        });
        (activity, tasks)
    }

    async fn setup_huts(
        db: &Database,
        runner: Arc<FakeHutRunner>,
        clock: Arc<MutableClock>,
    ) -> (HutAssistant, RoomTargetService, RoomId, LiveHub) {
        setup_huts_with_uploads(db, runner, clock, None).await
    }

    #[expect(
        clippy::too_many_lines,
        reason = "shared integration test fixture for hut turns and uploads"
    )]
    async fn setup_huts_with_uploads(
        db: &Database,
        runner: Arc<FakeHutRunner>,
        clock: Arc<MutableClock>,
        uploads_dir: Option<std::path::PathBuf>,
    ) -> (HutAssistant, RoomTargetService, RoomId, LiveHub) {
        let dyn_clock: Arc<dyn Clock> = clock;
        let random: Arc<dyn RandomSource> = Arc::new(OsRandom);
        let api: Arc<dyn RunnerApi> = runner;
        let (activity, tasks) = setup_tasks(db, Arc::clone(&dyn_clock));
        let threads =
            ThreadService::new(db.threads(), Arc::clone(&dyn_clock), Arc::new(NoCodingApp));
        let transfer_dir = uploads_dir
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("/tmp"));
        let transfer = TransferService::new(TransferParts {
            api: Arc::clone(&api),
            pulls: db.pulls(),
            activity: activity.clone(),
            roots: Roots {
                uploads: transfer_dir,
                home: None,
                private: PrivatePaths::default(),
            },
            clock: Arc::clone(&dyn_clock),
            random: Arc::clone(&random),
        });
        let runners = RunnerService::new(RunnerParts {
            api: Arc::clone(&api),
            threads,
            store: db.threads(),
            usage: db.usage(),
            activity,
            transfer: transfer.clone(),
            clock: Arc::clone(&dyn_clock),
            tasks,
            prefs: db.prefs(),
        });
        runners.tick_one("workstation").await;
        let (targets, models, execution_tokens, room) =
            setup_pinned_room(db, runners.clone(), &dyn_clock, &random).await;
        let live = LiveHub::default();
        let pools = crate::services::pools::PoolService::new(crate::services::pools::PoolParts {
            pools: db.pools(),
            failover_events: db.failover_events(),
            usage: db.usage(),
            prefs: db.prefs(),
            log: db.log(),
            providers: crate::services::providers::ProviderService::new(
                crate::services::providers::ProviderParts {
                    runners: runners.clone(),
                    prefs: db.prefs(),
                    probe: Arc::new(crate::services::agent_provider::NoClaudeProbe),
                    clock: Arc::clone(&dyn_clock),
                    accounts: Vec::new(),
                    usage: db.usage(),
                    pools: db.pools(),
                    live_pools: crate::services::pools::LivePools::new(),
                },
            ),
            live_pools: crate::services::pools::LivePools::new(),
            clock: Arc::clone(&dyn_clock),
        });
        let compute =
            crate::services::compute::ComputeService::new(crate::services::compute::ComputeParts {
                db: db.clone(),
                providers: crate::services::providers::ProviderService::new(
                    crate::services::providers::ProviderParts {
                        runners: runners.clone(),
                        prefs: db.prefs(),
                        probe: Arc::new(crate::services::agent_provider::NoClaudeProbe),
                        clock: Arc::clone(&dyn_clock),
                        accounts: Vec::new(),
                        usage: db.usage(),
                        pools: db.pools(),
                        live_pools: crate::services::pools::LivePools::new(),
                    },
                ),
                runners,
                pools,
                clock: Arc::clone(&dyn_clock),
            });
        let huts = HutAssistant::new(HutParts {
            api,
            targets: targets.clone(),
            models,
            execution_tokens,
            transfer,
            settings: db.settings(),
            messages: db.messages(),
            traces: db.message_traces(),
            live: live.clone(),
            private: PrivatePaths::default(),
            clock: Arc::clone(&dyn_clock),
            mcp_url: format!("http://127.0.0.1:8080{}", opensecond_api::paths::MCP_HUT),
        });
        huts.use_compute(compute);
        if let Some(dir) = uploads_dir {
            std::fs::create_dir_all(&dir).unwrap();
            let uploads = crate::services::uploads::UploadService::new(
                db.files(),
                dir,
                PrivatePaths::default(),
                dyn_clock,
                random,
            );
            huts.use_uploads(uploads);
        }
        (huts, targets, room, live)
    }

    async fn setup_pinned_room(
        db: &Database,
        runners: RunnerService,
        clock: &Arc<dyn Clock>,
        random: &Arc<dyn RandomSource>,
    ) -> (
        RoomTargetService,
        EmberModels,
        ExecutionTokenRegistry,
        RoomId,
    ) {
        let machines = MachineService::new(
            db.machines(),
            db.threads(),
            db.usage(),
            runners.clone(),
            Arc::clone(clock),
        );
        let mut catalog = Catalog::default();
        catalog.models.push(CatalogModel {
            provider: Provider::Claude,
            model: "claude-sonnet-4-6".to_owned(),
            label: "Sonnet 4.6".to_owned(),
        });
        let models = EmberModels::new(
            db.settings(),
            db.rooms(),
            db.messages(),
            Arc::clone(clock),
            catalog,
            None,
        );
        let execution_tokens = ExecutionTokenRegistry::new(
            Arc::clone(random),
            Arc::clone(clock),
            db.token_leases(),
            db.rooms(),
        );
        let targets = RoomTargetService::new(RoomTargetParts {
            settings: db.settings(),
            rooms: db.rooms(),
            messages: db.messages(),
            agents: db.agents(),
            family: db.family(),
            runners,
            links: RunnerLinks::new(),
            machines,
            models: models.clone(),
            execution_tokens: execution_tokens.clone(),
            clock: Arc::clone(clock),
        });
        let room = db.rooms().create("api", clock.now()).await.unwrap().id;
        let target = RoomTargetChange {
            target: Some(RoomTarget::Pinned(PinnedTarget {
                machine: "workstation".into(),
                cwd: "~/api".to_owned(),
                worktree: true,
            })),
            server_once: false,
        };
        targets.change(room, target).await.unwrap();
        (targets, models, execution_tokens, room)
    }

    #[tokio::test]
    async fn runs_turn_on_hut_streams_masked_trace_and_closes_idle() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(false));
        let (huts, _targets, room, live) = setup_huts(&db, runner.clone(), clock.clone()).await;

        let msg = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "Run tests".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let sink = LiveSink::new(live.clone(), room);
        let turn = Turn {
            room,
            said: msg,
            history: Vec::new(),
            files: Vec::new(),
            stopping: CancellationToken::new(),
            prompt: "Run tests".to_owned(),
            from_owner: true,
            allow_no_reply: false,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token: None,
            fresh_session: false,
            lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
        };
        let reply = huts.respond(turn.clone(), sink.clone()).await.unwrap();
        assert_eq!(reply.as_deref(), Some("All fixed on workstation!"));
        let trace = sink.take_trace().unwrap();
        assert_eq!(trace.session.as_deref(), Some("sess-demo-1"));
        assert_eq!(
            sink.take_executed_target(),
            Some(crate::services::talk::ExecutedTarget::Hut {
                machine: "workstation".to_owned(),
                session: Some("sess-demo-1".to_owned()),
            })
        );
        assert!(
            !trace.steps[0]
                .detail
                .as_ref()
                .unwrap()
                .command
                .as_deref()
                .unwrap()
                .contains(&["sk-", "123456"].concat())
        );

        let calls = runner.calls.lock().unwrap().clone();
        let open_body = calls
            .iter()
            .find(|(m, p, _)| m == "POST" && p == "/sessions")
            .unwrap()
            .2
            .clone()
            .unwrap();
        assert_eq!(open_body["kind"], "room");
        assert_eq!(open_body["permission"], "ask");
        assert!(open_body["mcp"].get("url").is_none(), "{open_body}");
        assert_eq!(open_body["mcp"][SERVER_NAME]["type"], "http");
        assert_eq!(
            open_body["mcp"][SERVER_NAME]["url"],
            format!("http://127.0.0.1:8080{}", opensecond_api::paths::MCP_HUT)
        );
        assert_eq!(
            open_body["mcp"][SERVER_NAME]["headers"]["Authorization"],
            TOKEN_HEADER_VALUE
        );
        assert_eq!(
            open_body["mcp"][SERVER_NAME]["headers"][SESSION_HEADER],
            SESSION_HEADER_VALUE
        );
        assert!(open_body["token"].as_str().is_some_and(|s| !s.is_empty()));

        // Advance past IDLE (30m) and trigger close_idle -> calls POST /sessions/sess-demo-1/stop.
        *clock.0.lock().unwrap() = now
            .checked_add(jiff::SignedDuration::from_mins(31))
            .unwrap();
        huts.close_idle();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(
            runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .any(|(m, p, _)| m == "POST" && p == "/sessions/sess-demo-1/stop")
        );

        // Make sure unused helper types in tests aren't flagged.
        let _ = AgentId::MAIN;
    }

    #[tokio::test]
    #[expect(
        clippy::too_many_lines,
        reason = "verifies end-to-end kept hut session migration on model pick change"
    )]
    async fn a_new_pick_moves_the_kept_hut_session_to_its_model_once() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(false));
        let (huts, _targets, room, live) = setup_huts(&db, runner.clone(), clock.clone()).await;
        let turn = |text: &str, said| Turn {
            room,
            said,
            history: Vec::new(),
            files: Vec::new(),
            stopping: CancellationToken::new(),
            prompt: text.to_owned(),
            from_owner: true,
            allow_no_reply: false,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token: None,
            fresh_session: false,
            lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
        };
        let say = |text: &'static str| {
            let messages = db.messages();
            async move {
                messages
                    .append(
                        NewMessage {
                            room,
                            author: Author::User,
                            text: text.to_owned(),
                            reply_to: None,
                        },
                        now,
                    )
                    .await
                    .unwrap()
            }
        };
        let model_calls = || {
            runner
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, p, b)| {
                    m == "POST"
                        && p == "/sessions/sess-demo-1/settings"
                        && b.as_ref().is_some_and(|b| b.get("model").is_some())
                })
                .map(|(_, _, b)| b.clone().unwrap())
                .collect::<Vec<_>>()
        };

        let said = say("First").await;
        huts.respond(turn("First", said), LiveSink::new(live.clone(), room))
            .await
            .unwrap();
        assert!(model_calls().is_empty(), "a new session opens on its model");

        let acp_target = opensecond_core::compute::ComputeTarget {
            device: "workstation".to_owned(),
            instance_id: "acp".to_owned(),
            driver: ComputeDriverKind::Acp,
            continuation_family: "acp:acp".to_owned(),
            model: "gemini-pro-orchestrator-neon".to_owned(),
            options: BTreeMap::new(),
            cost_class: opensecond_core::compute::CostClass::IncludedQuota,
            supports_native_swarm: false,
            supports_guarded_gate: true,
        };
        huts.compute
            .get()
            .unwrap()
            .set_room_chat_target(room, acp_target, BTreeMap::new(), None)
            .await
            .unwrap();
        let said = say("Second").await;
        huts.respond(turn("Second", said), LiveSink::new(live.clone(), room))
            .await
            .unwrap();
        assert_eq!(
            model_calls(),
            vec![json!({ "model": "gemini-pro-orchestrator-neon" })]
        );
        let calls = runner.calls.lock().unwrap().clone();
        let moved = calls
            .iter()
            .position(|(_, p, b)| {
                p == "/sessions/sess-demo-1/settings"
                    && b.as_ref().is_some_and(|b| b.get("model").is_some())
            })
            .unwrap();
        let sent = calls
            .iter()
            .rposition(|(_, p, _)| p == "/sessions/sess-demo-1/send")
            .unwrap();
        assert!(moved < sent, "the session moves before the turn is sent");
        let kept = db.settings().get(&kept_key(room)).await.unwrap().unwrap();
        assert_eq!(kept.model.as_deref(), Some("gemini-pro-orchestrator-neon"));
        assert_eq!(kept.account, None, "the ACP agent runs on its own sign-in");

        let said = say("Third").await;
        huts.respond(turn("Third", said), LiveSink::new(live.clone(), room))
            .await
            .unwrap();
        assert_eq!(model_calls().len(), 1, "an unchanged pick moves nothing");
    }

    #[tokio::test]
    async fn handles_mid_turn_drop_and_recovers_without_duplicate_answers() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(true));
        let (huts, _targets, room, live) = setup_huts(&db, runner, clock).await;

        let msg = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "Fix bug".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let turn = Turn {
            room,
            said: msg,
            history: Vec::new(),
            files: Vec::new(),
            stopping: CancellationToken::new(),
            prompt: "Fix bug".to_owned(),
            from_owner: true,
            allow_no_reply: false,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token: None,
            fresh_session: false,
            lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
        };
        let reply = huts.respond(turn, LiveSink::new(live, room)).await.unwrap();
        assert_eq!(reply, None);

        // Event posted noting hut dropped off mid-turn.
        let history = db
            .messages()
            .page(room, HistoryQuery::default())
            .await
            .unwrap();
        assert!(
            history
                .iter()
                .any(|m| m.author == Author::Event && m.text.contains("dropped off"))
        );

        // Reconnect recovers the answer once and dedupes a second call.
        huts.recover_dropped("workstation").await;
        huts.recover_dropped("workstation").await;
        let after = db
            .messages()
            .page(room, HistoryQuery::default())
            .await
            .unwrap();
        let answers: Vec<_> = after
            .iter()
            .filter(|m| m.author == Author::Assistant && m.text == "All fixed on workstation!")
            .collect();
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].author_agent_id, Some(AgentId::MAIN));
        assert!(
            db.message_traces()
                .get(answers[0].id)
                .await
                .unwrap()
                .is_some()
        );
    }

    #[tokio::test]
    async fn runner_context_events_and_session_head_propagate_to_room_context_service() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(false));
        let (huts, _targets, room, live) = setup_huts(&db, runner, clock.clone()).await;
        let ctx_service = crate::services::room_context::RoomContextService::new(
            db.room_context(),
            db.settings(),
            live,
            clock,
        );
        huts.use_room_context(ctx_service.clone());
        let mut rx = ctx_service.events().subscribe();

        let mut buf = Vec::from(
            concat!(
                "data: {\"type\":\"context\",\"turn\":\"sess-demo-1:1\",\"context\":{\"usedTokens\":24000,\"maxTokens\":1000000,\"percent\":2,\"model\":\"gemini-pro-orchestrator-neon\",\"estimated\":false,\"updatedAt\":\"2026-02-01T00:00:00Z\"}}\n\n",
                "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"end\",\"outcome\":\"completed\"}}\n\n",
            )
            .as_bytes(),
        );
        let mut activity = Activity::new(LiveSink::new(huts.parts.live.clone(), room));
        let mut delta = String::new();
        let mut last = String::new();
        let mut outcome = None;
        let mut updates = Vec::new();
        drain_sse_buf(
            &mut buf,
            "sess-demo-1:1",
            &mut activity,
            &mut delta,
            &mut last,
            &mut outcome,
            &mut updates,
        );
        assert_eq!(outcome.as_deref(), Some("completed"));
        assert_eq!(updates.len(), 1);
        huts.record_remote_context(room, updates.pop().unwrap())
            .await;

        let saved = ctx_service.get(room).await.unwrap().expect("saved context");
        assert_eq!(saved.used_tokens, 24_000);
        assert_eq!(saved.max_tokens, 1_000_000);
        assert_eq!(saved.percent, 2);
        let ev = rx.recv().await.unwrap();
        assert_eq!(ev.room, room_to_api(room));
        assert_eq!(ev.context.as_ref().map(|c| c.used_tokens), Some(24_000));
    }

    #[tokio::test]
    async fn recovers_dropped_turn_with_files_line_attaching_and_stripping() {
        let dir = tempfile::Builder::new()
            .prefix("hut-recover-")
            .tempdir()
            .unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(true));
        runner.set_last_answer("Recovered.\n\nFiles: /work/report.md, /work/.env");
        runner.add_file("/work/report.md", b"# Report");

        let (huts, _targets, room, live) =
            setup_huts_with_uploads(&db, runner, clock, Some(dir.path().join("uploads"))).await;

        let msg = db
            .messages()
            .append(
                NewMessage {
                    room,
                    author: Author::User,
                    text: "Make report".to_owned(),
                    reply_to: None,
                },
                now,
            )
            .await
            .unwrap();
        let turn = Turn {
            room,
            said: msg,
            history: Vec::new(),
            files: Vec::new(),
            stopping: CancellationToken::new(),
            prompt: "Make report".to_owned(),
            from_owner: true,
            allow_no_reply: false,
            is_event: false,
            interrupt: CancellationToken::new(),
            agent_token: None,
            fresh_session: false,
            lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
        };
        assert_eq!(
            huts.respond(turn, LiveSink::new(live, room)).await.unwrap(),
            None
        );

        huts.recover_dropped("workstation").await;
        let history = db
            .messages()
            .page(room, HistoryQuery::default())
            .await
            .unwrap();
        let reply = history
            .iter()
            .find(|m| m.author == Author::Assistant)
            .expect("recovered assistant message");
        assert_eq!(reply.text, "Recovered.\n\nFiles: /work/.env");
        assert_eq!(reply.author_agent_id, Some(AgentId::MAIN));
        let attached = db.files().of_messages(&[reply.id]).await.unwrap();
        let files = attached.get(&reply.id).expect("attached file");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "report.md");
    }

    #[tokio::test]
    async fn remote_hut_turn_records_room_turn_usage() {
        let dir = tempfile::Builder::new()
            .prefix("hut-turn-usage-")
            .tempdir()
            .unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(false));
        let (huts, _targets, room, live) =
            setup_huts_with_uploads(&db, runner, Arc::clone(&clock), None).await;
        let ctx_service = crate::services::room_context::RoomContextService::new(
            db.room_context(),
            db.settings(),
            live.clone(),
            clock,
        )
        .with_turn_log(db.turn_usage());
        huts.use_room_context(ctx_service.clone());

        let mut buf = Vec::from(
            concat!(
                "data: {\"type\":\"step\",\"step\":{\"turn\":\"sess-demo-1:1\",\"kind\":\"result\",\"id\":\"c-1\",\"error\":false,\"text\":\"read 400 chars\"}}\n\n",
                "data: {\"type\":\"context\",\"turn\":\"sess-demo-1:1\",\"context\":{\"usedTokens\":32000,\"maxTokens\":200000,\"percent\":16,\"inputTokens\":200,\"cacheReadTokens\":30000,\"cacheWriteTokens\":1800,\"model\":\"claude-sonnet-5-5\",\"estimated\":false,\"updatedAt\":\"2026-02-01T00:00:00Z\"}}\n\n"
            )
            .as_bytes(),
        );
        let mut activity = Activity::new(LiveSink::new(live, room));
        let mut delta = String::new();
        let mut last = String::new();
        let mut outcome = None;
        let mut updates = Vec::new();
        let mut tool_outputs = Vec::new();
        drain_sse_buf_with_tools(
            &mut buf,
            "sess-demo-1:1",
            &mut activity,
            &mut delta,
            &mut last,
            &mut outcome,
            &mut updates,
            &mut tool_outputs,
        );
        let answer = huts
            .finish_live_answer_with_usage(
                room,
                "workstation",
                "sess-demo-1",
                "sess-demo-1:1",
                "Done".to_owned(),
                String::new(),
                "completed",
                updates.pop(),
                true,
                None,
                &tool_outputs,
            )
            .await
            .unwrap();
        assert_eq!(answer, "All fixed on workstation!");

        let rows = db
            .turn_usage()
            .since(Timestamp::from_second(0).unwrap())
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].room, room);
        assert_eq!(rows[0].session_id.as_deref(), Some("sess-demo-1"));
        assert_eq!(rows[0].input_tokens, 200);
        assert_eq!(rows[0].cache_read_tokens, 30_000);
        assert_eq!(rows[0].cache_write_tokens, 1_800);
        assert_eq!(rows[0].context_tokens, 32_000);
        assert_eq!(rows[0].model.as_deref(), Some("claude-sonnet-5-5"));
        assert!(rows[0].fresh_session);
        assert_eq!(rows[0].tool_outputs, 1);
        assert!(ctx_service.take_turn(room).is_some());
    }

    #[derive(Debug, Default)]
    struct CountingAssistant {
        prompt_calls: AtomicUsize,
    }

    impl Assistant for CountingAssistant {
        fn respond(
            &self,
            _turn: Turn,
            _live: LiveSink,
        ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
            Box::pin(async { Ok(None) })
        }

        fn can_think(&self) -> BoxFuture<'_, bool> {
            Box::pin(async { false })
        }

        fn room_prompt(&self, _room: RoomId) -> BoxFuture<'_, Result<Option<String>, DbError>> {
            self.prompt_calls.fetch_add(1, Ordering::Relaxed);
            Box::pin(async { Ok(Some("static system prompt".to_owned())) })
        }
    }

    #[tokio::test]
    async fn existing_session_skips_room_system_prompt_until_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
        let db = Database::connect(&url).await.unwrap();
        let now = Timestamp::from_second(1_770_000_000).unwrap();
        let clock = Arc::new(MutableClock(Mutex::new(now)));
        let runner = Arc::new(FakeHutRunner::new(false));
        let (service, _targets, room, live) = setup_huts(&db, runner.clone(), clock).await;
        let counting = Arc::new(CountingAssistant::default());
        let assistant_trait: Arc<dyn Assistant> = counting.clone();
        service.use_assistant(Arc::downgrade(&assistant_trait));

        let make_turn = |text: &'static str| {
            let messages = db.messages();
            async move {
                let said = messages
                    .append(
                        NewMessage {
                            room,
                            author: Author::User,
                            text: text.to_owned(),
                            reply_to: None,
                        },
                        now,
                    )
                    .await
                    .unwrap();
                Turn {
                    room,
                    said,
                    history: Vec::new(),
                    files: Vec::new(),
                    stopping: CancellationToken::new(),
                    prompt: text.to_owned(),
                    from_owner: true,
                    allow_no_reply: false,
                    is_event: false,
                    interrupt: CancellationToken::new(),
                    agent_token: None,
                    fresh_session: false,
                    lane: crate::services::agent_turns::direct_dm_lane(room, AgentId::MAIN),
                }
            }
        };

        // First turn opens a fresh session and builds the system prompt once.
        service
            .respond(make_turn("First").await, LiveSink::new(live.clone(), room))
            .await
            .unwrap();
        assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 1);

        // Continuing the existing session skips rebuilding the system prompt.
        service
            .respond(make_turn("Second").await, LiveSink::new(live.clone(), room))
            .await
            .unwrap();
        assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 1);

        // When send_existing is refused and a replacement session opens, rebuild once.
        runner.refuse_next_send.store(true, Ordering::Relaxed);
        service
            .respond(make_turn("Third").await, LiveSink::new(live, room))
            .await
            .unwrap();
        assert_eq!(counting.prompt_calls.load(Ordering::Relaxed), 2);
    }
}
