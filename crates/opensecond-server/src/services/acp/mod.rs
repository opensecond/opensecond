//! A room's assistant on an agent that speaks the Agent Client Protocol (ACP) over its
//! standard input and output, in place of the agent CLI: [`AcpAssistant`]. Which one answers a
//! room is the owner's choice, for every room or one at a time ([`engine`]).
//!
//! - **The same assistant.** A session gets the static system prompt the agent CLI's would
//!   (the server's rules, the ember's name, the configured prompt; ADR 0045), appended to the
//!   agent's own (`_meta.<agent>.systemPrompt.append` on `session/new`), the same session
//!   envelope in its turns (the room, the rooms, the owner's rules, the profile and the cards,
//!   then what changed), and the server's MCP endpoint with the room's token, sent over the
//!   protocol (never on a command line or in a file).
//! - **A session per room**, started with its first turn and kept for the next ones; its id is
//!   kept (a setting per room), so after a restart, or when it was closed to make room or for
//!   sitting idle ([`IDLE`]), the next turn resumes the same conversation, with the prompt bytes
//!   the prefix ledger kept for it. A session whose token changed (a server restart) is closed
//!   and resumed; a card, rule, profile or room change never closes it.
//! - **A turn** is one `session/prompt`: its text chunks show as the answer is written; its
//!   thoughts, tool calls (as they start, change and end) and plan as what the assistant is
//!   doing ([`crate::services::live_steps`]); and the reply is the last text it wrote. A
//!   stopped turn sends `session/cancel` and ends without a reply.
//! - **Nothing unattended asks.** The agent runs with its own permission prompts off (its
//!   arguments); a permission request that comes anyway is answered with its first allowing
//!   option, and requests for the client's files or terminal (which it is told it hasn't) are
//!   refused.
//!
//! The protocol itself (its framing, requests and answers, versions) is the shared client's,
//! [`opensecond_acp`], spoken over the started agent's pipes.

pub mod engine;
mod transcript;
mod wire;

use opensecond_core::execution::ExecutionLaneKey;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::hash::{Hash as _, Hasher as _};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use jiff::Timestamp;
use opensecond_acp::{Client, Event, Events, PendingPrompt, PromptAnswer, StopReason};
use opensecond_api::live::{LiveStepKind, StepDetail};
use opensecond_core::message::Author;
use opensecond_core::providers::{
    AcpModelError, STARTED_AFRESH_PREFACE, is_invalid_argument_error, is_not_found_error,
};
use opensecond_core::room_context::fallback_context_window;
use opensecond_core::session_lifecycle::{SERVER_IDLE_TIMEOUT, is_pinned_lane, should_evict_idle};
use opensecond_core::upload::FileKind;
use opensecond_core::{Clock, RoomId};
use opensecond_db::{DbError, SettingKey, SettingStore};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use self::transcript::{SubagentWatcher, TranscriptUpdate, default_transcripts_dir};
use crate::services::claude::{CliPipes, CliSpawner, Launch, SpawnError};
use crate::services::live_steps::detail::{ToolOutcome, extract_acp_call};
use crate::services::live_steps::plan::{parse_acp_plan, parse_tool_plan};
use crate::services::live_steps::{Activity, bare_name, subagent_meta, tool_kind, tool_label};
use crate::services::private::PrivatePaths;
use crate::services::room_context::{ContextInput, RoomContextService};
use crate::services::session_envelope::{
    self as envelope, Engine, Frozen, Prepared, RETIRED_PREFACE, SessionEnvelope, StaticPrefix,
};
use crate::services::talk::{LiveSink, Turn};

/// A room's session closes after this long without a turn (Main's never does).
pub const IDLE: Duration = SERVER_IDLE_TIMEOUT;

/// How long a stopped turn waits for the agent to end it before its session is closed.
const CANCEL_GRACE: Duration = Duration::from_secs(20);

/// How long the agent gets to start a session (initialize, then new or resume).
const START_WITHIN: Duration = Duration::from_secs(120);

/// What the handover of a session that replaced one gone `NOT_FOUND (404)` starts with.
const NOT_FOUND_PREFACE: &str = "(Your earlier Gemini session hit a NOT_FOUND (404) error and \
was reset to a fresh session. This conversation's card and its latest messages:)";

/// What the handover of a session that repeatedly hit `INVALID_ARGUMENT (400)` starts with.
const INVALID_ARGUMENT_PREFACE: &str = "(Your earlier Gemini session repeatedly hit an \
INVALID_ARGUMENT (400) error and was reset to a fresh session. This conversation's card and its \
latest messages:)";

/// The largest picture sent with a prompt; a larger one is only named in it.
const IMAGE_BYTES: u64 = 8 * 1024 * 1024;

/// How to run the ACP agent.
#[derive(Clone, Debug)]
pub struct AcpConfig {
    /// Its program (`agy`, or a path).
    pub command: PathBuf,
    /// Its arguments (`acp --dangerously-skip-permissions`).
    pub args: Vec<String>,
    /// The model its sessions use (`session/set_model`); the agent's default when none.
    pub model: Option<String>,
    /// The directory its sessions work in; the server's when none.
    pub workdir: Option<PathBuf>,
    /// The server's MCP endpoint, as the agent reaches it.
    pub mcp_url: String,
    /// Sessions open at once.
    pub max_sessions: usize,
}

/// Why a turn on the ACP agent failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AcpError {
    /// It could not start.
    #[error(transparent)]
    Spawn(#[from] SpawnError),
    /// It ended (or stopped answering) before the turn's end.
    #[error("the ACP agent ended before answering")]
    Ended,
    /// It answered a request with an error.
    #[error("the ACP agent refused {method}: {message}")]
    Refused {
        /// The request.
        method: &'static str,
        /// What it said.
        message: String,
    },
    /// The session's id could not be kept.
    #[error("could not keep the session's id")]
    Database(#[from] DbError),
    /// Its model provider refused or failed the turn's request and surfaced it inline.
    #[error("{0}")]
    Model(AcpModelError),
}

/// How a turn on the ACP agent failed, and whether anything happened before it did: a turn
/// that did nothing yet can be answered by the agent CLI instead.
#[derive(Debug, thiserror::Error)]
#[error("{error}")]
pub struct Failed {
    /// Why.
    #[source]
    pub error: AcpError,
    /// The agent did something in the turn (a tool call, or text).
    pub acted: bool,
}

impl Failed {
    const fn before(error: AcpError) -> Self {
        Self {
            error,
            acted: false,
        }
    }
}

/// Where a lane's ACP session id is kept (`acpSession:<room>` for `DirectDm`,
/// `acpSession:<lane.kept_suffix()>` for isolated lanes such as `BackgroundEvents`).
fn lane_kept_key(lane: &ExecutionLaneKey) -> SettingKey<String> {
    let suffix = lane.kept_suffix();
    if suffix.is_empty() {
        let room = lane.room().unwrap_or(RoomId::MAIN);
        SettingKey::named(format!("acpSession:{room}"))
    } else {
        SettingKey::named(format!("acpSession:{suffix}"))
    }
}

/// A running session.
struct Session {
    client: Client,
    /// What the agent sends on its own: its updates and requests.
    events: Events,
    /// The agent's process: closing them stops it.
    pipes: CliPipes,
    id: String,
    /// The system prompt bytes it runs with (the ledger's on a resume) and its Agent.
    prefix: StaticPrefix,
    /// The prompt and token it started with (a hash), to tell when the token changed.
    made_with: u64,
    /// The model it runs on now (none: the agent's default).
    model: Option<String>,
    /// The next turn on this session started a new conversation (`session/new`) rather than resuming.
    fresh_next_turn: bool,
    /// A kept session could not be resumed on open, so this session started a fresh conversation.
    lost_kept: bool,
    /// A kept session made under an older prefix epoch was retired, so this one is new.
    retired: bool,
    used_at: Timestamp,
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Session")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Session {
    /// Ends the connection and stops the agent; resolves once it has exited.
    async fn close(self) {
        let Self {
            client,
            events,
            pipes,
            ..
        } = self;
        drop((client, events));
        pipes.close().await;
    }
}

/// The sessions, by lane. The ACP engine runs rooms' own lanes only (ADR 0045): another
/// Agent's lane in a room runs on the CLI engine, which takes configured Agents.
#[derive(Debug, Default)]
struct Rooms {
    open: HashMap<ExecutionLaneKey, Session>,
    busy: HashSet<ExecutionLaneKey>,
    invalid_argument_sessions: HashMap<ExecutionLaneKey, String>,
}

/// The room assistant on an ACP agent: a session per room.
pub struct AcpAssistant {
    config: AcpConfig,
    spawner: Arc<dyn CliSpawner>,
    settings: SettingStore,
    clock: Arc<dyn Clock>,
    transcripts_dir: Option<PathBuf>,
    room_context: OnceLock<RoomContextService>,
    nodes: OnceLock<crate::services::nodes::NodeService>,
    state: Mutex<Rooms>,
}

impl fmt::Debug for AcpAssistant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcpAssistant")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// Last `usage_update` measurement recorded in an ACP turn so cumulative prompt totals never
/// overwrite live context window occupancy.
#[derive(Clone, Copy)]
struct RecordedAcpUsage {
    used: u64,
    max: u64,
    estimated: bool,
}

/// What a turn's reading came to.
struct Reading {
    /// The text it wrote, one piece per stretch between tool calls.
    pieces: Vec<String>,
    acted: bool,
    /// Human-readable labels of tool calls seen in this turn (capped for handoff).
    tool_calls_seen: Vec<String>,
    /// What it is doing, said on the room's live value.
    activity: Activity,
    /// What the agent said of each call so far (its `tool_call` and updates merged), by id.
    calls: HashMap<String, serde_json::Map<String, Value>>,
    /// Call ids suppressed from `steps[]` because they feed structured `Live::plan` directly.
    plan_calls: HashSet<String>,
    /// Subagent call ids already announced via `subagent_started`.
    started_subagents: HashSet<String>,
    /// Optional documented local transcript watcher for `invoke_subagent` telemetry.
    watcher: Option<SubagentWatcher>,
    /// Whether the current stretch is already inside a thinking block.
    in_thinking: bool,
    /// Latest `usage_update` measurement recorded during this turn, if any.
    last_usage: Option<RecordedAcpUsage>,
    /// Agent session id for this turn, when known.
    session_id: Option<String>,
    /// Number of `usage_update` notifications observed during this turn.
    usage_updates: u32,
    /// Whether this turn started a fresh ACP session rather than resuming one.
    fresh_session: bool,
    /// Estimated tokens of each non-subagent tool result completed during this turn.
    tool_outputs: Vec<u32>,
    model: Option<String>,
}

impl Reading {
    fn new(activity: Activity, watcher: Option<SubagentWatcher>, model: Option<String>) -> Self {
        Self {
            pieces: vec![String::new()],
            acted: false,
            tool_calls_seen: Vec::new(),
            activity,
            calls: HashMap::new(),
            plan_calls: HashSet::new(),
            started_subagents: HashSet::new(),
            watcher,
            in_thinking: false,
            last_usage: None,
            session_id: None,
            usage_updates: 0,
            fresh_session: false,
            tool_outputs: Vec::new(),
            model,
        }
    }

    /// The reply: the last piece with words in it.
    fn reply(&self) -> Option<String> {
        self.pieces
            .iter()
            .rev()
            .map(|piece| piece.trim())
            .find(|piece| !piece.is_empty())
            .map(str::to_owned)
    }

    /// Parses an inline ACP model refusal/error on the reply's final line, returning the error,
    /// any text written before it in the same piece, and whether real work occurred beforehand.
    fn model_error(&self) -> Option<(AcpModelError, String, bool)> {
        let non_empty = self
            .pieces
            .iter()
            .map(|piece| piece.trim())
            .filter(|piece| !piece.is_empty());
        let last = non_empty.clone().next_back()?;
        let written = non_empty.count();
        let (error, before) = AcpModelError::split_from_text(last)?;
        let did = !self.tool_calls_seen.is_empty() || written > 1 || !before.is_empty();
        Some((error, before, did))
    }
}

impl AcpAssistant {
    /// The assistant for `config`, starting sessions with `spawner`, keeping their ids in
    /// `settings`.
    #[must_use]
    pub fn new(
        config: AcpConfig,
        spawner: Arc<dyn CliSpawner>,
        settings: SettingStore,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            config,
            spawner,
            settings,
            clock,
            transcripts_dir: default_transcripts_dir(),
            room_context: OnceLock::new(),
            nodes: OnceLock::new(),
            state: Mutex::default(),
        }
    }

    /// Binds [`RoomContextService`] to persist and broadcast real per-room context usage.
    pub fn use_room_context(&self, context: RoomContextService) {
        drop(self.room_context.set(context));
    }

    /// Binds [`NodeService`](crate::services::nodes::NodeService) to assemble recent room context
    /// when recovering an unresumable or `NOT_FOUND (404)` ACP session.
    pub fn use_nodes(&self, nodes: crate::services::nodes::NodeService) {
        drop(self.nodes.set(nodes));
    }

    /// Drops any open in-memory ACP session belonging to `room` (its own lane and any other
    /// agent lane scoped to it) so its next turn starts fresh.
    pub fn reset_room_session(&self, room: RoomId) {
        let mut state = self.state();
        state.open.retain(|lane, _| lane.room() != Some(room));
        state
            .invalid_argument_sessions
            .retain(|lane, _| lane.room() != Some(room));
    }

    /// Drops any open in-memory ACP session belonging to `(room, agent)`.
    pub fn reset_agent_lane_session(&self, room: RoomId, agent: &opensecond_core::agents::AgentId) {
        let mut state = self.state();
        state
            .open
            .retain(|lane, _| !(lane.room() == Some(room) && lane.agent() == agent));
        state
            .invalid_argument_sessions
            .retain(|lane, _| !(lane.room() == Some(room) && lane.agent() == agent));
    }

    /// Overrides the directory scanned for local ACP subagent transcripts.
    #[must_use]
    pub fn with_transcripts_dir(mut self, dir: Option<PathBuf>) -> Self {
        self.transcripts_dir = dir;
        self
    }

    fn state(&self) -> MutexGuard<'_, Rooms> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Answers `turn` with `prefix` as a new session's system prompt (a resumed one gets the
    /// bytes the ledger kept for it), its `envelope` before the turn's text, saying on `live`
    /// what it is doing meanwhile.
    ///
    /// An open session goes on while its prompt and token stay the same: a card, rule, profile
    /// or room change reaches it as a delta in its next turn and never closes it (ADR 0045).
    ///
    /// # Errors
    ///
    /// [`Failed`] when the agent could not start or answer; [`Failed::acted`] says whether it
    /// did something first.
    #[expect(
        clippy::too_many_lines,
        reason = "orchestrates session open/resume, model selection, turn read, and bounded NOT_FOUND (404) fresh-session recovery"
    )]
    pub async fn respond(
        &self,
        turn: &Turn,
        live: &LiveSink,
        prefix: &StaticPrefix,
        envelope: &SessionEnvelope,
        model: Option<&str>,
    ) -> Result<Option<String>, Failed> {
        live.timing().set_engine("acp");
        let room = turn.room;
        let lane = turn.lane.clone();
        let token = turn
            .agent_token
            .as_ref()
            .map(|token| token.as_str().to_owned());
        let kept = {
            let mut state = self.state();
            state.busy.insert(lane.clone());
            state.open.remove(&lane)
        };
        let _busy = Busy {
            assistant: self,
            lane: lane.clone(),
        };
        let mut session = match kept {
            // Its fingerprint is over the bytes it runs with and the token: only a new token
            // (a server restart) or another Agent (a renamed ember) closes it.
            Some(session)
                if !turn.fresh_session
                    && session.prefix.agent == prefix.agent
                    && session.made_with == fingerprint(&session.prefix.text, token.as_deref())
                    && !session.pipes.exited.is_cancelled() =>
            {
                live.timing().record_session_start(Duration::ZERO, false);
                session
            }
            other => {
                if let Some(old) = other {
                    old.close().await;
                }
                if turn.fresh_session {
                    self.reset_kept_session_state(room, &lane, envelope)
                        .await
                        .map_err(Failed::before)?;
                }
                self.make_room(&lane).await;
                let start_at = tokio::time::Instant::now();
                let session = self
                    .start(room, &lane, prefix, envelope, token.as_deref())
                    .await
                    .map_err(Failed::before)?;
                live.timing().record_session_start(start_at.elapsed(), true);
                session
            }
        };
        // The turn starts with its envelope: a boot block for a session the ledger doesn't
        // know (with a handover when it lost its conversation), else what changed.
        let handover = if std::mem::take(&mut session.retired) {
            session.lost_kept = false;
            Some(RETIRED_PREFACE)
        } else if !turn.fresh_session && session.lost_kept {
            session.lost_kept = false;
            Some(STARTED_AFRESH_PREFACE)
        } else {
            session.lost_kept = false;
            None
        };
        let mut delivery = envelope
            .prepare_for_agent_with_scope(
                room,
                turn.lane.agent(),
                Some(&session.id),
                handover,
                turn.scope_snapshot.as_deref(),
            )
            .await;
        live.timing().mark_envelope_done();
        let mut prompt_text = envelope::wrap(
            &delivery.text,
            &self.without_cards(turn, handover.is_some()),
        );
        let wanted = model
            .map(str::to_owned)
            .or_else(|| self.config.model.clone());
        if let Some(resolved_model) = wanted.as_deref().or(session.model.as_deref()) {
            live.timing().set_model(resolved_model);
        }
        let mut retried_not_found = false;
        let mut retried_invalid_argument = false;
        let mut acted_before_retry = false;
        loop {
            let cancelled = turn.interrupt.is_cancelled() || turn.stopping.is_cancelled();
            if session.model != wanted
                && let Some(model_name) = &wanted
            {
                let switch_at = tokio::time::Instant::now();
                let set_model_result = session.client.set_model(&session.id, model_name).await;
                live.timing().record_set_model(switch_at.elapsed());
                if let Err(error) = set_model_result {
                    let err = wire::acp_error("session/set_model", &error);
                    if !retried_not_found && !cancelled && is_not_found_acp_error(&err) {
                        tracing::warn!(
                            %room,
                            session = %session.id,
                            error = %err,
                            "ACP session/set_model hit NOT_FOUND (404); retrying in a fresh session"
                        );
                        retried_not_found = true;
                        session.close().await;
                        session = self
                            .restart_fresh_session(
                                room,
                                &lane,
                                live,
                                prefix,
                                envelope,
                                token.as_deref(),
                            )
                            .await
                            .map_err(|e| Failed {
                                error: e,
                                acted: acted_before_retry,
                            })?;
                        (delivery, prompt_text) = self
                            .recovery_handoff(turn, envelope, &session, &[], "", NOT_FOUND_PREFACE)
                            .await;
                        continue;
                    }
                    if is_invalid_argument_acp_error(&err) {
                        if !retried_invalid_argument
                            && !cancelled
                            && self.is_repeated_invalid_argument(&lane, &session.id)
                        {
                            tracing::warn!(
                                %room,
                                %lane,
                                session = %session.id,
                                error = %err,
                                "ACP session/set_model repeatedly hit INVALID_ARGUMENT (400); retrying in a fresh session"
                            );
                            retried_invalid_argument = true;
                            session.close().await;
                            session = self
                                .restart_fresh_session(
                                    room,
                                    &lane,
                                    live,
                                    prefix,
                                    envelope,
                                    token.as_deref(),
                                )
                                .await
                                .map_err(|e| Failed {
                                    error: e,
                                    acted: acted_before_retry,
                                })?;
                            (delivery, prompt_text) = self
                                .recovery_handoff(
                                    turn,
                                    envelope,
                                    &session,
                                    &[],
                                    "",
                                    INVALID_ARGUMENT_PREFACE,
                                )
                                .await;
                            continue;
                        }
                        if retried_invalid_argument {
                            self.clear_kept_session_best_effort(room, &lane, envelope)
                                .await;
                        } else {
                            self.state()
                                .invalid_argument_sessions
                                .insert(lane.clone(), session.id.clone());
                        }
                    }
                    if is_not_found_acp_error(&err) {
                        self.clear_kept_session_best_effort(room, &lane, envelope)
                            .await;
                    }
                    session.close().await;
                    return Err(Failed {
                        error: err,
                        acted: acted_before_retry,
                    });
                }
                session.model.clone_from(&wanted);
            }
            let blocks = prompt_blocks_for_text(turn, &prompt_text).await;
            match self.read_turn(&mut session, turn, live, blocks).await {
                Ok(Some(reading)) => {
                    if let Some((refusal, before, did)) = reading.model_error() {
                        let cancelled =
                            turn.interrupt.is_cancelled() || turn.stopping.is_cancelled();
                        if refusal.is_not_found() && !retried_not_found && !cancelled {
                            tracing::warn!(
                                %room,
                                session = %session.id,
                                status = %refusal.status,
                                code = refusal.code,
                                message = %refusal.message,
                                acted = did,
                                "ACP turn hit NOT_FOUND (404); resetting to a fresh session with context handoff"
                            );
                            retried_not_found = true;
                            acted_before_retry |= did;
                            let prior_tools = reading.tool_calls_seen.clone();
                            session.close().await;
                            session = self
                                .restart_fresh_session(
                                    room,
                                    &lane,
                                    live,
                                    prefix,
                                    envelope,
                                    token.as_deref(),
                                )
                                .await
                                .map_err(|e| Failed {
                                    error: e,
                                    acted: acted_before_retry,
                                })?;
                            (delivery, prompt_text) = self
                                .recovery_handoff(
                                    turn,
                                    envelope,
                                    &session,
                                    &prior_tools,
                                    &before,
                                    NOT_FOUND_PREFACE,
                                )
                                .await;
                            continue;
                        }
                        if refusal.is_invalid_argument() {
                            if !retried_invalid_argument
                                && !cancelled
                                && self.is_repeated_invalid_argument(&lane, &session.id)
                            {
                                tracing::warn!(
                                    %room,
                                    %lane,
                                    session = %session.id,
                                    status = %refusal.status,
                                    code = refusal.code,
                                    message = %refusal.message,
                                    acted = did,
                                    "ACP turn repeatedly hit INVALID_ARGUMENT (400); resetting to a fresh session with context handoff"
                                );
                                retried_invalid_argument = true;
                                acted_before_retry |= did;
                                let prior_tools = reading.tool_calls_seen.clone();
                                session.close().await;
                                session = self
                                    .restart_fresh_session(
                                        room,
                                        &lane,
                                        live,
                                        prefix,
                                        envelope,
                                        token.as_deref(),
                                    )
                                    .await
                                    .map_err(|e| Failed {
                                        error: e,
                                        acted: acted_before_retry,
                                    })?;
                                (delivery, prompt_text) = self
                                    .recovery_handoff(
                                        turn,
                                        envelope,
                                        &session,
                                        &prior_tools,
                                        &before,
                                        INVALID_ARGUMENT_PREFACE,
                                    )
                                    .await;
                                continue;
                            }
                            if retried_invalid_argument {
                                self.clear_kept_session_best_effort(room, &lane, envelope)
                                    .await;
                            } else {
                                self.state()
                                    .invalid_argument_sessions
                                    .insert(lane.clone(), session.id.clone());
                            }
                        }
                        tracing::warn!(
                            %room,
                            %lane,
                            session = %session.id,
                            status = %refusal.status,
                            code = refusal.code,
                            message = %refusal.message,
                            "the ACP agent's model refused the turn"
                        );
                        session.close().await;
                        if refusal.is_not_found() {
                            self.clear_kept_session_best_effort(room, &lane, envelope)
                                .await;
                        }
                        let total_acted = acted_before_retry || did;
                        if !total_acted {
                            live.clear_trace();
                            live.text_start();
                            return Err(Failed::before(AcpError::Model(refusal)));
                        }
                        return Ok(Some(format_refusal_reply(&refusal, &before)));
                    }
                    envelope
                        .record_logged(
                            &session.id,
                            Engine::Acp,
                            &lane,
                            &session.prefix,
                            delivery.seen.as_ref(),
                        )
                        .await;
                    session.used_at = self.clock.now();
                    {
                        let mut state = self.state();
                        state.invalid_argument_sessions.remove(&lane);
                        state.open.insert(lane.clone(), session);
                    }
                    return Ok(reading.reply());
                }
                // Stopped: the turn ends without a reply.
                Ok(None) => {
                    if session.pipes.exited.is_cancelled() {
                        session.close().await;
                    } else {
                        envelope
                            .record_logged(
                                &session.id,
                                Engine::Acp,
                                &lane,
                                &session.prefix,
                                delivery.seen.as_ref(),
                            )
                            .await;
                        session.used_at = self.clock.now();
                        self.state().open.insert(lane.clone(), session);
                    }
                    return Ok(None);
                }
                Err(mut failure) => {
                    let cancelled = turn.interrupt.is_cancelled() || turn.stopping.is_cancelled();
                    if !retried_not_found
                        && !cancelled
                        && is_not_found_acp_error(&failure.failed.error)
                    {
                        tracing::warn!(
                            %room,
                            session = %session.id,
                            error = %failure.failed.error,
                            acted = failure.failed.acted,
                            "ACP session/prompt returned NOT_FOUND (404); resetting to a fresh session with context handoff"
                        );
                        retried_not_found = true;
                        acted_before_retry |= failure.failed.acted;
                        session.close().await;
                        session = self
                            .restart_fresh_session(
                                room,
                                &lane,
                                live,
                                prefix,
                                envelope,
                                token.as_deref(),
                            )
                            .await
                            .map_err(|e| Failed {
                                error: e,
                                acted: acted_before_retry,
                            })?;
                        (delivery, prompt_text) = self
                            .recovery_handoff(
                                turn,
                                envelope,
                                &session,
                                &failure.prior_tools,
                                &failure.prior_text,
                                NOT_FOUND_PREFACE,
                            )
                            .await;
                        continue;
                    }
                    if is_invalid_argument_acp_error(&failure.failed.error) {
                        if !retried_invalid_argument
                            && !cancelled
                            && self.is_repeated_invalid_argument(&lane, &session.id)
                        {
                            tracing::warn!(
                                %room,
                                %lane,
                                session = %session.id,
                                error = %failure.failed.error,
                                acted = failure.failed.acted,
                                "ACP session/prompt repeatedly returned INVALID_ARGUMENT (400); resetting to a fresh session with context handoff"
                            );
                            retried_invalid_argument = true;
                            acted_before_retry |= failure.failed.acted;
                            session.close().await;
                            session = self
                                .restart_fresh_session(
                                    room,
                                    &lane,
                                    live,
                                    prefix,
                                    envelope,
                                    token.as_deref(),
                                )
                                .await
                                .map_err(|e| Failed {
                                    error: e,
                                    acted: acted_before_retry,
                                })?;
                            (delivery, prompt_text) = self
                                .recovery_handoff(
                                    turn,
                                    envelope,
                                    &session,
                                    &failure.prior_tools,
                                    &failure.prior_text,
                                    INVALID_ARGUMENT_PREFACE,
                                )
                                .await;
                            continue;
                        }
                        if retried_invalid_argument {
                            self.clear_kept_session_best_effort(room, &lane, envelope)
                                .await;
                        } else {
                            self.state()
                                .invalid_argument_sessions
                                .insert(lane.clone(), session.id.clone());
                        }
                    }
                    if is_not_found_acp_error(&failure.failed.error) {
                        self.clear_kept_session_best_effort(room, &lane, envelope)
                            .await;
                    }
                    session.close().await;
                    failure.failed.acted |= acted_before_retry;
                    if !failure.failed.acted {
                        live.clear_trace();
                        live.text_start();
                    }
                    return Err(failure.failed);
                }
            }
        }
    }

    fn is_repeated_invalid_argument(&self, lane: &ExecutionLaneKey, session_id: &str) -> bool {
        self.state()
            .invalid_argument_sessions
            .get(lane)
            .is_some_and(|sid| sid == session_id)
    }

    /// Forgets `lane`'s kept session (its id, its ledger row) and, for interactive lanes, its
    /// room context usage.
    async fn reset_kept_session_state(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        envelope: &SessionEnvelope,
    ) -> Result<(), AcpError> {
        self.state().invalid_argument_sessions.remove(lane);
        let key = lane_kept_key(lane);
        if let Some(old) = self.settings.get(&key).await? {
            envelope.forget(&old).await;
        }
        self.settings.remove(&key).await?;
        if !matches!(lane, ExecutionLaneKey::BackgroundEvents { .. })
            && let Some(ctx) = self.room_context.get()
            && let Err(error) = ctx.clear(room).await
        {
            tracing::warn!(%room, %error, "failed clearing ACP room context before fresh session");
        }
        Ok(())
    }

    async fn clear_kept_session_best_effort(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        envelope: &SessionEnvelope,
    ) {
        if let Err(error) = self.reset_kept_session_state(room, lane, envelope).await {
            tracing::warn!(%room, %lane, %error, "failed clearing stale ACP session setting");
        }
    }

    async fn restart_fresh_session(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        live: &LiveSink,
        prefix: &StaticPrefix,
        envelope: &SessionEnvelope,
        token: Option<&str>,
    ) -> Result<Session, AcpError> {
        self.reset_kept_session_state(room, lane, envelope).await?;
        live.clear_trace();
        live.text_start();
        live.doing("Starting a fresh Gemini session");
        self.make_room(lane).await;
        let start_at = tokio::time::Instant::now();
        let mut session = self.start(room, lane, prefix, envelope, token).await?;
        live.timing().record_session_start(start_at.elapsed(), true);
        session.lost_kept = false;
        session.retired = false;
        Ok(session)
    }

    /// The turn's text, with the room's recent messages before it when a handover needs them
    /// and no card context can be assembled (no node service bound): the boot envelope holds
    /// them otherwise.
    fn without_cards(&self, turn: &Turn, handover: bool) -> String {
        if handover && self.nodes.get().is_none() {
            let history = room_history_fallback(turn);
            if !history.is_empty() {
                return format!("{history}\n\n{}", turn.prompt);
            }
        }
        turn.prompt.clone()
    }

    /// What the first turn of `session`, which replaced one that hit `NOT_FOUND (404)` or
    /// repeated `INVALID_ARGUMENT (400)`, sends: a boot envelope handing over the room's card and
    /// recent messages, what this turn had already done, then the turn's text.
    async fn recovery_handoff(
        &self,
        turn: &Turn,
        envelope: &SessionEnvelope,
        session: &Session,
        prior_tools: &[String],
        prior_text: &str,
        preface: &'static str,
    ) -> (Prepared, String) {
        use std::fmt::Write as _;
        let delivery = envelope
            .prepare_for_agent_with_scope(
                turn.room,
                turn.lane.agent(),
                Some(&session.id),
                Some(preface),
                turn.scope_snapshot.as_deref(),
            )
            .await;
        let mut out = String::new();
        let clean_prior = prior_text.trim();
        if !prior_tools.is_empty() || !clean_prior.is_empty() {
            out.push_str("(Work already attempted in this turn before the reset:");
            for step in prior_tools {
                write!(out, "\n- {step}").unwrap_or_default();
            }
            if !clean_prior.is_empty() {
                write!(
                    out,
                    "\n- Partial reply written: {}",
                    clip_chars(clean_prior, 500)
                )
                .unwrap_or_default();
            }
            out.push_str(
                "\nDo not repeat side-effecting actions that already completed; verify current \
                 state if needed and finish answering the request.)\n\n",
            );
        }
        out.push_str(&self.without_cards(turn, true));
        let text = envelope::wrap(&delivery.text, &out);
        (delivery, text)
    }

    /// Starts `lane`'s session: the agent, then the conversation kept for the lane resumed
    /// with the bytes it was started with (or a new one with `prefix`), and the server's MCP
    /// endpoint on `token`.
    async fn start(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        prefix: &StaticPrefix,
        envelope: &SessionEnvelope,
        token: Option<&str>,
    ) -> Result<Session, AcpError> {
        let launch = Launch {
            program: self.config.command.clone(),
            args: self.config.args.clone(),
            env: Vec::new(),
            env_remove: vec!["CLAUDECODE".to_owned()],
            env_remove_prefixed: Vec::new(),
            cwd: self.config.workdir.clone(),
            bridge: None,
        };
        let mut pipes = self.spawner.spawn(&launch)?;
        let (client, events) = wire::connect(&mut pipes);
        let started = tokio::time::timeout(
            START_WITHIN,
            self.open(&client, room, lane, prefix, envelope, token),
        )
        .await;
        let opened = match started {
            Ok(Ok(found)) => found,
            Ok(Err(error)) => {
                drop((client, events));
                pipes.close().await;
                return Err(error);
            }
            Err(_) => {
                drop((client, events));
                pipes.close().await;
                return Err(AcpError::Ended);
            }
        };
        tracing::info!(%room, %lane, session = %opened.id, "the lane's ACP session started");
        let made_with = fingerprint(&opened.prefix, token);
        Ok(Session {
            client,
            events,
            pipes,
            id: opened.id,
            prefix: StaticPrefix::new(opened.prefix, prefix.agent.clone()),
            made_with,
            model: opened.model,
            fresh_next_turn: opened.fresh,
            lost_kept: opened.lost_kept,
            retired: opened.retired,
            used_at: self.clock.now(),
        })
    }

    /// Opens `lane`'s session on `client`: initialized, then the conversation kept for the
    /// lane resumed with its frozen prefix (or a new one with `prefix`, kept), and the server's
    /// MCP endpoint on `token`. A kept one made under an older prefix epoch is retired: a new
    /// one is made in its place.
    async fn open(
        &self,
        client: &Client,
        room: RoomId,
        lane: &ExecutionLaneKey,
        prefix: &StaticPrefix,
        envelope: &SessionEnvelope,
        token: Option<&str>,
    ) -> Result<OpenedRoomSession, AcpError> {
        client
            .initialize()
            .await
            .map_err(|e| wire::acp_error("initialize", &e))?;
        let cwd = self
            .config
            .workdir
            .as_ref()
            .map_or_else(|| ".".to_owned(), |dir| dir.display().to_string());
        let named = |model: Option<&str>| {
            model
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        let key = lane_kept_key(lane);
        let mut replaced_kept = false;
        let mut retired = false;
        if let Some(kept) = self.settings.get(&key).await? {
            match envelope.frozen_prefix(Some(&kept), prefix).await? {
                Frozen::Retire => {
                    tracing::info!(%room, %lane, session = kept, "retiring an ACP session made under an older prefix epoch");
                    envelope.forget(&kept).await;
                    retired = true;
                }
                frozen => {
                    let text = match frozen {
                        Frozen::Stored(text) => text,
                        Frozen::Built | Frozen::Retire => prefix.text.clone(),
                    };
                    let params = wire::session_params(&cwd, &self.config.mcp_url, token, &text);
                    match client.resume_session(&kept, &params).await {
                        Ok(resumed) => {
                            return Ok(OpenedRoomSession {
                                id: kept,
                                model: named(resumed.current_model()),
                                prefix: text,
                                fresh: false,
                                lost_kept: false,
                                retired: false,
                            });
                        }
                        Err(error) if error.rpc_message().is_some() => {
                            replaced_kept = true;
                            envelope.forget(&kept).await;
                            let message = error.rpc_message().unwrap_or_default();
                            tracing::info!(%room, %lane, %message, "the kept ACP session wasn't resumed: a new one");
                        }
                        Err(error) => return Err(wire::acp_error("session/resume", &error)),
                    }
                }
            }
        }
        let params = wire::session_params(&cwd, &self.config.mcp_url, token, &prefix.text);
        let made = client
            .new_session(&params)
            .await
            .map_err(|e| wire::acp_error("session/new", &e))?;
        self.settings.set(&key, &made.id).await?;
        if (replaced_kept || retired)
            && !matches!(lane, ExecutionLaneKey::BackgroundEvents { .. })
            && let Some(ctx) = self.room_context.get()
            && let Err(error) = ctx.clear(room).await
        {
            tracing::warn!(%room, %error, "failed clearing stale ACP room context");
        }
        let model = named(made.current_model());
        Ok(OpenedRoomSession {
            id: made.id,
            model,
            prefix: prefix.text.clone(),
            fresh: true,
            lost_kept: replaced_kept,
            retired,
        })
    }

    /// Sends the turn's prompt and reads the session until its end: what it wrote, or none
    /// when the turn was stopped.
    async fn read_turn(
        &self,
        session: &mut Session,
        turn: &Turn,
        live: &LiveSink,
        blocks: Vec<Value>,
    ) -> Result<Option<Reading>, Box<ReadFailure>> {
        let mut answer: PendingPrompt = match session.client.send_prompt(&session.id, blocks).await
        {
            Ok(answer) => answer,
            Err(error) => {
                return Err(Box::new(ReadFailure {
                    failed: Failed::before(wire::acp_error("session/prompt", &error)),
                    prior_tools: Vec::new(),
                    prior_text: String::new(),
                }));
            }
        };
        let stop_watcher = CancellationToken::new();
        let watcher = SubagentWatcher::prepare(
            self.transcripts_dir.clone(),
            session.id.clone(),
            &stop_watcher,
        );
        let activity = Activity::new(live.clone()).suppress_no_reply(turn.suppress_no_reply());
        let model = session.model.clone().or_else(|| self.config.model.clone());
        let mut reading = Reading::new(activity, Some(watcher), model);
        reading.session_id = Some(session.id.clone());
        reading.fresh_session = std::mem::take(&mut session.fresh_next_turn);
        let mut cancelled_at: Option<tokio::time::Instant> = None;
        // Once the agent's events end, only the prompt's answer (its failure) is left.
        let mut listening = true;
        loop {
            let heard = if let Some(at) = cancelled_at {
                let deadline = at + CANCEL_GRACE;
                tokio::select! {
                    biased;
                    event = session.events.recv(), if listening => Heard::Event(event),
                    done = &mut answer => Heard::Done(done),
                    () = tokio::time::sleep_until(deadline) => {
                        tracing::warn!(room = %turn.room, "the ACP agent didn't end a stopped turn: closing its session");
                        stop_watcher.cancel();
                        session.pipes.stop.cancel();
                        return Ok(None);
                    }
                }
            } else {
                let watcher_active = reading
                    .watcher
                    .as_ref()
                    .is_some_and(SubagentWatcher::is_active);
                tokio::select! {
                    biased;
                    event = session.events.recv(), if listening => Heard::Event(event),
                    done = &mut answer => Heard::Done(done),
                    update = async {
                        if let Some(w) = reading.watcher.as_mut() {
                            w.recv().await
                        } else {
                            None
                        }
                    }, if watcher_active => {
                        if let Some(update) = update {
                            apply_transcript_update(&mut reading.activity, update);
                        }
                        continue;
                    }
                    () = stopped(turn) => {
                        stop_watcher.cancel();
                        if let Err(error) = session.client.cancel(&session.id).await {
                            tracing::info!(room = %turn.room, %error, "the ACP agent was gone when its turn was stopped");
                        }
                        cancelled_at = Some(tokio::time::Instant::now());
                        continue;
                    }
                }
            };
            match heard {
                Heard::Event(Some(event)) => {
                    self.on_event(turn.room, &turn.lane, event, &mut reading)
                        .await;
                }
                Heard::Event(None) => listening = false,
                Heard::Done(done) => {
                    stop_watcher.cancel();
                    // What the agent sent before its answer is read first.
                    while let Ok(event) = session.events.try_recv() {
                        self.on_event(turn.room, &turn.lane, event, &mut reading)
                            .await;
                    }
                    return self
                        .finish_prompt_response(
                            turn.room,
                            &turn.lane,
                            done,
                            cancelled_at.is_some(),
                            reading,
                        )
                        .await;
                }
            }
        }
    }

    /// Takes one thing the agent sent during a turn into its reading.
    async fn on_event(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        event: Event,
        reading: &mut Reading,
    ) {
        match event {
            Event::Update { update, .. } => {
                if update.get("sessionUpdate").and_then(Value::as_str) == Some("usage_update") {
                    self.on_usage_update(room, lane, &update, reading).await;
                } else {
                    on_update(&update, reading);
                }
            }
            Event::Request(request) if request.method() == "session/request_permission" => {
                wire::answer_permission(request, true).await;
            }
            Event::Request(request) => wire::not_offered(request).await,
            _ => {}
        }
    }

    async fn finish_prompt_response(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        result: Result<PromptAnswer, opensecond_acp::Error>,
        cancelled: bool,
        mut reading: Reading,
    ) -> Result<Option<Reading>, Box<ReadFailure>> {
        match result {
            Ok(done) => {
                self.on_prompt_usage(room, lane, &done.raw, &reading).await;
                if done.stop_reason == StopReason::Cancelled || cancelled {
                    Ok(None)
                } else {
                    reading.activity.finish();
                    Ok(Some(reading))
                }
            }
            Err(error) => {
                let prior_text = reading
                    .reply()
                    .filter(|r| AcpModelError::split_from_text(r).is_none())
                    .unwrap_or_default();
                let acted = !reading.tool_calls_seen.is_empty() || !prior_text.is_empty();
                let prior_tools = reading.tool_calls_seen;
                Err(Box::new(ReadFailure {
                    failed: Failed {
                        error: wire::acp_error("session/prompt", &error),
                        acted,
                    },
                    prior_tools,
                    prior_text,
                }))
            }
        }
    }

    /// Closes the session idle longest (never a pinned lane such as Main's, never `lane`'s,
    /// never one in a turn) while the open ones, those in a turn included, would be more than
    /// [`AcpConfig::max_sessions`] with `lane`'s. When every other one is pinned or in a turn,
    /// `lane`'s starts anyway.
    async fn make_room(&self, lane: &ExecutionLaneKey) {
        let closing = {
            let mut state = self.state();
            let Rooms { open, busy, .. } = &mut *state;
            let mut evicted = Vec::new();
            loop {
                let others = open
                    .keys()
                    .chain(busy.iter())
                    .filter(|other| *other != lane)
                    .collect::<HashSet<_>>()
                    .len();
                if others < self.config.max_sessions.max(1) {
                    break;
                }
                let oldest = open
                    .iter()
                    .filter(|(idle, _)| {
                        !is_pinned_lane(idle) && *idle != lane && !busy.contains(*idle)
                    })
                    .min_by_key(|(_, session)| session.used_at)
                    .map(|(idle, _)| idle.clone());
                let Some(oldest) = oldest else {
                    tracing::debug!(
                        %lane,
                        others,
                        "every other ACP session is pinned or in a turn"
                    );
                    break;
                };
                if let Some(session) = open.remove(&oldest) {
                    tracing::info!(lane = %oldest, "closed an ACP session to make room");
                    evicted.push(session);
                }
            }
            evicted
        };
        for session in closing {
            session.close().await;
        }
    }

    /// Closes the sessions idle for [`IDLE`] (never pinned lanes such as Main).
    pub fn close_idle(&self) {
        let now = self.clock.now();
        let mut state = self.state();
        let lanes: Vec<ExecutionLaneKey> = state
            .open
            .iter()
            .filter(|(lane, session)| {
                should_evict_idle(lane, now.duration_since(session.used_at), IDLE)
            })
            .map(|(lane, _)| lane.clone())
            .collect();
        for lane in lanes {
            if let Some(session) = state.open.remove(&lane) {
                tracing::info!(%lane, "an idle ACP session closed");
                drop(session);
            }
        }
    }

    /// Closes every session, and resolves once they have ended.
    pub async fn close_all(&self) {
        let sessions: Vec<Session> = self.state().open.drain().map(|(_, s)| s).collect();
        for session in sessions {
            session.close().await;
        }
    }

    async fn on_usage_update(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        update: &Value,
        reading: &mut Reading,
    ) {
        let Some((used, size, update_model)) = parse_acp_usage_update(update) else {
            return;
        };
        if let Some(model) = update_model {
            reading.model = Some(model);
        }
        reading.usage_updates = reading.usage_updates.saturating_add(1);
        let (max_tokens, estimated) = match size {
            Some(s) => (s, false),
            None => (fallback_context_window(reading.model.as_deref()), true),
        };
        reading.last_usage = Some(RecordedAcpUsage {
            used,
            max: max_tokens,
            estimated,
        });
        if matches!(lane, ExecutionLaneKey::BackgroundEvents { .. }) {
            return;
        }
        let Some(service) = self.room_context.get() else {
            return;
        };
        if let Err(error) = service
            .record_usage(
                room,
                ContextInput {
                    used_tokens: used,
                    max_tokens,
                    input_tokens: None,
                    cache_read_tokens: None,
                    cache_write_tokens: None,
                    model: reading.model.clone(),
                    estimated,
                },
            )
            .await
        {
            tracing::warn!(%room, %error, "failed persisting ACP usage_update context");
        }
    }

    async fn on_prompt_usage(
        &self,
        room: RoomId,
        lane: &ExecutionLaneKey,
        done: &Value,
        reading: &Reading,
    ) {
        let Some(service) = self.room_context.get() else {
            return;
        };
        let pu = parse_acp_prompt_usage(done);
        let recorded_context = if matches!(lane, ExecutionLaneKey::BackgroundEvents { .. }) {
            reading.last_usage.map(|prev| prev.used).or_else(|| {
                let pu = pu.as_ref()?;
                let used =
                    if pu.input.is_some() || pu.cache_read.is_some() || pu.cache_write.is_some() {
                        pu.input
                            .unwrap_or(0)
                            .saturating_add(pu.cache_read.unwrap_or(0))
                            .saturating_add(pu.cache_write.unwrap_or(0))
                    } else if let Some(total) = pu.total {
                        total.saturating_sub(pu.output.saturating_add(pu.thought))
                    } else {
                        0
                    };
                (used > 0).then_some(used)
            })
        } else {
            self.record_prompt_context(service, room, reading, pu.as_ref())
                .await
        };
        let cache_read_tokens = pu.as_ref().and_then(|p| p.cache_read).unwrap_or(0);
        let cache_write_tokens = pu.as_ref().and_then(|p| p.cache_write).unwrap_or(0);
        let output_tokens = pu
            .as_ref()
            .map_or(0, |p| p.output.saturating_add(p.thought));
        let context_tokens = recorded_context.unwrap_or(0);
        let input_tokens = pu.as_ref().and_then(|p| p.input).unwrap_or_else(|| {
            context_tokens
                .saturating_sub(cache_read_tokens)
                .saturating_sub(cache_write_tokens)
        });
        if context_tokens == 0
            && input_tokens == 0
            && cache_read_tokens == 0
            && cache_write_tokens == 0
            && output_tokens == 0
        {
            return;
        }
        let turn = opensecond_core::room_context::TurnUsage {
            room,
            session_id: reading.session_id.clone(),
            at: self.clock.now(),
            input_tokens,
            cache_read_tokens,
            cache_write_tokens,
            cache_write_1h_tokens: 0,
            output_tokens,
            api_calls: reading.usage_updates.max(1),
            context_tokens,
            model: reading.model.clone(),
            compacted: false,
            fresh_session: reading.fresh_session,
            tool_outputs: reading.tool_outputs.clone(),
        };
        if let Err(error) = service.record_turn(turn).await {
            tracing::warn!(%room, %error, "failed keeping the ACP turn's token counts");
        }
    }

    async fn record_prompt_context(
        &self,
        service: &RoomContextService,
        room: RoomId,
        reading: &Reading,
        pu: Option<&AcpPromptUsage>,
    ) -> Option<u64> {
        let mut recorded_context = reading.last_usage.map(|prev| prev.used);
        let Some(pu) = pu else {
            return recorded_context;
        };
        if let Some(prev) = reading.last_usage {
            let (max_tokens, estimated) = if prev.estimated
                && let Some(size) = pu.size
            {
                (size, false)
            } else {
                (prev.max, prev.estimated)
            };
            let breakdown_sum = pu
                .input
                .unwrap_or(0)
                .saturating_add(pu.cache_read.unwrap_or(0))
                .saturating_add(pu.cache_write.unwrap_or(0));
            let has_valid_breakdown =
                (pu.input.is_some() || pu.cache_read.is_some() || pu.cache_write.is_some())
                    && breakdown_sum <= prev.used;
            let upgraded_window = prev.estimated && !estimated;
            if has_valid_breakdown || upgraded_window {
                let (input_tokens, cache_read_tokens, cache_write_tokens) = if has_valid_breakdown {
                    (pu.input, pu.cache_read, pu.cache_write)
                } else {
                    (None, None, None)
                };
                if let Err(error) = service
                    .record_usage(
                        room,
                        ContextInput {
                            used_tokens: prev.used,
                            max_tokens,
                            input_tokens,
                            cache_read_tokens,
                            cache_write_tokens,
                            model: reading.model.clone(),
                            estimated,
                        },
                    )
                    .await
                {
                    tracing::warn!(%room, %error, "failed updating ACP prompt usage breakdown");
                }
            }
            return recorded_context;
        }
        let used_tokens =
            if pu.input.is_some() || pu.cache_read.is_some() || pu.cache_write.is_some() {
                pu.input
                    .unwrap_or(0)
                    .saturating_add(pu.cache_read.unwrap_or(0))
                    .saturating_add(pu.cache_write.unwrap_or(0))
            } else if let Some(total) = pu.total {
                total.saturating_sub(pu.output.saturating_add(pu.thought))
            } else {
                0
            };
        if used_tokens > 0 {
            recorded_context = Some(used_tokens);
            let (max_tokens, estimated) = match pu.size {
                Some(size) => (size, false),
                None => (fallback_context_window(reading.model.as_deref()), true),
            };
            if let Err(error) = service
                .record_usage(
                    room,
                    ContextInput {
                        used_tokens,
                        max_tokens,
                        input_tokens: pu.input,
                        cache_read_tokens: pu.cache_read,
                        cache_write_tokens: pu.cache_write,
                        model: reading.model.clone(),
                        estimated,
                    },
                )
                .await
            {
                tracing::warn!(%room, %error, "failed persisting ACP prompt fallback usage");
            }
        }
        recorded_context
    }
}

#[derive(Debug, PartialEq, Eq)]
struct AcpPromptUsage {
    input: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    output: u64,
    thought: u64,
    total: Option<u64>,
    size: Option<u64>,
}

fn parse_acp_usage_update(update: &Value) -> Option<(u64, Option<u64>, Option<String>)> {
    if update.get("sessionUpdate").and_then(Value::as_str) != Some("usage_update") {
        return None;
    }
    let used = update
        .get("used")
        .or_else(|| update.get("usedTokens"))
        .and_then(Value::as_u64)?;
    let size = update
        .get("size")
        .or_else(|| update.get("maxTokens"))
        .or_else(|| update.get("contextWindow"))
        .and_then(Value::as_u64)
        .filter(|&s| s > 0);
    let model = update
        .get("model")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    Some((used, size, model))
}

fn parse_acp_prompt_usage(done: &Value) -> Option<AcpPromptUsage> {
    let usage = done.get("usage")?.as_object()?;
    let pick = |keys: &[&str]| {
        keys.iter()
            .find_map(|k| usage.get(*k).and_then(Value::as_u64))
    };
    let input = pick(&["inputTokens", "input_tokens"]);
    let cache_read = pick(&[
        "cachedReadTokens",
        "cacheReadInputTokens",
        "cache_read_input_tokens",
    ]);
    let cache_write = pick(&[
        "cachedWriteTokens",
        "cacheCreationInputTokens",
        "cache_creation_input_tokens",
    ]);
    let output = pick(&["outputTokens", "output_tokens"]).unwrap_or(0);
    let thought = pick(&["thoughtTokens", "thought_tokens"]).unwrap_or(0);
    let total = pick(&["totalTokens", "total_tokens"]);
    let size = pick(&["size", "contextWindow", "context_window", "maxTokens"])
        .or_else(|| {
            done.get("contextWindow")
                .or_else(|| done.get("size"))
                .and_then(Value::as_u64)
        })
        .filter(|&s| s > 0);
    if input.is_none() && cache_read.is_none() && cache_write.is_none() && total.is_none() {
        return None;
    }
    Some(AcpPromptUsage {
        input,
        cache_read,
        cache_write,
        output,
        thought,
        total,
        size,
    })
}

/// What a turn's reading heard next.
enum Heard {
    /// Something the agent sent on its own; none once its events have ended.
    Event(Option<Event>),
    /// The prompt's answer.
    Done(Result<PromptAnswer, opensecond_acp::Error>),
}

/// Marks a room in a turn while it lives.
struct Busy<'a> {
    assistant: &'a AcpAssistant,
    lane: ExecutionLaneKey,
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.assistant.state().busy.remove(&self.lane);
    }
}

/// Resolves when `turn` is to stop: the owner stopped it, or the server is shutting down.
async fn stopped(turn: &Turn) {
    tokio::select! {
        () = turn.interrupt.cancelled() => {}
        () = turn.stopping.cancelled() => {}
    }
}

/// A hash of what a session starts with, so a change to either starts it again.
fn fingerprint(prompt: &str, token: Option<&str>) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    prompt.hash(&mut hasher);
    token.hash(&mut hasher);
    hasher.finish()
}

/// The turn's prompt as content blocks: `text`, then the pictures attached to `turn`.
async fn prompt_blocks_for_text(turn: &Turn, text: &str) -> Vec<Value> {
    let mut blocks = vec![json!({ "type": "text", "text": text })];
    for file in &turn.files {
        if file.file.kind != FileKind::Image || file.file.size > IMAGE_BYTES {
            continue;
        }
        let Some(mime) = image_type(&file.file.stored_name) else {
            continue;
        };
        match tokio::fs::read(&file.path).await {
            Ok(bytes) => {
                use base64::Engine as _;
                let data = base64::engine::general_purpose::STANDARD.encode(bytes);
                blocks.push(json!({ "type": "image", "mimeType": mime, "data": data }));
            }
            Err(error) => {
                tracing::warn!(%error, "an attached picture wasn't read for the ACP agent");
            }
        }
    }
    blocks
}

struct OpenedRoomSession {
    id: String,
    model: Option<String>,
    /// The system prompt bytes it runs with.
    prefix: String,
    fresh: bool,
    lost_kept: bool,
    /// A kept session made under an older prefix epoch was retired for it.
    retired: bool,
}

struct ReadFailure {
    failed: Failed,
    prior_tools: Vec<String>,
    prior_text: String,
}

fn is_not_found_acp_error(error: &AcpError) -> bool {
    match error {
        AcpError::Refused { message, .. } => is_not_found_error(message),
        AcpError::Model(refusal) => refusal.is_not_found(),
        _ => false,
    }
}

fn is_invalid_argument_acp_error(error: &AcpError) -> bool {
    match error {
        AcpError::Refused { message, .. } => is_invalid_argument_error(message),
        AcpError::Model(refusal) => refusal.is_invalid_argument(),
        _ => false,
    }
}

fn refusal_note(refusal: &AcpModelError) -> String {
    if refusal.is_limit() {
        format!("{refusal}. Switch this room to Claude from the model in its header to keep going.")
    } else if refusal.is_not_found() {
        format!(
            "{refusal}. Google didn't say more. The next message starts Gemini again on a fresh \
             session; if it's refused again, switch this room to Claude from the model in its \
             header."
        )
    } else {
        format!(
            "{refusal}. Google didn't say more. The next message starts Gemini again on this \
             conversation; if it's refused again, switch this room to Claude from the model in \
             its header."
        )
    }
}

fn format_refusal_reply(refusal: &AcpModelError, before: &str) -> String {
    let note = refusal_note(refusal);
    if before.is_empty() {
        note
    } else {
        format!("{before}\n\n{note}")
    }
}

fn clip_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((idx, _)) => format!("{}...", &text[..idx]),
        None => text.to_owned(),
    }
}

fn room_history_fallback(turn: &Turn) -> String {
    let mut selected = Vec::new();
    let mut total_chars = 0usize;
    for msg in turn.history.iter().rev() {
        if msg.id == turn.said.id {
            continue;
        }
        let trimmed = msg.text.trim();
        let pure_refusal = AcpModelError::split_from_text(trimmed).is_some_and(|(err, before)| {
            (err.is_not_found() || err.is_invalid_argument()) && before.is_empty()
        }) || (is_invalid_argument_error(trimmed)
            && trimmed.starts_with("Gemini refused this request:"));
        if trimmed.is_empty() || pure_refusal {
            continue;
        }
        let speaker = match msg.author {
            Author::User => "User",
            Author::Assistant => "Assistant",
            Author::Event => "Event",
        };
        let line = format!("[{speaker}] {}", clip_chars(trimmed, 500));
        let line_chars = line.chars().count() + 1;
        if !selected.is_empty() && total_chars + line_chars > 4000 {
            break;
        }
        total_chars += line_chars;
        selected.push(line);
        if selected.len() >= 12 {
            break;
        }
    }
    selected.reverse();
    selected.join("\n")
}

/// The type of a picture called `name`, when the agent takes it.
fn image_type(name: &str) -> Option<&'static str> {
    let extension = name.rsplit('.').next()?.to_ascii_lowercase();
    match extension.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "webp" => Some("image/webp"),
        "heic" => Some("image/heic"),
        _ => None,
    }
}

/// Takes one `session/update` into the turn's reading, and says on its live value what it shows.
fn on_update(update: &Value, reading: &mut Reading) {
    match update.get("sessionUpdate").and_then(Value::as_str) {
        Some("agent_message_chunk") => {
            let text = chunk_text(update);
            if text.is_empty() {
                return;
            }
            reading.in_thinking = false;
            reading.acted = true;
            if let Some(piece) = reading.pieces.last_mut() {
                if piece.is_empty() {
                    let trimmed = text.trim_start();
                    if !trimmed.is_empty() {
                        piece.push_str(trimmed);
                        reading.activity.text_start();
                        reading.activity.text_delta(trimmed);
                    }
                } else {
                    piece.push_str(text);
                    reading.activity.text_delta(text);
                }
            }
        }
        Some("agent_thought_chunk") => {
            let text = chunk_text(update);
            if reading.in_thinking {
                if !text.is_empty() {
                    reading.activity.think_delta(text);
                }
            } else if !text.trim().is_empty() {
                reading.in_thinking = true;
                reading.activity.think_start();
                reading.activity.think_delta(text.trim_start());
            }
        }
        Some("tool_call") => on_tool_call(update, reading),
        Some("tool_call_update") => on_tool_call_update(update, reading),
        Some("plan") => {
            if let Some((source, items)) = parse_acp_plan(update) {
                reading.activity.set_plan(&source, items);
            }
        }
        _ => {}
    }
}

fn apply_transcript_update(activity: &mut Activity, update: TranscriptUpdate) {
    match update {
        TranscriptUpdate::Attached {
            call_id,
            conversation_id,
        } => {
            activity.subagent_attach_conversation(&call_id, conversation_id);
        }
        TranscriptUpdate::Progress {
            call_id,
            step,
            model,
            increment_tool,
        } => {
            activity.subagent_progress(&call_id, step, model, increment_tool);
        }
        TranscriptUpdate::Ended { call_id, failed } => {
            activity.subagent_ended(&call_id, failed);
        }
    }
}

fn handle_plan_tool(call: &Call, reading: &mut Reading) -> bool {
    if bare_name(&call.name) == "update_steps" || reading.plan_calls.contains(&call.id) {
        reading.plan_calls.insert(call.id.clone());
        if let Some((source, items)) = parse_tool_plan(&call.name, &call.input) {
            reading.activity.set_plan(&source, items);
        }
        if call.ended.is_some() {
            reading.plan_calls.remove(&call.id);
            reading.calls.remove(&call.id);
        }
        return true;
    }
    false
}

fn maybe_track_subagent_start(call: &Call, reading: &mut Reading) {
    if call.kind != LiveStepKind::Subagent {
        return;
    }
    if reading.started_subagents.insert(call.id.clone()) {
        reading.activity.subagent_started(
            &call.id,
            call.subagent_role
                .clone()
                .unwrap_or_else(|| call.line.clone()),
            call.subagent_model.clone(),
        );
        if bare_name(&call.name) == "invoke_subagent"
            && let Some(watcher) = reading.watcher.as_mut()
        {
            watcher.track_spawn(call.id.clone());
        }
    }
}

fn maybe_track_subagent_end(call: &Call, failed: bool, reading: &mut Reading) {
    if call.kind != LiveStepKind::Subagent {
        return;
    }
    // `invoke_subagent` completes immediately once launched asynchronously; only fail-on-launch
    // ends its LiveSubagent early, otherwise the transcript watcher / finish() completes it.
    if bare_name(&call.name) == "invoke_subagent" && !failed {
        return;
    }
    reading.activity.subagent_ended(&call.id, failed);
}

fn on_tool_call(update: &Value, reading: &mut Reading) {
    reading.in_thinking = false;
    reading.acted = true;
    let was_known = update
        .get("toolCallId")
        .and_then(Value::as_str)
        .is_some_and(|id| reading.calls.contains_key(id));
    let Some(call) = Reading::read_call(&mut reading.calls, reading.activity.private(), update)
    else {
        return;
    };
    if handle_plan_tool(&call, reading) {
        return;
    }
    if !was_known && reading.tool_calls_seen.len() < 12 {
        reading.tool_calls_seen.push(call.line.clone());
    }
    if call.private_hit {
        reading.activity.mark_private(&call.id);
    }
    maybe_track_subagent_start(&call, reading);
    reading.activity.call_started_with(
        &call.id,
        call.line.clone(),
        call.kind.clone(),
        call.detail.clone(),
    );
    if let Some(failed) = call.ended {
        record_acp_tool_output(&call, reading);
        reading
            .activity
            .call_ended_with(&call.id, failed, call.outcome.as_ref());
        maybe_track_subagent_end(&call, failed, reading);
    }
    if reading
        .pieces
        .last()
        .is_some_and(|piece| !piece.trim().is_empty())
    {
        reading.pieces.push(String::new());
    }
}

fn on_tool_call_update(update: &Value, reading: &mut Reading) {
    let was_known = update
        .get("toolCallId")
        .and_then(Value::as_str)
        .is_some_and(|id| reading.calls.contains_key(id));
    let Some(call) = Reading::read_call(&mut reading.calls, reading.activity.private(), update)
    else {
        return;
    };
    if handle_plan_tool(&call, reading) {
        return;
    }
    if !was_known {
        reading.acted = true;
        if reading.tool_calls_seen.len() < 12 {
            reading.tool_calls_seen.push(call.line.clone());
        }
    }
    if call.private_hit {
        reading.activity.mark_private(&call.id);
    }
    maybe_track_subagent_start(&call, reading);
    if let Some(failed) = call.ended {
        record_acp_tool_output(&call, reading);
        reading
            .activity
            .call_ended_with(&call.id, failed, call.outcome.as_ref());
        maybe_track_subagent_end(&call, failed, reading);
        reading.calls.remove(&call.id);
    } else {
        reading
            .activity
            .call_changed_with(&call.id, call.line, call.detail, call.private_hit);
    }
}

fn record_acp_tool_output(call: &Call, reading: &mut Reading) {
    if call.kind == LiveStepKind::Subagent {
        return;
    }
    let Some(output) = call.outcome.as_ref().and_then(|o| o.output.as_deref()) else {
        return;
    };
    let chars = output.chars().count();
    reading
        .tool_outputs
        .push(u32::try_from(chars.div_ceil(4).max(1)).unwrap_or(u32::MAX));
}

/// What is known of a tool call after one of its updates.
struct Call {
    id: String,
    name: String,
    input: Value,
    line: String,
    kind: LiveStepKind,
    subagent_role: Option<String>,
    subagent_model: Option<String>,
    detail: Option<StepDetail>,
    outcome: Option<ToolOutcome>,
    private_hit: bool,
    /// It ended: whether it failed.
    ended: Option<bool>,
}

impl Reading {
    /// Takes a `tool_call` or `tool_call_update` into what is known of its call.
    fn read_call(
        calls: &mut HashMap<String, serde_json::Map<String, Value>>,
        private: &PrivatePaths,
        update: &Value,
    ) -> Option<Call> {
        let id = update.get("toolCallId").and_then(Value::as_str)?.to_owned();
        let known = calls.entry(id.clone()).or_default();
        if let Value::Object(fields) = update {
            for (key, value) in fields {
                if !value.is_null() {
                    known.insert(key.clone(), value.clone());
                }
            }
        }
        let field = |key: &str| known.get(key).and_then(Value::as_str);
        let name = field("name").unwrap_or_default().to_owned();
        let title = field("title").map(str::to_owned);
        let input = known
            .get("rawInput")
            .or_else(|| known.get("args"))
            .cloned()
            .unwrap_or(Value::Null);
        let line = tool_label(&name, &input, title.as_deref());
        let kind = tool_kind(&name);
        let (subagent_role, subagent_model) = if kind == LiveStepKind::Subagent {
            let (role, model) = subagent_meta(&name, &input, title.as_deref());
            (Some(role), model)
        } else {
            (None, None)
        };
        let (detail, outcome, private_hit) = extract_acp_call(known, private);
        let ended = match field("status") {
            Some("completed") => Some(false),
            Some("failed") => Some(true),
            _ => None,
        };
        Some(Call {
            id,
            name,
            input,
            line,
            kind,
            subagent_role,
            subagent_model,
            detail,
            outcome,
            private_hit,
            ended,
        })
    }
}

/// The text of a message or thought chunk (its `content`, a text block), or nothing.
fn chunk_text(update: &Value) -> &str {
    update
        .get("content")
        .filter(|content| content.get("type").and_then(Value::as_str) == Some("text"))
        .and_then(|content| content.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::services::live::LiveHub;
    use crate::services::live_steps::THINKING;

    /// The status line, live value, and answer so far, after each of `updates`, read in one turn.
    fn shown_with_live(
        updates: &[Value],
    ) -> (
        Vec<Option<String>>,
        Reading,
        Vec<String>,
        opensecond_api::live::Live,
    ) {
        let hub = LiveHub::default();
        let room = RoomId::MAIN;
        let mut reading = Reading::new(Activity::new(LiveSink::new(hub.clone(), room)), None, None);
        let lines = updates
            .iter()
            .map(|update| {
                on_update(update, &mut reading);
                hub.now(room).and_then(|live| live.doing)
            })
            .collect();
        let live = hub.now(room).unwrap_or_default();
        let trail = live
            .steps
            .iter()
            .map(|step| format!("{} {} {}", step.status, step.kind, step.label))
            .collect();
        (lines, reading, trail, live)
    }

    fn shown(updates: &[Value]) -> (Vec<Option<String>>, Reading, Vec<String>) {
        let (lines, reading, trail, _) = shown_with_live(updates);
        (lines, reading, trail)
    }

    /// A status line, as [`shown`] gives them.
    #[expect(clippy::unnecessary_wraps, reason = "the shape `shown` gives")]
    fn line(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    #[test]
    fn a_turn_s_thoughts_calls_and_their_ends_move_the_status_line() {
        // A turn as the agent sends it (its fields as they come, outputs left out).
        let run = json!({ "CommandLine": "ls -la", "WaitMsBeforeAsync": 5000,
            "toolSummary": "List directory contents" });
        let (lines, reading, trail, live) = shown_with_live(&[
            json!({ "sessionUpdate": "session_info_update", "title": "Execute Shell Commands" }),
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text",
                "text": "Request requires structuring a multi-step execution plan.\n\n" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c-1", "name": "update_steps",
                "status": "in_progress", "kind": "other", "title": "Run update_steps",
                "rawInput": { "steps": [{ "status": "in_progress", "title": "List the files" }] } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c-1",
                "name": "update_steps", "status": "completed", "kind": "other",
                "title": "Run update_steps" }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c-2", "name": "run_command",
                "args": run, "status": "in_progress", "kind": "execute", "title": "ls -la",
                "rawInput": run }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c-2",
                "name": "run_command", "status": "completed", "kind": "execute",
                "title": "ls -la", "rawInput": run, "rawOutput": { "output": "total 12" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c-3", "name": "read_file",
                "status": "in_progress", "kind": "read", "title": "File notes.txt",
                "locations": [{ "path": "/tmp/work/notes.txt" }],
                "rawInput": { "Path": "/tmp/work/notes.txt" } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c-3",
                "status": "completed" }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "c-4",
                "name": "mcp_opensecond_task", "status": "in_progress", "kind": "other",
                "title": "Run mcp_opensecond_task", "rawInput": { "id": 12 } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "c-4",
                "status": "failed" }),
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text",
                "text": "**Wrapping up**\n\nAll steps are done." } }),
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text",
                "text": "More reasoning, no heading." } }),
            json!({ "sessionUpdate": "agent_message_chunk", "content": { "type": "text",
                "text": "All done." } }),
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text",
                "text": "**Checking**" } }),
        ]);
        assert_eq!(
            lines,
            [
                None,
                line(THINKING),
                line("List the files"),
                line("List the files"),
                line("List directory contents"),
                line(THINKING),
                line("Reading notes.txt"),
                line(THINKING),
                line("Reading T-12"),
                line(THINKING),
                line("Wrapping up"),
                // A stretch's heading stays while it goes on.
                line("Wrapping up"),
                line("Wrapping up"),
                // Once the answer is being written, thinking doesn't move the line.
                line("Wrapping up"),
            ]
        );
        assert!(reading.acted);
        assert_eq!(reading.reply().as_deref(), Some("All done."));
        assert!(reading.calls.is_empty());
        assert_eq!(live.plan.len(), 1);
        assert_eq!(live.plan[0].title, "List the files");
        assert_eq!(
            trail,
            [
                "done tool List directory contents",
                "done tool Reading notes.txt",
                "failed tool Reading T-12",
            ]
        );
    }

    #[test]
    fn a_call_s_update_can_tell_more_and_parallel_calls_end_in_any_order() {
        let (lines, _, trail) = shown(&[
            json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "status": "pending",
                "title": "Run read_file" }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a",
                "name": "read_file", "rawInput": { "Path": "/x/main.rs" } }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "b", "name": "search_web",
                "status": "in_progress", "rawInput": { "query": "acp spec" } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a",
                "status": "in_progress", "rawInput": { "Path": "/x/lib.rs" } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "b",
                "status": "completed" }),
            json!({ "sessionUpdate": "agent_thought_chunk", "content": { "type": "text",
                "text": "Still reading." } }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "a",
                "status": "completed" }),
            json!({ "sessionUpdate": "tool_call_update", "toolCallId": "zzz",
                "status": "completed" }),
        ]);
        assert_eq!(
            lines,
            [
                line("Reading a file"),
                line("Reading main.rs"),
                line("Searching the web: acp spec"),
                // Not the latest call: it changes quietly.
                line("Searching the web: acp spec"),
                line("Reading lib.rs"),
                line("Reading lib.rs"),
                line(THINKING),
                line(THINKING),
            ]
        );
        assert_eq!(
            trail,
            [
                "done tool Reading lib.rs",
                "done tool Searching the web: acp spec",
            ]
        );
    }

    #[test]
    fn a_plan_s_step_in_progress_shows_between_calls() {
        let (lines, _, trail, live) = shown_with_live(&[
            json!({ "sessionUpdate": "plan", "entries": [
                { "content": "Read the code", "priority": "high", "status": "completed" },
                { "content": "write the fix", "priority": "high", "status": "in_progress" },
            ] }),
            json!({ "sessionUpdate": "tool_call", "toolCallId": "a", "name": "edit_file",
                "status": "in_progress", "rawInput": { "Path": "/x/fix.rs" } }),
            json!({ "sessionUpdate": "plan", "entries": [
                { "content": "Test it", "priority": "high", "status": "in_progress" },
            ] }),
            json!({ "sessionUpdate": "plan", "entries": [] }),
        ]);
        assert_eq!(
            lines,
            [
                line("Write the fix"),
                line("Editing fix.rs"),
                line("Editing fix.rs"),
                line("Editing fix.rs"),
            ]
        );
        assert_eq!(trail, ["running tool Editing fix.rs"]);
        assert_eq!(live.plan, Vec::new());
    }

    #[test]
    fn invoke_subagent_launch_ack_keeps_subagent_running() {
        let (_, _, _, live) = shown_with_live(&[
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "sub-1",
                "name": "invoke_subagent",
                "status": "in_progress",
                "rawInput": { "Role": "Code Researcher", "Model": "flash_lite" }
            }),
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "sub-1",
                "name": "invoke_subagent",
                "status": "completed"
            }),
        ]);
        assert_eq!(live.subagents.len(), 1);
        assert_eq!(live.subagents[0].role, "Code Researcher");
        assert_eq!(live.subagents[0].model.as_deref(), Some("flash_lite"));
        assert_eq!(
            live.subagents[0].status,
            opensecond_api::live::LiveSubagentStatus::Running
        );
    }

    #[test]
    fn parses_acp_usage_update_and_prompt_usage() {
        assert_eq!(
            parse_acp_usage_update(&json!({
                "sessionUpdate": "usage_update",
                "used": 14_388,
                "size": 1_000_000,
                "model": "gemini-pro-orchestrator-neon"
            })),
            Some((
                14_388,
                Some(1_000_000),
                Some("gemini-pro-orchestrator-neon".to_owned())
            ))
        );
        assert_eq!(
            parse_acp_usage_update(&json!({
                "sessionUpdate": "usage_update",
                "used": 9000
            })),
            Some((9000, None, None))
        );
        assert_eq!(
            parse_acp_prompt_usage(&json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 4000,
                    "cachedReadTokens": 1000,
                    "cachedWriteTokens": 500,
                    "outputTokens": 200,
                    "thoughtTokens": 100,
                    "totalTokens": 5800
                }
            })),
            Some(AcpPromptUsage {
                input: Some(4000),
                cache_read: Some(1000),
                cache_write: Some(500),
                output: 200,
                thought: 100,
                total: Some(5800),
                size: None,
            })
        );
    }

    #[derive(Debug)]
    struct NoopSpawner;

    impl CliSpawner for NoopSpawner {
        fn spawn(&self, launch: &Launch) -> Result<CliPipes, SpawnError> {
            Err(SpawnError {
                program: launch.program.display().to_string(),
                source: std::io::Error::other("unused in unit test"),
            })
        }
    }

    async fn acp_test_harness() -> (
        tempfile::TempDir,
        RoomId,
        opensecond_db::Database,
        RoomContextService,
        LiveHub,
        AcpAssistant,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("acp-turns.db")).unwrap();
        let db = opensecond_db::Database::connect(&url).await.unwrap();
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let room = db.rooms().create("ACP", t0).await.unwrap().id;
        let clock = Arc::new(opensecond_core::SystemClock);
        let live = LiveHub::default();
        let context = RoomContextService::new(
            db.room_context(),
            db.settings(),
            live.clone(),
            Arc::clone(&clock) as Arc<dyn Clock>,
        )
        .with_turn_log(db.turn_usage());

        let acp = AcpAssistant::new(
            AcpConfig {
                command: PathBuf::from("agy"),
                args: Vec::new(),
                model: Some("gemini-pro-orchestrator-neon".to_owned()),
                workdir: None,
                mcp_url: "http://127.0.0.1:0/mcp".to_owned(),
                max_sessions: 1,
            },
            Arc::new(NoopSpawner),
            db.settings(),
            clock,
        );
        acp.use_room_context(context.clone());
        (dir, room, db, context, live, acp)
    }

    #[tokio::test]
    async fn acp_prompt_usage_records_room_turn_usage_and_tool_outputs() {
        let (_dir, room, db, context, live, acp) = acp_test_harness().await;

        let mut reading = Reading::new(
            Activity::new(LiveSink::new(live, room)),
            None,
            Some("gemini-pro-orchestrator-neon".to_owned()),
        );
        reading.session_id = Some("acp-s-1".to_owned());
        reading.fresh_session = true;

        on_update(
            &json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "tc-1",
                "name": "read_file",
                "status": "in_progress",
                "rawInput": { "Path": "src/lib.rs" }
            }),
            &mut reading,
        );
        on_update(
            &json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": "tc-1",
                "status": "completed",
                "rawOutput": { "output": "fn main() { /* 40 chars of tool output */ }" }
            }),
            &mut reading,
        );
        let dm_lane = ExecutionLaneKey::DirectDm {
            room_id: room,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        acp.on_usage_update(
            room,
            &dm_lane,
            &json!({
                "sessionUpdate": "usage_update",
                "used": 14_388,
                "size": 1_000_000,
                "model": "gemini-pro-orchestrator-neon"
            }),
            &mut reading,
        )
        .await;
        acp.on_prompt_usage(
            room,
            &dm_lane,
            &json!({
                "stopReason": "end_turn",
                "usage": {
                    "inputTokens": 4_000,
                    "cachedReadTokens": 9_000,
                    "cachedWriteTokens": 1_388,
                    "outputTokens": 200,
                    "thoughtTokens": 100
                }
            }),
            &reading,
        )
        .await;

        let rows = db
            .turn_usage()
            .since(Timestamp::from_second(0).unwrap())
            .await
            .unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.room, room);
        assert_eq!(row.session_id.as_deref(), Some("acp-s-1"));
        assert_eq!(row.input_tokens, 4_000);
        assert_eq!(row.cache_read_tokens, 9_000);
        assert_eq!(row.cache_write_tokens, 1_388);
        assert_eq!(row.output_tokens, 300);
        assert_eq!(row.api_calls, 1);
        assert_eq!(row.context_tokens, 14_388);
        assert_eq!(row.model.as_deref(), Some("gemini-pro-orchestrator-neon"));
        assert!(row.fresh_session);
        assert_eq!(row.tool_outputs, 1);
        assert!(row.tool_output_tokens >= 10);

        let held = context.take_turn(room).expect("hook copy held");
        assert_eq!(held.cache_read_tokens, 9_000);
        assert_eq!(held.tool_outputs.len(), 1);
    }

    #[test]
    fn reading_model_error_tracks_acted_before_not_found() {
        let text = |s: &str| {
            json!({
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": s }
            })
        };
        let not_found = "\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n";

        let (_, alone, _) = shown(&[text(not_found)]);
        let (err, before, did) = alone.model_error().unwrap();
        assert!(err.is_not_found());
        assert_eq!((before.as_str(), did), ("", false));

        let (_, after_tool, _) = shown(&[
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "c-1",
                "name": "read_file",
                "rawInput": { "Path": "src/lib.rs" },
                "status": "completed"
            }),
            text("\n"),
            text(not_found),
        ]);
        let (err, before, did) = after_tool.model_error().unwrap();
        assert!(err.is_not_found());
        assert_eq!((before.as_str(), did), ("", true));
        assert_eq!(after_tool.tool_calls_seen.len(), 1);

        let (_, with_prose, _) = shown(&[text("Half an answer.\n"), text(not_found)]);
        let (err, before, did) = with_prose.model_error().unwrap();
        assert!(err.is_not_found());
        assert_eq!((before.as_str(), did), ("Half an answer.", true));

        let (_, mention, _) = shown(&[text(
            "All done. NOT_FOUND (code 404): Requested entity was not found.",
        )]);
        assert!(mention.model_error().is_none());
    }

    fn dummy_session(id: &str, used_at: Timestamp) -> Session {
        let (in_tx, _in_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel();
        let exited = CancellationToken::new();
        exited.cancel();
        let mut pipes = CliPipes {
            input: in_tx,
            output: out_rx,
            stop: CancellationToken::new(),
            exited,
            killed: CancellationToken::new(),
        };
        let (client, events) = wire::connect(&mut pipes);
        Session {
            client,
            events,
            pipes,
            id: id.to_owned(),
            prefix: StaticPrefix::new(
                String::new(),
                opensecond_core::agents::AgentId::MAIN.as_str().to_owned(),
            ),
            made_with: 0,
            model: None,
            fresh_next_turn: false,
            lost_kept: false,
            retired: false,
            used_at,
        }
    }

    async fn acp_with_clock(
        max_sessions: usize,
        t0: Timestamp,
    ) -> (
        tempfile::TempDir,
        Arc<opensecond_core::ManualClock>,
        AcpAssistant,
    ) {
        let dir = tempfile::tempdir().unwrap();
        let url =
            opensecond_db::DatabaseUrl::from_path(&dir.path().join("acp-lifecycle.db")).unwrap();
        let db = opensecond_db::Database::connect(&url).await.unwrap();
        let clock = Arc::new(opensecond_core::ManualClock::new(t0));
        let acp = AcpAssistant::new(
            AcpConfig {
                command: PathBuf::from("agy"),
                args: Vec::new(),
                model: None,
                workdir: None,
                mcp_url: "http://127.0.0.1:0/mcp".to_owned(),
                max_sessions,
            },
            Arc::new(NoopSpawner),
            db.settings(),
            Arc::clone(&clock) as Arc<dyn Clock>,
        );
        (dir, clock, acp)
    }

    #[tokio::test]
    async fn close_idle_keeps_pinned_main_and_evicts_non_main_rooms() {
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let (_dir, clock, acp) = acp_with_clock(4, t0).await;

        let main_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let atlas_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::new(2),
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let birch_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::new(3),
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };

        {
            let mut state = acp.state();
            state
                .open
                .insert(main_lane.clone(), dummy_session("s-main", t0));
            state
                .open
                .insert(atlas_lane.clone(), dummy_session("s-atlas", t0));
            state.open.insert(
                birch_lane.clone(),
                dummy_session("s-birch", t0 + jiff::SignedDuration::from_mins(10)),
            );
        }

        // At 29 minutes, nothing has reached SERVER_IDLE_TIMEOUT (30m).
        clock.advance(jiff::SignedDuration::from_mins(29));
        acp.close_idle();
        assert_eq!(acp.state().open.len(), 3);

        // At 30 minutes, Atlas is evicted, Birch (idle 20m) stays, and Main stays pinned.
        clock.advance(jiff::SignedDuration::from_mins(1));
        acp.close_idle();
        {
            let state = acp.state();
            assert!(
                state.open.contains_key(&main_lane),
                "Main stays pinned warm"
            );
            assert!(
                !state.open.contains_key(&atlas_lane),
                "Atlas evicted at 30m idle"
            );
            assert!(
                state.open.contains_key(&birch_lane),
                "Birch only idle 20m so far"
            );
        }

        // Even hours later, Main stays open while Birch is evicted.
        clock.advance(jiff::SignedDuration::from_hours(4));
        acp.close_idle();
        let state = acp.state();
        assert!(
            state.open.contains_key(&main_lane),
            "Main never closes on idle"
        );
        assert!(!state.open.contains_key(&birch_lane));
    }

    #[tokio::test]
    async fn make_room_never_evicts_pinned_main_and_evicts_oldest_non_main() {
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let (_dir, _clock, acp) = acp_with_clock(2, t0).await;

        let main_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let atlas_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::new(2),
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let birch_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::new(3),
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };

        // Main is older than Atlas, yet Atlas must be evicted when Birch needs a slot.
        {
            let mut state = acp.state();
            state
                .open
                .insert(main_lane.clone(), dummy_session("s-main", t0));
            state.open.insert(
                atlas_lane.clone(),
                dummy_session("s-atlas", t0 + jiff::SignedDuration::from_mins(5)),
            );
            state.busy.insert(birch_lane.clone());
        }

        acp.make_room(&birch_lane).await;
        {
            let state = acp.state();
            assert!(
                state.open.contains_key(&main_lane),
                "Main must not be evicted by make_room even when oldest"
            );
            assert!(
                !state.open.contains_key(&atlas_lane),
                "Oldest non-Main session should be evicted"
            );
        }

        // When only Main is open (even with max_sessions == 1), Main is never evicted.
        let (_dir1, _clock1, acp1) = acp_with_clock(1, t0).await;
        {
            let mut state = acp1.state();
            state
                .open
                .insert(main_lane.clone(), dummy_session("s-main", t0));
            state.busy.insert(atlas_lane.clone());
        }
        acp1.make_room(&atlas_lane).await;
        assert!(
            acp1.state().open.contains_key(&main_lane),
            "Main stays open when every other session is pinned"
        );
    }

    #[test]
    fn lane_kept_key_isolates_background_events_from_direct_dm() {
        let dm = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let bg_main = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let bg_specialist = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::new(5),
            agent_id: opensecond_core::agents::AgentId::parse("lead").unwrap(),
        };
        assert_eq!(lane_kept_key(&dm).name(), "acpSession:1");
        assert_eq!(lane_kept_key(&bg_main).name(), "acpSession:event:1");
        assert_eq!(
            lane_kept_key(&bg_specialist).name(),
            "acpSession:event:5:agent:lead"
        );
    }

    #[tokio::test]
    async fn close_idle_evicts_main_background_events_while_keeping_direct_dm_pinned() {
        let t0 = Timestamp::from_second(1_800_000_000).unwrap();
        let (_dir, clock, acp) = acp_with_clock(4, t0).await;

        let main_dm = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let main_bg = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };

        {
            let mut state = acp.state();
            state
                .open
                .insert(main_dm.clone(), dummy_session("s-main", t0));
            state
                .open
                .insert(main_bg.clone(), dummy_session("s-event", t0));
        }

        clock.advance(jiff::SignedDuration::from_mins(30));
        acp.close_idle();
        let state = acp.state();
        assert!(
            state.open.contains_key(&main_dm),
            "DirectDm Main stays pinned"
        );
        assert!(
            !state.open.contains_key(&main_bg),
            "BackgroundEvents Main evicts on idle"
        );
    }

    #[tokio::test]
    async fn background_events_usage_records_turn_without_overwriting_room_context() {
        let (_dir, room, db, context, live, acp) = acp_test_harness().await;

        let dm_lane = ExecutionLaneKey::DirectDm {
            room_id: room,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let bg_lane = ExecutionLaneKey::BackgroundEvents {
            room_id: room,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };

        let mut dm_reading = Reading::new(
            Activity::new(LiveSink::new(live.clone(), room)),
            None,
            Some("gemini-4-neon-high".to_owned()),
        );
        dm_reading.session_id = Some("acp-dm".to_owned());
        acp.on_usage_update(
            room,
            &dm_lane,
            &json!({
                "sessionUpdate": "usage_update",
                "used": 12_000,
                "size": 1_000_000,
                "model": "gemini-4-neon-high"
            }),
            &mut dm_reading,
        )
        .await;
        acp.on_prompt_usage(
            room,
            &dm_lane,
            &json!({
                "stopReason": "end_turn",
                "usage": { "inputTokens": 12_000, "outputTokens": 100 }
            }),
            &dm_reading,
        )
        .await;

        let mut bg_reading = Reading::new(
            Activity::new(LiveSink::new(live, room)),
            None,
            Some("gemini-4-neon-low".to_owned()),
        );
        bg_reading.session_id = Some("acp-event".to_owned());
        acp.on_usage_update(
            room,
            &bg_lane,
            &json!({
                "sessionUpdate": "usage_update",
                "used": 450_000,
                "size": 1_000_000,
                "model": "gemini-4-neon-low"
            }),
            &mut bg_reading,
        )
        .await;
        acp.on_prompt_usage(
            room,
            &bg_lane,
            &json!({
                "stopReason": "end_turn",
                "usage": { "inputTokens": 450_000, "outputTokens": 50 }
            }),
            &bg_reading,
        )
        .await;

        let meter = context
            .get(room)
            .await
            .unwrap()
            .expect("interactive context present");
        assert_eq!(meter.used_tokens, 12_000);
        assert_eq!(meter.model.as_deref(), Some("gemini-4-neon-high"));

        let rows = db
            .turn_usage()
            .since(Timestamp::from_second(0).unwrap())
            .await
            .unwrap();
        assert_eq!(
            rows.len(),
            2,
            "both interactive and background turns recorded"
        );
    }

    #[derive(Debug, Default)]
    struct ScriptedAcpSpawner {
        next_session: std::sync::atomic::AtomicUsize,
        set_models: Arc<Mutex<Vec<(String, String)>>>,
        prompts: Arc<Mutex<Vec<(String, String)>>>,
    }

    impl CliSpawner for ScriptedAcpSpawner {
        fn spawn(&self, _launch: &Launch) -> Result<CliPipes, SpawnError> {
            let session_num = self
                .next_session
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let session_id = format!("acp-s-{session_num}");
            let (in_tx, mut in_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let (out_tx, out_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
            let stop = CancellationToken::new();
            let exited = CancellationToken::new();
            let killed = CancellationToken::new();
            let exited_bg = exited.clone();
            let set_models = Arc::clone(&self.set_models);
            let prompts = Arc::clone(&self.prompts);
            tokio::spawn(async move {
                while let Some(line) = in_rx.recv().await {
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    let id = msg["id"].clone();
                    let method = msg["method"].as_str().unwrap_or_default();
                    let reply = |result: Value| {
                        json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
                    };
                    match method {
                        "initialize" => {
                            drop(out_tx.send(reply(json!({ "protocolVersion": 1 }))));
                        }
                        "session/new" => {
                            drop(out_tx.send(reply(json!({ "sessionId": session_id }))));
                        }
                        "session/resume" => {
                            drop(out_tx.send(reply(json!({}))));
                        }
                        "session/set_model" => {
                            let sid = msg["params"]["sessionId"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            let model = msg["params"]["modelId"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            set_models.lock().unwrap().push((sid, model));
                            drop(out_tx.send(reply(json!({}))));
                        }
                        "session/prompt" => {
                            let sid = msg["params"]["sessionId"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            let text = msg["params"]["prompt"][0]["text"]
                                .as_str()
                                .unwrap_or_default()
                                .to_owned();
                            prompts.lock().unwrap().push((sid.clone(), text));
                            let update = json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": sid,
                                    "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": format!("ok:{sid}") }
                                    }
                                }
                            })
                            .to_string();
                            drop(out_tx.send(update));
                            drop(out_tx.send(reply(json!({ "stopReason": "end_turn" }))));
                        }
                        _ => {}
                    }
                }
                exited_bg.cancel();
            });
            Ok(CliPipes {
                input: in_tx,
                output: out_rx,
                stop,
                exited,
                killed,
            })
        }
    }

    fn make_acp_test_turn(
        clock: &dyn Clock,
        id: i64,
        text: &str,
        is_event: bool,
        lane: ExecutionLaneKey,
    ) -> Turn {
        Turn {
            room: RoomId::MAIN,
            said: opensecond_core::message::Message {
                id: opensecond_core::MessageId::new(id),
                room: RoomId::MAIN,
                author: if is_event {
                    Author::Event
                } else {
                    Author::User
                },
                text: text.to_owned(),
                created_at: clock.now(),
                reply_to: None,
                author_agent_id: None,
                author_is_guest: false,
                hop: 0,
                run_id: None,
                client_id: None,
            },
            history: Vec::new(),
            files: Vec::new(),
            stopping: CancellationToken::new(),
            prompt: text.to_owned(),
            from_owner: !is_event,
            allow_no_reply: is_event,
            is_event,
            interrupt: CancellationToken::new(),
            agent_token: None,
            fresh_session: false,
            is_guest: false,
            lane,
            scope_snapshot: None,
        }
    }

    #[tokio::test]
    async fn acp_keeps_separate_sessions_and_models_for_direct_dm_and_background_events() {
        let dir = tempfile::tempdir().unwrap();
        let url = opensecond_db::DatabaseUrl::from_path(&dir.path().join("acp-lanes.db")).unwrap();
        let db = opensecond_db::Database::connect(&url).await.unwrap();
        let clock: Arc<dyn Clock> = Arc::new(opensecond_core::SystemClock);
        let spawner = Arc::new(ScriptedAcpSpawner::default());
        let acp = AcpAssistant::new(
            AcpConfig {
                command: PathBuf::from("agy"),
                args: Vec::new(),
                model: None,
                workdir: None,
                mcp_url: "http://127.0.0.1:0/mcp".to_owned(),
                max_sessions: 4,
            },
            Arc::clone(&spawner) as Arc<dyn CliSpawner>,
            db.settings(),
            Arc::clone(&clock),
        );
        let envelope = SessionEnvelope::new(
            db.rooms(),
            None,
            None,
            None,
            crate::services::session_envelope::Ledger::default(),
            Arc::clone(&clock),
        );
        let prefix = StaticPrefix::new(
            "system".to_owned(),
            opensecond_core::agents::AgentId::MAIN.as_str().to_owned(),
        );
        let live = LiveSink::new(LiveHub::default(), RoomId::MAIN);

        let dm_lane = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };
        let bg_lane = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::MAIN,
            agent_id: opensecond_core::agents::AgentId::MAIN,
        };

        // 1. Interactive DM turn on high model -> session acp-s-1.
        let r1 = acp
            .respond(
                &make_acp_test_turn(clock.as_ref(), 1, "hello", false, dm_lane.clone()),
                &live,
                &prefix,
                &envelope,
                Some("gemini-4-neon-high"),
            )
            .await
            .unwrap();
        assert_eq!(r1.as_deref(), Some("ok:acp-s-1"));

        // 2. Background Event turn on low model -> separate session acp-s-2.
        let r2 = acp
            .respond(
                &make_acp_test_turn(clock.as_ref(), 2, "Event: check-in", true, bg_lane.clone()),
                &live,
                &prefix,
                &envelope,
                Some("gemini-4-neon-low"),
            )
            .await
            .unwrap();
        assert_eq!(r2.as_deref(), Some("ok:acp-s-2"));

        // 3. Next interactive DM turn on high model -> reuses acp-s-1 with NO set_model flip!
        let r3 = acp
            .respond(
                &make_acp_test_turn(clock.as_ref(), 3, "follow-up", false, dm_lane.clone()),
                &live,
                &prefix,
                &envelope,
                Some("gemini-4-neon-high"),
            )
            .await
            .unwrap();
        assert_eq!(r3.as_deref(), Some("ok:acp-s-1"));

        assert_eq!(
            db.settings()
                .get(&SettingKey::<String>::new("acpSession:1"))
                .await
                .unwrap()
                .as_deref(),
            Some("acp-s-1")
        );
        assert_eq!(
            db.settings()
                .get(&SettingKey::<String>::new("acpSession:event:1"))
                .await
                .unwrap()
                .as_deref(),
            Some("acp-s-2")
        );
        assert_eq!(
            *spawner.set_models.lock().unwrap(),
            vec![
                ("acp-s-1".to_owned(), "gemini-4-neon-high".to_owned()),
                ("acp-s-2".to_owned(), "gemini-4-neon-low".to_owned()),
            ],
            "interactive session must never receive a set_model flip from background Event turns"
        );
        acp.close_all().await;
    }
}
