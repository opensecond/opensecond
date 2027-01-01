//! Saying something in a room, and the assistant's turn that answers it.
//!
//! A message is stored at once and the request answers straight away; the turn runs on its own
//! task, one turn at a time per room, at most [`MAX_WAITING`] per room at once (the one running
//! included). While it runs, the room's live value says what the assistant is doing
//! ([`LiveSink`]); at its end the reply (if any) is stored and the live value goes back to
//! `None`, which the live stream sends as `data: null`. A turn whose assistant fails or panics
//! ends the same way, with a short note in the chat instead of a reply.
//!
//! A restart never loses a turn of the person's. Each of their messages is marked in the
//! database while its turn has not ended ([`TurnMark`](opensecond_db::TurnMark)). On shutdown the
//! service first drains ([`TalkService::drain`]): no new turn starts, a turn still waiting gives
//! up its place, and a message said meanwhile is stored without one; both are marked interrupted.
//! The running turns get to finish ([`TalkService::drained`], up to a cap); a turn the shutdown
//! cuts off anyway (the cap reached, or its CLI stopped along with the server) is marked
//! interrupted too, never failed. At the next start [`TalkService::replay`] answers every message
//! so marked, or left waiting by a crash, as if it had just been said: once, and a replay cut off
//! again ends with the failure note. Then the server's own grace ([`TalkService::finish`]) is
//! for what is left.
//!
//! What answers is behind the [`Assistant`] trait: the agent runtime
//! ([`crate::services::claude`], a CLI session per room) when one is configured, [`Silent`]
//! (which answers nothing) otherwise.
//!
//! Besides the person's messages, the server's own events become turns ([`TalkService::post`]):
//! they show in the chat as event lines and reach the assistant as `Event: ...`. A turn can be
//! stopped ([`TalkService::interrupt`], the app's stop button) and every turn stopped at once
//! (pausing). Files the assistant sends during a turn ([`TalkService::send_file`]) go out with
//! its reply; a reply that is exactly `NO_REPLY` puts nothing in the chat (only a line in the
//! activity log). A reply to an event turn reaches the phones only outside quiet hours.

mod execution;
mod lifecycle;
mod messages;
mod queue;
mod quotes;
mod routing;
#[cfg(test)]
mod tests;
mod types;

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use opensecond_api::chat::{MessageBlock, SuggestedReply};
use opensecond_api::live::TurnEndReason;
use opensecond_api::time::Timestamp;
use opensecond_core::agents::VerifiedIdentity;
use opensecond_core::{Clock, MessageId, QueuedId, RoomId};
use opensecond_db::{
    AgentStore, EventStore, FileStore, MessageBlockStore, MessageProposalStore, MessageRefStore,
    MessageStore, MessageTraceStore, QueuedMessageStore, RoomStore, SettingStore,
    SuggestedReplyStore, TaskStore,
};
use tokio::sync::{Notify, watch};
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;

pub(crate) use quotes::{any_comment, normalize_quotes, replying_to_quotes, resolve_quotes};
pub(crate) use types::ExecutedTarget;
pub use types::{
    Assistant, AssistantError, LiveSink, MAX_WAITING, NO_REPLY, OwnerHeard, QUIET_TURN_LINE, Said,
    Silent, TalkError, TalkParts, Turn, TurnStart,
};

use crate::mcp::execution_tokens::ExecutionTokenRegistry;
use crate::services::activity::ActivityLog;
use crate::services::learning::LearningService;
use crate::services::live::LiveHub;
use crate::services::notes::NoteService;
use crate::services::private::PrivatePaths;
use crate::services::push::PushService;
use crate::services::quiet::QuietService;
use crate::services::uploads::{Attachment, UploadService};

/// Stores what the person says, runs the assistant's turns, and marks rooms seen.
#[derive(Clone, Debug)]
pub struct TalkService {
    pub(super) inner: Arc<Inner>,
}

type LaneCancelMap =
    HashMap<(RoomId, opensecond_core::agents::AgentId), Vec<(u64, CancellationToken)>>;

#[derive(Debug)]
pub(super) struct Inner {
    pub(super) messages: MessageStore,
    pub(super) rooms: RoomStore,
    pub(super) live: LiveHub,
    pub(super) clock: Arc<dyn Clock>,
    pub(super) assistant: Arc<dyn Assistant>,
    pub(super) stopping: CancellationToken,
    /// Cancelled when the server starts to drain (and with `stopping`): no new turn starts.
    pub(super) draining: CancellationToken,
    pub(super) push: PushService,
    pub(super) tokens: ExecutionTokenRegistry,
    pub(super) quiet: QuietService,
    pub(super) activity: ActivityLog,
    pub(super) refs: MessageRefStore,
    pub(super) traces: MessageTraceStore,
    pub(super) proposals: MessageProposalStore,
    pub(super) suggested_replies: SuggestedReplyStore,
    pub(super) blocks: MessageBlockStore,
    pub(super) settings: SettingStore,
    pub(super) notes: NoteService,
    pub(super) events: EventStore,
    pub(super) learning: LearningService,
    pub(super) agents: AgentStore,
    pub(super) tasks: TaskStore,
    pub(super) files: FileStore,
    pub(super) held: QueuedMessageStore,
    pub(super) uploads: UploadService,
    pub(super) private: PrivatePaths,
    pub(super) targets: OnceLock<crate::services::room_target::RoomTargetService>,
    pub(super) transfer: OnceLock<crate::services::transfer::TransferService>,
    pub(super) hooks: OnceLock<crate::plugins::HookBus>,
    pub(super) turn_usage: OnceLock<crate::services::room_context::RoomContextService>,
    pub(super) heard: OnceLock<Arc<dyn OwnerHeard>>,
    pub(super) agent_turns: OnceLock<crate::services::agent_turns::AgentTurns>,
    pub(super) browser: OnceLock<crate::services::browser::BrowserService>,
    pub(super) sync: OnceLock<crate::services::sync::SyncService>,
    pub(super) issues: OnceLock<crate::services::issues::IssuesService>,
    pub(super) decorators: OnceLock<crate::plugins::PluginStateRegistry>,
    pub(super) redelivered: Mutex<std::collections::HashSet<MessageId>>,
    pub(super) tracker: TaskTracker,
    pub(super) turns: Mutex<HashMap<(RoomId, TurnQueueKind), RoomTurns>>,
    pub(super) lane_cancels: Mutex<LaneCancelMap>,
    pub(super) next_cancel_id: std::sync::atomic::AtomicU64,
    pub(super) in_flight: watch::Sender<usize>,
    pub(super) pushing: watch::Sender<usize>,
}

/// Scheduling class separating interactive turns from background `Event:` turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum TurnQueueKind {
    Interactive,
    BackgroundEvent,
}

/// A held message of the person's, as its room's queue shows it.
#[derive(Debug)]
pub(super) struct QueuedUserMeta {
    pub(super) id: QueuedId,
    pub(super) preview: String,
    pub(super) text: String,
    pub(super) at: Timestamp,
    pub(super) files: Vec<Attachment>,
}

#[derive(Debug)]
pub(super) struct QueuedEntry {
    pub(super) seq: u64,
    pub(super) user: Option<QueuedUserMeta>,
    pub(super) cancel: CancellationToken,
}

#[derive(Debug)]
pub(super) struct RoomTurns {
    pub(super) active: bool,
    pub(super) queue: VecDeque<QueuedEntry>,
    pub(super) next_seq: u64,
    pub(super) notify: Arc<Notify>,
    pub(super) count: usize,
    pub(super) running: Option<CancellationToken>,
    pub(super) outbox: Vec<crate::services::reply_files::AttachedFile>,
    pub(super) proposals: Vec<crate::services::proposals::ProposalDraft>,
    pub(super) replies: Vec<SuggestedReply>,
    pub(super) blocks: Vec<MessageBlock>,
    pub(super) started: Option<TurnStart>,
    pub(super) verified_sender: Option<VerifiedIdentity>,
}

impl Default for RoomTurns {
    fn default() -> Self {
        Self {
            active: false,
            queue: VecDeque::new(),
            next_seq: 0,
            notify: Arc::new(Notify::new()),
            count: 0,
            running: None,
            outbox: Vec::new(),
            proposals: Vec::new(),
            replies: Vec::new(),
            blocks: Vec::new(),
            started: None,
            verified_sender: None,
        }
    }
}

pub(super) enum TurnTicket {
    Active(ActiveTurn),
    Queued { seq: u64, cancel: CancellationToken },
}

pub(super) enum Taken {
    Turn(ActiveTurn),
    Cancelled,
    Draining,
}

pub(super) struct ActiveTurn {
    pub(super) service: TalkService,
    pub(super) room: RoomId,
    pub(super) kind: TurnQueueKind,
    pub(super) interrupt: CancellationToken,
}

impl Drop for ActiveTurn {
    fn drop(&mut self) {
        if let Some(entry) = self.service.turns().get_mut(&(self.room, self.kind)) {
            entry.active = false;
            entry.running = None;
            entry.started = None;
            entry.verified_sender = None;
            entry.notify.notify_waiters();
        }
    }
}

pub(super) struct QueueGuard {
    pub(super) service: TalkService,
    pub(super) room: RoomId,
    pub(super) kind: TurnQueueKind,
    pub(super) seq: u64,
    pub(super) armed: bool,
}

impl QueueGuard {
    pub(super) fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for QueueGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Some(entry) = self.service.turns().get_mut(&(self.room, self.kind))
            && let Some(pos) = entry.queue.iter().position(|item| item.seq == self.seq)
        {
            entry.queue.remove(pos);
            entry.notify.notify_waiters();
            if self.kind == TurnQueueKind::Interactive {
                self.service.inner.live.notify_room_changed(self.room);
            }
        }
    }
}

pub(super) struct Outgoing {
    pub(super) sent: Vec<crate::services::reply_files::AttachedFile>,
    pub(super) proposed: Vec<crate::services::proposals::ProposalDraft>,
    pub(super) replies: Vec<SuggestedReply>,
    pub(super) blocks: Vec<MessageBlock>,
}

impl Outgoing {
    pub(super) fn is_empty(&self) -> bool {
        self.sent.is_empty() && self.proposed.is_empty() && self.blocks.is_empty()
    }
}

/// RAII guard unregistering a lane turn's [`CancellationToken`] on drop.
#[derive(Debug)]
pub struct LaneCancelGuard {
    service: TalkService,
    room: RoomId,
    agent: opensecond_core::agents::AgentId,
    id: u64,
}

impl Drop for LaneCancelGuard {
    fn drop(&mut self) {
        let mut map = self
            .service
            .inner
            .lane_cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let key = (self.room, self.agent.clone());
        if let Some(entries) = map.get_mut(&key) {
            entries.retain(|(entry_id, _)| *entry_id != self.id);
            if entries.is_empty() {
                map.remove(&key);
            }
        }
    }
}

#[derive(Debug)]
pub(super) enum OwnRouting {
    Unrouted,
    Routed(Option<crate::services::agent_turns::OwnSlice>),
}

#[derive(Debug)]
pub(super) struct Start {
    pub(super) prompt: String,
    pub(super) from_owner: bool,
    pub(super) is_event: bool,
    pub(super) doing: String,
    pub(super) marks: Vec<MessageId>,
    pub(super) replay: bool,
    pub(super) verified_sender: Option<VerifiedIdentity>,
    pub(super) own_routing: OwnRouting,
    pub(super) scope_snapshot: Option<Arc<crate::services::scopes::ScopeSnapshot>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Ended {
    Settled,
    CutOff,
}

#[derive(Debug)]
pub(super) struct Slot {
    pub(super) service: TalkService,
    pub(super) room: RoomId,
    pub(super) kind: TurnQueueKind,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if let Some(entry) = self.service.turns().get_mut(&(self.room, self.kind)) {
            entry.count = entry.count.saturating_sub(1);
        }
        self.service
            .inner
            .in_flight
            .send_modify(|count| *count = count.saturating_sub(1));
    }
}

pub(super) struct Pushing(watch::Sender<usize>);

impl Pushing {
    pub(super) fn start(count: &watch::Sender<usize>) -> Self {
        count.send_modify(|count| *count += 1);
        Self(count.clone())
    }
}

impl Drop for Pushing {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

pub(super) struct EndOfTurn {
    pub(super) service: TalkService,
    pub(super) room: RoomId,
    pub(super) kind: TurnQueueKind,
    pub(super) turn_id: Option<u64>,
}

impl Drop for EndOfTurn {
    fn drop(&mut self) {
        if let Some(turn_id) = self.turn_id {
            self.service
                .inner
                .live
                .end_turn(self.room, Some(turn_id), TurnEndReason::Idle, None);
        }
        if let Some(turns) = self.service.turns().get_mut(&(self.room, self.kind)) {
            turns.running = None;
            turns.started = None;
            turns.verified_sender = None;
        }
    }
}

impl TalkService {
    /// A service from its parts.
    #[must_use]
    pub fn new(parts: TalkParts) -> Self {
        let TalkParts {
            messages,
            rooms,
            live,
            clock,
            assistant,
            stopping,
            push,
            tokens,
            quiet,
            activity,
            refs,
            traces,
            proposals,
            suggested_replies,
            blocks,
            settings,
            notes,
            events,
            learning,
            agents,
            tasks,
            files,
            held,
            uploads,
            private,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                messages,
                rooms,
                live,
                clock,
                assistant,
                draining: stopping.child_token(),
                stopping,
                push,
                tokens,
                quiet,
                activity,
                refs,
                traces,
                proposals,
                suggested_replies,
                blocks,
                settings,
                notes,
                events,
                learning,
                agents,
                tasks,
                files,
                held,
                uploads,
                private,
                targets: OnceLock::new(),
                transfer: OnceLock::new(),
                hooks: OnceLock::new(),
                turn_usage: OnceLock::new(),
                heard: OnceLock::new(),
                agent_turns: OnceLock::new(),
                browser: OnceLock::new(),
                sync: OnceLock::new(),
                issues: OnceLock::new(),
                decorators: OnceLock::new(),
                redelivered: Mutex::default(),
                tracker: TaskTracker::new(),
                turns: Mutex::default(),
                lane_cancels: Mutex::default(),
                next_cancel_id: std::sync::atomic::AtomicU64::new(1),
                in_flight: watch::Sender::new(0),
                pushing: watch::Sender::new(0),
            }),
        }
    }

    /// Registers an active lane turn's cancellation token so removing `agent` from `room`
    /// cancels it immediately.
    pub fn register_lane_cancel(
        &self,
        room: RoomId,
        agent: opensecond_core::agents::AgentId,
        token: CancellationToken,
    ) -> LaneCancelGuard {
        let id = self
            .inner
            .next_cancel_id
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.inner
            .lane_cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry((room, agent.clone()))
            .or_default()
            .push((id, token));
        LaneCancelGuard {
            service: self.clone(),
            room,
            agent,
            id,
        }
    }

    /// Cancels every in-flight lane turn for `(room, agent)` and drops any open cached session
    /// for that lane.
    pub fn cancel_agent_in_room(&self, room: RoomId, agent: &opensecond_core::agents::AgentId) {
        let tokens = self
            .inner
            .lane_cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&(room, agent.clone()));
        if let Some(tokens) = tokens {
            for (_, token) in tokens {
                token.cancel();
            }
        }
        self.inner.assistant.reset_agent_lane_session(room, agent);
    }

    /// Attaches the unified [`crate::plugins::PluginStateRegistry`] so message block decorators
    /// run generically on pushed chat messages.
    pub fn use_decorators(&self, registry: crate::plugins::PluginStateRegistry) {
        drop(self.inner.decorators.set(registry));
    }

    /// Whether `room` has a turn running or waiting on either the interactive or background queue.
    #[must_use]
    pub fn busy(&self, room: RoomId) -> bool {
        let turns = self.turns();
        [TurnQueueKind::Interactive, TurnQueueKind::BackgroundEvent]
            .into_iter()
            .any(|kind| {
                turns
                    .get(&(room, kind))
                    .is_some_and(|entry| entry.count > 0)
            })
    }

    /// Whether an interactive turn is currently executing in `room`.
    pub(super) fn is_interactive_active(&self, room: RoomId) -> bool {
        self.turns()
            .get(&(room, TurnQueueKind::Interactive))
            .is_some_and(|entry| entry.active)
    }

    fn active_queue_kind_locked(
        turns: &HashMap<(RoomId, TurnQueueKind), RoomTurns>,
        room: RoomId,
    ) -> TurnQueueKind {
        if turns
            .get(&(room, TurnQueueKind::Interactive))
            .is_some_and(|entry| entry.active)
        {
            TurnQueueKind::Interactive
        } else if turns
            .get(&(room, TurnQueueKind::BackgroundEvent))
            .is_some_and(|entry| entry.active)
        {
            TurnQueueKind::BackgroundEvent
        } else {
            TurnQueueKind::Interactive
        }
    }

    /// Whether a turn runs or waits in any room.
    #[must_use]
    pub fn busy_anywhere(&self) -> bool {
        *self.inner.in_flight.borrow() > 0
    }

    /// A file the assistant sends in `room`.
    pub fn send_file(&self, room: RoomId, file: Attachment) {
        self.send_file_with_sources(room, file, Vec::new());
    }

    /// Queues an attached file along with its canonicalized source keys.
    pub(crate) fn send_file_with_sources(
        &self,
        room: RoomId,
        file: Attachment,
        sources: Vec<String>,
    ) {
        let mut turns = self.turns();
        let kind = Self::active_queue_kind_locked(&turns, room);
        turns.entry((room, kind)).or_default().outbox.push(
            crate::services::reply_files::AttachedFile {
                attachment: file,
                sources,
            },
        );
    }

    /// A task the assistant proposes in `room`.
    pub(crate) fn propose(
        &self,
        room: RoomId,
        draft: crate::services::proposals::ProposalDraft,
        most: usize,
    ) -> bool {
        let mut turns = self.turns();
        let kind = Self::active_queue_kind_locked(&turns, room);
        let queued = &mut turns.entry((room, kind)).or_default().proposals;
        if queued.len() >= most {
            return false;
        }
        queued.push(draft);
        true
    }

    /// One-tap answers the assistant offers in `room`.
    pub(crate) fn suggest_replies(&self, room: RoomId, replies: Vec<SuggestedReply>) {
        let mut turns = self.turns();
        let kind = Self::active_queue_kind_locked(&turns, room);
        turns.entry((room, kind)).or_default().replies = replies;
    }

    /// The assistant itself.
    #[must_use]
    pub fn assistant(&self) -> &dyn Assistant {
        self.inner.assistant.as_ref()
    }

    /// Underlying message block store.
    #[must_use]
    pub(crate) fn blocks(&self) -> &MessageBlockStore {
        &self.inner.blocks
    }

    /// Weak reference to the underlying assistant.
    #[must_use]
    pub(crate) fn assistant_weak(&self) -> std::sync::Weak<dyn Assistant> {
        Arc::downgrade(&self.inner.assistant)
    }

    /// Hands each of the owner's messages to `heard`.
    pub fn use_heard(&self, heard: Arc<dyn OwnerHeard>) {
        if self.inner.heard.set(heard).is_err() {
            tracing::warn!("the owner's messages are heard already");
        }
    }

    /// Routes each message between the Agents of its Scope (ADR 0045).
    pub fn use_agent_turns(&self, turns: crate::services::agent_turns::AgentTurns) {
        if self.inner.agent_turns.set(turns).is_err() {
            tracing::warn!("the Agents' turns are routed already");
        }
    }

    /// Binds [`crate::services::room_target::RoomTargetService`].
    pub fn use_targets(&self, targets: crate::services::room_target::RoomTargetService) {
        drop(self.inner.targets.set(targets));
    }

    /// Binds [`crate::services::transfer::TransferService`].
    pub fn use_transfer(&self, transfer: crate::services::transfer::TransferService) {
        drop(self.inner.transfer.set(transfer));
    }

    /// Binds [`crate::plugins::HookBus`].
    pub fn use_hooks(&self, hooks: crate::plugins::HookBus) {
        drop(self.inner.hooks.set(hooks));
    }

    /// Binds where the engine leaves each finished turn's token counts.
    pub fn use_turn_usage(&self, context: crate::services::room_context::RoomContextService) {
        drop(self.inner.turn_usage.set(context));
    }

    /// Binds [`crate::services::browser::BrowserService`].
    pub fn use_browser(&self, browser: crate::services::browser::BrowserService) {
        drop(self.inner.browser.set(browser));
    }

    /// Binds [`crate::services::sync::SyncService`] so committed chat messages emit SSE `v=5`
    /// `chat_message` events with monotonic `seq`.
    pub fn use_sync(&self, sync: crate::services::sync::SyncService) {
        drop(self.inner.sync.set(sync));
    }

    /// Binds [`crate::services::issues::IssuesService`] so messages in `# issues` produce
    /// structured replies without starting slow LLM turns.
    pub fn use_issues(&self, issues: crate::services::issues::IssuesService) {
        drop(self.inner.issues.set(issues));
    }

    /// Pushes `title` and `detail` to the phones as an alert from `room`.
    pub async fn alert(&self, room: RoomId, title: &str, detail: &str) -> bool {
        self.inner.push.alert(room, title, detail).await;
        self.inner.push.ready().await
    }

    /// Attaches `block` to the currently running turn in `room`.
    #[must_use]
    pub fn attach_block(&self, room: RoomId, block: MessageBlock) -> bool {
        let mut turns = self.turns();
        for kind in [TurnQueueKind::Interactive, TurnQueueKind::BackgroundEvent] {
            if let Some(entry) = turns.get_mut(&(room, kind))
                && entry.active
            {
                entry.blocks.push(block);
                return true;
            }
        }
        false
    }

    /// What started `room`'s running turn; none when no turn runs there.
    #[must_use]
    pub fn started(&self, room: RoomId) -> Option<TurnStart> {
        let turns = self.turns();
        turns
            .get(&(room, TurnQueueKind::Interactive))
            .and_then(|entry| entry.started)
            .or_else(|| {
                turns
                    .get(&(room, TurnQueueKind::BackgroundEvent))
                    .and_then(|entry| entry.started)
            })
    }

    /// Server-verified external sender identity of `room`'s currently running inbound turn.
    #[must_use]
    pub fn verified_sender(&self, room: RoomId) -> Option<VerifiedIdentity> {
        let turns = self.turns();
        turns
            .get(&(room, TurnQueueKind::Interactive))
            .and_then(|entry| entry.verified_sender.clone())
            .or_else(|| {
                turns
                    .get(&(room, TurnQueueKind::BackgroundEvent))
                    .and_then(|entry| entry.verified_sender.clone())
            })
    }

    pub(super) fn turns(&self) -> MutexGuard<'_, HashMap<(RoomId, TurnQueueKind), RoomTurns>> {
        self.inner
            .turns
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn sink(&self, room: RoomId) -> LiveSink {
        LiveSink::new(self.inner.live.clone(), room).with_private(self.inner.private.clone())
    }

    pub(super) fn detached_sink(&self, room: RoomId) -> LiveSink {
        LiveSink::new(LiveHub::default(), room).with_private(self.inner.private.clone())
    }
}
