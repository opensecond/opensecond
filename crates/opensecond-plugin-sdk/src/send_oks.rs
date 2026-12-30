//! Shared send-approval contract between the server's guard rails and outbound messaging
//! adapters.
//!
//! [`SendOks`] lets outbound adapters check whether the owner already authorized an exact message
//! (a tap on the task card, an explicit go in chat, an OK on another card, or a standing OK for
//! a 1:1 chat) and spend that authorization once sent. [`CardOnly`] is the default no-op
//! implementation when guard rails are not wired.

use std::fmt;

use futures_util::future::BoxFuture;
use jiff::Timestamp;
use opensecond_core::RoomId;

/// Raw task identifier used by [`SendOks`].
pub type TaskId = i64;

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
