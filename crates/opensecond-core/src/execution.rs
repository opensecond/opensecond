//! One session primitive (ADR 0044): every piece of agent work, a worker the server runs for an
//! assistant task, a runner session the assistant opened for a task, or the person's own session
//! on a machine, is a session described by the same [`SessionSpec`]: the device it runs on, the
//! folder it works in, and its [`ExecutionPolicy`]. The policy, not the program that happens to
//! host the session, decides its guard rails and its tools.
//!
//! The apps read the work going on as one list, [`unify`]: each task with something live on it
//! and each session no such task covers, a session linked to a task folded into that task's
//! entry, so a task worked by a session shows once, with the session's device and line.

use jiff::{SignedDuration, Timestamp};

use crate::agents::AgentId;
pub use crate::durable::{FencedTaskClaim, TaskClaimRegistry};
use crate::ids::{RoomId, SpaceId};
pub use crate::supervise::{ExecutionActivity, ThreadStatus};
use crate::task::TaskId;
use crate::task::wire::{RUNNER_SESSION_PREFIX, WORKER_SESSION_PREFIX};
use crate::tree::RoomTree;

/// The rules a session runs under.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionPolicy {
    /// Conversational turn in a DM, Channel, or Thread.
    Interactive,
    /// Unattended work for one of the assistant's tasks: the worker endpoint's tools
    /// (`POST /mcp/worker`), outward commands refused, and every shell command through the gate
    /// (`POST /ultra/gate`).
    Guarded,
    /// A coding session the assistant opened for a task on a runner: full access in its folder,
    /// the runner sessions' short list of tools (`POST /mcp/runner`), scoped to its tasks.
    Coding,
    /// The person's own session: they are at the keys; its questions come to them.
    Direct,
}

impl ExecutionPolicy {
    /// Its word on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Guarded => "guarded",
            Self::Coding => "coding",
            Self::Direct => "direct",
        }
    }

    /// The policy `word` names; anything else is `None`.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "interactive" => Some(Self::Interactive),
            "guarded" => Some(Self::Guarded),
            "coding" => Some(Self::Coding),
            "direct" => Some(Self::Direct),
            _ => None,
        }
    }

    /// Whether every shell command of the session goes through the gate first.
    #[must_use]
    pub const fn gated(self) -> bool {
        matches!(self, Self::Guarded)
    }

    /// The server's MCP endpoint the session's agent reaches, each with a token kind of its own.
    #[must_use]
    pub const fn mcp_path(self) -> &'static str {
        match self {
            Self::Interactive => "/mcp/opensecond",
            Self::Guarded | Self::Coding | Self::Direct => "/mcp/runner",
        }
    }
}

/// The four execution runtimes governed by one [`ExecutionIdentity`] and execution gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuntimeKind {
    /// Interactive turn inside a DM, Channel, or Thread conversation.
    ChatTurn,
    /// Server-supervised or local-runner unattended worker with shell/tool gate.
    GuardedWorker,
    /// Paired machine coding session operating inside an isolated git worktree.
    CodingRunner,
    /// Zero-open-ports ephemeral Cloud VM managed by a sleep machine.
    CloudVm,
}

impl RuntimeKind {
    /// Its canonical snake-case wire/storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChatTurn => "chat_turn",
            Self::GuardedWorker => "guarded_worker",
            Self::CodingRunner => "coding_runner",
            Self::CloudVm => "cloud_vm",
        }
    }

    /// Parses a snake-case [`RuntimeKind`] wire/storage value.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "chat_turn" => Some(Self::ChatTurn),
            "guarded_worker" => Some(Self::GuardedWorker),
            "coding_runner" => Some(Self::CodingRunner),
            "cloud_vm" => Some(Self::CloudVm),
            _ => None,
        }
    }

    /// Whether tokens issued for this runtime persist as SHA-256 leases across server restarts.
    #[must_use]
    pub const fn is_durable_lease(self) -> bool {
        matches!(self, Self::CodingRunner | Self::CloudVm)
    }
}

/// Logical MCP endpoint bound strictly to an issued bearer token grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EndpointKind {
    /// `POST /mcp/opensecond` (and pre-rename room alias).
    Room,
    /// `POST /mcp/worker`.
    Worker,
    /// `POST /mcp/runner`.
    Runner,
    /// `POST /mcp/hut`.
    Hut,
    /// `POST /mcp/vm`.
    Vm,
}

impl EndpointKind {
    /// Its canonical snake-case wire/storage word.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Room => "room",
            Self::Worker => "worker",
            Self::Runner => "runner",
            Self::Hut => "hut",
            Self::Vm => "vm",
        }
    }

    /// Parses a snake-case [`EndpointKind`] wire/storage value.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "room" => Some(Self::Room),
            "worker" => Some(Self::Worker),
            "runner" => Some(Self::Runner),
            "hut" => Some(Self::Hut),
            "vm" => Some(Self::Vm),
            _ => None,
        }
    }

    /// Canonical HTTP MCP path for this endpoint.
    #[must_use]
    pub const fn path(self) -> &'static str {
        match self {
            Self::Room => "/mcp/opensecond",
            Self::Worker => "/mcp/worker",
            Self::Runner => "/mcp/runner",
            Self::Hut => "/mcp/hut",
            Self::Vm => "/mcp/vm",
        }
    }
}

/// Symmetric session lane key replacing room-special-cased lanes.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ExecutionLaneKey {
    /// A 1:1 DM room conversation with `agent_id` (preserves legacy `room:<id>` ledger key).
    DirectDm {
        /// The DM room id (`rooms.kind = 'direct'`).
        room_id: RoomId,
        /// The DM's Agent principal.
        agent_id: AgentId,
    },
    /// A background `Event:` lane for `agent_id` in `room_id`, isolated from interactive DM turns
    /// so background wakes/routines never contend with or flip models on the owner's session.
    BackgroundEvents {
        /// The room receiving the background `Event:` turn.
        room_id: RoomId,
        /// The room's Agent principal.
        agent_id: AgentId,
    },
    /// A per-Channel lane for `agent_id`.
    Channel {
        /// The Channel room id.
        scope_id: RoomId,
        /// The roster Agent principal.
        agent_id: AgentId,
    },
    /// One shared lane across a Space's public Channels for `agent_id`.
    SharedSpaceAgent {
        /// The owning Space id.
        space_id: SpaceId,
        /// The Agent principal.
        agent_id: AgentId,
    },
    /// A lane bound to one bounded Work Thread for `agent_id`.
    ThreadWork {
        /// The bounded Thread room id.
        thread_id: RoomId,
        /// The Agent principal.
        agent_id: AgentId,
    },
}

impl ExecutionLaneKey {
    /// The Agent principal executing on this lane.
    #[must_use]
    pub const fn agent(&self) -> &AgentId {
        match self {
            Self::DirectDm { agent_id, .. }
            | Self::BackgroundEvents { agent_id, .. }
            | Self::Channel { agent_id, .. }
            | Self::SharedSpaceAgent { agent_id, .. }
            | Self::ThreadWork { agent_id, .. } => agent_id,
        }
    }

    /// The room holding this lane's kept session, or `None` for a Space-wide lane.
    #[must_use]
    pub const fn room(&self) -> Option<RoomId> {
        match self {
            Self::DirectDm { room_id, .. } | Self::BackgroundEvents { room_id, .. } => {
                Some(*room_id)
            }
            Self::Channel { scope_id, .. } => Some(*scope_id),
            Self::ThreadWork { thread_id, .. } => Some(*thread_id),
            Self::SharedSpaceAgent { .. } => None,
        }
    }

    /// The suffix appended to a kept-session storage key. Empty for `DirectDm` so existing DM
    /// sessions (including `RoomId::MAIN`) remain warm across upgrades.
    #[must_use]
    pub fn kept_suffix(&self) -> String {
        match self {
            Self::DirectDm { .. } => String::new(),
            Self::BackgroundEvents { room_id, agent_id } => {
                if agent_id.is_main() {
                    format!("event:{}", room_id.get())
                } else {
                    format!("event:{}:agent:{agent_id}", room_id.get())
                }
            }
            Self::Channel { scope_id, agent_id } => {
                format!("scope:{}:agent:{agent_id}", scope_id.get())
            }
            Self::SharedSpaceAgent { space_id, agent_id } => {
                format!("space:{}:agent:{agent_id}", space_id.get())
            }
            Self::ThreadWork {
                thread_id,
                agent_id,
            } => format!("task:{}:agent:{agent_id}", thread_id.get()),
        }
    }

    /// Stable lane identifier for `prefix_ledger`. Formats `DirectDm` as `room:<id>` so existing
    /// prompt caches stay warm across upgrade.
    #[must_use]
    pub fn ledger_lane(&self) -> String {
        match self {
            Self::DirectDm { room_id, .. } => format!("room:{}", room_id.get()),
            Self::BackgroundEvents { room_id, agent_id } => {
                if agent_id.is_main() {
                    format!("event:{}", room_id.get())
                } else {
                    format!("event:{}/agent:{agent_id}", room_id.get())
                }
            }
            Self::Channel { scope_id, agent_id } => {
                format!("scope:{}/agent:{agent_id}", scope_id.get())
            }
            Self::SharedSpaceAgent { space_id, agent_id } => {
                format!("space:{}/agent:{agent_id}", space_id.get())
            }
            Self::ThreadWork {
                thread_id,
                agent_id,
            } => format!("task:{}/agent:{agent_id}", thread_id.get()),
        }
    }
}

impl std::fmt::Display for ExecutionLaneKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.ledger_lane())
    }
}

/// Immutable delegation provenance carried through an execution chain.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DelegationContext {
    /// Root bounded Thread id for subtree accounting.
    pub root_thread_id: RoomId,
    /// Immediate parent Thread id, when delegated from a Thread.
    pub parent_thread_id: Option<RoomId>,
    /// Delegating Agent principal, when delegated by another Agent.
    pub delegated_by: Option<AgentId>,
    /// Optional fan-out group identifier.
    pub fanout_group_id: Option<String>,
    /// Delegation nesting depth (`0` for root work).
    pub depth: u8,
    /// Whether the executing Agent entered as a `thread_guest`.
    pub is_guest: bool,
}

/// Single authoritative identity attached to every turn, worker, runner, and VM lease.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExecutionIdentity {
    /// Verified calling Agent principal (never inferred from `rooms`).
    pub actor_agent_id: AgentId,
    /// Owning Space id.
    pub space_id: SpaceId,
    /// Scope room id hosting this execution.
    pub scope_id: RoomId,
    /// Bounded Work Thread room id, when executing on a Thread.
    pub thread_id: Option<RoomId>,
    /// Run record id (`runs.id`), when attached.
    pub run_id: Option<i64>,
    /// Bound runner/worker session id (`r-...` / `w-...`), when bound to one session.
    pub session_id: Option<String>,
    /// Runtime hosting this execution.
    pub runtime_kind: RuntimeKind,
    /// Governing security/tool policy.
    pub policy: ExecutionPolicy,
    /// Symmetric session lane key.
    pub lane: ExecutionLaneKey,
    /// Mandatory monotonic fence token bound at issuance.
    pub fence_token: u64,
    /// Optional delegation provenance.
    pub delegation: Option<DelegationContext>,
    /// Whether the executing Agent entered the Scope as an isolated Guest (`channel_guest` or
    /// `thread_guest`), independent of delegation provenance.
    pub is_guest: bool,
}

impl ExecutionIdentity {
    /// Whether this execution runs under Guest isolation (either directly via `is_guest` or via
    /// `delegation.is_guest`).
    #[must_use]
    pub fn is_guest(&self) -> bool {
        self.is_guest || self.delegation.as_ref().is_some_and(|d| d.is_guest)
    }

    /// Marks this identity as executing under Guest isolation.
    #[must_use]
    pub const fn with_guest(mut self, is_guest: bool) -> Self {
        self.is_guest = is_guest;
        self
    }
}

/// Immutable grant record stored in the token registry keyed by SHA-256 of the bearer secret.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IssuedTokenGrant {
    /// Verified identity attached to this grant.
    pub identity: ExecutionIdentity,
    /// Exact MCP endpoint this bearer token may authenticate against.
    pub allowed_endpoint: EndpointKind,
    /// Issuance timestamp in Unix epoch milliseconds.
    pub issued_at_ms: i64,
    /// Optional expiration timestamp in Unix epoch milliseconds.
    pub expires_at_ms: Option<i64>,
}

/// Where a session runs.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    /// A child process of the server itself.
    Server,
    /// A runner on a machine (a hut), by its name.
    Hut(String),
}

/// One session: what it is for, where it runs and under which rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionSpec {
    /// Its rules.
    pub policy: ExecutionPolicy,
    /// Where it runs.
    pub device: Device,
    /// The folder it works in, when one was chosen.
    pub workspace: Option<String>,
    /// The task it works for.
    pub task: Option<TaskId>,
}

impl SessionSpec {
    /// A worker for `task`: on the server, or on a hut when its thread is pinned to one.
    #[must_use]
    pub fn worker(task: TaskId, hut: Option<String>, workspace: Option<String>) -> Self {
        Self {
            policy: ExecutionPolicy::Guarded,
            device: hut.map_or(Device::Server, Device::Hut),
            workspace,
            task: Some(task),
        }
    }

    /// A runner's session on `machine`: the person's own when `direct`, else a coding session
    /// the assistant opened.
    #[must_use]
    pub fn runner_session(
        machine: String,
        direct: bool,
        workspace: Option<String>,
        task: Option<TaskId>,
    ) -> Self {
        Self {
            policy: if direct {
                ExecutionPolicy::Direct
            } else {
                ExecutionPolicy::Coding
            },
            device: Device::Hut(machine),
            workspace,
            task,
        }
    }

    /// Whether the session lives on when the server restarts. A runner keeps its sessions'
    /// processes (and resumes them after its own restart); a child of the server is ended with
    /// it, and only its task's session id lets the next worker resume the conversation.
    #[must_use]
    pub fn survives_server_restart(&self) -> bool {
        matches!(self.device, Device::Hut(_))
    }
}

/// Whether a worker may take `task`'s work now. One task, one live session: a session linked
/// to the task holds it (`session_holds`), whatever the task's `tracked` flag says, so marking a
/// task tracked is never needed to keep a worker off a task a session works on; `tracked` keeps
/// its own meaning, work done outside OpenSecond altogether.
#[must_use]
pub const fn worker_may_take(tracked: bool, session_holds: bool) -> bool {
    !tracked && !session_holds
}

/// Where a piece of work stands, as the apps show it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionState {
    /// A turn runs now.
    Running,
    /// Sent, waiting to start.
    Queued,
    /// Waiting on the person.
    Waiting,
    /// Just finished: its plan is all done, or it was closed a short while ago.
    Finished,
}

impl ExecutionState {
    /// Its word on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Queued => "queued",
            Self::Waiting => "waiting",
            Self::Finished => "finished",
        }
    }

    /// Running or queued: work under way.
    #[must_use]
    pub const fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Queued)
    }

    /// Its place in the list: under way first, then waiting on the person, then finished.
    const fn rank(self) -> u8 {
        match self {
            Self::Running | Self::Queued => 0,
            Self::Waiting => 1,
            Self::Finished => 2,
        }
    }
}

/// How long a task closed as done stays in the list, as just finished.
pub const FINISHED_SHOWN: SignedDuration = SignedDuration::from_mins(30);

/// What a task says of itself, for [`task_state`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent fact projected from the task's live snapshot"
)]
pub struct TaskFacts<'a> {
    /// Its status word (`todo`, `working`, `waiting`, `done`, `canceled`).
    pub status: &'a str,
    /// Its live state's word, when it has one (`running`, `queued`, ...).
    pub live: Option<&'a str>,
    /// Put away.
    pub archived: bool,
    /// The assistant's task (not the person's own).
    pub assistant: bool,
    /// Its plan's steps done and counted.
    pub plan: Option<(u32, u32)>,
    /// When it was closed as done.
    pub done_at: Option<Timestamp>,
    /// An active turn or worker run is attached (`live.run.is_some()`).
    pub has_run: bool,
    /// An active watch or detached unit runner carries this working task.
    pub active_runner: bool,
}

/// Where a task's work stands, or `None` when nothing about it is live: running or queued while
/// a turn of its own runs (a complete plan stays running when an active run or runner is
/// attached, and otherwise shows finished to suppress stale overlays); waiting when the
/// assistant's task asks the person; finished when the assistant's task's plan is all done, or it
/// was done less than [`FINISHED_SHOWN`] ago. Never the backlog: a task not started, parked or
/// stalled is not work going on.
#[must_use]
pub fn task_state(facts: &TaskFacts<'_>, now: Timestamp) -> Option<ExecutionState> {
    if facts.status == "canceled" || facts.archived {
        return None;
    }
    let complete = facts
        .plan
        .is_some_and(|(done, total)| total > 0 && done >= total);
    if facts.status == "done" {
        let recent = facts
            .done_at
            .is_some_and(|at| now.duration_since(at) < FINISHED_SHOWN);
        return (facts.assistant && recent).then_some(ExecutionState::Finished);
    }
    if facts.status == "waiting" || facts.live == Some("waiting") {
        return facts.assistant.then_some(ExecutionState::Waiting);
    }
    if facts.status == "working" && facts.active_runner {
        return Some(ExecutionState::Running);
    }
    match facts.live {
        Some("running") if !complete || facts.has_run => Some(ExecutionState::Running),
        Some("queued") if !complete || facts.has_run => Some(ExecutionState::Queued),
        _ if complete && facts.assistant => Some(ExecutionState::Finished),
        _ => None,
    }
}

/// The room a task's work belongs to: the top room its thread sits in
/// ([`RoomTree::root_room`]: a thread's nearest ancestor that is not a thread), else its
/// project's room, else Main. A thread room the tree doesn't know says nothing about where the
/// work lives.
#[must_use]
pub fn task_room(tree: &RoomTree, thread: Option<RoomId>, project_room: Option<RoomId>) -> RoomId {
    task_room_with_channel(tree, thread, None, project_room)
}

/// Like [`task_room`], checking the task's owning `channel` after its thread and before its
/// project's room. A room the tree doesn't know says nothing about where the work lives.
#[must_use]
pub fn task_room_with_channel(
    tree: &RoomTree,
    thread: Option<RoomId>,
    channel: Option<RoomId>,
    project_room: Option<RoomId>,
) -> RoomId {
    if let Some(thread) = thread
        && tree.get(thread).is_some()
    {
        return tree.root_room(thread);
    }
    if let Some(channel) = channel
        && tree.get(channel).is_some()
    {
        return tree.root_room(channel);
    }
    project_room.unwrap_or(RoomId::MAIN)
}

/// A task, for [`unify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TaskWork {
    /// Its id.
    pub task: TaskId,
    /// Its key (`T-12`).
    pub key: String,
    /// Its title.
    pub title: String,
    /// Its parent task.
    pub parent: Option<TaskId>,
    /// The room it belongs to ([`task_room`]).
    pub room: RoomId,
    /// The bounded Thread room backing this task, when one exists.
    pub thread_room: Option<RoomId>,
    /// Where its work stands ([`task_state`]); `None`: nothing live, kept so a session linked
    /// to it is shown under its title.
    pub state: Option<ExecutionState>,
    /// The assistant's task.
    pub assistant: bool,
    /// Its live run is a worker's.
    pub worker: bool,
    /// The session of its live run (`r-…`, `w-…`).
    pub session: Option<String>,
    /// The machine of its live run.
    pub machine: Option<String>,
    /// That machine in words.
    pub place: Option<String>,
    /// Its plan's current step.
    pub step: Option<String>,
    /// What its run is doing now.
    pub doing: Option<String>,
    /// Its plan's steps done and counted.
    pub plan: Option<(u32, u32)>,
    /// Since when its state holds.
    pub since: Option<Timestamp>,
    /// When it last changed.
    pub updated: Timestamp,
}

/// A runner session, for [`unify`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionWork {
    /// Its id (`r-…`).
    pub id: String,
    /// The machine it runs on.
    pub machine: String,
    /// That machine in words.
    pub place: String,
    /// Its title.
    pub title: String,
    /// The room it belongs to (its thread's host room, else its own).
    pub room: RoomId,
    /// The bounded Thread room this lease is attached to, when known.
    pub thread_room: Option<RoomId>,
    /// The tasks it works on.
    pub tasks: Vec<TaskId>,
    /// The person's own.
    pub direct: bool,
    /// Where it stands: running, queued or waiting on the person; `None`: nothing live.
    pub state: Option<ExecutionState>,
    /// What it is doing now.
    pub doing: Option<String>,
    /// Since when its turn runs.
    pub since: Option<Timestamp>,
    /// When it last changed.
    pub updated: Timestamp,
}

/// A bounded Thread room entry, for [`unify_threads`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoundedThreadWork {
    /// Its bounded Thread room id.
    pub room_id: RoomId,
    /// Its host Channel room id.
    pub host_room: RoomId,
    /// Optional attached backing task id.
    pub task: Option<TaskId>,
    /// Optional legacy task key.
    pub key: Option<String>,
    /// Optional parent task id for family folding.
    pub parent: Option<TaskId>,
    /// Its title.
    pub title: String,
    /// Where its work stands; `None`: nothing live unless an active lease folds in.
    pub state: Option<ExecutionState>,
    /// Whether the thread belongs to the assistant.
    pub assistant: bool,
    /// Whether its live run is a worker's.
    pub worker: bool,
    /// The session of its live run (`r-…`, `w-…`).
    pub session: Option<String>,
    /// The machine of its live run.
    pub machine: Option<String>,
    /// That machine in words.
    pub place: Option<String>,
    /// Its plan's current step.
    pub step: Option<String>,
    /// What its run is doing now.
    pub doing: Option<String>,
    /// Its plan's steps done and counted.
    pub plan: Option<(u32, u32)>,
    /// Since when its state holds.
    pub since: Option<Timestamp>,
    /// When it last changed.
    pub updated: Timestamp,
}

/// One piece of work going on, waiting on the person, or just finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Execution {
    /// Its id in the list: `task:<id>`, or `session:<id>` for a session no task covers.
    pub id: String,
    /// The rules it runs under.
    pub policy: ExecutionPolicy,
    /// Where it stands.
    pub state: ExecutionState,
    /// Its task.
    pub task: Option<TaskId>,
    /// Its task's key.
    pub key: Option<String>,
    /// The bounded Thread room backing this entry, when known.
    pub thread_room: Option<RoomId>,
    /// The session doing it (`r-…`, `w-…`), when one is.
    pub session: Option<String>,
    /// The room it belongs to.
    pub room: RoomId,
    /// Its title.
    pub title: String,
    /// What it is on now: its plan's current step, else its session's live line.
    pub step: Option<String>,
    /// The machine it runs on.
    pub machine: Option<String>,
    /// That machine in words.
    pub place: Option<String>,
    /// Its plan's steps done and counted.
    pub plan: Option<(u32, u32)>,
    /// Since when its state holds.
    pub since: Option<Timestamp>,
    /// When it last changed.
    pub updated: Timestamp,
}

fn some_text(text: Option<&str>) -> Option<String> {
    text.map(str::trim)
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
}

/// The policy of a task's work with no session folded in: a worker's run is guarded; a runner
/// session's run is a coding session; else the assistant's task is a worker's to do (guarded)
/// and the person's is their own.
fn task_policy(task: &TaskWork) -> ExecutionPolicy {
    match task.session.as_deref() {
        _ if task.worker => ExecutionPolicy::Guarded,
        Some(session) if session.starts_with(RUNNER_SESSION_PREFIX) => ExecutionPolicy::Coding,
        Some(session) if session.starts_with(WORKER_SESSION_PREFIX) => ExecutionPolicy::Guarded,
        _ if task.assistant => ExecutionPolicy::Guarded,
        _ => ExecutionPolicy::Direct,
    }
}

/// A bounded Thread entry, and whether it shows on its own (a thread with no live state shows
/// only once an active lease folds into it).
fn bounded_thread_entry(t: BoundedThreadWork) -> (Execution, bool) {
    let policy = match t.session.as_deref() {
        _ if t.worker => ExecutionPolicy::Guarded,
        Some(session) if session.starts_with(RUNNER_SESSION_PREFIX) => ExecutionPolicy::Coding,
        Some(session) if session.starts_with(WORKER_SESSION_PREFIX) => ExecutionPolicy::Guarded,
        _ if t.assistant => ExecutionPolicy::Guarded,
        _ => ExecutionPolicy::Direct,
    };
    let shown = t.state.is_some();
    let step = some_text(t.step.as_deref()).or_else(|| some_text(t.doing.as_deref()));
    let id = t.task.map_or_else(
        || format!("thread:{}", t.room_id.get()),
        |task| format!("task:{}", task.get()),
    );
    (
        Execution {
            id,
            policy,
            state: t.state.unwrap_or(ExecutionState::Finished),
            task: t.task,
            key: t.key,
            thread_room: Some(t.room_id),
            session: t.session,
            room: t.host_room,
            title: t.title,
            step,
            machine: t.machine,
            place: t.place,
            plan: t.plan.filter(|(_, total)| *total > 0),
            since: t.since,
            updated: t.updated,
        },
        shown,
    )
}

/// A task's entry, and whether it shows on its own (a task with no live state shows only once a
/// session folds into it).
fn task_entry(t: TaskWork) -> (Execution, bool) {
    let policy = task_policy(&t);
    let shown = t.state.is_some();
    let step = some_text(t.step.as_deref()).or_else(|| some_text(t.doing.as_deref()));
    (
        Execution {
            id: format!("task:{}", t.task.get()),
            policy,
            state: t.state.unwrap_or(ExecutionState::Finished),
            task: Some(t.task),
            key: Some(t.key),
            thread_room: t.thread_room,
            session: t.session,
            room: t.room,
            title: t.title,
            step,
            machine: t.machine,
            place: t.place,
            plan: t.plan.filter(|(_, total)| *total > 0),
            since: t.since,
            updated: t.updated,
        },
        shown,
    )
}

/// The policy of a session's own work.
const fn session_policy(direct: bool) -> ExecutionPolicy {
    if direct {
        ExecutionPolicy::Direct
    } else {
        ExecutionPolicy::Coding
    }
}

/// Folds the live session `s` (at `state`) into its task's `entry`. The task's own state wins
/// (it asks the person, its plan is all done), except that a session under way makes a task
/// with nothing live, or only finished, run.
fn fold(entry: &mut Execution, shown: &mut bool, s: SessionWork, state: ExecutionState) {
    if !*shown || (state.is_live() && entry.state == ExecutionState::Finished) {
        entry.state = state;
    }
    *shown = true;
    entry.policy = session_policy(s.direct);
    entry.session = Some(s.id);
    entry.machine = Some(s.machine);
    entry.place = Some(s.place).filter(|p| !p.is_empty());
    if entry.step.is_none() {
        entry.step = some_text(s.doing.as_deref());
    }
    entry.since = entry.since.or(s.since);
    entry.updated = entry.updated.max(s.updated);
}

/// A live session's own entry, for one no listed task covers.
fn session_entry(s: SessionWork, state: ExecutionState) -> Execution {
    Execution {
        id: format!("session:{}", s.id),
        policy: session_policy(s.direct),
        state,
        task: s.tasks.first().copied(),
        key: None,
        thread_room: s.thread_room,
        step: some_text(s.doing.as_deref()),
        session: Some(s.id),
        room: s.room,
        title: s.title,
        machine: Some(s.machine),
        place: Some(s.place).filter(|p| !p.is_empty()),
        plan: None,
        since: s.since,
        updated: s.updated,
    }
}

fn fold_and_sort(mut out: Vec<(Execution, bool)>, leases: Vec<SessionWork>) -> Vec<Execution> {
    let mut seen: Vec<String> = Vec::new();
    for s in leases {
        let Some(state) = s.state else { continue };
        if seen.contains(&s.id) {
            continue;
        }
        seen.push(s.id.clone());
        let at = s
            .thread_room
            .and_then(|room| out.iter().position(|(e, _)| e.thread_room == Some(room)))
            .or_else(|| {
                s.tasks
                    .iter()
                    .find_map(|task| out.iter().position(|(e, _)| e.task == Some(*task)))
            });
        match at.and_then(|at| out.get_mut(at)) {
            Some((entry, shown)) => fold(entry, shown, s, state),
            None => out.push((session_entry(s, state), true)),
        }
    }
    let mut out: Vec<Execution> = out
        .into_iter()
        .filter_map(|(e, shown)| shown.then_some(e))
        .collect();
    out.sort_by(|a, b| {
        a.state
            .rank()
            .cmp(&b.state.rank())
            .then(b.updated.cmp(&a.updated))
    });
    out
}

/// Converged projection over bounded Thread `rooms` and active execution leases.
///
/// Matches each lease to a Thread first by `thread_room`, falling back to linked `tasks` during
/// the compatibility window. Keeps parent/child family folding and canonical sort order.
#[must_use]
pub fn unify_threads(threads: Vec<BoundedThreadWork>, leases: Vec<SessionWork>) -> Vec<Execution> {
    let listed: Vec<(TaskId, ExecutionState)> =
        threads.iter().filter_map(|t| t.task.zip(t.state)).collect();
    let folded = |t: &BoundedThreadWork| {
        t.parent.is_some_and(|p| {
            listed.iter().any(|(id, parent)| {
                *id == p && (parent.is_live() || !t.state.is_some_and(ExecutionState::is_live))
            })
        })
    };
    let out: Vec<(Execution, bool)> = threads
        .into_iter()
        .filter(|t| !folded(t))
        .map(bounded_thread_entry)
        .collect();
    fold_and_sort(out, leases)
}

/// Everything going on, one entry per piece of work: each task with a live state
/// ([`TaskWork::state`]) and each live session, a session linked to a listed task folded into
/// that task's entry (its device, its live line when the task has none, its policy, and running
/// when it runs), so a task worked by a session shows once. A subtask is left out when its
/// parent is listed (the parent's entry stands for its family), unless it runs while its parent
/// only waits or has finished. Under way first, then waiting on the person, then finished; the
/// most recently changed first within each.
#[must_use]
pub fn unify(tasks: Vec<TaskWork>, sessions: Vec<SessionWork>) -> Vec<Execution> {
    let listed: Vec<(TaskId, ExecutionState)> = tasks
        .iter()
        .filter_map(|t| t.state.map(|state| (t.task, state)))
        .collect();
    let folded = |t: &TaskWork| {
        t.parent.is_some_and(|p| {
            listed.iter().any(|(id, parent)| {
                *id == p && (parent.is_live() || !t.state.is_some_and(ExecutionState::is_live))
            })
        })
    };
    let out: Vec<(Execution, bool)> = tasks
        .into_iter()
        .filter(|t| !folded(t))
        .map(task_entry)
        .collect();
    fold_and_sort(out, sessions)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(minutes: i64) -> Timestamp {
        Timestamp::UNIX_EPOCH
            .checked_add(SignedDuration::from_mins(minutes))
            .unwrap_or(Timestamp::UNIX_EPOCH)
    }

    fn facts(status: &'static str, live: Option<&'static str>) -> TaskFacts<'static> {
        TaskFacts {
            status,
            live,
            archived: false,
            assistant: true,
            plan: None,
            done_at: None,
            has_run: false,
            active_runner: false,
        }
    }

    fn task(id: i64, state: Option<ExecutionState>) -> TaskWork {
        TaskWork {
            task: TaskId::new(id),
            key: format!("T-{id}"),
            title: format!("Task {id}"),
            parent: None,
            room: RoomId::MAIN,
            thread_room: None,
            state,
            assistant: true,
            worker: false,
            session: None,
            machine: None,
            place: None,
            step: None,
            doing: None,
            plan: None,
            since: None,
            updated: at(id),
        }
    }

    fn session(id: &str, tasks: &[i64], state: Option<ExecutionState>) -> SessionWork {
        SessionWork {
            id: id.to_owned(),
            machine: "pc".to_owned(),
            place: "Linux PC".to_owned(),
            title: format!("Session {id}"),
            room: RoomId::new(7),
            thread_room: None,
            tasks: tasks.iter().copied().map(TaskId::new).collect(),
            direct: false,
            state,
            doing: Some("Running: cargo test".to_owned()),
            since: Some(at(1)),
            updated: at(50),
        }
    }

    #[test]
    fn each_policy_says_its_rules() {
        for policy in [
            ExecutionPolicy::Interactive,
            ExecutionPolicy::Guarded,
            ExecutionPolicy::Coding,
            ExecutionPolicy::Direct,
        ] {
            assert_eq!(ExecutionPolicy::parse(policy.as_str()), Some(policy));
        }
        assert_eq!(ExecutionPolicy::parse("ultra"), None);
        assert!(ExecutionPolicy::Guarded.gated());
        assert!(!ExecutionPolicy::Interactive.gated());
        assert!(!ExecutionPolicy::Coding.gated());
        assert_eq!(ExecutionPolicy::Interactive.mcp_path(), "/mcp/opensecond");
        assert_eq!(ExecutionPolicy::Guarded.mcp_path(), "/mcp/runner");
        assert_eq!(ExecutionPolicy::Direct.mcp_path(), "/mcp/runner");
        assert!(RuntimeKind::CodingRunner.is_durable_lease());
        assert!(RuntimeKind::CloudVm.is_durable_lease());
        assert!(!RuntimeKind::ChatTurn.is_durable_lease());
        assert!(!RuntimeKind::GuardedWorker.is_durable_lease());
        let dm = ExecutionLaneKey::DirectDm {
            room_id: RoomId::MAIN,
            agent_id: AgentId::MAIN,
        };
        assert_eq!(dm.ledger_lane(), "room:1");
        assert_eq!(dm.kept_suffix(), "");
        let bg_main = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::MAIN,
            agent_id: AgentId::MAIN,
        };
        assert_eq!(bg_main.agent(), &AgentId::MAIN);
        assert_eq!(bg_main.room(), Some(RoomId::MAIN));
        assert_eq!(bg_main.kept_suffix(), "event:1");
        assert_eq!(bg_main.ledger_lane(), "event:1");
        let bg_lead = ExecutionLaneKey::BackgroundEvents {
            room_id: RoomId::new(7),
            agent_id: AgentId::parse("reviewer").unwrap(),
        };
        assert_eq!(bg_lead.agent().as_str(), "reviewer");
        assert_eq!(bg_lead.room(), Some(RoomId::new(7)));
        assert_eq!(bg_lead.kept_suffix(), "event:7:agent:reviewer");
        assert_eq!(bg_lead.ledger_lane(), "event:7/agent:reviewer");
        let chan = ExecutionLaneKey::Channel {
            scope_id: RoomId::new(7),
            agent_id: AgentId::parse("reviewer").unwrap(),
        };
        assert_eq!(chan.ledger_lane(), "scope:7/agent:reviewer");
        assert_eq!(chan.kept_suffix(), "scope:7:agent:reviewer");
    }

    #[test]
    fn a_worker_on_the_server_dies_with_it_and_a_runner_session_lives_on() {
        let on_server = SessionSpec::worker(TaskId::new(3), None, None);
        assert_eq!(on_server.policy, ExecutionPolicy::Guarded);
        assert!(!on_server.survives_server_restart());
        let on_hut = SessionSpec::worker(TaskId::new(3), Some("pc".to_owned()), None);
        assert!(on_hut.survives_server_restart());
        assert_eq!(
            on_hut.policy,
            ExecutionPolicy::Guarded,
            "a hut keeps the gate"
        );
        let coding = SessionSpec::runner_session("pc".to_owned(), false, None, None);
        assert_eq!(coding.policy, ExecutionPolicy::Coding);
        assert!(coding.survives_server_restart());
        let mine =
            SessionSpec::runner_session("mac".to_owned(), true, Some("api".to_owned()), None);
        assert_eq!(mine.policy, ExecutionPolicy::Direct);
    }

    #[test]
    fn a_session_holds_its_task_without_the_tracked_flag() {
        assert!(worker_may_take(false, false));
        assert!(!worker_may_take(false, true), "the link is the claim");
        assert!(
            !worker_may_take(true, false),
            "work done outside stays outside"
        );
    }

    #[test]
    fn a_tasks_state_is_only_what_is_live() {
        let now = at(100);
        assert_eq!(
            task_state(&facts("working", Some("running")), now),
            Some(ExecutionState::Running)
        );
        assert_eq!(
            task_state(&facts("todo", Some("queued")), now),
            Some(ExecutionState::Queued)
        );
        assert_eq!(
            task_state(&facts("waiting", None), now),
            Some(ExecutionState::Waiting)
        );
        assert_eq!(task_state(&facts("working", Some("stalled")), now), None);
        assert_eq!(task_state(&facts("todo", Some("todo")), now), None);
        let complete = TaskFacts {
            plan: Some((5, 5)),
            ..facts("working", Some("running"))
        };
        assert_eq!(
            task_state(&complete, now),
            Some(ExecutionState::Finished),
            "a complete plan without an active run stays finished to guard against stale overlays"
        );
        let complete_running = TaskFacts {
            plan: Some((6, 6)),
            has_run: true,
            ..facts("working", Some("running"))
        };
        assert_eq!(
            task_state(&complete_running, now),
            Some(ExecutionState::Running),
            "a complete plan with an active run stays running until the run ends"
        );
        let complete_queued = TaskFacts {
            plan: Some((6, 6)),
            has_run: true,
            ..facts("working", Some("queued"))
        };
        assert_eq!(
            task_state(&complete_queued, now),
            Some(ExecutionState::Queued)
        );
        let active_runner = TaskFacts {
            plan: Some((6, 6)),
            active_runner: true,
            ..facts("working", Some("scheduled"))
        };
        assert_eq!(
            task_state(&active_runner, now),
            Some(ExecutionState::Running),
            "a working task carried by an active watch or detached unit stays running"
        );
        let done = TaskFacts {
            done_at: Some(at(80)),
            ..facts("done", Some("done"))
        };
        assert_eq!(task_state(&done, now), Some(ExecutionState::Finished));
        assert_eq!(task_state(&done, at(200)), None, "gone after half an hour");
        let mine = TaskFacts {
            assistant: false,
            ..facts("waiting", None)
        };
        assert_eq!(task_state(&mine, now), None, "the person's own to-do");
        let mine_running = TaskFacts {
            assistant: false,
            ..facts("working", Some("running"))
        };
        assert_eq!(
            task_state(&mine_running, now),
            Some(ExecutionState::Running),
            "a session at work on the person's task is work going on"
        );
        let archived = TaskFacts {
            archived: true,
            ..facts("working", Some("running"))
        };
        assert_eq!(task_state(&archived, now), None);
    }

    #[test]
    fn work_belongs_to_the_room_its_thread_sits_in() {
        use crate::tree::TreeNode;
        let node = |id: i64, parent: Option<i64>, task: Option<i64>| TreeNode {
            id: RoomId::new(id),
            parent: parent.map(RoomId::new),
            task: task.map(TaskId::new),
            anchor: None,
        };
        // A project's room under Main (every room's parent is Main), its thread, a subtask's.
        let tree = RoomTree::new([
            node(1, None, None),
            node(14, Some(1), None),
            node(15, Some(1), None),
            node(17, Some(14), Some(5348)),
            node(18, Some(17), Some(5349)),
        ]);
        assert_eq!(
            task_room(&tree, Some(RoomId::new(18)), None),
            RoomId::new(14)
        );
        assert_eq!(
            task_room(&tree, Some(RoomId::new(17)), None),
            RoomId::new(14)
        );
        assert_eq!(
            task_room_with_channel(&tree, None, Some(RoomId::new(15)), Some(RoomId::new(14))),
            RoomId::new(15),
            "no thread: its channel beats its project's room"
        );
        assert_eq!(
            task_room(&tree, None, Some(RoomId::new(14))),
            RoomId::new(14),
            "no thread or channel: its project's room"
        );
        assert_eq!(
            task_room(&tree, Some(RoomId::new(99)), Some(RoomId::new(14))),
            RoomId::new(14)
        );
        assert_eq!(task_room(&tree, None, None), RoomId::MAIN);
    }

    #[test]
    fn a_session_on_a_task_shows_once_as_that_task() {
        let mut t = task(5, Some(ExecutionState::Running));
        t.session = Some("r-ab12".to_owned());
        t.plan = Some((2, 7));
        t.room = RoomId::new(4);
        let list = unify(
            vec![t],
            vec![session("r-ab12", &[5], Some(ExecutionState::Running))],
        );
        assert_eq!(list.len(), 1, "{list:?}");
        let e = &list[0];
        assert_eq!(e.id, "task:5");
        assert_eq!(e.policy, ExecutionPolicy::Coding);
        assert_eq!(e.room, RoomId::new(4), "the task's room, not the session's");
        assert_eq!(e.step.as_deref(), Some("Running: cargo test"));
        assert_eq!(e.place.as_deref(), Some("Linux PC"));
        assert_eq!(e.plan, Some((2, 7)));
        assert_eq!(e.session.as_deref(), Some("r-ab12"));
    }

    #[test]
    fn a_running_session_makes_its_quiet_task_run() {
        let list = unify(
            vec![task(5, None)],
            vec![session("r-1", &[5], Some(ExecutionState::Running))],
        );
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].state, ExecutionState::Running);
        assert_eq!(list[0].title, "Task 5", "under its task's title");
        let waiting = unify(
            vec![task(5, Some(ExecutionState::Waiting))],
            vec![session("r-1", &[5], Some(ExecutionState::Running))],
        );
        assert_eq!(
            waiting[0].state,
            ExecutionState::Waiting,
            "the task's ask wins"
        );
    }

    #[test]
    fn a_session_no_task_covers_shows_on_its_own() {
        let mut mine = session("r-9", &[], Some(ExecutionState::Running));
        mine.direct = true;
        let list = unify(
            vec![task(5, Some(ExecutionState::Running))],
            vec![
                mine,
                session("r-9", &[], Some(ExecutionState::Running)),
                session("r-10", &[], None),
            ],
        );
        assert_eq!(
            list.len(),
            2,
            "deduped, and idle sessions left out: {list:?}"
        );
        let direct = list.iter().find(|e| e.id == "session:r-9");
        assert_eq!(direct.map(|e| e.policy), Some(ExecutionPolicy::Direct));
        assert_eq!(direct.map(|e| e.room), Some(RoomId::new(7)));
        assert_eq!(
            list.iter().find(|e| e.id == "task:5").map(|e| e.policy),
            Some(ExecutionPolicy::Guarded),
            "an assistant's task with no session is a worker's"
        );
    }

    #[test]
    fn under_way_comes_first_and_a_family_shows_once() {
        let mut kid = task(8, Some(ExecutionState::Running));
        kid.parent = Some(TaskId::new(6));
        let mut worker = task(9, Some(ExecutionState::Running));
        worker.worker = true;
        worker.session = Some("w-9".to_owned());
        let list = unify(
            vec![
                task(2, Some(ExecutionState::Finished)),
                task(3, Some(ExecutionState::Waiting)),
                task(6, Some(ExecutionState::Running)),
                kid,
                worker,
            ],
            Vec::new(),
        );
        let ids: Vec<&str> = list.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["task:9", "task:6", "task:3", "task:2"]);
        assert_eq!(list[0].policy, ExecutionPolicy::Guarded);
        let mut kid = task(8, Some(ExecutionState::Running));
        kid.parent = Some(TaskId::new(3));
        let list = unify(
            vec![task(3, Some(ExecutionState::Waiting)), kid],
            Vec::new(),
        );
        assert_eq!(
            list.len(),
            2,
            "a subtask at work under a parent that only waits shows"
        );
        assert_eq!(list[0].id, "task:8");
    }

    #[test]
    fn unify_threads_matches_by_room_id_first_then_task_fallback() {
        let room_thread = BoundedThreadWork {
            room_id: RoomId::new(40),
            host_room: RoomId::new(2),
            task: None,
            key: None,
            parent: None,
            title: "Design discussion".to_owned(),
            state: None,
            assistant: true,
            worker: false,
            session: None,
            machine: None,
            place: None,
            step: None,
            doing: None,
            plan: None,
            since: None,
            updated: at(10),
        };
        let task_thread = BoundedThreadWork {
            room_id: RoomId::new(41),
            host_room: RoomId::new(2),
            task: Some(TaskId::new(9)),
            key: Some("T-9".to_owned()),
            parent: None,
            title: "Build API".to_owned(),
            state: Some(ExecutionState::Waiting),
            assistant: true,
            worker: false,
            session: None,
            machine: None,
            place: None,
            step: None,
            doing: None,
            plan: Some((1, 3)),
            since: None,
            updated: at(20),
        };
        let mut by_room = session("r-room", &[], Some(ExecutionState::Running));
        by_room.thread_room = Some(RoomId::new(40));
        let by_task = session("r-task", &[9], Some(ExecutionState::Running));

        let list = unify_threads(vec![room_thread, task_thread], vec![by_room, by_task]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "thread:40");
        assert_eq!(list[0].thread_room, Some(RoomId::new(40)));
        assert_eq!(list[0].room, RoomId::new(2));
        assert_eq!(list[0].state, ExecutionState::Running);
        assert_eq!(list[0].policy, ExecutionPolicy::Coding);

        assert_eq!(list[1].id, "task:9");
        assert_eq!(list[1].thread_room, Some(RoomId::new(41)));
        assert_eq!(list[1].state, ExecutionState::Waiting);
        assert_eq!(list[1].session.as_deref(), Some("r-task"));
    }
}
