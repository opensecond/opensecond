//! The owner's "send it" in the chat as the OK for a message, and their yes in the chat about
//! a task ([`opensecond_core::guard::chat_ok`]'s rules over a room's lines). One message per OK: the
//! messages used are kept (`chatOksUsed`, the last 200).

use jiff::Timestamp;
use opensecond_core::RoomId;
use opensecond_core::guard::chat_ok::{self as rules, ChatLine, ChatOkMsg};
use opensecond_core::message::Author;
use opensecond_core::task::TaskId;
use opensecond_db::{DbError, SettingKey};

use super::Guard;

pub(crate) const USED: SettingKey<Vec<i64>> = SettingKey::new("chatOksUsed");

impl Guard {
    /// A room's lines since `since`, oldest first, as the rules read them.
    pub(super) async fn lines(
        &self,
        room: RoomId,
        since: Timestamp,
    ) -> Result<Vec<ChatLine>, DbError> {
        Ok(self
            .inner
            .messages
            .said_since(room, since, 500)
            .await?
            .into_iter()
            .map(|m| ChatLine {
                id: m.id.get(),
                at: m.created_at,
                text: m.text,
                mine: m.author == Author::User,
                reply_to: m.reply_to.map(opensecond_core::MessageId::get),
            })
            .collect())
    }

    /// The owner's OK in `room` for exactly `text` to `to` (`to_self`: their own chat), after
    /// the card asked at `asked` when there is one.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn find_chat_ok(
        &self,
        room: RoomId,
        text: &str,
        to: &str,
        to_self: bool,
        asked: Option<Timestamp>,
    ) -> Result<Option<ChatOkMsg>, DbError> {
        let now = self.now();
        let lines = self
            .lines(room, now - rules::WINDOW - rules::WINDOW)
            .await?;
        let used = self.inner.settings.get_or(&USED, Vec::new()).await?;
        Ok(rules::find(&lines, text, to, to_self, asked, &used, now))
    }

    /// The owner's yes about the task in one of `rooms`, when they gave one in the window.
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn task_chat_ok(
        &self,
        task: TaskId,
        rooms: &[RoomId],
    ) -> Result<Option<ChatOkMsg>, DbError> {
        let now = self.now();
        let key = task.key();
        let mut seen = Vec::new();
        for room in rooms {
            if seen.contains(room) {
                continue;
            }
            seen.push(*room);
            let lines = self
                .lines(*room, now - rules::WINDOW - rules::WINDOW)
                .await?;
            if let Some(ok) = rules::task_ok(&lines, &key, now) {
                return Ok(Some(ok));
            }
        }
        Ok(None)
    }

    /// Spends the owner's message `id` as an OK: one message per OK. `false` when it was
    /// spent already (another call got there first).
    ///
    /// # Errors
    ///
    /// [`DbError`].
    pub async fn spend(&self, id: i64) -> Result<bool, DbError> {
        self.inner
            .settings
            .update(&USED, Vec::new(), |used| {
                if used.contains(&id) {
                    return false;
                }
                used.push(id);
                let extra = used.len().saturating_sub(200);
                used.drain(..extra);
                true
            })
            .await
    }

    /// The task's line on which message of the owner's gave the OK.
    pub(crate) async fn ok_line(&self, ok: &ChatOkMsg, room: RoomId) -> String {
        let name = self.room_name(room).await;
        rules::ok_line(ok, &self.hhmm(ok.at), &name)
    }

    /// The card `question` still open on the task is answered by an OK given another way: no-op
    /// in Core (task card state is owned by the tasks plugin).
    ///
    /// # Errors
    ///
    /// [`super::GuardError`].
    pub fn close_card(
        &self,
        _task: TaskId,
        _question: &str,
    ) -> impl Future<Output = Result<(), super::GuardError>> {
        std::future::ready(Ok(()))
    }
}
