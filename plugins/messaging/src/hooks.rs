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

/// A task's id.
pub type TaskId = i64;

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

/// An OK the owner gave in the chat: their go as their next message after they were shown the
/// exact text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatOk {
    /// Its id, to spend it.
    pub id: String,
    /// The line the task's log gets for it.
    pub line: String,
}

/// An OK of an exact text given elsewhere (on another card): how it was given.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextOk {
    /// How the owner OK'd it, for the log.
    pub how: String,
}

/// The ways besides the task's card that the owner OKs a message (the guard rails' area).
pub trait SendOks: fmt::Debug + Send + Sync {
    /// Whether the owner tapped the card's send answer for the card asked at `asked`.
    fn tapped(&self, task: TaskId, asked: Timestamp) -> BoxFuture<'_, bool>;

    /// The owner's go in `room` for exactly `text` to `to`, when they gave one (after the card
    /// asked at `asked`, when there is one). `to_self`: the owner's own chat.
    fn chat_ok<'a>(
        &'a self,
        room: Option<RoomId>,
        text: &'a str,
        to: &'a str,
        to_self: bool,
        asked: Option<Timestamp>,
    ) -> BoxFuture<'a, Option<ChatOk>>;

    /// Spends `ok` on one message; false when it was spent already.
    fn spend<'a>(&'a self, ok: &'a ChatOk) -> BoxFuture<'a, bool>;

    /// The owner's OK of exactly `text` on another card of `task`, if there is one.
    fn text_ok<'a>(&'a self, task: TaskId, text: &'a str) -> BoxFuture<'a, Option<TextOk>>;

    /// The owner's standing OK for these chats (a 1:1 chat on their list), as a line for the
    /// log.
    fn standing_ok<'a>(
        &'a self,
        chats: &'a [String],
        one_to_one: bool,
    ) -> BoxFuture<'a, Option<String>>;

    /// `text` went out (or was tried) on `task` through `via`: its OK is used up.
    fn sent<'a>(&'a self, task: TaskId, text: &'a str, via: &'a str) -> BoxFuture<'a, ()>;

    /// The card `question` on `task` is answered by an OK given another way: it closes.
    fn close_card<'a>(&'a self, task: TaskId, question: &'a str) -> BoxFuture<'a, ()>;
}

/// Only the card's Send it counts: no standing OKs, no OK in the chat, no taps.
#[derive(Clone, Copy, Debug, Default)]
pub struct CardOnly;

impl SendOks for CardOnly {
    fn tapped(&self, _: TaskId, _: Timestamp) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }

    fn chat_ok<'a>(
        &'a self,
        _: Option<RoomId>,
        _: &'a str,
        _: &'a str,
        _: bool,
        _: Option<Timestamp>,
    ) -> BoxFuture<'a, Option<ChatOk>> {
        Box::pin(async { None })
    }

    fn spend<'a>(&'a self, _: &'a ChatOk) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }

    fn text_ok<'a>(&'a self, _: TaskId, _: &'a str) -> BoxFuture<'a, Option<TextOk>> {
        Box::pin(async { None })
    }

    fn standing_ok<'a>(&'a self, _: &'a [String], _: bool) -> BoxFuture<'a, Option<String>> {
        Box::pin(async { None })
    }

    fn sent<'a>(&'a self, _: TaskId, _: &'a str, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn close_card<'a>(&'a self, _: TaskId, _: &'a str) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
}
