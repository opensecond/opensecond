//! The guard rails around what the assistant and its workers do, over `opensecond_core::guard`'s
//! rules: where the owner's OKs are kept (the settings), who is asked, and what a step that
//! is held back is told.
//!
//! - [`grants`]: one job, one OK: the job's grant, the OK of an exact text for any channel,
//!   a post's OK, the cards about one step only, the standing OK for a 1:1 chat.
//! - [`chat_ok`]: the owner's go in the chat on an exact text, and their yes about a task.
//! - [`outward`]: a push, merge or deploy held until the owner's words cover it.
//! - [`go_ahead`]: the Go ahead cards of a job's final steps (the browser's and the Mac's).
//! - [`desk`]: [`desk::GuardHeard`], handing each of the owner's messages to these rails
//!   (the browser and Mac tools' `GuardDesk` / `GuardGate` live in `app::plugin_bridges_w23`).
//! - [`ask_guard`]: an ask the owner's words already cover comes back "do it".
//! - [`agents`]: a task made in a configured agent's room, decided by the agent's policies.
//! - [`send_tap`]: the owner's Send it on a message's card sends it there and then, and the
//!   [`SendOks`](opensecond_plugin_sdk::send_oks::SendOks) messaging asks.
//!
//! Outside services are traits: the judge model ([`Judge`], none by default) and a folder's
//! git remotes ([`RepoRemotes`], `git remote -v`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use opensecond_core::task::{Owner, Status, Task, TaskId};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{Database, DbError, EventStore, MessageStore, RoomStore, SettingStore};

use opensecond_plugin_messaging::Messaging;

use crate::convert::timestamp_to_api;

mod agent_files;
pub mod agents;
pub mod ask_guard;
pub mod chat_ok;
pub mod desk;
pub mod go_ahead;
pub mod grants;
pub mod outward;
pub mod send_tap;

pub use outward::{GitRemotes, RepoRemotes};

/// The judge model: one turn, no tools, its instructions and the prompt in, its text out.
pub trait Judge: std::fmt::Debug + Send + Sync {
    /// Whether there is a judge to ask: without one the guard is off.
    fn on(&self) -> bool {
        true
    }

    /// The judge's answer to `prompt` under `rules`; none when it couldn't answer.
    fn judge<'a>(&'a self, rules: &'a str, prompt: &'a str) -> BoxFuture<'a, Option<String>>;
}

/// No judge: the guard is off, and every ask reaches the owner.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoJudge;

impl Judge for NoJudge {
    fn on(&self) -> bool {
        false
    }

    fn judge<'a>(&'a self, _: &'a str, _: &'a str) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }
}

/// Why a guard rail could not answer.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum GuardError {
    /// The database failed.
    #[error("the guard rails could not read or write their OKs")]
    Db(#[from] DbError),
    /// An agent's approval could not be asked for or used.
    #[error(transparent)]
    Approvals(#[from] crate::services::approvals::ApprovalError),
}

/// How the guard rails are set up.
#[derive(Clone, Debug, Default)]
pub struct GuardConfig {
    /// The repositories whose push and merge always go through (`owner/name`, or `*/name` for
    /// a name under any owner); none by default.
    pub always_merge: Vec<String>,
    /// A JSON file of the people the assistant may message without an OK per text
    /// (`{ "Name": ["slack:team:id", "wa:123"] }`), read at every send; none: nobody.
    pub send_without_ok: Option<PathBuf>,
    /// The server user's home (`~` and `$HOME` in a command line).
    pub home: Option<PathBuf>,
}

/// The guard rails. Cheap to clone.
#[derive(Clone, Debug)]
pub struct Guard {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    settings: SettingStore,
    messages: MessageStore,
    rooms: RoomStore,
    scopes: opensecond_db::ScopeStore,
    events: EventStore,
    clock: Arc<dyn Clock>,
    zone: TimeZone,
    config: GuardConfig,
    judge: Arc<dyn Judge>,
    remotes: Arc<dyn RepoRemotes>,
    /// Messaging, for a card's Send it, once it is built (it is built after the guard).
    messaging: OnceLock<Messaging>,
    /// The owner's standing rules, for the ask guard, once set.
    learning: OnceLock<opensecond_plugin_memory::LearningService>,
    /// The facts the owner set, for the ask guard, once set.
    facts: OnceLock<opensecond_plugin_memory::FactService>,
    /// The approvals and agents, for the tasks made in an agent's room, once set.
    agents: OnceLock<agents::AgentHook>,
    /// The cards whose send answer the owner just tapped: `(task, asked)`, read once by the
    /// sending tool's own guard.
    tapped: Mutex<Vec<(i64, Timestamp)>>,
    /// The assistant's last verdicts on commands the outward rules couldn't be sure of:
    /// (folder and command, whether it only reads).
    read_only: Mutex<Vec<(String, bool)>>,
}

/// What the guard rails are built from.
#[derive(Clone, Debug)]
pub struct GuardParts {
    /// The database.
    pub db: Database,
    /// What time it is.
    pub clock: Arc<dyn Clock>,
    /// The server's time zone (the times of day an OK names).
    pub zone: TimeZone,
    /// The setup.
    pub config: GuardConfig,
    /// The ask guard's judge.
    pub judge: Arc<dyn Judge>,
    /// A folder's git remotes.
    pub remotes: Arc<dyn RepoRemotes>,
}

impl Guard {
    /// The judge model: one turn of the assistant's model, no tools (also what reads a typed
    /// Tasks filter).
    #[must_use]
    pub fn judge(&self) -> Arc<dyn Judge> {
        Arc::clone(&self.inner.judge)
    }

    /// The guard rails over `parts`.
    #[must_use]
    pub fn new(parts: GuardParts) -> Self {
        let GuardParts {
            db,
            clock,
            zone,
            config,
            judge,
            remotes,
        } = parts;
        Self {
            inner: Arc::new(Inner {
                settings: db.settings(),
                messages: db.messages(),
                rooms: db.rooms(),
                scopes: db.scopes(),
                events: db.events(),
                clock,
                zone,
                config,
                judge,
                remotes,
                messaging: OnceLock::new(),
                learning: OnceLock::new(),
                facts: OnceLock::new(),
                agents: OnceLock::new(),
                tapped: Mutex::new(Vec::new()),
                read_only: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Hands the guard rails messaging, for the cards' Send it.
    pub fn use_messaging(&self, messaging: Messaging) {
        if self.inner.messaging.set(messaging).is_err() {
            tracing::warn!("the guard rails have their messaging already");
        }
    }

    /// Hands the ask guard the owner's standing rules and facts, which the judge reads.
    pub fn use_memory(
        &self,
        learning: opensecond_plugin_memory::LearningService,
        facts: opensecond_plugin_memory::FactService,
    ) {
        if self.inner.learning.set(learning).is_err() || self.inner.facts.set(facts).is_err() {
            tracing::warn!("the guard rails have their memory already");
        }
    }

    pub(crate) fn events(&self) -> &EventStore {
        &self.inner.events
    }

    pub(crate) fn now(&self) -> Timestamp {
        self.inner.clock.now()
    }

    /// `at` as the settings write an instant (the wire's ISO form).
    fn iso(at: Timestamp) -> String {
        timestamp_to_api(at).as_str().to_owned()
    }

    /// An ISO instant read back.
    fn parse(at: &str) -> Option<Timestamp> {
        at.parse().ok()
    }

    /// `at`'s time of day on the server's clock, `16:34`.
    fn hhmm(&self, at: Timestamp) -> String {
        at.to_zoned_datetime(self.inner.zone.clone())
            .strftime("%H:%M")
            .to_string()
    }

    /// The home folder, as a command line's `~` reads it.
    fn home(&self) -> String {
        self.inner
            .config
            .home
            .as_ref()
            .map_or_else(|| "/".to_owned(), |home| home.display().to_string())
    }

    pub(crate) async fn task(&self, id: TaskId) -> Result<Option<Task>, DbError> {
        if id.get() <= 0 {
            return Ok(None);
        }
        let room = match self.inner.rooms.of_task(id).await? {
            Some(room) => Some(room),
            None => self
                .inner
                .rooms
                .get(RoomId::new(id.get()))
                .await?
                .filter(|r| r.parent.is_some()),
        };
        let (title, status, created, room_id) = if let Some(room) = room {
            let settled = self
                .inner
                .rooms
                .thread_meta(room.id)
                .await?
                .is_some_and(|meta| meta.settled_at.is_some());
            let status = if room.is_archived() {
                Status::Canceled
            } else if settled {
                Status::Done
            } else {
                Status::Todo
            };
            (room.name, status, room.created_at, Some(room.id))
        } else {
            let now = self.now();
            (id.key(), Status::Todo, now, None)
        };
        Ok(Some(Task {
            id,
            title,
            body: None,
            owner: Owner::Assistant,
            status,
            goal: None,
            project: None,
            pid: None,
            hard: false,
            size: None,
            priority: 0,
            due: None,
            today: false,
            parked_until: None,
            decide_by: None,
            decision: None,
            action: None,
            created,
            updated: created,
            done_at: (status == Status::Done).then_some(created),
            last: None,
            parent: None,
            progress: None,
            total: None,
            unit: None,
            tracked: false,
            eta: None,
            ultra: false,
            model: None,
            area: None,
            finding: false,
            landed: None,
            fixed_by: None,
            runner: None,
            next: None,
            worker: None,
            session: None,
            requested: None,
            requested_by: None,
            verified_requester: None,
            space: None,
            room: room_id,
            assignee_agent_id: None,
            fence_token: 1,
        }))
    }

    /// Resolves the room for `task` via Core `rooms`, falling back to [`RoomId::MAIN`] when no
    /// linked room exists.
    pub async fn room_of(&self, task: TaskId) -> RoomId {
        match self.inner.rooms.of_task(task).await {
            Ok(Some(room)) => room.id,
            Ok(None) => match self.inner.rooms.get(RoomId::new(task.get())).await {
                Ok(Some(room)) if room.parent.is_some() => room.id,
                _ => RoomId::MAIN,
            },
            Err(error) => {
                tracing::warn!(
                    %error,
                    task = task.get(),
                    "a task's room wasn't read; falling back to Main"
                );
                RoomId::MAIN
            }
        }
    }

    /// A room's name, as a line names it.
    async fn room_name(&self, room: RoomId) -> String {
        if room == RoomId::MAIN {
            return "Main".to_owned();
        }
        match self.inner.rooms.get(room).await {
            Ok(Some(room)) => room.name,
            _ => format!("room {room}"),
        }
    }

    fn take_tap(&self, task: i64, asked: Timestamp) -> bool {
        let mut tapped = self
            .inner
            .tapped
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = tapped.len();
        tapped.retain(|(t, at)| !(*t == task && *at == asked));
        tapped.len() != before
    }

    fn note_tap(&self, task: i64, asked: Timestamp) {
        self.inner
            .tapped
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((task, asked));
    }
}

/// A boxed future, for the traits here.
pub type Answer<'a, T> = BoxFuture<'a, T>;
