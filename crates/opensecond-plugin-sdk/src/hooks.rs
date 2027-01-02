//! Typed lifecycle hook payloads, traits, and capability-checked `HookRegistrar`.

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::task::{ProjectId, Status, TaskId};
use opensecond_core::{MessageId, RoomId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::PluginError;
use crate::manifest::{Capability, HookKind, PluginManifest};
use crate::sockets::{RoomDeletedHook, RunEventHook, SpaceDeletedHook};

/// Input passed to `before_turn_context` hooks prior to prompt dispatch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnContextInput {
    /// Target room receiving the turn.
    pub room: RoomId,
    /// Triggering message identifier.
    pub message_id: MessageId,
    /// Bounded preview of the incoming prompt text.
    pub prompt_preview: String,
    /// Linked task when the room is a task thread.
    pub active_task_id: Option<TaskId>,
    /// The project whose room it is, if any (`MemoryReader::project_name` names it).
    pub project: Option<ProjectId>,
    /// Remaining prompt token budget reserved for plugin context frames.
    pub remaining_token_budget: u32,
    /// Agent principal executing this turn, when known.
    pub actor_agent_id: Option<opensecond_core::agents::AgentId>,
    /// Mandatory fail-closed readable scope computed by `compute_readable_scope`.
    pub readable_scope: opensecond_core::memory::recall::ReadableScope,
    /// `true` when the room currently contains any cross-Space or bounded-thread Guest (strips
    /// private owner/host-Space context from host-agent turns inside that room too).
    pub has_guests_in_room: bool,
}

/// Prompt context contribution returned by a `before_turn_context` hook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextFrame {
    /// Plugin-unique frame identifier used for deterministic tie-breaking.
    pub id: String,
    /// Contributing plugin identifier.
    pub source_plugin: Cow<'static, str>,
    /// Priority score (higher packs earlier into `remaining_token_budget`).
    pub priority: u16,
    /// Estimated token cost checked against `remaining_token_budget`.
    pub estimated_tokens: u32,
    /// Plain/markdown context text injected into the turn prompt.
    pub content: String,
    /// Hint describing how many turns the frame remains relevant.
    pub ttl_turns: u8,
}

/// Coarse completion outcome of a room turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnOutcome {
    /// Assistant committed a reply message.
    Replied,
    /// Assistant returned `NO_REPLY` / empty reply.
    NoReply,
    /// Turn was cancelled by the user or shutdown drain.
    Stopped,
    /// Assistant returned an error or panicked.
    Failed,
}

/// Event delivered asynchronously to `after_turn` observers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnCompletedEvent {
    /// Room where the turn ran.
    pub room: RoomId,
    /// Triggering user or event message identifier.
    pub prompt_message_id: MessageId,
    /// Committed assistant message identifier when [`TurnOutcome::Replied`].
    pub reply_message_id: Option<MessageId>,
    /// Final turn outcome.
    pub outcome: TurnOutcome,
    /// Bounded preview of the assistant reply when present.
    pub reply_preview: Option<String>,
    /// Number of tool uses observed during the turn.
    pub tool_count: u32,
    /// Timestamp when the turn settled.
    pub completed_at: Timestamp,
    /// What the turn cost in tokens, when the engine reported it.
    pub usage: Option<opensecond_core::room_context::TurnUsage>,
    /// `true` when the turn was executed by a cross-Space or bounded-thread Guest (must never
    /// ingest into host-Space memory or cognition).
    pub author_is_guest: bool,
}

/// Task lifecycle mutation kind dispatched strictly after database commit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskLifecycleKind {
    /// New task created.
    Created,
    /// Task metadata changed without changing status.
    Updated,
    /// Task workflow status transitioned.
    StatusChanged,
    /// Full task plan replaced (`plan_set`).
    PlanSet,
    /// Individual task plan step modified or added (`plan_step`).
    PlanStepUpdated,
    /// Task ask posted to the owner.
    Asked,
    /// Owner answered or messaged a task ask.
    Answered,
    /// Task marked done (`task_done`).
    Done,
}

/// Post-commit task lifecycle event dispatched to `on_task_event` hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskLifecycleEvent {
    /// Affected task identifier.
    pub task_id: TaskId,
    /// Kind of mutation that committed.
    pub kind: TaskLifecycleKind,
    /// Current task status, if loaded.
    pub status: Option<Status>,
    /// Prior task status on status transitions.
    pub previous_status: Option<Status>,
    /// Current task title, if available.
    pub title: Option<String>,
    /// Optional concise summary or note.
    pub summary: Option<String>,
    /// Commit timestamp.
    pub occurred_at: Timestamp,
}

/// Normalized urgency level of an inbound [`SignalEvent`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalUrgency {
    /// Background informational signal.
    Low,
    /// Routine actionable signal.
    Normal,
    /// Time-sensitive or important signal.
    High,
    /// Immediate attention required.
    Critical,
}

/// Normalized inbound signal dispatched to `on_signal_event` hooks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignalEvent {
    /// Signal identifier.
    pub id: String,
    /// Originating producer (e.g., `"wake"`, `"messaging:important"`).
    pub source: String,
    /// Producer-defined signal kind.
    pub kind: String,
    /// Target room when scoped to a room.
    pub room: Option<RoomId>,
    /// External actor or sender label, if known.
    pub actor: Option<String>,
    /// Ingestion timestamp.
    pub timestamp: Timestamp,
    /// Normalized urgency.
    pub urgency: SignalUrgency,
    /// Human-readable summary of the signal.
    pub summary: String,
    /// Structured producer metadata.
    pub payload: Value,
}

/// One event waiting in a room, as the wake rule read it for a [`WakeGateInput`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakeGateEvent {
    /// The event's id.
    pub id: i64,
    /// Its kind (`thread`, `recheck`, `ask`, ...).
    pub kind: String,
    /// Its text.
    pub text: String,
    /// When it was told.
    pub at: Timestamp,
}

/// A room's batch of waiting events that the wake rule found due, passed to `wake_gate` hooks
/// before the room wakes (and before the wake counts against the hourly ceilings).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakeGateInput {
    /// The room.
    pub room: RoomId,
    /// Its waiting events, oldest first (at most one wake's worth).
    pub events: Vec<WakeGateEvent>,
    /// Now.
    pub now: Timestamp,
    /// The room's wakes in the last hour.
    pub wakes_last_hour: u32,
    /// Whether it is the owner's quiet hours.
    pub quiet: bool,
}

/// What a `wake_gate` hook says to do with a batch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WakeGateAction {
    /// Wake the room as usual.
    Wake,
    /// Wake it, framed to ask the owner one short question rather than act.
    Ask,
    /// Leave the events waiting until `until` or the room's next wake, whichever is first.
    Hold {
        /// The latest the events wait.
        until: Timestamp,
    },
}

/// A room woke for a batch: the message its turn reads, dispatched to `wake_gate` hooks so
/// they can match the turn's `after_turn` outcome to their verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WakePostedEvent {
    /// The room.
    pub room: RoomId,
    /// The event message the turn reads (its `after_turn` `prompt_message_id`).
    pub message_id: MessageId,
    /// The events it carries.
    pub event_ids: Vec<i64>,
    /// Whether it went out with the ask framing.
    pub asked: bool,
    /// When.
    pub at: Timestamp,
}

/// Packed frames and optional memory attributions returned by
/// [`BeforeTurnContextHook::before_turn_context_with_attributions`].
pub type TurnContextOutput = (
    Vec<ContextFrame>,
    Vec<opensecond_api::chat::MemoryAttribution>,
);

/// Concurrent pre-turn context hook (`before_turn_context`).
pub trait BeforeTurnContextHook: Send + Sync + fmt::Debug + 'static {
    /// Computes bounded `ContextFrame` entries for an upcoming turn.
    fn before_turn_context<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<Vec<ContextFrame>, PluginError>>;

    /// Computes bounded `ContextFrame` entries alongside optional structured
    /// [`opensecond_api::chat::MemoryAttribution`] provenance items.
    ///
    /// Existing plugins that implement only [`Self::before_turn_context`] inherit this default
    /// implementation with zero breaking changes.
    fn before_turn_context_with_attributions<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<TurnContextOutput, PluginError>> {
        Box::pin(async move {
            let frames = self.before_turn_context(input).await?;
            Ok((frames, Vec::new()))
        })
    }
}

/// Asynchronous post-turn observer hook (`after_turn`).
pub trait AfterTurnHook: Send + Sync + fmt::Debug + 'static {
    /// Observes a completed turn off the critical reply path.
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Post-commit task lifecycle observer hook (`on_task_event`).
pub trait OnTaskEventHook: Send + Sync + fmt::Debug + 'static {
    /// Reacts to a committed task change (never invoked inside a write transaction).
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Post-ingest inbound signal observer hook (`on_signal_event`).
pub trait OnSignalEventHook: Send + Sync + fmt::Debug + 'static {
    /// Reacts to an inbound signal event.
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Pre-wake gate (`wake_gate`): judges a room's due batch before it wakes the assistant.
///
/// The kernel calls it with a short timeout and fails open: an error, a panic or a late
/// answer wakes the room as if no gate were there.
pub trait WakeGateHook: Send + Sync + fmt::Debug + 'static {
    /// What to do with `input`'s batch.
    fn wake_gate<'a>(
        &'a self,
        input: &'a WakeGateInput,
    ) -> BoxFuture<'a, Result<WakeGateAction, PluginError>>;

    /// The room woke: `event` names the message its turn reads.
    fn wake_posted<'a>(
        &'a self,
        event: &'a WakePostedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>>;
}

/// Decision returned by a built-in `before_turn_compact` hook.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionCompactAction {
    /// Keep resuming the current session (off, shadow, or trigger held).
    Keep,
    /// Start a fresh session for this turn seeded with a compiled structured checkpoint.
    FreshSession {
        /// Structured Markdown checkpoint compiled from raw room history.
        checkpoint: String,
    },
}

/// Pre-turn compaction hook (`before_turn_compact`): built-in plugins only.
///
/// The kernel calls it before dispatching a turn with a short timeout and fails open to
/// [`SessionCompactAction::Keep`] on any error, panic, or timeout.
pub trait BeforeTurnCompactHook: Send + Sync + fmt::Debug + 'static {
    /// Evaluates whether the upcoming turn in `input.room` should keep its session or start a
    /// fresh session from a compiled checkpoint.
    fn before_turn_compact<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<SessionCompactAction, PluginError>>;
}

/// Collected hook registrations validated against one plugin's manifest.
#[derive(Debug, Default)]
pub struct HookRegistrations {
    /// Registered `before_turn_context` handlers.
    pub before_turn_context: Vec<Arc<dyn BeforeTurnContextHook>>,
    /// Registered `after_turn` handlers.
    pub after_turn: Vec<Arc<dyn AfterTurnHook>>,
    /// Registered `on_task_event` handlers.
    pub on_task_event: Vec<Arc<dyn OnTaskEventHook>>,
    /// Registered `on_signal_event` handlers.
    pub on_signal_event: Vec<Arc<dyn OnSignalEventHook>>,
    /// Registered `wake_gate` handlers.
    pub wake_gate: Vec<Arc<dyn WakeGateHook>>,
    /// Registered `before_turn_compact` handlers.
    pub before_turn_compact: Vec<Arc<dyn BeforeTurnCompactHook>>,
    /// Registered `on_run_event` handlers.
    pub on_run_event: Vec<Arc<dyn RunEventHook>>,
    /// Registered `on_room_deleted` handlers.
    pub on_room_deleted: Vec<Arc<dyn RoomDeletedHook>>,
    /// Registered `on_space_deleted` handlers.
    pub on_space_deleted: Vec<Arc<dyn SpaceDeletedHook>>,
}

/// Capability- and manifest-checked registrar passed to [`crate::plugin::OpenSecondPlugin::register_hooks`].
#[derive(Debug)]
pub struct HookRegistrar<'a> {
    manifest: &'a PluginManifest,
    registrations: HookRegistrations,
}

impl<'a> HookRegistrar<'a> {
    /// Creates a registrar bounded by `manifest`.
    #[must_use]
    pub fn new(manifest: &'a PluginManifest) -> Self {
        Self {
            manifest,
            registrations: HookRegistrations::default(),
        }
    }

    fn require(&self, hook: HookKind, capability: Capability) -> Result<(), PluginError> {
        if !self.manifest.has_hook(hook) {
            return Err(PluginError::HookNotDeclared {
                plugin_id: self.manifest.id.to_string(),
                hook,
            });
        }
        if !self.manifest.has_capability(capability) {
            return Err(PluginError::CapabilityDenied {
                plugin_id: self.manifest.id.to_string(),
                capability,
            });
        }
        Ok(())
    }

    /// Registers a `before_turn_context` hook (requires [`HookKind::BeforeTurnContext`] and
    /// [`Capability::InjectTurnContext`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_before_turn_context(
        &mut self,
        hook: Arc<dyn BeforeTurnContextHook>,
    ) -> Result<(), PluginError> {
        self.require(HookKind::BeforeTurnContext, Capability::InjectTurnContext)?;
        self.registrations.before_turn_context.push(hook);
        Ok(())
    }

    /// Registers an `after_turn` hook (requires [`HookKind::AfterTurn`] and
    /// [`Capability::ObserveTurns`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_after_turn(&mut self, hook: Arc<dyn AfterTurnHook>) -> Result<(), PluginError> {
        self.require(HookKind::AfterTurn, Capability::ObserveTurns)?;
        self.registrations.after_turn.push(hook);
        Ok(())
    }

    /// Registers an `on_task_event` hook (requires [`HookKind::OnTaskEvent`] and
    /// [`Capability::ReadTasks`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_task_event(&mut self, hook: Arc<dyn OnTaskEventHook>) -> Result<(), PluginError> {
        self.require(HookKind::OnTaskEvent, Capability::ReadTasks)?;
        self.registrations.on_task_event.push(hook);
        Ok(())
    }

    /// Registers an `on_signal_event` hook (requires [`HookKind::OnSignalEvent`] and
    /// [`Capability::ReadSignals`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_signal_event(&mut self, hook: Arc<dyn OnSignalEventHook>) -> Result<(), PluginError> {
        self.require(HookKind::OnSignalEvent, Capability::ReadSignals)?;
        self.registrations.on_signal_event.push(hook);
        Ok(())
    }

    /// Registers a `wake_gate` hook (requires [`HookKind::WakeGate`] and
    /// [`Capability::GateWakes`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_wake_gate(&mut self, hook: Arc<dyn WakeGateHook>) -> Result<(), PluginError> {
        self.require(HookKind::WakeGate, Capability::GateWakes)?;
        self.registrations.wake_gate.push(hook);
        Ok(())
    }

    /// Registers a `before_turn_compact` hook (requires [`HookKind::BeforeTurnCompact`] and
    /// [`Capability::CompactSessions`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_before_turn_compact(
        &mut self,
        hook: Arc<dyn BeforeTurnCompactHook>,
    ) -> Result<(), PluginError> {
        self.require(HookKind::BeforeTurnCompact, Capability::CompactSessions)?;
        self.registrations.before_turn_compact.push(hook);
        Ok(())
    }

    /// Registers an `on_run_event` hook (requires [`HookKind::OnRunEvent`] and
    /// [`Capability::ReadRooms`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_run_event(&mut self, hook: Arc<dyn RunEventHook>) -> Result<(), PluginError> {
        self.require(HookKind::OnRunEvent, Capability::ReadRooms)?;
        self.registrations.on_run_event.push(hook);
        Ok(())
    }

    /// Registers an `on_room_deleted` hook (requires [`HookKind::OnRoomDeleted`] and
    /// [`Capability::ReadRooms`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_room_deleted(&mut self, hook: Arc<dyn RoomDeletedHook>) -> Result<(), PluginError> {
        self.require(HookKind::OnRoomDeleted, Capability::ReadRooms)?;
        self.registrations.on_room_deleted.push(hook);
        Ok(())
    }

    /// Registers an `on_space_deleted` hook (requires [`HookKind::OnSpaceDeleted`] and
    /// [`Capability::ReadRooms`]).
    ///
    /// # Errors
    ///
    /// [`PluginError::HookNotDeclared`] or [`PluginError::CapabilityDenied`].
    pub fn on_space_deleted(&mut self, hook: Arc<dyn SpaceDeletedHook>) -> Result<(), PluginError> {
        self.require(HookKind::OnSpaceDeleted, Capability::ReadRooms)?;
        self.registrations.on_space_deleted.push(hook);
        Ok(())
    }

    /// Consumes the registrar and returns validated hook registrations.
    #[must_use]
    pub fn into_registrations(self) -> HookRegistrations {
        self.registrations
    }
}
