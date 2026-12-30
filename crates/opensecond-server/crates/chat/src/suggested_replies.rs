//! One-tap answers the assistant offers with a reply: `suggest_replies` queues them on the
//! room's running turn, they are kept with the answer that turn posts, and they ride on that
//! answer's chat line (the state's `chat`, `GET /api/history`, the live stream) until the person
//! writes again in the room, which drops them.
//!
//! Nothing else happens: no task, nothing under Needs you. A tap just sends the chip's message
//! like any other.

use opensecond_api::chat::{ChatMessage, SuggestedReply};
use opensecond_core::{MessageId, RoomId};
use opensecond_db::{DbError, SuggestedReplyStore};

use opensecond_server_foundation::convert::message_from_api;

/// Keeps `replies` as the one-tap answers of `message`, the reply just posted. None: nothing.
///
/// # Errors
///
/// [`DbError`] when they could not be written.
pub async fn keep(
    store: &SuggestedReplyStore,
    message: MessageId,
    replies: &[SuggestedReply],
) -> Result<(), DbError> {
    if replies.is_empty() {
        return Ok(());
    }
    match serde_json::to_string(replies) {
        Ok(json) => store.set(message, json).await,
        Err(error) => {
            tracing::warn!(%error, "an answer's suggested replies could not be written");
            Ok(())
        }
    }
}

/// Puts each answer's one-tap answers on its line.
///
/// # Errors
///
/// [`DbError`] when they could not be read.
pub async fn fill(store: &SuggestedReplyStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines
        .iter()
        .filter(|line| !line.mine && !line.event)
        .map(|line| message_from_api(line.id))
        .collect();
    let kept = store.of_messages(&ids).await?;
    apply(kept, lines);
    Ok(())
}

/// Applies pre-fetched suggested replies onto `lines`.
pub fn apply(mut kept: std::collections::BTreeMap<MessageId, String>, lines: &mut [ChatMessage]) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(json) = kept.remove(&message_from_api(line.id)) {
            match serde_json::from_str(&json) {
                Ok(replies) => line.suggested_replies = replies,
                Err(error) => {
                    tracing::warn!(%error, id = %line.id, "an answer's suggested replies could not be read");
                }
            }
        }
    }
}

/// Drops `room`'s one-tap answers: the person wrote, so they are stale.
pub async fn clear(store: &SuggestedReplyStore, room: RoomId) {
    if let Err(error) = store.clear_room(room).await {
        tracing::warn!(%error, %room, "the room's suggested replies could not be dropped");
    }
}
