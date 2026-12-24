//! Structured interactive cards ([`MessageBlock`]) attached to assistant chat messages.
//!
//! Persisted in `message_blocks`, hydrated in `GET /api/state`, `GET /api/history`, and `LiveHub`
//! `chat_message` frames. Unknown stored `kind` values degrade gracefully to
//! [`MessageBlock::Unknown`].

use opensecond_api::chat::{ChatMessage, MessageBlock};
use opensecond_core::MessageId;
use opensecond_db::{DbError, MessageBlockStore, NewMessageBlock};

use crate::convert::message_from_api;

/// Persists `blocks` for `message` in display order. Does nothing when `blocks` is empty.
///
/// # Errors
///
/// [`DbError`] when persisting blocks fails.
pub async fn keep(
    store: &MessageBlockStore,
    message: MessageId,
    blocks: &[MessageBlock],
    now: jiff::Timestamp,
) -> Result<(), DbError> {
    if blocks.is_empty() {
        return Ok(());
    }
    let mut entries = Vec::with_capacity(blocks.len());
    for block in blocks {
        let Ok(payload_json) = block.payload_json() else {
            tracing::warn!(
                kind = block.kind(),
                "message block payload could not be serialized"
            );
            continue;
        };
        entries.push(NewMessageBlock {
            kind: block.kind().to_owned(),
            payload_json,
        });
    }
    if entries.is_empty() {
        return Ok(());
    }
    store.set(message, &entries, now).await
}

/// Hydrates each assistant line's [`ChatMessage::blocks`] from `store`.
///
/// # Errors
///
/// [`DbError`] when reading blocks fails.
pub async fn fill(store: &MessageBlockStore, lines: &mut [ChatMessage]) -> Result<(), DbError> {
    let ids: Vec<MessageId> = lines
        .iter()
        .filter(|line| !line.mine)
        .map(|line| message_from_api(line.id))
        .collect();
    let kept = store.of_messages(&ids).await?;
    apply(kept, lines);
    Ok(())
}

/// Applies pre-fetched message blocks onto `lines`.
pub(crate) fn apply(
    mut kept: std::collections::BTreeMap<MessageId, Vec<opensecond_db::StoredMessageBlock>>,
    lines: &mut [ChatMessage],
) {
    if kept.is_empty() {
        return;
    }
    for line in lines {
        if let Some(stored_blocks) = kept.remove(&message_from_api(line.id)) {
            let mut decoded = Vec::with_capacity(stored_blocks.len());
            for stored in stored_blocks {
                match MessageBlock::from_stored(&stored.kind, &stored.payload_json) {
                    Ok(block) => decoded.push(block),
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            id = %line.id,
                            kind = %stored.kind,
                            "a message block's JSON could not be parsed"
                        );
                    }
                }
            }
            line.blocks = decoded;
        }
    }
}
