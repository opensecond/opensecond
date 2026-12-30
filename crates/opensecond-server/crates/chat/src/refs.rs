//! The chips under the assistant's answers: found in an answer's text when it is stored
//! ([`opensecond_core::refs`]), kept with the message, and put back on its chat line wherever the
//! chat is shown (the state's `chat`, `GET /api/history`).

use opensecond_api::chat::{ChatMessage, MessageRef, RefKind};
use opensecond_api::node::RollupMeta;
use opensecond_core::MessageId;
use opensecond_core::refs::{LinkKind, LinkRef, link_refs};
use opensecond_db::{DbError, MessageRefStore};

use opensecond_server_foundation::convert::message_from_api;

/// An answer's chips as the chat shows them; none when its text has no link worth one.
#[must_use]
pub fn refs_of(text: &str) -> Vec<MessageRef> {
    link_refs(text).into_iter().map(to_api).collect()
}

fn to_api(chip: LinkRef) -> MessageRef {
    let kind = match chip.kind {
        LinkKind::PullRequest => RefKind::Pr,
        LinkKind::Ticket => RefKind::Ticket,
        LinkKind::Report => RefKind::Report,
    };
    MessageRef {
        kind,
        label: chip.label,
        task: None,
        title: Some(chip.title),
        url: Some(chip.url),
        name: None,
        room: None,
        trigger: None,
    }
}

/// Stores explicit `refs` (such as roll-up `thread` chips) on `message`.
///
/// # Errors
///
/// [`DbError`].
pub async fn keep_refs(
    store: &MessageRefStore,
    message: MessageId,
    refs: &[MessageRef],
) -> Result<(), DbError> {
    if refs.is_empty() {
        return Ok(());
    }
    match serde_json::to_string(refs) {
        Ok(json) => store.set(message, json).await,
        Err(error) => {
            tracing::warn!(%error, "explicit message chips could not be written");
            Ok(())
        }
    }
}

/// Keeps `message`'s chips, found in its `text`; nothing when it has none.
///
/// # Errors
///
/// [`DbError`].
pub async fn keep(store: &MessageRefStore, message: MessageId, text: &str) -> Result<(), DbError> {
    let refs = refs_of(text);
    if refs.is_empty() {
        return Ok(());
    }
    match serde_json::to_string(&refs) {
        Ok(json) => store.set(message, json).await,
        Err(error) => {
            tracing::warn!(%error, "an answer's chips could not be written");
            Ok(())
        }
    }
}

/// Puts each line's kept chips back on it.
///
/// # Errors
///
/// [`DbError`].
pub async fn fill(store: &MessageRefStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines.iter().map(|line| message_from_api(line.id)).collect();
    let kept = store.of_messages(&ids).await?;
    apply(&kept, lines);
    Ok(())
}

/// Applies pre-fetched message chips onto `lines`.
pub fn apply(kept: &std::collections::BTreeMap<MessageId, String>, lines: &mut [ChatMessage]) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(json) = kept.get(&message_from_api(line.id)) {
            match serde_json::from_str::<Vec<MessageRef>>(json) {
                Ok(refs) => {
                    if let Some(thread_ref) = refs
                        .iter()
                        .find(|r| r.kind == RefKind::Thread && r.room.is_some())
                        && let (Some(room), Some(trigger)) =
                            (thread_ref.room, thread_ref.trigger.clone())
                    {
                        line.rollup = Some(RollupMeta {
                            room,
                            task: thread_ref.task,
                            key: Some(thread_ref.label.clone()),
                            title: thread_ref.title.clone(),
                            trigger,
                        });
                    }
                    line.refs = refs;
                }
                Err(error) => tracing::warn!(%error, "an answer's chips could not be read"),
            }
        }
    }
}
