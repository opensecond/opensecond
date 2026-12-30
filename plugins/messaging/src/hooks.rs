//! What messaging needs from other areas, behind traits so it can be wired to them: the tasks
//! (where the owner is asked, and answers, and where what was sent is logged) and the other
//! ways the owner can OK a message (the guard rails' standing OKs, an OK in the chat, a tap on
//! a card). The server host provides `ServerTasks`; [`NoTasks`] stands in where there are none
//! (with no tasks nothing can be asked, so nothing is ever sent as the owner). Until the guard
//! rails are wired in, [`CardOnly`] stands in: the owner's Send it on the task's card is the one
//! OK there is. The server host also bridges `WhatsAppAnswers` back into the assistant's own
//! WhatsApp number's tasks.

use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RoomId;
pub use opensecond_core::task::AskId;
pub use opensecond_plugin_sdk::send_oks::{CardOnly, ChatOk, SendOks, TaskId, TextOk};

/// Why another area didn't do what was asked.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HookError {
    /// That area isn't wired into this server.
    #[error("{0} isn't set up on this server")]
    NotWired(&'static str),
    /// It failed; its words.
    #[error("{0}")]
    Failed(String),
}

/// A question put to the owner on a task, with the answers to tap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    /// The question.
    pub question: String,
    /// The answers offered; none for a free reply.
    pub options: Vec<String>,
    /// The card's title.
    pub title: String,
    /// The lines that go with it (to, from, the message).
    pub brief: Vec<String>,
    /// It approves something to go out (a send card).
    pub approve: bool,
}

/// An answer the owner chose on a task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chosen {
    /// When the owner chose it.
    pub at: Timestamp,
    /// The answer chosen (`Send it`, `Cancel`, `Allow`...).
    pub choice: String,
}

/// The owner's answers to one ask on a task, and the task's latest ask.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answers {
    /// The answers chosen to that ask, oldest first.
    pub chosen: Vec<Chosen>,
    /// The task's latest ask: when it is another, that ask was replaced.
    pub latest: Option<AskId>,
}

/// The tasks, as messaging uses them.
pub trait Tasks: fmt::Debug + Send + Sync {
    /// Makes a task for the owner titled `title`, in `room`'s project.
    fn create<'a>(
        &'a self,
        title: &'a str,
        room: RoomId,
    ) -> BoxFuture<'a, Result<TaskId, HookError>>;

    /// Whether `task` is still open; none when there is no such task.
    fn is_open(&self, task: TaskId) -> BoxFuture<'_, Result<Option<bool>, HookError>>;

    /// Asks the owner `ask` on `task` (and pushes it to the phones); the ask's id.
    fn ask(&self, task: TaskId, ask: Ask) -> BoxFuture<'_, Result<AskId, HookError>>;

    /// Notes `text` on `task`, as the assistant.
    fn note(&self, task: TaskId, text: String) -> BoxFuture<'_, Result<(), HookError>>;

    /// The answers the owner chose on `task` to the ask `ask`, and the task's latest ask.
    fn answers(&self, task: TaskId, ask: AskId) -> BoxFuture<'_, Result<Answers, HookError>>;

    /// Marks `task` done.
    fn done(&self, task: TaskId) -> BoxFuture<'_, Result<(), HookError>>;

    /// The room of the project called `name`, made (with `instructions` as its standing
    /// instructions) when there is none and `make` is set; none when there is no such project
    /// and it wasn't made.
    fn project_room<'a>(
        &'a self,
        name: &'a str,
        instructions: &'a str,
        make: bool,
    ) -> BoxFuture<'a, Result<Option<RoomId>, HookError>>;
}

/// No tasks on this server: nothing can be asked or noted, and no project has a room of its
/// own (the main room stands in for the one messaging would make).
#[derive(Clone, Copy, Debug, Default)]
pub struct NoTasks;

impl Tasks for NoTasks {
    fn create<'a>(&'a self, _: &'a str, _: RoomId) -> BoxFuture<'a, Result<TaskId, HookError>> {
        Box::pin(async { Err(HookError::NotWired("tasks")) })
    }

    fn is_open(&self, _: TaskId) -> BoxFuture<'_, Result<Option<bool>, HookError>> {
        Box::pin(async { Ok(None) })
    }

    fn ask(&self, _: TaskId, _: Ask) -> BoxFuture<'_, Result<AskId, HookError>> {
        Box::pin(async { Err(HookError::NotWired("tasks")) })
    }

    fn note(&self, _: TaskId, _: String) -> BoxFuture<'_, Result<(), HookError>> {
        Box::pin(async { Err(HookError::NotWired("tasks")) })
    }

    fn answers(&self, _: TaskId, _: AskId) -> BoxFuture<'_, Result<Answers, HookError>> {
        Box::pin(async { Ok(Answers::default()) })
    }

    fn done(&self, _: TaskId) -> BoxFuture<'_, Result<(), HookError>> {
        Box::pin(async { Err(HookError::NotWired("tasks")) })
    }

    fn project_room<'a>(
        &'a self,
        _: &'a str,
        _: &'a str,
        make: bool,
    ) -> BoxFuture<'a, Result<Option<RoomId>, HookError>> {
        Box::pin(async move { Ok(make.then_some(RoomId::MAIN)) })
    }
}
